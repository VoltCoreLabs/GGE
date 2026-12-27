//! Pure owner/queue contract fixtures. Closures here are deliberately test witnesses, not
//! real GPU evidence; the owned D3D11 harness separately tests actual frame submission.
use super::*;
use crate::protocol::{Command, Reply, validate_response};
use gge_presets::EffectId;
use std::time::Duration;

fn queued(handle: &RuntimeHandle, request: Request) -> (Receiver<Response>, Arc<AtomicBool>) {
    let (reply, rx) = mpsc::sync_channel(1);
    let cancelled = Arc::new(AtomicBool::new(false));
    assert!(
        handle
            .queue
            .try_send(Job {
                request,
                deadline: Instant::now() + Duration::from_secs(2),
                cancelled: Arc::clone(&cancelled),
                reply
            })
            .is_ok()
    );
    (rx, cancelled)
}
fn req(handle: &RuntimeHandle, id: u64, command: Command) -> Request {
    Request::new(id, Some(handle.session()), command).unwrap()
}
fn cinematic() -> ConfigDocument {
    ConfigDocument::from_preset(&Preset::builtin(BuiltinProfile::Cinematic).unwrap()).unwrap()
}
fn submit(owner: &mut RuntimeOwner) {
    owner.submit_frame(|_| Ok::<_, ()>(())).unwrap();
}

#[test]
fn actual_boundary_contract_ack_conflict_replay_and_snapshot() {
    let (mut owner, handle) = RuntimeOwner::new().unwrap();
    assert_eq!(owner.revision(), 0);
    assert_eq!(owner.submitted_frames(), 0);
    let config = cinematic();
    let apply = req(
        &handle,
        1,
        Command::ApplyConfig {
            expected_revision: 0,
            config: config.clone(),
        },
    );
    let (rx, _) = queued(&handle, apply.clone());
    assert!(rx.try_recv().is_err());
    owner
        .submit_frame(|candidate| {
            assert!(candidate == config.preset());
            Ok::<_, ()>(())
        })
        .unwrap();
    let accepted = rx.try_recv().unwrap();
    validate_response(&apply, &accepted).unwrap();
    assert_eq!(accepted.runtime_revision(), 1);
    assert!(matches!(accepted.reply(),Reply::AppliedConfig{frame_id:1,config:c} if c==&config));
    assert_eq!(owner.revision(), 1);
    let stale = req(
        &handle,
        2,
        Command::ApplyConfig {
            expected_revision: 0,
            config: cinematic(),
        },
    );
    let (rx, _) = queued(&handle, stale.clone());
    submit(&mut owner);
    assert!(matches!(
        rx.try_recv().unwrap().reply(),
        Reply::Error {
            code: ErrorCode::Conflict
        }
    ));
    let (rx, _) = queued(&handle, apply);
    submit(&mut owner);
    assert!(matches!(
        rx.try_recv().unwrap().reply(),
        Reply::Error {
            code: ErrorCode::Replay
        }
    ));
    let capture = req(
        &handle,
        3,
        Command::SavePreset {
            expected_revision: 1,
        },
    );
    let (rx, _) = queued(&handle, capture.clone());
    submit(&mut owner);
    let response = rx.try_recv().unwrap();
    validate_response(&capture, &response).unwrap();
    assert_eq!(response.runtime_revision(), 1);
    assert!(matches!(response.reply(),Reply::PresetSnapshot{frame_id:4,config:c} if c==&config));
    assert_eq!(owner.submitted_frames(), 4);
    let status = req(&handle, 4, Command::GetStatus);
    let (rx, _) = queued(&handle, status);
    submit(&mut owner);
    assert!(matches!(
        rx.try_recv().unwrap().reply(),
        Reply::Status {
            scope: RuntimeScope::OwnedHarness,
            frame_id: Some(5),
            applied: false,
            ..
        }
    ));
    let metrics = req(&handle, 5, Command::GetMetrics);
    let (rx, _) = queued(&handle, metrics);
    submit(&mut owner);
    assert!(matches!(
        rx.try_recv().unwrap().reply(),
        Reply::Metrics {
            frame_id: Some(6),
            submitted_frames: 6,
            cpu_submit_ns: Some(_)
        }
    ));
    let caps = req(&handle, 6, Command::GetCapabilities);
    let (rx, _) = queued(&handle, caps);
    submit(&mut owner);
    let response = rx.try_recv().unwrap();
    match response.reply() {
        Reply::Capabilities { effects } => {
            assert_eq!(effects.len(), 11);
            assert!(effects.iter().all(|e| !e.applied));
        }
        _ => panic!("expected capabilities"),
    }
}

#[test]
fn failed_submission_never_adopts_or_increments_frame_and_reset_is_one_effect() {
    let (mut owner, handle) = RuntimeOwner::new().unwrap();
    let config = cinematic();
    let (rx, _) = queued(
        &handle,
        req(
            &handle,
            10,
            Command::ApplyConfig {
                expected_revision: 0,
                config: config.clone(),
            },
        ),
    );
    assert!(matches!(
        owner.submit_frame(|_| Err("not submitted")),
        Err(FrameError::Submit("not submitted"))
    ));
    assert_eq!(owner.revision(), 0);
    assert_eq!(owner.submitted_frames(), 0);
    assert!(matches!(
        rx.try_recv().unwrap().reply(),
        Reply::Error {
            code: ErrorCode::Unavailable
        }
    ));
    let mut json: serde_json::Value = serde_json::from_str(config.as_json()).unwrap();
    json["master_enabled"] = true.into();
    json["effects"]["post"]["enabled"] = true.into();
    json["effects"]["ao"]["enabled"] = true.into();
    let config = ConfigDocument::from_json(&serde_json::to_vec(&json).unwrap()).unwrap();
    let (rx, _) = queued(
        &handle,
        req(
            &handle,
            11,
            Command::ApplyConfig {
                expected_revision: 0,
                config,
            },
        ),
    );
    submit(&mut owner);
    rx.try_recv().unwrap();
    let reset = req(
        &handle,
        12,
        Command::ResetEffect {
            expected_revision: 1,
            effect: EffectId::G01,
        },
    );
    let (rx, _) = queued(&handle, reset.clone());
    submit(&mut owner);
    let response = rx.try_recv().unwrap();
    validate_response(&reset, &response).unwrap();
    match response.reply() {
        Reply::EffectReset {
            frame_id: 2,
            effect: EffectId::G01,
            config,
        } => {
            assert!(!config.preset().effect_intent(EffectId::G01));
            assert!(config.preset().effect_intent(EffectId::G02));
        }
        _ => panic!("reset ack"),
    }
    assert_eq!(owner.revision(), 2);

    // Pure boundary/slot contract only. Disabled capture deliberately
    // provides no numeric/native GPU evidence in this fixture.
    let stamp = owner
        .submit_owned_exposure_frame(|_| Ok::<_, ()>(OwnedGpuRoute::Original))
        .unwrap();
    let snapshot = OwnedGpuSnapshot {
        frame_id: 3,
        revision: 2,
        route: OwnedGpuRoute::Original,
        backend: None,
        capture_state: crate::protocol::OwnedGpuCaptureState::Disabled,
        latest_attempt: None,
        latest_calibrated: None,
    };
    owner
        .publish_owned_exposure_gpu_metrics(stamp, snapshot)
        .unwrap();
    let read = req(&handle, 13, Command::GetOwnedExposureGpuMetricsV1);
    let (rx, _) = queued(&handle, read.clone());
    let stamp = owner
        .submit_owned_exposure_frame(|_| Ok::<_, ()>(OwnedGpuRoute::Original))
        .unwrap();
    let reply = rx.try_recv().unwrap();
    validate_response(&read, &reply).unwrap();
    assert_eq!(
        reply.reply(),
        &Reply::OwnedExposureGpuMetricsV1 {
            read_frame: 4,
            observation: OwnedGpuObservation::Settled { snapshot },
        }
    );

    owner
        .publish_owned_exposure_gpu_metrics(
            stamp,
            OwnedGpuSnapshot {
                frame_id: 4,
                ..snapshot
            },
        )
        .unwrap();
    assert!(matches!(
        owner.submit_frame(|_| Err("failed owner")),
        Err(FrameError::Submit("failed owner"))
    ));
    assert_eq!(owner.submitted_frames(), 4);
    let (rx, _) = queued(
        &handle,
        req(&handle, 14, Command::GetOwnedExposureGpuMetricsV1),
    );
    submit(&mut owner);
    assert_eq!(
        rx.try_recv().unwrap().reply(),
        &Reply::OwnedExposureGpuMetricsV1 {
            read_frame: 5,
            observation: OwnedGpuObservation::Unavailable {
                reason: OwnedGpuUnavailableReason::NoSettledSnapshot,
            },
        }
    );
}

#[test]
fn queue_capacity_timeout_and_cancelled_job_are_fail_closed() {
    let (mut owner, handle) = RuntimeOwner::new().unwrap();
    let config = cinematic();
    let (cancelled_rx, cancel) = queued(
        &handle,
        req(
            &handle,
            1,
            Command::ApplyConfig {
                expected_revision: 0,
                config: config.clone(),
            },
        ),
    );
    cancel.store(true, Ordering::Release);
    let replies: Vec<_> = (2..=QUEUE_CAPACITY as u64)
        .map(|id| queued(&handle, req(&handle, id, Command::GetStatus)).0)
        .collect();
    let busy = handle
        .dispatch(
            req(&handle, 99, Command::GetConfig),
            Instant::now() + Duration::from_secs(1),
        )
        .unwrap();
    assert!(matches!(
        busy.reply(),
        Reply::Error {
            code: ErrorCode::Busy
        }
    ));
    submit(&mut owner);
    assert!(matches!(
        cancelled_rx.try_recv().unwrap().reply(),
        Reply::Error {
            code: ErrorCode::Timeout
        }
    ));
    assert_eq!(owner.revision(), 0);
    for rx in replies {
        submit(&mut owner);
        assert!(rx.try_recv().is_ok());
    }
    let timed = handle
        .dispatch(
            req(
                &handle,
                100,
                Command::ApplyConfig {
                    expected_revision: 0,
                    config: config.clone(),
                },
            ),
            Instant::now() + Duration::from_millis(5),
        )
        .unwrap();
    assert!(matches!(
        timed.reply(),
        Reply::Error {
            code: ErrorCode::Uncertain
        }
    ));
    submit(&mut owner);
    assert_eq!(owner.revision(), 0);
    // Once a real submission already began, a lost response is uncertain, not a rollback.
    let (rx, cancel) = queued(
        &handle,
        req(
            &handle,
            101,
            Command::ApplyConfig {
                expected_revision: 0,
                config,
            },
        ),
    );
    drop(rx);
    owner
        .submit_frame(|_| {
            cancel.store(true, Ordering::Release);
            Ok::<_, ()>(())
        })
        .unwrap();
    assert_eq!(owner.revision(), 1);
}

#[test]
fn old_epoch_and_bounded_replay_set_refuse_without_adoption() {
    let (mut owner, handle) = RuntimeOwner::new().unwrap();
    let old = SessionId::from_bytes([7; 16]).unwrap();
    let stale = Request::new(
        1,
        Some(old),
        Command::ApplyConfig {
            expected_revision: 0,
            config: cinematic(),
        },
    )
    .unwrap();
    let response = handle
        .dispatch(stale.clone(), Instant::now() + Duration::from_secs(1))
        .unwrap();
    assert!(matches!(
        response.reply(),
        Reply::Error {
            code: ErrorCode::SessionMismatch
        }
    ));
    validate_response(&stale, &response).unwrap();
    owner.seen.extend(1..=MAX_REQUESTS_PER_SESSION as u64);
    let (rx, _) = queued(
        &handle,
        req(
            &handle,
            MAX_REQUESTS_PER_SESSION as u64 + 1,
            Command::ApplyConfig {
                expected_revision: 0,
                config: cinematic(),
            },
        ),
    );
    submit(&mut owner);
    assert!(matches!(
        rx.try_recv().unwrap().reply(),
        Reply::Error {
            code: ErrorCode::Capacity
        }
    ));
    assert_eq!(owner.revision(), 0);
    let (_, fresh) = RuntimeOwner::new().unwrap();
    assert_ne!(fresh.session(), handle.session());
}
