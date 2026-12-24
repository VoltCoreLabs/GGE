//! Narrow Windows native boundary. Only owned local named-pipe handles and limited token
//! observations; no process memory, impersonation, launch or arbitrary endpoint access.
#![allow(unsafe_code)]

use super::TransportError;
use sha2::{Digest, Sha256};
use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER,
    ERROR_INVALID_PARAMETER, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_MORE_DATA, ERROR_NO_DATA,
    ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenSessionId, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING,
    PIPE_ACCESS_DUPLEX, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
};
use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    GetNamedPipeClientSessionId, GetNamedPipeServerProcessId, GetNamedPipeServerSessionId,
    PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_WAIT,
    SetNamedPipeHandleState,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
};

const MAX_TOKEN_BYTES: usize = 4096;
const CANCEL_GRACE: Duration = Duration::from_secs(1);
// An impossible/unresponsive cancellation must never free pages still referenced by an
// OVERLAPPED operation. Poison the process transport and retain that one allocation until
// process exit instead of an unbounded wait or repeated unbounded leaks (one client and one
// owned server operation are admitted at a time).
static POISONED: AtomicBool = AtomicBool::new(false);
static CONSOLE_STOP: AtomicBool = AtomicBool::new(false);
static CONSOLE_OWNED: AtomicBool = AtomicBool::new(false);

pub(super) fn healthy() -> bool {
    !POISONED.load(Ordering::Acquire)
}
fn raw(handle: &OwnedHandle) -> HANDLE {
    handle.as_raw_handle().cast()
}
fn owned(handle: HANDLE) -> Result<OwnedHandle, TransportError> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(TransportError::Io);
    }
    // SAFETY: this is a newly returned live owned Win32 handle, not a pseudo-handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle.cast()) })
}
fn error_code() -> u32 {
    // SAFETY: reads thread-local status immediately after Win32 call.
    unsafe { GetLastError() }
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}
fn ms_until(deadline: Instant) -> u32 {
    let remaining = deadline.saturating_duration_since(Instant::now());
    // Never use INFINITE; round a nonzero submillisecond remainder up.
    u32::try_from(remaining.as_nanos().div_ceil(1_000_000))
        .unwrap_or(u32::MAX - 1)
        .min(u32::MAX - 1)
}

#[derive(Clone, PartialEq, Eq)]
struct Identity {
    sid: Vec<u8>,
    session: u32,
}
fn identity(process: HANDLE) -> Result<Identity, TransportError> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: live process or current-process pseudo handle; only TOKEN_QUERY on token.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(TransportError::PeerMismatch);
    }
    let token = owned(token).map_err(|_| TransportError::PeerMismatch)?;
    let mut required = 0u32;
    // SAFETY: documented size query with null buffer and valid length output.
    if unsafe {
        GetTokenInformation(
            raw(&token),
            TokenUser,
            std::ptr::null_mut(),
            0,
            &mut required,
        )
    } != 0
        || error_code() != ERROR_INSUFFICIENT_BUFFER
        || required as usize > MAX_TOKEN_BYTES
        || (required as usize) < size_of::<TOKEN_USER>()
    {
        return Err(TransportError::PeerMismatch);
    }
    let mut storage = vec![0usize; (required as usize).div_ceil(size_of::<usize>())];
    let mut actual = 0u32;
    // SAFETY: aligned, initialized, bounded allocation of at least required bytes.
    if unsafe {
        GetTokenInformation(
            raw(&token),
            TokenUser,
            storage.as_mut_ptr().cast(),
            required,
            &mut actual,
        )
    } == 0
        || actual > required
        || (actual as usize) < size_of::<TOKEN_USER>()
    {
        return Err(TransportError::PeerMismatch);
    }
    // SAFETY: TOKEN_USER prefix is in aligned initialized allocation; raw SID pointer is
    // only used as an integer offset into that allocation, never directly dereferenced.
    let user = unsafe { storage.as_ptr().cast::<TOKEN_USER>().read() };
    let start = (user.User.Sid as usize)
        .checked_sub(storage.as_ptr() as usize)
        .ok_or(TransportError::PeerMismatch)?;
    // SAFETY: initialized allocation, actual bytes validated against its size.
    let bytes =
        unsafe { std::slice::from_raw_parts(storage.as_ptr().cast::<u8>(), actual as usize) };
    let header = bytes
        .get(start..start.checked_add(8).ok_or(TransportError::PeerMismatch)?)
        .ok_or(TransportError::PeerMismatch)?;
    if header[0] != 1 || !(1..=15).contains(&header[1]) {
        return Err(TransportError::PeerMismatch);
    }
    let len = 8 + 4 * usize::from(header[1]);
    let sid = bytes
        .get(start..start.checked_add(len).ok_or(TransportError::PeerMismatch)?)
        .ok_or(TransportError::PeerMismatch)?
        .to_vec();
    let mut session = 0u32;
    let mut written = 0u32;
    // SAFETY: TokenSessionId yields a DWORD; exact initialized writable output, live token.
    if unsafe {
        GetTokenInformation(
            raw(&token),
            TokenSessionId,
            (&mut session as *mut u32).cast(),
            4,
            &mut written,
        )
    } == 0
        || written != 4
    {
        return Err(TransportError::PeerMismatch);
    }
    Ok(Identity { sid, session })
}
fn current_identity() -> Result<Identity, TransportError> {
    // SAFETY: GetCurrentProcess returns a process pseudo handle used only to query its token.
    identity(unsafe { GetCurrentProcess() })
}
fn sid_string(sid: &[u8]) -> Result<String, TransportError> {
    if sid.len() < 12
        || sid[0] != 1
        || sid.len() != 8 + 4 * usize::from(sid[1])
        || sid[2] != 0
        || sid[3] != 0
    {
        return Err(TransportError::PeerMismatch);
    }
    let authority = u32::from_be_bytes(
        sid[4..8]
            .try_into()
            .map_err(|_| TransportError::PeerMismatch)?,
    );
    let mut result = format!("S-1-{authority}");
    for sub in sid[8..].as_chunks::<4>().0 {
        use std::fmt::Write;
        write!(result, "-{}", u32::from_le_bytes(*sub))
            .map_err(|_| TransportError::PeerMismatch)?;
    }
    Ok(result)
}

pub(super) struct Endpoint {
    name: Vec<u16>,
    owner: Identity,
}
impl Endpoint {
    pub fn current() -> Result<Self, TransportError> {
        Self::derived(None)
    }
    fn derived(suffix: Option<&str>) -> Result<Self, TransportError> {
        let owner = current_identity()?;
        let mut digest = Sha256::new();
        digest.update(b"GGE owned local IPC SID v1\0");
        digest.update(&owner.sid);
        let mut hash = String::new();
        use std::fmt::Write;
        for byte in digest.finalize() {
            write!(hash, "{byte:02x}").map_err(|_| TransportError::Io)?;
        }
        let name = match suffix {
            Some(suffix) => format!(
                r"\\.\pipe\GGE-owned-v1-{hash}-{}-fixture-{suffix}",
                owner.session
            ),
            None => format!(r"\\.\pipe\GGE-owned-v1-{hash}-{}", owner.session),
        };
        Ok(Self {
            name: wide(&name),
            owner,
        })
    }
    #[cfg(test)]
    pub fn fixture(nonce: crate::protocol::SessionId) -> Result<Self, TransportError> {
        Self::derived(Some(&nonce.as_token()))
    }
}
struct SecurityDescriptor(*mut c_void);
impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: ConvertStringSecurityDescriptorToSecurityDescriptorW returned this local allocation.
        unsafe { LocalFree(self.0) };
    }
}
fn security(endpoint: &Endpoint) -> Result<SecurityDescriptor, TransportError> {
    // Protected DACL with exactly one allow ACE, current user SID. No inherited/world/remote ACE.
    let sid = sid_string(&endpoint.owner.sid)?;
    let sddl = wide(&format!("O:{sid}D:P(A;;GA;;;{sid})"));
    let mut descriptor: *mut c_void = std::ptr::null_mut();
    // SAFETY: retained NUL-terminated SDDL; valid out pointer. Win32 allocates self-relative SD.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    } == 0
        || descriptor.is_null()
    {
        return Err(TransportError::Io);
    }
    Ok(SecurityDescriptor(descriptor))
}
pub(super) fn create_pipe(
    endpoint: &Endpoint,
    max_bytes: u32,
) -> Result<OwnedHandle, TransportError> {
    let descriptor = security(endpoint)?;
    let attr = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    // SAFETY: fixed local name, live SD and attributes; one instance, reject remote clients,
    // overlapped message-type/read-mode access, FIRST_PIPE_INSTANCE refuses a preexisting
    // server. Not inheritable. Each WriteFile is one OS-defined message record.
    let pipe = unsafe {
        CreateNamedPipeW(
            endpoint.name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            max_bytes,
            max_bytes,
            1000,
            &attr,
        )
    };
    if pipe == INVALID_HANDLE_VALUE {
        let code = error_code();
        #[cfg(test)]
        eprintln!("CreateNamedPipeW failed with Win32 status {code}");
        // FIRST_PIPE_INSTANCE documents ACCESS_DENIED; the one-instance quota can
        // also refuse creation with PIPE_BUSY. Both are failed creates (no handle).
        // Do not retry without FIRST_PIPE_INSTANCE or reinterpret unrelated errors.
        return Err(match code {
            ERROR_ACCESS_DENIED | ERROR_PIPE_BUSY => TransportError::EndpointBusy,
            _ => TransportError::Io,
        });
    }
    owned(pipe)
}
pub(super) fn client_pipe(
    endpoint: &Endpoint,
    deadline: Instant,
) -> Result<OwnedHandle, TransportError> {
    loop {
        if Instant::now() >= deadline {
            return Err(TransportError::Timeout);
        }
        // SAFETY: fixed local name and OPEN_EXISTING only. Identification SQOS protects client
        // from server impersonation; overlapped I/O, no inheritable handle, no writes to disk.
        let pipe = unsafe {
            CreateFileW(
                endpoint.name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                std::ptr::null_mut(),
            )
        };
        if pipe != INVALID_HANDLE_VALUE {
            let pipe = owned(pipe)?;
            // CreateFile starts in byte-read mode even on a message-type pipe. Refuse unless
            // this handle can enter message-read mode (no fallback to byte-prefix acceptance).
            let mode = PIPE_READMODE_MESSAGE | PIPE_WAIT;
            // SAFETY: live local overlapped read/write pipe, valid DWORD mode, optional
            // collection settings null as required for local clients.
            if unsafe {
                SetNamedPipeHandleState(raw(&pipe), &mode, std::ptr::null(), std::ptr::null())
            } == 0
            {
                return Err(if error_code() == ERROR_INVALID_PARAMETER {
                    TransportError::VersionMismatch
                } else {
                    TransportError::Io
                });
            }
            return Ok(pipe);
        }
        match error_code() {
            ERROR_FILE_NOT_FOUND => return Err(TransportError::Unavailable),
            ERROR_ACCESS_DENIED => return Err(TransportError::PeerMismatch),
            ERROR_PIPE_BUSY => std::thread::sleep(
                Duration::from_millis(12).min(deadline.saturating_duration_since(Instant::now())),
            ),
            _ => return Err(TransportError::Io),
        }
    }
}
pub(super) fn verify_peer(
    pipe: &OwnedHandle,
    endpoint: &Endpoint,
    as_server: bool,
) -> Result<(), TransportError> {
    let query = |pid: &mut u32, session: &mut u32| {
        // SAFETY: exact DWORD outputs, live connected local pipe; only peer identity metadata.
        unsafe {
            if as_server {
                GetNamedPipeClientProcessId(raw(pipe), pid) != 0
                    && GetNamedPipeClientSessionId(raw(pipe), session) != 0
            } else {
                GetNamedPipeServerProcessId(raw(pipe), pid) != 0
                    && GetNamedPipeServerSessionId(raw(pipe), session) != 0
            }
        }
    };
    let (mut pid, mut session) = (0, 0);
    if !query(&mut pid, &mut session) || pid == 0 || session != endpoint.owner.session {
        return Err(TransportError::PeerMismatch);
    }
    // SAFETY: limited process-query handle, non-inheritable. Only the token is subsequently queried.
    let process = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
        .map_err(|_| TransportError::PeerMismatch)?;
    let actual = identity(raw(&process))?;
    let (mut again_pid, mut again_session) = (0, 0);
    if actual != endpoint.owner
        || !query(&mut again_pid, &mut again_session)
        || (again_pid, again_session) != (pid, session)
    {
        return Err(TransportError::PeerMismatch);
    }
    Ok(())
}

pub(super) fn event() -> Result<OwnedHandle, TransportError> {
    // SAFETY: manual-reset, initially nonsignalled, unnamed private event, not inherited.
    owned(unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) })
}
pub(super) fn signal(event: &OwnedHandle) {
    // SAFETY: live event handle; no memory pointers.
    unsafe { SetEvent(raw(event)) };
}
pub(super) fn signalled(event: &OwnedHandle) -> bool {
    // SAFETY: live event; zero-time polling only.
    unsafe { WaitForSingleObject(raw(event), 0) == WAIT_OBJECT_0 }
}

struct Operation {
    overlapped: OVERLAPPED,
    event: OwnedHandle,
    bytes: Vec<u8>,
}
impl Operation {
    fn new(bytes: Vec<u8>) -> Result<Box<Self>, TransportError> {
        if !healthy() {
            return Err(TransportError::Io);
        }
        let event = event()?;
        let overlapped = OVERLAPPED {
            hEvent: raw(&event),
            ..Default::default()
        };
        Ok(Box::new(Self {
            overlapped,
            event,
            bytes,
        }))
    }
}
fn wait(
    event: &OwnedHandle,
    stop: Option<&OwnedHandle>,
    deadline: Instant,
) -> Result<(), TransportError> {
    let timeout = ms_until(deadline);
    let result = if let Some(stop) = stop {
        let handles = [raw(stop), raw(event)];
        // SAFETY: two live handles retained for the bounded wait, wait-any.
        let status = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout) };
        if status == WAIT_OBJECT_0 {
            return Err(TransportError::Cancelled);
        }
        if status == WAIT_OBJECT_0 + 1 {
            return Ok(());
        }
        status
    } else {
        // SAFETY: live event, finite timeout.
        let status = unsafe { WaitForSingleObject(raw(event), timeout) };
        if status == WAIT_OBJECT_0 {
            return Ok(());
        }
        status
    };
    Err(if result == WAIT_TIMEOUT {
        TransportError::Timeout
    } else {
        TransportError::Io
    })
}
fn cancel(pipe: &OwnedHandle, operation: Box<Operation>, error: TransportError) -> TransportError {
    // SAFETY: both pipe and exact outstanding OVERLAPPED allocation remain alive during cancel.
    unsafe { CancelIoEx(raw(pipe), &operation.overlapped) };
    // SAFETY: local overlapped operation event retained with its buffer; finite cancellation grace.
    if unsafe { WaitForSingleObject(raw(&operation.event), CANCEL_GRACE.as_millis() as u32) }
        == WAIT_OBJECT_0
    {
        // Confirm that the kernel no longer reports this exact operation pending before
        // dropping the pages. A contradictory incomplete state poisons the transport below.
        let mut ignored = 0;
        // SAFETY: live pipe and stable OVERLAPPED; query without blocking.
        if unsafe { GetOverlappedResult(raw(pipe), &operation.overlapped, &mut ignored, 0) } != 0
            || error_code() != ERROR_IO_INCOMPLETE
        {
            return error;
        }
    }
    // Never free potential kernel-referenced pages or wait forever after a broken local driver.
    // Process-wide poison prevents admitting more operations; the pipe is closed by its owner.
    POISONED.store(true, Ordering::Release);
    let _ = Box::leak(operation);
    TransportError::Io
}
fn complete(
    pipe: &OwnedHandle,
    operation: Box<Operation>,
    pending: bool,
    stop: Option<&OwnedHandle>,
    deadline: Instant,
) -> Result<(Box<Operation>, u32), TransportError> {
    if pending && let Err(error) = wait(&operation.event, stop, deadline) {
        return Err(cancel(pipe, operation, error));
    }
    let mut count = 0u32;
    // SAFETY: operation storage and pipe live. Do not block; completion was immediate or signalled.
    if unsafe { GetOverlappedResult(raw(pipe), &operation.overlapped, &mut count, 0) } == 0 {
        let code = error_code();
        if code == ERROR_IO_INCOMPLETE {
            return Err(cancel(pipe, operation, TransportError::Io));
        }
        // A completed failed operation (e.g. broken pipe) has no outstanding buffer use.
        return Err(match code {
            ERROR_BROKEN_PIPE | ERROR_NO_DATA => TransportError::Unavailable,
            // A message larger than the fixed read buffer is never a successful prefix.
            // This also covers asynchronous completion of a too-small ReadFile operation.
            ERROR_MORE_DATA => TransportError::Protocol,
            _ => TransportError::Io,
        });
    }
    Ok((operation, count))
}
pub(super) fn connect(
    pipe: &OwnedHandle,
    stop: &OwnedHandle,
    deadline: Instant,
) -> Result<(), TransportError> {
    let mut operation = Operation::new(Vec::new())?;
    // SAFETY: exact stable owned OVERLAPPED/event on this local pipe; no I/O buffer.
    if unsafe { ConnectNamedPipe(raw(pipe), &mut operation.overlapped) } != 0 {
        return Ok(());
    }
    match error_code() {
        ERROR_PIPE_CONNECTED => Ok(()), // client may connect between CreateNamedPipe and Connect
        ERROR_IO_PENDING => complete(pipe, operation, true, Some(stop), deadline).map(|_| ()),
        ERROR_NO_DATA | ERROR_BROKEN_PIPE => Err(TransportError::Unavailable),
        _ => Err(TransportError::Io),
    }
}
pub(super) fn disconnect(pipe: &OwnedHandle) {
    // SAFETY: owned local pipe; no FlushFileBuffers (could wait indefinitely for peer).
    unsafe { DisconnectNamedPipe(raw(pipe)) };
}
/// Read exactly one bounded message record. Win32 message-read mode succeeds only for
/// an entire record; ERROR_MORE_DATA (immediate or overlapped) is a hard refusal, not a
/// continuation. Never assemble bytes from another record or accept a prefix.
/// https://learn.microsoft.com/windows/win32/ipc/named-pipe-type-read-and-wait-modes
pub(super) fn read_message(
    pipe: &OwnedHandle,
    max: usize,
    stop: Option<&OwnedHandle>,
    deadline: Instant,
) -> Result<Vec<u8>, TransportError> {
    if max == 0 || max > super::PIPE_BUFFER as usize {
        return Err(TransportError::Protocol);
    }
    if Instant::now() >= deadline {
        return Err(TransportError::Timeout);
    }
    if stop.is_some_and(signalled) {
        return Err(TransportError::Cancelled);
    }
    let mut operation = Operation::new(vec![0; max])?;
    // SAFETY: unique stable OVERLAPPED and initialized bounded mutable buffer, retained
    // through immediate/pending completion or cancellation. Exactly one message read.
    let status = unsafe {
        ReadFile(
            raw(pipe),
            operation.bytes.as_mut_ptr(),
            operation.bytes.len() as u32,
            std::ptr::null_mut(),
            &mut operation.overlapped,
        )
    };
    let pending = if status == 0 {
        match error_code() {
            ERROR_IO_PENDING => true,
            ERROR_MORE_DATA => return Err(TransportError::Protocol),
            ERROR_BROKEN_PIPE | ERROR_NO_DATA => return Err(TransportError::Unavailable),
            _ => return Err(TransportError::Io),
        }
    } else {
        false
    };
    let (mut operation, count) = complete(pipe, operation, pending, stop, deadline)?;
    let count = count as usize;
    if count == 0 || count > operation.bytes.len() {
        return Err(TransportError::Protocol);
    }
    operation.bytes.truncate(count);
    Ok(std::mem::take(&mut operation.bytes))
}
/// One full WriteFile is one Win32 message record. A short completion is refusal,
/// NEVER retry remaining bytes as a second message.
pub(super) fn write_message(
    pipe: &OwnedHandle,
    buffer: &[u8],
    stop: Option<&OwnedHandle>,
    deadline: Instant,
) -> Result<(), TransportError> {
    if buffer.is_empty() || buffer.len() > super::PIPE_BUFFER as usize {
        return Err(TransportError::Protocol);
    }
    write_record(pipe, buffer, stop, deadline)
}
fn write_record(
    pipe: &OwnedHandle,
    buffer: &[u8],
    stop: Option<&OwnedHandle>,
    deadline: Instant,
) -> Result<(), TransportError> {
    if Instant::now() >= deadline {
        return Err(TransportError::Timeout);
    }
    if stop.is_some_and(signalled) {
        return Err(TransportError::Cancelled);
    }
    let mut operation = Operation::new(buffer.to_vec())?;
    // SAFETY: exact stable owned OVERLAPPED and initialized bounded bytes retained until
    // completion/cancellation. One WriteFile call defines the complete message record.
    let status = unsafe {
        WriteFile(
            raw(pipe),
            operation.bytes.as_ptr(),
            operation.bytes.len() as u32,
            std::ptr::null_mut(),
            &mut operation.overlapped,
        )
    };
    let pending = if status == 0 {
        match error_code() {
            ERROR_IO_PENDING => true,
            ERROR_BROKEN_PIPE | ERROR_NO_DATA => return Err(TransportError::Unavailable),
            _ => return Err(TransportError::Io),
        }
    } else {
        false
    };
    let (operation, count) = complete(pipe, operation, pending, stop, deadline)?;
    if count as usize != operation.bytes.len() {
        return Err(TransportError::Protocol);
    }
    Ok(())
}

/// Test-only send of exactly one record one byte over the production cap, so the real
/// Windows driver can exercise ERROR_MORE_DATA on the production reader. Not a public
/// API or a production limit bypass.
#[cfg(test)]
pub(super) fn write_oversized_fixture_message(
    pipe: &OwnedHandle,
    buffer: &[u8],
    deadline: Instant,
) -> Result<(), TransportError> {
    if buffer.len() != super::PIPE_BUFFER as usize + 1 {
        return Err(TransportError::Protocol);
    }
    write_record(pipe, buffer, None, deadline)
}

unsafe extern "system" fn console_handler(kind: u32) -> i32 {
    if matches!(kind, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
        CONSOLE_STOP.store(true, Ordering::Release);
        1
    } else {
        0
    }
}
/// Only explicitly selected owned CLI mode registers console cancellation. Atomic flag only.
pub struct ConsoleStop {
    _private: (),
}
impl ConsoleStop {
    pub fn install() -> Result<Self, TransportError> {
        if CONSOLE_OWNED.swap(true, Ordering::AcqRel) {
            return Err(TransportError::EndpointBusy);
        }
        CONSOLE_STOP.store(false, Ordering::Release);
        // SAFETY: static function pointer; handler touches only process-lifetime atomic state.
        if unsafe { SetConsoleCtrlHandler(Some(console_handler), 1) } == 0 {
            CONSOLE_OWNED.store(false, Ordering::Release);
            return Err(TransportError::Io);
        }
        Ok(Self { _private: () })
    }
    pub fn requested(&self) -> bool {
        CONSOLE_STOP.load(Ordering::Acquire)
    }
}
impl Drop for ConsoleStop {
    fn drop(&mut self) {
        // SAFETY: unregister the same static handler installed by this guard.
        unsafe { SetConsoleCtrlHandler(Some(console_handler), 0) };
        CONSOLE_OWNED.store(false, Ordering::Release);
    }
}
