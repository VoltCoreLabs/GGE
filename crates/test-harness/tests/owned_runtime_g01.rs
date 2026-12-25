#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual fixed same-user pipe -> authoritative v2 runtime -> checked owned G01
//! automatic exposure and separate HUD -> native offscreen consumer boundary.
//! Test-only SDK FXC for exact HUD shader; no production/release runtime changes.
#[path = "owned_runtime_g01/native.rs"]
mod native;
use gge_gfx_d3d11::device_session::{DeviceSession, Driver};
use gge_ipc::{
    protocol::{
        Availability, Command, ConfigDocument, ErrorCode, Reply, Request, Response, RuntimeScope,
        SessionId,
    },
    runtime::RuntimeOwner,
    transport::{self, OwnedServer, TransportError},
};
use gge_presets::{EffectId, ToneMapping};
use native::*;
use std::time::{Duration, Instant};
use windows::{
    Win32::Graphics::Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice},
    core::Interface,
};

fn change(
    config: &ConfigDocument,
    master: bool,
    post: bool,
    tone: ToneMapping,
    other: bool,
    name: &str,
) -> ConfigDocument {
    let mut value: serde_json::Value = serde_json::from_str(config.as_json()).unwrap();
    value["master_enabled"] = serde_json::json!(master);
    value["preset_name"] = serde_json::json!(name);
    value["effects"]["post"]["enabled"] = serde_json::json!(post);
    value["effects"]["post"]["tone_mapping"] = serde_json::json!(tone);
    value["effects"]["ao"]["enabled"] = serde_json::json!(other);
    ConfigDocument::from_json(&serde_json::to_vec(&value).unwrap()).unwrap()
}
fn checked_step(
    runtime: &mut RuntimeOwner,
    lab: &mut Lab<'_>,
    oracle: &mut Oracle,
    state: &State,
    mode: SubmitMode,
) -> Result<Observation> {
    let before = lab.counts();
    let rev = runtime.revision();
    let frame = runtime.submitted_frames();
    let result = lab.step(runtime, mode);
    state.exact(&lab.state());
    match result {
        Ok(actual) => {
            assert_eq!(actual.frame, frame + 1);
            assert_eq!(actual.session, runtime.session());
            assert_eq!(actual.revision, runtime.revision());
            oracle.verify(lab, actual);
            Ok(actual)
        }
        Err(e) => {
            assert_eq!(runtime.revision(), rev);
            assert_eq!(runtime.submitted_frames(), frame);
            match e {
                Error::UnsupportedToneMapping => {
                    assert!(!lab.poisoned());
                    assert_eq!(lab.counts(), before);
                    assert_eq!(lab.native_snapshot(), oracle.snapshot);
                }
                Error::InjectedBeforeBoundary => {
                    assert!(lab.poisoned());
                    assert_eq!(lab.counts(), (before.0 + 2, before.1 + 2));
                    let after = lab.native_snapshot();
                    assert_eq!(after.consumer_hdr, oracle.snapshot.consumer_hdr);
                    assert_eq!(after.consumer_sdr, oracle.snapshot.consumer_sdr);
                    // Actual graph work happened; no claim optional outputs stayed pristine.
                }
                other => panic!("unexpected actual G01 native failure: {other:?}"),
            }
            Err(e)
        }
    }
}
struct Pumped {
    response: Response,
    frames: Vec<Observation>,
    failure: Option<Error>,
}
fn pump(
    runtime: &mut RuntimeOwner,
    lab: &mut Lab<'_>,
    oracle: &mut Oracle,
    state: &State,
    request: (u64, Option<SessionId>, Command),
    mode: SubmitMode,
) -> Pumped {
    let (id, session, command) = request;
    let req = Request::new(id, session, command).unwrap();
    std::thread::scope(|scope| {
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        scope.spawn(move || {
            let _ = send.send(transport::request(&req));
        });
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut frames = Vec::new();
        loop {
            if let Ok(response) = receive.try_recv() {
                let response = response.expect("actual owned G01 pipe response");
                assert_eq!(response.request_id(), id);
                return Pumped {
                    response,
                    frames,
                    failure: None,
                };
            }
            assert!(
                Instant::now() < deadline && frames.len() < 1024,
                "bounded actual G01 runtime graph pump"
            );
            match checked_step(runtime, lab, oracle, state, mode) {
                Ok(actual) => frames.push(actual),
                Err(error) => {
                    let response = receive
                        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        .unwrap()
                        .expect("actual owner failure refusal");
                    assert_eq!(response.request_id(), id);
                    return Pumped {
                        response,
                        frames,
                        failure: Some(error),
                    };
                }
            }
            std::thread::sleep(Duration::from_millis(8));
        }
    })
}
fn assert_frame(result: &Pumped, frame: u64, revision: u64, route: Route) -> Observation {
    assert!(result.failure.is_none());
    let actual = *result
        .frames
        .iter()
        .find(|f| f.frame == frame)
        .expect("exact ACK must name actual observed native owner G01 frame");
    assert_eq!(actual.session, result.response.session());
    assert_eq!(actual.revision, revision);
    assert_eq!(actual.route, route);
    assert_eq!(result.response.runtime_revision(), revision);
    assert_eq!(
        (actual.dispatches, actual.draws),
        if route == Route::Off { (0, 0) } else { (2, 2) }
    );
    actual
}
fn apply_ack(result: &Pumped, config: &ConfigDocument, revision: u64, route: Route) -> Observation {
    match result.response.reply() {
        Reply::AppliedConfig {
            frame_id,
            config: adopted,
        } if adopted == config => assert_frame(result, *frame_id, revision, route),
        other => panic!("exact actual G01 config ACK expected: {other:?}"),
    }
}
fn get_config(result: &Pumped, revision: u64) -> ConfigDocument {
    assert!(result.failure.is_none());
    assert_eq!(result.response.runtime_revision(), revision);
    match result.response.reply() {
        Reply::Config { config } => config.clone(),
        other => panic!("actual current config expected: {other:?}"),
    }
}
fn expect_error(result: &Pumped, revision: u64, code: ErrorCode, failure: Option<Error>) {
    assert_eq!(result.response.runtime_revision(), revision);
    assert_eq!(result.response.reply(), &Reply::Error { code });
    assert_eq!(result.failure, failure);
}
fn apply(expected_revision: u64, config: &ConfigDocument) -> Command {
    Command::ApplyConfig {
        expected_revision,
        config: config.clone(),
    }
}
fn software(device: &windows::Win32::Graphics::Direct3D11::ID3D11Device) {
    let dxgi: IDXGIDevice = device.cast().unwrap();
    let adapter: IDXGIAdapter1 = unsafe { dxgi.GetAdapter().unwrap().cast().unwrap() };
    assert_ne!(
        unsafe { adapter.GetDesc1().unwrap() }.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32,
        0
    );
}
#[test]
fn actual_owned_runtime_g01_auto_cold_warm_hud_off_refusal_and_retirement() {
    let mut device = DeviceSession::<()>::new().unwrap();
    let first_ticket = device
        .start_with(Driver::Warp, |_, _| Ok::<(), ()>(()))
        .unwrap();
    let (mut runtime, handle) = RuntimeOwner::new().unwrap();
    // Private logical owner ID local to exactly this single serialized fixture,
    // combined with DeviceSession's real changing device and arena generations.
    static NEXT_OWNER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let owner_id = NEXT_OWNER
        .try_update(
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
            |n| n.checked_add(1),
        )
        .unwrap();
    let (server, session, off, auto, first_epoch) = device
        .with_current(first_ticket, |_, d, c| {
            software(d);
            let setup = Setup::new(d, c, owner_id, first_ticket.generation());
            let graph_epoch = setup.epoch();
            let state = setup.initial_sentinel(d, c);
            let mut lab = setup.attach(d, c);
            let mut oracle = Oracle::new(&lab);
            let first = checked_step(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                SubmitMode::Normal,
            )
            .unwrap();
            assert_eq!(
                (first.frame, first.revision, first.route),
                (1, 0, Route::Off)
            );
            assert_eq!(first.epoch, graph_epoch);
            let server = OwnedServer::start(handle)
                .expect("fixed endpoint free for isolated actual G01 test");
            assert!(server.is_running());
            let hello = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (1, None, Command::GetStatus),
                SubmitMode::Normal,
            );
            let session = hello.response.session();
            match hello.response.reply() {
                Reply::Status {
                    scope: RuntimeScope::OwnedHarness,
                    frame_id: Some(frame),
                    master_requested: false,
                    applied: false,
                } => {
                    assert_frame(&hello, *frame, 0, Route::Off);
                }
                other => panic!("actual owned status {other:?}"),
            }
            let base = get_config(
                &pump(
                    &mut runtime,
                    &mut lab,
                    &mut oracle,
                    &state,
                    (2, Some(session), Command::GetConfig),
                    SubmitMode::Normal,
                ),
                0,
            );
            let auto = change(
                &base,
                true,
                true,
                ToneMapping::Auto,
                false,
                "Owned native G01 Auto",
            );
            let ack = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (3, Some(session), apply(0, &auto)),
                SubmitMode::Normal,
            );
            let born = apply_ack(&ack, &auto, 1, Route::Cold);
            assert_eq!(born.epoch, graph_epoch);
            let warm = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (4, Some(session), Command::GetMetrics),
                SubmitMode::Normal,
            );
            match warm.response.reply() {
                Reply::Metrics {
                    frame_id: Some(frame),
                    submitted_frames,
                    ..
                } => {
                    assert_eq!(frame, submitted_frames);
                    let actual = assert_frame(&warm, *frame, 1, Route::Warm);
                    assert!(actual.frame > born.frame);
                }
                other => panic!("actual owned warm G01 frame {other:?}"),
            }
            let unsupported = change(
                &base,
                true,
                true,
                ToneMapping::Neutral,
                false,
                "Unsupported active neutral",
            );
            let blocked = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (5, Some(session), apply(1, &unsupported)),
                SubmitMode::Normal,
            );
            expect_error(
                &blocked,
                1,
                ErrorCode::Unavailable,
                Some(Error::UnsupportedToneMapping),
            );
            assert!(!lab.poisoned());
            let current = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (6, Some(session), Command::GetConfig),
                SubmitMode::Normal,
            );
            assert_eq!(get_config(&current, 1), auto);
            assert!(
                current
                    .frames
                    .iter()
                    .all(|f| f.route == Route::Warm && f.revision == 1)
            );
            let replay = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (3, Some(session), apply(0, &auto)),
                SubmitMode::Normal,
            );
            expect_error(&replay, 1, ErrorCode::Replay, None);
            let conflict = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (7, Some(session), apply(0, &unsupported)),
                SubmitMode::Normal,
            );
            expect_error(&conflict, 1, ErrorCode::Conflict, None);
            // Master enabled but explicit post OFF (even Neutral), and other
            // unsupported effect requested. Adopt intent only, exact original HDR.
            let post_off = change(
                &base,
                true,
                false,
                ToneMapping::Neutral,
                true,
                "Owned post disabled another intent",
            );
            let ack = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (8, Some(session), apply(1, &post_off)),
                SubmitMode::Normal,
            );
            let actual = apply_ack(&ack, &post_off, 2, Route::Off);
            assert!(actual.master && !actual.post);
            let caps = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (9, Some(session), Command::GetCapabilities),
                SubmitMode::Normal,
            );
            match caps.response.reply() {
                Reply::Capabilities { effects } => {
                    assert_eq!(effects.len(), EffectId::ALL.len());
                    assert!(
                        effects
                            .iter()
                            .all(|r| r.availability == Availability::Unavailable && !r.applied)
                    );
                    let ao = effects.iter().find(|r| r.effect == EffectId::G02).unwrap();
                    assert!(ao.requested && ao.effective);
                    let post = effects.iter().find(|r| r.effect == EffectId::G01).unwrap();
                    assert!(!post.requested && !post.effective);
                }
                other => panic!("actual G01 capability view {other:?}"),
            }
            let ack = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (10, Some(session), apply(2, &auto)),
                SubmitMode::Normal,
            );
            apply_ack(&ack, &auto, 3, Route::Cold);
            let warm = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (11, Some(session), Command::GetStatus),
                SubmitMode::Normal,
            );
            match warm.response.reply() {
                Reply::Status {
                    frame_id: Some(frame),
                    scope: RuntimeScope::OwnedHarness,
                    master_requested: true,
                    applied: false,
                } => {
                    assert_frame(&warm, *frame, 3, Route::Warm);
                }
                other => panic!("actual ON but no applied claim {other:?}"),
            }
            // Master OFF ignores valid retained post intent, clears history.
            let off = change(
                &base,
                false,
                true,
                ToneMapping::Auto,
                false,
                "Owned master OFF",
            );
            let ack = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (12, Some(session), apply(3, &off)),
                SubmitMode::Normal,
            );
            let actual = apply_ack(&ack, &off, 4, Route::Off);
            assert!(!actual.master && actual.post);
            let capture = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (
                    13,
                    Some(session),
                    Command::SavePreset {
                        expected_revision: 4,
                    },
                ),
                SubmitMode::Normal,
            );
            match capture.response.reply() {
                Reply::PresetSnapshot { frame_id, config } if config == &off => {
                    assert_frame(&capture, *frame_id, 4, Route::Off);
                }
                other => panic!("actual capture no disk {other:?}"),
            }
            // Genuine G01 graph work on candidate, fail before native consumer
            // copy/Flush; no successful ACK or revision/frame adoption. Retire
            // this exact graph/resource/device generation, never retry stamp.
            let failed = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (14, Some(session), apply(4, &auto)),
                SubmitMode::FailBeforeBoundaryIfAuto,
            );
            expect_error(
                &failed,
                4,
                ErrorCode::Unavailable,
                Some(Error::InjectedBeforeBoundary),
            );
            assert!(lab.poisoned());
            assert_eq!(runtime.revision(), 4);
            (server, session, off, auto, graph_epoch)
        })
        .unwrap();
    let before = runtime.submitted_frames();
    device.suspend(first_ticket).unwrap();
    assert!(
        device
            .with_current(first_ticket, |_, _, _| panic!(
                "stale actual device generation"
            ))
            .is_err()
    );
    let second_ticket = device
        .start_with(Driver::Warp, |_, _| Ok::<(), ()>(()))
        .unwrap();
    assert!(second_ticket.generation() > first_ticket.generation());
    device
        .with_current(second_ticket, |_, d, c| {
            software(d);
            let setup = Setup::new(d, c, owner_id, second_ticket.generation());
            assert_ne!(setup.epoch(), first_epoch);
            let state = setup.initial_sentinel(d, c);
            let mut lab = setup.attach(d, c);
            let mut oracle = Oracle::new(&lab);
            let prior = checked_step(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                SubmitMode::Normal,
            )
            .unwrap();
            assert_eq!(
                (prior.session, prior.frame, prior.revision, prior.route),
                (session, before + 1, 4, Route::Off)
            );
            assert_eq!(
                get_config(
                    &pump(
                        &mut runtime,
                        &mut lab,
                        &mut oracle,
                        &state,
                        (15, Some(session), Command::GetConfig),
                        SubmitMode::Normal
                    ),
                    4
                ),
                off
            );
            let ack = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (16, Some(session), apply(4, &auto)),
                SubmitMode::Normal,
            );
            let actual = apply_ack(&ack, &auto, 5, Route::Cold);
            assert_eq!(actual.epoch, setup.epoch());
            let warm = pump(
                &mut runtime,
                &mut lab,
                &mut oracle,
                &state,
                (17, Some(session), Command::GetMetrics),
                SubmitMode::Normal,
            );
            match warm.response.reply() {
                Reply::Metrics {
                    frame_id: Some(frame),
                    ..
                } => {
                    assert_frame(&warm, *frame, 5, Route::Warm);
                }
                other => panic!("actual fresh warm frame {other:?}"),
            }
            assert!(!lab.poisoned());
            assert_eq!(runtime.revision(), 5);
        })
        .unwrap();
    server.stop().unwrap();
    assert!(matches!(
        transport::request(&Request::new(18, None, Command::GetStatus).unwrap()),
        Err(TransportError::Unavailable)
    ));
    device.suspend(second_ticket).unwrap();
    device.shutdown();
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    writeln!(out,"OWNED_RUNTIME_G01 scope=warp actual_runtime_revision={} submitted_owner_frames={} neutral_active_refused=1 candidate_boundary_refused=1 device_generations=2 effects_applied=0",runtime.revision(),runtime.submitted_frames()).unwrap();
    out.flush().unwrap();
}
