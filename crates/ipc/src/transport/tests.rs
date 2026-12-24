//! Windows-native pipe/identity/framing fixtures. The isolated namespace is test-only and
//! derived from a nonce plus current SID/session. Actual WARP frame submission is tested in
//! the harness; these owner callbacks exercise transport/queue contracts, not graphics.
use super::*;
use crate::protocol::{ErrorCode, Reply, SessionId};
use crate::runtime::RuntimeOwner;
use std::sync::Mutex;
use uuid::Uuid;
static FIXTURES: Mutex<()> = Mutex::new(());
fn nonce() -> SessionId {
    SessionId::from_bytes(*Uuid::new_v4().as_bytes()).unwrap()
}
fn req(id: u64, session: Option<SessionId>, command: Command) -> Request {
    Request::new(id, session, command).unwrap()
}
fn call(nonce: SessionId, request: &Request) -> Result<Response, TransportError> {
    request_at(request, Endpoint::fixture(nonce).unwrap())
}
struct Fixture {
    nonce: SessionId,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}
impl Fixture {
    fn start(nonce: SessionId) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let running = Arc::clone(&stop);
        let (ready, rx) = std::sync::mpsc::sync_channel(1);
        let worker = thread::spawn(move || {
            let (mut owner, handle) = RuntimeOwner::new().unwrap();
            let server = OwnedServer::start_at(handle, Endpoint::fixture(nonce).unwrap()).unwrap();
            ready.send(()).unwrap();
            while !running.load(Ordering::Acquire) {
                owner.submit_frame(|_| Ok::<_, ()>(())).unwrap();
                thread::sleep(Duration::from_millis(4));
            }
            server.stop().unwrap();
        });
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        Self {
            nonce,
            stop,
            worker: Some(worker),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
fn raw_client(nonce: SessionId) -> OwnedHandle {
    let endpoint = Endpoint::fixture(nonce).unwrap();
    let pipe = win::client_pipe(&endpoint, Instant::now() + CONNECT_TIMEOUT).unwrap();
    win::verify_peer(&pipe, &endpoint, false).unwrap();
    pipe
}

#[test]
fn actual_local_pipe_handshake_correlated_requests_and_refused_frames() {
    let _serial = FIXTURES.lock().unwrap();
    let fixture = Fixture::start(nonce());
    let status = call(fixture.nonce, &req(1, None, Command::GetStatus)).unwrap();
    assert!(matches!(
        status.reply(),
        Reply::Status {
            frame_id: Some(_),
            applied: false,
            ..
        }
    ));
    let epoch = status.session();
    let config = call(fixture.nonce, &req(2, Some(epoch), Command::GetConfig)).unwrap();
    let config = match config.reply() {
        Reply::Config { config } => config.clone(),
        _ => panic!("config"),
    };
    let apply = req(
        3,
        Some(epoch),
        Command::ApplyConfig {
            expected_revision: 0,
            config,
        },
    );
    assert!(
        matches!(call(fixture.nonce,&apply).unwrap().reply(),Reply::AppliedConfig{frame_id,..} if *frame_id>0)
    );
    assert!(matches!(
        call(fixture.nonce, &apply).unwrap().reply(),
        Reply::Error {
            code: ErrorCode::Replay
        }
    ));
    // Oversized advertised frame cannot allocate or dispatch; a subsequent fresh connection works.
    let pipe = raw_client(fixture.nonce);
    win::write_message(
        &pipe,
        &((MAX_FRAME_BYTES + 1) as u32).to_le_bytes(),
        None,
        Instant::now() + WRITE_TIMEOUT,
    )
    .unwrap();
    drop(pipe);
    // Disconnect with only a partial header, no request can be accepted.
    let pipe = raw_client(fixture.nonce);
    win::write_message(&pipe, &[1, 2], None, Instant::now() + WRITE_TIMEOUT).unwrap();
    drop(pipe);
    // Wrong version raw frame is rejected before owner dispatch. No response was trusted.
    let pipe = raw_client(fixture.nonce);
    let mut bad = encode_request(&req(4, Some(epoch), Command::GetConfig)).unwrap();
    let text = String::from_utf8(std::mem::take(&mut bad))
        .unwrap()
        .replace("\"protocol_version\":1", "\"protocol_version\":9");
    let frame = encode_frame(text.as_bytes()).unwrap();
    win::write_message(&pipe, &frame, None, Instant::now() + WRITE_TIMEOUT).unwrap();
    drop(pipe);
    let after = call(fixture.nonce, &req(5, Some(epoch), Command::GetConfig)).unwrap();
    assert_eq!(after.runtime_revision(), 1);
    let snapshot = call(
        fixture.nonce,
        &req(
            6,
            Some(epoch),
            Command::SavePreset {
                expected_revision: 1,
            },
        ),
    )
    .unwrap();
    assert!(matches!(snapshot.reply(),Reply::PresetSnapshot{frame_id,..} if *frame_id>0));
}

#[test]
fn actual_pipe_timeout_cancels_unsubmitted_mutation_and_idle_stop_is_bounded() {
    let _serial = FIXTURES.lock().unwrap();
    let nonce = nonce();
    let (mut owner, handle) = RuntimeOwner::new().unwrap();
    let epoch = handle.session();
    let server = OwnedServer::start_at(handle, Endpoint::fixture(nonce).unwrap()).unwrap();
    let config = crate::protocol::ConfigDocument::from_preset(
        &gge_presets::Preset::builtin(gge_presets::BuiltinProfile::Cinematic).unwrap(),
    )
    .unwrap();
    // Owner has intentionally not submitted a frame; transport cannot adopt config itself.
    let started = Instant::now();
    let result = call(
        nonce,
        &req(
            1,
            Some(epoch),
            Command::ApplyConfig {
                expected_revision: 0,
                config,
            },
        ),
    )
    .unwrap();
    assert!(matches!(
        result.reply(),
        Reply::Error {
            code: ErrorCode::Uncertain
        }
    ));
    assert!(started.elapsed() < Duration::from_secs(5));
    owner.submit_frame(|_| Ok::<_, ()>(())).unwrap();
    assert_eq!(owner.revision(), 0);
    let started = Instant::now();
    server.stop().unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(matches!(
        call(nonce, &req(2, None, Command::GetStatus)),
        Err(TransportError::Unavailable)
    ));
}

#[test]
fn first_native_pipe_instance_refuses_duplicate_and_fresh_epoch_refuses_stale() {
    let _serial = FIXTURES.lock().unwrap();
    let nonce = nonce();
    let endpoint = Endpoint::fixture(nonce).unwrap();
    let pipe = win::create_pipe(&endpoint, PIPE_BUFFER).unwrap();
    assert_eq!(
        win::create_pipe(&endpoint, PIPE_BUFFER).unwrap_err(),
        TransportError::EndpointBusy
    );
    drop(pipe);
    let old = Fixture::start(nonce);
    let before = call(nonce, &req(1, None, Command::GetStatus)).unwrap();
    let epoch = before.session();
    // Bypass only the process-local server admission guard to exercise the kernel
    // first-instance gate while the real owner worker is serving this endpoint.
    assert_eq!(
        win::create_pipe(&endpoint, PIPE_BUFFER).unwrap_err(),
        TransportError::EndpointBusy
    );
    let after = call(nonce, &req(2, Some(epoch), Command::GetStatus)).unwrap();
    assert!(matches!(after.reply(), Reply::Status { .. }));
    assert_eq!(after.session(), epoch);
    assert_eq!(after.runtime_revision(), before.runtime_revision());
    drop(old);
    let fresh = Fixture::start(nonce);
    let new_epoch = call(nonce, &req(1, None, Command::GetStatus))
        .unwrap()
        .session();
    assert_ne!(epoch, new_epoch);
    assert!(matches!(
        call(
            nonce,
            &req(
                2,
                Some(epoch),
                Command::SavePreset {
                    expected_revision: 0
                }
            )
        )
        .unwrap()
        .reply(),
        Reply::Error {
            code: ErrorCode::SessionMismatch
        }
    ));
    drop(fresh);
}

#[test]
fn actual_same_message_suffix_or_coalesced_frame_refuses_mutation_before_owner() {
    let _serial = FIXTURES.lock().unwrap();
    let fixture = Fixture::start(nonce());
    let epoch = call(fixture.nonce, &req(1, None, Command::GetStatus))
        .unwrap()
        .session();
    let original = call(fixture.nonce, &req(2, Some(epoch), Command::GetConfig)).unwrap();
    let Reply::Config { config: original } = original.reply() else {
        panic!("initial config")
    };
    let changed = crate::protocol::ConfigDocument::from_preset(
        &gge_presets::Preset::builtin(gge_presets::BuiltinProfile::Cinematic).unwrap(),
    )
    .unwrap();
    assert_ne!(&changed, original);
    for (index, variant) in [0u8, 1, 2].into_iter().enumerate() {
        let apply = req(
            10 + index as u64,
            Some(epoch),
            Command::ApplyConfig {
                expected_revision: 0,
                config: changed.clone(),
            },
        );
        let mut malformed = encode_frame(&encode_request(&apply).unwrap()).unwrap();
        match variant {
            0 => malformed.push(DELIVERY_RECEIPT), // valid prefix plus suffix in same message
            1 => malformed.extend(
                encode_frame(&encode_request(&req(30, Some(epoch), Command::GetConfig)).unwrap())
                    .unwrap(),
            ),
            _ => malformed.resize(PIPE_BUFFER as usize + 1, 0xa5), // actual oversized record
        }
        let pipe = raw_client(fixture.nonce);
        if variant == 2 {
            // Depending on driver buffering, refusing the oversized record can disconnect
            // the writer before its write reports success. Either way no prefix can dispatch.
            let result = win::write_oversized_fixture_message(
                &pipe,
                &malformed,
                Instant::now() + WRITE_TIMEOUT,
            );
            assert!(
                result.is_ok()
                    || matches!(
                        result,
                        Err(TransportError::Unavailable
                            | TransportError::Protocol
                            | TransportError::Io)
                    )
            );
        } else {
            win::write_message(&pipe, &malformed, None, Instant::now() + WRITE_TIMEOUT).unwrap();
        }
        // No successful ACK, including on the valid mutating prefix. Server closes this connection.
        assert!(read_body(&pipe, None, Instant::now() + READ_TIMEOUT).is_err());
        drop(pipe);
        let after = call(
            fixture.nonce,
            &req(40 + index as u64, Some(epoch), Command::GetConfig),
        )
        .unwrap();
        assert_eq!(after.runtime_revision(), 0);
        assert!(matches!(after.reply(),Reply::Config{config} if config==original));
    }
    // An ordinary complete one-message mutation is still admitted, exactly once.
    let valid = req(
        50,
        Some(epoch),
        Command::ApplyConfig {
            expected_revision: 0,
            config: changed,
        },
    );
    let result = call(fixture.nonce, &valid).unwrap();
    assert_eq!(result.runtime_revision(), 1);
    assert!(matches!(result.reply(), Reply::AppliedConfig { .. }));
}

#[test]
fn actual_client_refuses_correlated_response_with_same_message_suffix() {
    let _serial = FIXTURES.lock().unwrap();
    // Test-only authenticated local pipe peer writes structurally valid replies plus one
    // extra byte in the SAME message. Must not be accepted as status or a mutation ACK.
    for mutation in [false, true] {
        let fixture_nonce = nonce();
        let epoch = nonce();
        let config = crate::protocol::ConfigDocument::from_preset(
            &gge_presets::Preset::builtin(gge_presets::BuiltinProfile::Cinematic).unwrap(),
        )
        .unwrap();
        let request = if mutation {
            req(
                70,
                Some(epoch),
                Command::ApplyConfig {
                    expected_revision: 0,
                    config: config.clone(),
                },
            )
        } else {
            req(71, None, Command::GetStatus)
        };
        let expected_id = request.request_id();
        let endpoint = Endpoint::fixture(fixture_nonce).unwrap();
        let pipe = win::create_pipe(&endpoint, PIPE_BUFFER).unwrap();
        let worker = thread::spawn(move || {
            let stop = win::event().unwrap();
            win::connect(&pipe, &stop, Instant::now() + Duration::from_secs(3)).unwrap();
            win::verify_peer(&pipe, &endpoint, true).unwrap();
            let incoming = decode_request(
                &read_body(&pipe, Some(&stop), Instant::now() + READ_TIMEOUT).unwrap(),
            )
            .unwrap();
            assert_eq!(incoming.request_id(), expected_id);
            let reply = if mutation {
                Reply::AppliedConfig {
                    frame_id: 1,
                    config,
                }
            } else {
                Reply::Status {
                    scope: crate::protocol::RuntimeScope::OwnedHarness,
                    frame_id: Some(1),
                    master_requested: false,
                    applied: false,
                }
            };
            let response = Response::new(expected_id, epoch, u64::from(mutation), reply).unwrap();
            let mut record = encode_frame(&encode_response(&response).unwrap()).unwrap();
            record.push(DELIVERY_RECEIPT);
            win::write_message(&pipe, &record, Some(&stop), Instant::now() + WRITE_TIMEOUT)
                .unwrap();
            // Client must not send a successful delivery receipt for malformed response.
            assert!(
                win::read_message(&pipe, 1, Some(&stop), Instant::now() + READ_TIMEOUT).is_err()
            );
            win::disconnect(&pipe);
        });
        let error = call(fixture_nonce, &request).unwrap_err();
        assert_eq!(
            error,
            if mutation {
                TransportError::Uncertain
            } else {
                TransportError::Protocol
            }
        );
        worker.join().unwrap();
    }
}
#[test]
fn actual_driver_more_data_is_refused_when_message_exceeds_read_bound() {
    let _serial = FIXTURES.lock().unwrap();
    let nonce = nonce();
    for ready_first in [false, true] {
        let endpoint = Endpoint::fixture(nonce).unwrap();
        let pipe = win::create_pipe(&endpoint, PIPE_BUFFER).unwrap();
        let (ready, rx) = std::sync::mpsc::sync_channel(1);
        let (written, wait_written) = std::sync::mpsc::sync_channel(1);
        let worker = thread::spawn(move || {
            let stop = win::event().unwrap();
            win::connect(&pipe, &stop, Instant::now() + Duration::from_secs(3)).unwrap();
            win::verify_peer(&pipe, &endpoint, true).unwrap();
            ready.send(()).unwrap();
            if ready_first {
                wait_written.recv_timeout(Duration::from_secs(2)).unwrap();
            }
            // Two bytes in a single message; one-byte read must report ERROR_MORE_DATA,
            // never a successfully consumed prefix (whether completion is immediate/pending).
            assert_eq!(
                win::read_message(&pipe, 1, Some(&stop), Instant::now() + READ_TIMEOUT),
                Err(TransportError::Protocol)
            );
            // Avoid a fixture-only race between successful write completion and disconnect.
            if !ready_first {
                wait_written.recv_timeout(Duration::from_secs(2)).unwrap();
            }
            win::disconnect(&pipe);
        });
        let pipe = raw_client(nonce);
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        if !ready_first {
            thread::sleep(Duration::from_millis(20));
        }
        win::write_message(&pipe, &[1, 2], None, Instant::now() + WRITE_TIMEOUT).unwrap();
        written.send(()).unwrap();
        worker.join().unwrap();
        drop(pipe);
    }
}

#[test]
fn actual_maximum_record_is_one_complete_message_not_chunks() {
    let _serial = FIXTURES.lock().unwrap();
    let nonce = nonce();
    let endpoint = Endpoint::fixture(nonce).unwrap();
    let pipe = win::create_pipe(&endpoint, PIPE_BUFFER).unwrap();
    let (written, wait_written) = std::sync::mpsc::sync_channel(1);
    let worker = thread::spawn(move || {
        let stop = win::event().unwrap();
        win::connect(&pipe, &stop, Instant::now() + Duration::from_secs(3)).unwrap();
        win::verify_peer(&pipe, &endpoint, true).unwrap();
        let record = win::read_message(
            &pipe,
            PIPE_BUFFER as usize,
            Some(&stop),
            Instant::now() + READ_TIMEOUT,
        )
        .unwrap();
        assert_eq!(record.len(), PIPE_BUFFER as usize);
        assert!(
            record
                .iter()
                .enumerate()
                .all(|(index, byte)| *byte == (index % 251) as u8)
        );
        // Keep the receiver handle alive until the exact full-record write has returned.
        wait_written.recv_timeout(Duration::from_secs(2)).unwrap();
        win::disconnect(&pipe);
    });
    let pipe = raw_client(nonce);
    let record: Vec<u8> = (0..PIPE_BUFFER as usize)
        .map(|index| (index % 251) as u8)
        .collect();
    win::write_message(&pipe, &record, None, Instant::now() + WRITE_TIMEOUT).unwrap();
    written.send(()).unwrap();
    worker.join().unwrap();
}
