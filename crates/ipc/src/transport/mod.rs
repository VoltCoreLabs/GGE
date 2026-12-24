//! Explicit owned local Windows IPC. Fixed user/session endpoint, one server instance and
//! one bounded connection per command. A request/response is exactly one Win32 message
//! carrying one full encoded frame: same-message trailing bytes refuse before dispatch or
//! acceptance. A separate later message is never another command. The only post-response
//! record is a one-byte delivery receipt. Not a game, network, launch or arbitrary command
//! channel. A hostile same-user process is outside this trust boundary.
mod win;

use crate::protocol::{
    Command, MAX_FRAME_BYTES, ProtocolError, Request, Response, decode_request, decode_response,
    encode_frame, encode_request, encode_response, frame_payload, validate_response,
};
use crate::runtime::RuntimeHandle;
use std::os::windows::io::OwnedHandle;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
pub use win::ConsoleStop;
use win::Endpoint;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const SERVER_IDLE_SLICE: Duration = Duration::from_secs(2);
const READ_TIMEOUT: Duration = Duration::from_secs(1);
const OWNER_TIMEOUT: Duration = Duration::from_secs(1);
const WRITE_TIMEOUT: Duration = Duration::from_secs(1);
const CLIENT_TRANSACTION: Duration = Duration::from_secs(5);
const PIPE_BUFFER: u32 = (MAX_FRAME_BYTES + 4) as u32;
const DELIVERY_RECEIPT: u8 = 0xa5;
static CLIENT_ACTIVE: AtomicBool = AtomicBool::new(false);
static SERVER_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransportError {
    /// No current owned endpoint or a disconnected pipe before a confirmed response.
    Unavailable,
    PeerMismatch,
    EndpointBusy,
    Timeout,
    /// A mutation may have reached the authoritative peer; query state before another command.
    Uncertain,
    VersionMismatch,
    Protocol,
    Io,
    Cancelled,
}
impl TransportError {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::PeerMismatch => "peer_mismatch",
            Self::EndpointBusy => "endpoint_busy",
            Self::Timeout => "timeout",
            Self::Uncertain => "uncertain",
            Self::VersionMismatch => "protocol_mismatch",
            Self::Protocol => "protocol",
            Self::Io => "io",
            Self::Cancelled => "cancelled",
        }
    }
}
impl std::fmt::Display for TransportError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(self.as_str())
    }
}
impl std::error::Error for TransportError {}
fn codec(error: ProtocolError) -> TransportError {
    if matches!(error, ProtocolError::VersionMismatch) {
        TransportError::VersionMismatch
    } else {
        TransportError::Protocol
    }
}
struct Admission(&'static AtomicBool);
impl Admission {
    fn acquire(flag: &'static AtomicBool) -> Result<Self, TransportError> {
        if !win::healthy() {
            return Err(TransportError::Io);
        }
        if flag.swap(true, Ordering::AcqRel) {
            return Err(TransportError::EndpointBusy);
        }
        Ok(Self(flag))
    }
}
impl Drop for Admission {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn read_body(
    pipe: &OwnedHandle,
    stop: Option<&OwnedHandle>,
    deadline: Instant,
) -> Result<Vec<u8>, TransportError> {
    let record = win::read_message(pipe, PIPE_BUFFER as usize, stop, deadline)?;
    // Entire message was read, so declared vs actual length (including any suffix) is
    // checked before decoding and before the owner can receive a mutating command.
    Ok(frame_payload(&record).map_err(codec)?.to_vec())
}
fn serve_one(
    pipe: &OwnedHandle,
    endpoint: &Endpoint,
    stop: &OwnedHandle,
    runtime: &RuntimeHandle,
) -> Result<(), TransportError> {
    win::verify_peer(pipe, endpoint, true)?;
    let raw = read_body(pipe, Some(stop), Instant::now() + READ_TIMEOUT)?;
    let request = decode_request(&raw).map_err(codec)?;
    if win::signalled(stop) {
        return Err(TransportError::Cancelled);
    }
    let response = runtime
        .dispatch(request, Instant::now() + OWNER_TIMEOUT)
        .map_err(codec)?;
    let frame = encode_frame(&encode_response(&response).map_err(codec)?).map_err(codec)?;
    let deadline = Instant::now() + WRITE_TIMEOUT;
    win::write_message(pipe, &frame, Some(stop), deadline)?;
    // DisconnectNamedPipe discards buffered data. Wait boundedly for the client's one-byte
    // delivery receipt after it validates the complete correlated response, not FlushFileBuffers.
    let receipt = win::read_message(pipe, 1, Some(stop), deadline)?;
    if receipt.as_slice() != [DELIVERY_RECEIPT] {
        return Err(TransportError::Protocol);
    }
    Ok(())
}
fn worker(
    pipe: OwnedHandle,
    endpoint: Endpoint,
    stop: &OwnedHandle,
    stopping: &AtomicBool,
    runtime: RuntimeHandle,
) -> Result<(), TransportError> {
    while !stopping.load(Ordering::Acquire) && !win::signalled(stop) {
        if !win::healthy() {
            return Err(TransportError::Io);
        }
        match win::connect(&pipe, stop, Instant::now() + SERVER_IDLE_SLICE) {
            Ok(()) => {
                let result = serve_one(&pipe, &endpoint, stop, &runtime);
                win::disconnect(&pipe);
                if matches!(result, Err(TransportError::Cancelled))
                    || stopping.load(Ordering::Acquire)
                    || win::signalled(stop)
                {
                    break;
                }
                if !win::healthy() {
                    return Err(TransportError::Io);
                }
                // Bad peer/protocol, disconnect or timeout is confined to this connection;
                // no second command is read and no replay is performed on its behalf.
            }
            Err(TransportError::Timeout | TransportError::Unavailable) => win::disconnect(&pipe),
            Err(TransportError::Cancelled) => break,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// The explicitly created local owned peer server. Startup refuses an existing endpoint.
/// Drop/shutdown cancels pending local I/O and waits only for the bounded worker path; it
/// is intended for setup/teardown, never on a frame-submission hot path.
pub struct OwnedServer {
    stop: Arc<OwnedHandle>,
    stopping: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<(), TransportError>>>,
    _admission: Admission,
}
impl OwnedServer {
    pub fn start(runtime: RuntimeHandle) -> Result<Self, TransportError> {
        Self::start_at(runtime, Endpoint::current()?)
    }
    fn start_at(runtime: RuntimeHandle, endpoint: Endpoint) -> Result<Self, TransportError> {
        let admission = Admission::acquire(&SERVER_ACTIVE)?;
        let pipe = win::create_pipe(&endpoint, PIPE_BUFFER)?;
        let stop = Arc::new(win::event()?);
        let running = Arc::new(AtomicBool::new(true));
        let stopping = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let worker_stopping = Arc::clone(&stopping);
        let worker_running = Arc::clone(&running);
        let worker = thread::Builder::new()
            .name("gge-owned-ipc".into())
            .spawn(move || {
                // Clear running even if the worker unexpectedly panics; owner will stop.
                struct Running(Arc<AtomicBool>);
                impl Drop for Running {
                    fn drop(&mut self) {
                        self.0.store(false, Ordering::Release);
                    }
                }
                let _running = Running(worker_running);
                worker(pipe, endpoint, &worker_stop, &worker_stopping, runtime)
            })
            .map_err(|_| TransportError::Io)?;
        Ok(Self {
            stop,
            stopping,
            running,
            worker: Some(worker),
            _admission: admission,
        })
    }
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }
    pub fn stop(mut self) -> Result<(), TransportError> {
        self.shutdown()
    }
    fn shutdown(&mut self) -> Result<(), TransportError> {
        // Atomic fallback ensures the finite idle/read/dispatch/write slice exits even if
        // the event signal itself unexpectedly fails.
        self.stopping.store(true, Ordering::Release);
        win::signal(&self.stop);
        match self.worker.take() {
            Some(worker) => worker.join().map_err(|_| TransportError::Io)?,
            None => Ok(()),
        }
    }
}
impl Drop for OwnedServer {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

/// One bounded request to the fixed, freshly peer-verified local endpoint. No auto retry,
/// process launch or caller-provided endpoint. A valid correlated response is authoritative
/// only for the explicit owned peer epoch/revision; it never proves game/effect application.
pub fn request(request: &Request) -> Result<Response, TransportError> {
    request_at(request, Endpoint::current()?)
}
fn request_at(request: &Request, endpoint: Endpoint) -> Result<Response, TransportError> {
    let _admission = Admission::acquire(&CLIENT_ACTIVE)?;
    let frame = encode_frame(&encode_request(request).map_err(codec)?).map_err(codec)?;
    let pipe = win::client_pipe(&endpoint, Instant::now() + CONNECT_TIMEOUT)?;
    win::verify_peer(&pipe, &endpoint, false)?;
    let deadline = Instant::now() + CLIENT_TRANSACTION;
    let mutation = matches!(
        request.command(),
        Command::ApplyConfig { .. } | Command::ResetEffect { .. }
    );
    let post_send = |error| {
        if mutation {
            TransportError::Uncertain
        } else {
            error
        }
    };
    // Once a write is attempted we can't prove that no bytes reached the peer on failure.
    win::write_message(&pipe, &frame, None, deadline).map_err(post_send)?;
    let raw = read_body(&pipe, None, deadline).map_err(post_send)?;
    let response = decode_response(&raw).map_err(codec).map_err(post_send)?;
    validate_response(request, &response)
        .map_err(codec)
        .map_err(post_send)?;
    // Response was received and validated. Receipt is only a bounded connection teardown hint;
    // losing it cannot invalidate a response that has already been read in full.
    let _ = win::write_message(&pipe, &[DELIVERY_RECEIPT], None, deadline);
    Ok(response)
}

#[cfg(test)]
mod tests;
