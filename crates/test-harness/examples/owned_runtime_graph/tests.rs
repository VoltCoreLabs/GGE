//! Genuine same-user actual fixed named pipe + WARP owner graph integration.
//! All observations are fixture-local; no filesystem/game, virtual peer or
//! readback on the RuntimeOwner submission callback.
use super::*;
use gge_ipc::{
    protocol::{
        Availability, Command, ConfigDocument, ErrorCode, Reply, Request, Response, RuntimeScope,
        SessionId,
    },
    transport::{self, TransportError},
};
use gge_presets::{BuiltinProfile, EffectId, Preset};
use std::time::Instant;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_LINESTRIP;

fn check_pixels(graph: &GraphGeneration<'_>, demo: &Demo, observation: Observation) {
    // Independent test-only readback AFTER RuntimeOwner returned its actual
    // submission result. No CPU readback is included in its submission callback.
    for texture in [&demo.consumer, graph.original_texture()] {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        assert_eq!([desc.Width, desc.Height], demo.extent);
        desc.BindFlags = 0;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        unsafe {
            graph
                .device()
                .CreateTexture2D(&desc, None, Some(&mut staging))
        }
        .unwrap();
        let staging = staging.unwrap();
        unsafe { graph.context().CopyResource(&staging, texture) };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            graph
                .context()
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
        .unwrap();
        assert!(!mapped.pData.is_null() && mapped.RowPitch >= desc.Width * 4);
        let expected = color(observation.frame);
        for y in 0..desc.Height as usize {
            let row = unsafe {
                std::slice::from_raw_parts(
                    mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize),
                    (desc.Width * 4) as usize,
                )
            };
            assert!(
                row.as_chunks::<4>().0.iter().all(|p| *p == expected),
                "actual selected consumer pixels mismatch: {row:?}"
            );
        }
        unsafe { graph.context().Unmap(&staging, 0) };
    }
}

#[derive(Debug, Eq, PartialEq)]
struct NativeState {
    rtv: usize,
    srv: usize,
    viewport: [u32; 6],
    topology: windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY,
}
fn native_state(context: &ID3D11DeviceContext) -> NativeState {
    unsafe {
        let (mut rtv, mut srv) = ([None], [None]);
        context.OMGetRenderTargets(Some(&mut rtv), None);
        context.PSGetShaderResources(0, Some(&mut srv));
        let mut count = 1;
        let mut viewport = [D3D11_VIEWPORT::default()];
        context.RSGetViewports(&mut count, Some(viewport.as_mut_ptr()));
        assert_eq!(count, 1);
        let v = viewport[0];
        NativeState {
            rtv: rtv[0]
                .as_ref()
                .map_or(0, |v| identity(v).unwrap().as_raw() as usize),
            srv: srv[0]
                .as_ref()
                .map_or(0, |v| identity(v).unwrap().as_raw() as usize),
            viewport: [
                v.TopLeftX, v.TopLeftY, v.Width, v.Height, v.MinDepth, v.MaxDepth,
            ]
            .map(f32::to_bits),
            topology: context.IAGetPrimitiveTopology(),
        }
    }
}
fn sentinel(graph: &GraphGeneration<'_>) -> NativeState {
    let device = graph.device();
    let context = graph.context();
    let texture = |bind| {
        let mut texture = None;
        unsafe {
            device
                .CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: 2,
                        Height: 2,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: bind,
                        ..Default::default()
                    },
                    None,
                    Some(&mut texture),
                )
                .unwrap();
        }
        texture.unwrap()
    };
    let old_output = texture(D3D11_BIND_RENDER_TARGET.0 as u32);
    let old_input = texture(D3D11_BIND_SHADER_RESOURCE.0 as u32);
    let (mut rtv, mut srv) = (None, None);
    unsafe {
        device
            .CreateRenderTargetView(&old_output, None, Some(&mut rtv))
            .unwrap();
        device
            .CreateShaderResourceView(&old_input, None, Some(&mut srv))
            .unwrap();
        context.OMSetRenderTargets(Some(&[rtv]), None::<&ID3D11DepthStencilView>);
        context.PSSetShaderResources(0, Some(&[srv]));
        context.RSSetViewports(Some(&[D3D11_VIEWPORT {
            TopLeftX: 1.,
            TopLeftY: 2.,
            Width: 3.,
            Height: 4.,
            MinDepth: 0.25,
            MaxDepth: 0.75,
        }]));
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_LINESTRIP);
    }
    let before = native_state(context);
    assert_ne!(before.rtv, 0);
    assert_ne!(before.srv, 0);
    before
}
fn checked_step(
    runtime: &mut RuntimeOwner,
    graph: &mut GraphGeneration<'_>,
    demo: &Demo,
    state: &NativeState,
    mode: SubmitMode,
) -> Result<Observation> {
    let result = step(runtime, graph, demo, mode);
    assert_eq!(
        &native_state(graph.context()),
        state,
        "actual state restore around native runtime graph"
    );
    if let Ok(observation) = result.as_ref() {
        check_pixels(graph, demo, *observation);
    }
    result
}

struct Pumped {
    response: Response,
    frames: Vec<Observation>,
    failure: Option<Error>,
}
/// Actual client worker waits off the owner thread. The test only pumps actual
/// native frames (bounded) until the real local transport yields its reply.
/// On an injected failed native callback, stop advancing the graph lease;
/// allow the already-bounded worker to deliver its refusal.
fn pump(
    runtime: &mut RuntimeOwner,
    graph: &mut GraphGeneration<'_>,
    demo: &Demo,
    state: &NativeState,
    request: (u64, Option<SessionId>, Command),
    mode: SubmitMode,
) -> Pumped {
    let (id, epoch, command) = request;
    let req = Request::new(id, epoch, command).unwrap();
    std::thread::scope(|scope| {
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        scope.spawn(move || {
            let _ = send.send(transport::request(&req));
        });
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut frames = Vec::new();
        loop {
            if let Ok(response) = receive.try_recv() {
                let response = response.expect("actual owned pipe response");
                assert_eq!(response.request_id(), id);
                return Pumped {
                    response,
                    frames,
                    failure: None,
                };
            }
            assert!(
                Instant::now() < deadline && frames.len() < 1024,
                "bounded actual runtime graph pump did not complete"
            );
            match checked_step(runtime, graph, demo, state, mode) {
                Ok(frame) => frames.push(frame),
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
fn assert_frame(
    result: &Pumped,
    frame: u64,
    revision: u64,
    master: bool,
    graph: &GraphGeneration<'_>,
) {
    assert!(result.failure.is_none());
    let actual = result
        .frames
        .iter()
        .find(|f| f.frame == frame)
        .expect("ACK must name actual observed native owner frame, not timer");
    assert_eq!(actual.session, result.response.session());
    assert_eq!(actual.revision, revision);
    assert_eq!(actual.epoch, graph.epoch());
    assert_eq!(actual.master_requested, master);
    assert_eq!(actual.original_selected, !master);
    assert_eq!(actual.demo_drawn, master);
    assert_eq!(result.response.runtime_revision(), revision);
}
fn assert_error(result: &Pumped, error: ErrorCode, revision: u64) {
    assert_eq!(result.response.runtime_revision(), revision);
    assert_eq!(result.response.reply(), &Reply::Error { code: error });
}
fn current(result: &Pumped) -> ConfigDocument {
    match result.response.reply() {
        Reply::Config { config } => config.clone(),
        other => panic!("expected actual configuration read, got {other:?}"),
    }
}
fn changed(config: &ConfigDocument, master: bool, post: bool, name: &str) -> ConfigDocument {
    let mut value: serde_json::Value = serde_json::from_str(config.as_json()).unwrap();
    value["master_enabled"] = serde_json::json!(master);
    value["preset_name"] = serde_json::json!(name);
    value["effects"]["post"]["enabled"] = serde_json::json!(post);
    ConfigDocument::from_json(&serde_json::to_vec(&value).unwrap()).unwrap()
}

const STRESS_TRANSITIONS: u64 = 100;

/// Every pumped frame is genuine and independently read back by checked_step.
/// Count the exact contiguous newly submitted native frame indices, not just
/// successful messages; no synthetic timer or command-handler shortcut.
fn assert_pumped_interval(
    pumped: &Pumped,
    runtime: &RuntimeOwner,
    graph: &GraphGeneration<'_>,
    before: u64,
    mut expected: impl FnMut(&Observation) -> (u64, bool),
) {
    assert!(pumped.failure.is_none());
    assert!(
        !pumped.frames.is_empty(),
        "actual owner boundary requires native work"
    );
    assert_eq!(
        runtime.submitted_frames(),
        before.checked_add(pumped.frames.len() as u64).unwrap()
    );
    for (i, observed) in pumped.frames.iter().enumerate() {
        let (revision, master) = expected(observed);
        assert_eq!(observed.frame, before + i as u64 + 1);
        assert_eq!(observed.session, runtime.session());
        assert_eq!(observed.epoch, graph.epoch());
        assert_eq!(observed.revision, revision);
        assert_eq!(observed.master_requested, master);
        assert_eq!(observed.original_selected, !master);
        assert_eq!(observed.demo_drawn, master);
    }
}

/// Q04 bounded 100 actual v2 config transitions on the already owned fixed
/// local pipe. These are native runtime profile-derived intent changes, not
/// local catalogue saves, game effect application, or UIA user actions.
fn stress_config_transitions(
    runtime: &mut RuntimeOwner,
    graph: &mut GraphGeneration<'_>,
    demo: &Demo,
    state: &NativeState,
    epoch: SessionId,
    initial: &ConfigDocument,
) -> (u64, ConfigDocument) {
    assert_eq!(runtime.session(), epoch);
    let initial_revision = runtime.revision();
    let mut revision = initial_revision;
    let mut current_config = initial.clone();
    let mut last_ack_frame = runtime.submitted_frames();
    let first_observed_frame = last_ack_frame;
    let mut request_id = 1000u64; // disjoint from original test's IDs
    let mut accepted_on = 0;
    let mut accepted_off = 0;
    let mut actual_frames = 0u64;
    let (mut replay_count, mut conflict_count, mut read_count) = (0u64, 0u64, 0u64);
    let deadline = Instant::now() + Duration::from_secs(120);
    let next_id = |id: &mut u64| {
        let v = *id;
        *id = id.checked_add(1).unwrap();
        v
    };
    for n in 0..STRESS_TRANSITIONS {
        assert!(
            Instant::now() < deadline,
            "bounded Q04 runtime config schedule"
        );
        let profile = BuiltinProfile::ALL[(n as usize) % BuiltinProfile::ALL.len()];
        let builtin = Preset::builtin(profile).expect("actual verified v2 bundled profile");
        let baseline = ConfigDocument::from_preset(&builtin).unwrap();
        let master = n % 2 != 0;
        let post = n % 3 != 0;
        let next = changed(
            &baseline,
            master,
            post,
            &format!("Q04 actual intent {}", n + 1),
        );
        assert_ne!(next, current_config);
        let previous_master = current_config.preset().master_requested();
        assert_ne!(master, previous_master, "strict alternating owner route");
        assert_eq!(next.preset().master_requested(), master);
        assert_eq!(next.preset().effect_intent(EffectId::G01), post);
        let id = next_id(&mut request_id);
        let apply = Command::ApplyConfig {
            expected_revision: revision,
            config: next.clone(),
        };
        let before = runtime.submitted_frames();
        let result = pump(
            runtime,
            graph,
            demo,
            state,
            (id, Some(epoch), apply.clone()),
            SubmitMode::Actual,
        );
        let committed = match result.response.reply() {
            Reply::AppliedConfig { frame_id, config } if config == &next => *frame_id,
            other => panic!("Q04 exact actual config ACK {n}: {other:?}"),
        };
        let next_revision = revision + 1;
        assert!(committed > last_ack_frame);
        assert_frame(&result, committed, next_revision, master, graph);
        assert_pumped_interval(&result, runtime, graph, before, |f| {
            if f.frame < committed {
                (revision, previous_master)
            } else {
                (next_revision, master)
            }
        });
        actual_frames += result.frames.len() as u64;
        assert_eq!(result.response.request_id(), id);
        assert_eq!(result.response.session(), epoch);
        assert_eq!(runtime.revision(), next_revision);
        revision = next_revision;
        last_ack_frame = committed;
        if master {
            accepted_on += 1;
        } else {
            accepted_off += 1;
        }
        current_config = next;
        // Interleave exact replays and stale CAS mutations, never retry a
        // failed native candidate. Existing first generation separately
        // exercises a real injected failure before owner submission.
        if (n + 1) % 10 == 0 {
            let before = runtime.submitted_frames();
            let replay = pump(
                runtime,
                graph,
                demo,
                state,
                (id, Some(epoch), apply),
                SubmitMode::Actual,
            );
            assert_error(&replay, ErrorCode::Replay, revision);
            assert_pumped_interval(&replay, runtime, graph, before, |_| (revision, master));
            actual_frames += replay.frames.len() as u64;
            replay_count += 1;
            let conflict_candidate = changed(&baseline, !master, !post, "Q04 refused stale intent");
            let before = runtime.submitted_frames();
            let conflict = pump(
                runtime,
                graph,
                demo,
                state,
                (
                    next_id(&mut request_id),
                    Some(epoch),
                    Command::ApplyConfig {
                        expected_revision: revision - 1,
                        config: conflict_candidate,
                    },
                ),
                SubmitMode::Actual,
            );
            assert_error(&conflict, ErrorCode::Conflict, revision);
            assert_pumped_interval(&conflict, runtime, graph, before, |_| (revision, master));
            actual_frames += conflict.frames.len() as u64;
            conflict_count += 1;
            let before = runtime.submitted_frames();
            let read = pump(
                runtime,
                graph,
                demo,
                state,
                (next_id(&mut request_id), Some(epoch), Command::GetConfig),
                SubmitMode::Actual,
            );
            assert_eq!(read.response.runtime_revision(), revision);
            assert_eq!(current(&read), current_config);
            assert_pumped_interval(&read, runtime, graph, before, |_| (revision, master));
            actual_frames += read.frames.len() as u64;
            read_count += 1;
            assert_eq!(runtime.revision(), revision);
        }
    }
    assert_eq!((accepted_on, accepted_off), (50, 50));
    assert_eq!((replay_count, conflict_count, read_count), (10, 10, 10));
    assert_eq!(revision, initial_revision + STRESS_TRANSITIONS);
    assert!(
        actual_frames >= STRESS_TRANSITIONS + replay_count + conflict_count + read_count,
        "all real accepted and refusal/read frames counted"
    );
    assert_eq!(runtime.revision(), revision);
    let master = current_config.preset().master_requested();
    let before = runtime.submitted_frames();
    let caps = pump(
        runtime,
        graph,
        demo,
        state,
        (
            next_id(&mut request_id),
            Some(epoch),
            Command::GetCapabilities,
        ),
        SubmitMode::Actual,
    );
    assert_pumped_interval(&caps, runtime, graph, before, |_| (revision, master));
    actual_frames += caps.frames.len() as u64;
    assert_eq!(caps.response.runtime_revision(), revision);
    match caps.response.reply() {
        Reply::Capabilities { effects } => {
            assert_eq!(effects.len(), EffectId::ALL.len());
            for row in effects {
                let requested = current_config.preset().effect_intent(row.effect);
                assert_eq!(row.requested, requested);
                assert_eq!(row.effective, master && requested);
                assert_eq!(row.availability, Availability::Unavailable);
                assert!(!row.applied);
            }
        }
        other => panic!("Q04 closed capability receipt expected: {other:?}"),
    }
    assert!(
        Instant::now() < deadline,
        "bounded Q04 schedule completed too late"
    );
    assert_eq!(runtime.revision(), revision);
    assert_eq!(
        runtime.submitted_frames() - first_observed_frame,
        actual_frames
    );
    // Actual bounded receipt in ordinary libtest/CI output, not captured
    // println only, no raw config, peer identity, paths or inferred FPS.
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    writeln!(out,"Q04_RUNTIME_STRESS scope=owned_warp_reference_copy accepted_on={accepted_on} accepted_off={accepted_off} revision_before={initial_revision} revision_after={revision} replay_refused={replay_count} conflict_refused={conflict_count} config_reads={read_count} capability_reads=1 actual_submitted_frames={actual_frames} applied_effects=0").unwrap();
    out.flush().unwrap();
    (revision, current_config)
}

#[test]
fn actual_owned_runtime_graph_native_ack_master_modes_failure_resize_and_restart() {
    // Start the actual fixed endpoint only after our own graph's first actual
    // frame. Existing peer => fail closed, never send a command to another peer.
    let mut lifecycle = OwnedLifecycle::new().unwrap();
    let initial = lifecycle.start(Driver::Warp, budget()).unwrap();
    let a = layout(16, 12);
    let b = layout(83, 41);
    let generation_a = configure_demo_generation(&mut lifecycle, initial, a, None).unwrap();
    let (mut runtime, handle) = RuntimeOwner::new().unwrap();
    let first = lifecycle
        .with_generation_checked(generation_a, |lease| {
            with_demo(lease, |graph, demo| {
                let state = sentinel(graph);
                let first =
                    checked_step(&mut runtime, graph, demo, &state, SubmitMode::Actual).unwrap();
                assert_eq!(first.frame, 1);
                assert_eq!(first.revision, 0);
                assert!(!first.master_requested && first.original_selected && !first.demo_drawn);
                let server = OwnedServer::start(handle)
                    .expect("fixed endpoint must be free for isolated actual WARP test");
                assert!(server.is_running());
                let hello = pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (1, None, Command::GetStatus),
                    SubmitMode::Actual,
                );
                let epoch = hello.response.session();
                match hello.response.reply() {
                    Reply::Status {
                        scope: RuntimeScope::OwnedHarness,
                        frame_id: Some(frame),
                        master_requested: false,
                        applied: false,
                    } => assert_frame(&hello, *frame, 0, false, graph),
                    other => panic!("actual unavailable owner status expected: {other:?}"),
                }
                let base = current(&pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (2, Some(epoch), Command::GetConfig),
                    SubmitMode::Actual,
                ));
                assert!(!base.preset().master_requested());
                let on = changed(&base, true, true, "Owned graph demo requested ON");
                let apply = Command::ApplyConfig {
                    expected_revision: 0,
                    config: on.clone(),
                };
                let ack = pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (3, Some(epoch), apply.clone()),
                    SubmitMode::Actual,
                );
                match ack.response.reply() {
                    Reply::AppliedConfig { frame_id, config } if config == &on => {
                        assert_frame(&ack, *frame_id, 1, true, graph)
                    }
                    other => panic!("actual demo ON configuration ACK expected: {other:?}"),
                }
                let replay = pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (3, Some(epoch), apply.clone()),
                    SubmitMode::Actual,
                );
                assert_error(&replay, ErrorCode::Replay, 1);
                let conflict = pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (4, Some(epoch), apply),
                    SubmitMode::Actual,
                );
                assert_error(&conflict, ErrorCode::Conflict, 1);
                let caps = pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (5, Some(epoch), Command::GetCapabilities),
                    SubmitMode::Actual,
                );
                match caps.response.reply() {
                    Reply::Capabilities { effects } => {
                        assert_eq!(effects.len(), EffectId::ALL.len());
                        assert!(
                            effects
                                .iter()
                                .all(|r| r.availability == Availability::Unavailable && !r.applied)
                        );
                        let requested = effects.iter().find(|r| r.effect == EffectId::G01).unwrap();
                        assert!(requested.requested && requested.effective);
                    }
                    _ => panic!("actual closed capability observation"),
                }
                let reset = pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (
                        6,
                        Some(epoch),
                        Command::ResetEffect {
                            expected_revision: 1,
                            effect: EffectId::G01,
                        },
                    ),
                    SubmitMode::Actual,
                );
                let reset_config = match reset.response.reply() {
                    Reply::EffectReset {
                        frame_id,
                        effect: EffectId::G01,
                        config,
                    } => {
                        assert_frame(&reset, *frame_id, 2, true, graph);
                        assert!(!config.preset().effect_intent(EffectId::G01));
                        assert!(config.preset().master_requested());
                        config.clone()
                    }
                    other => panic!("actual reset ACK expected: {other:?}"),
                };
                let off = changed(&reset_config, false, false, "Owned graph exact OFF");
                let off_ack = pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (
                        7,
                        Some(epoch),
                        Command::ApplyConfig {
                            expected_revision: 2,
                            config: off.clone(),
                        },
                    ),
                    SubmitMode::Actual,
                );
                match off_ack.response.reply() {
                    Reply::AppliedConfig { frame_id, config } if config == &off => {
                        assert_frame(&off_ack, *frame_id, 3, false, graph)
                    }
                    other => panic!("actual OFF original ACK expected: {other:?}"),
                }
                let save = pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (
                        8,
                        Some(epoch),
                        Command::SavePreset {
                            expected_revision: 3,
                        },
                    ),
                    SubmitMode::Actual,
                );
                match save.response.reply() {
                    Reply::PresetSnapshot { frame_id, config } if config == &off => {
                        assert_frame(&save, *frame_id, 3, false, graph)
                    }
                    other => panic!("actual config capture only, no disk: {other:?}"),
                }
                let metrics = pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (9, Some(epoch), Command::GetMetrics),
                    SubmitMode::Actual,
                );
                match metrics.response.reply() {
                    Reply::Metrics {
                        frame_id: Some(frame),
                        submitted_frames,
                        ..
                    } => {
                        assert_eq!(frame, submitted_frames);
                        assert_frame(&metrics, *frame, 3, false, graph);
                    }
                    other => panic!("actual submission count expected: {other:?}"),
                }

                // Test-only failure on the candidate true master after actual native
                // graph work, before the genuine owner submission boundary. Real
                // transport receives no successful ACK; the previous intent survives.
                let failed = pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (
                        10,
                        Some(epoch),
                        Command::ApplyConfig {
                            expected_revision: 3,
                            config: on.clone(),
                        },
                    ),
                    SubmitMode::FailIfMasterRequested,
                );
                assert_error(&failed, ErrorCode::Unavailable, 3);
                assert_eq!(failed.failure, Some(Error::InjectedBeforeSubmit));
                assert!(
                    failed
                        .frames
                        .iter()
                        .all(|f| f.original_selected && !f.demo_drawn && f.revision == 3)
                );
                assert_eq!(runtime.revision(), 3);
                // No retry on this lease: its real producer stamp was already consumed.
                (server, epoch, off, on)
            })
            .unwrap()
        })
        .unwrap();
    let state = checked_next(&first).unwrap();
    let (server, epoch, off, on) = first.value;
    assert!(first.fault.is_none());
    assert_eq!(first.retired_arena.native_refs, 0);
    assert!(server.is_running());

    // The production cycle's same-extent transition must also retire and
    // recreate the actual resource generation under the unchanged runtime.
    let before_recreate = runtime.submitted_frames();
    let recreated_generation =
        configure_demo_generation(&mut lifecycle, state, a, Some(generation_a.epoch())).unwrap();
    assert_ne!(recreated_generation.epoch(), generation_a.epoch());
    let recreated = lifecycle
        .with_generation_checked(recreated_generation, |lease| {
            with_demo(lease, |graph, demo| {
                let state = sentinel(graph);
                let frame =
                    checked_step(&mut runtime, graph, demo, &state, SubmitMode::Actual).unwrap();
                assert_eq!(
                    (frame.session, frame.revision, frame.frame),
                    (epoch, 3, before_recreate + 1)
                );
                assert!(frame.original_selected && !frame.master_requested && !frame.demo_drawn);
            })
            .unwrap()
        })
        .unwrap();
    let state = suspend_without_layout(&mut lifecycle, checked_next(&recreated).unwrap()).unwrap();
    let frame_before_resize = runtime.submitted_frames();
    assert!(server.is_running());

    // Actual same-user request while no layout/owner frame is admitted.
    // The existing bounded transport/owner deadline refuses or is uncertain;
    // no actual submission happened, so this fixture knows there was no adoption.
    let no_layout = transport::request(
        &Request::new(
            11,
            Some(epoch),
            Command::ApplyConfig {
                expected_revision: 3,
                config: on.clone(),
            },
        )
        .unwrap(),
    );
    match no_layout {
        Ok(response) => assert!(matches!(
            response.reply(),
            Reply::Error {
                code: ErrorCode::Timeout | ErrorCode::Uncertain
            }
        )),
        Err(error) => assert!(matches!(
            error,
            TransportError::Timeout | TransportError::Uncertain
        )),
    }
    assert_eq!(
        (runtime.revision(), runtime.submitted_frames()),
        (3, frame_before_resize)
    );
    assert!(matches!(
        lifecycle.with_generation_checked::<()>(generation_a, |_| panic!("retired graph resumed")),
        Err(LifecycleError::StaleGeneration)
    ));
    assert!(matches!(
        lifecycle.with_generation_checked::<()>(recreated_generation, |_| panic!(
            "retired same-extent graph resumed"
        )),
        Err(LifecycleError::StaleGeneration)
    ));
    let generation_b =
        configure_demo_generation(&mut lifecycle, state, b, Some(recreated_generation.epoch()))
            .unwrap();
    assert_ne!(generation_b.epoch(), generation_a.epoch());
    assert_eq!(
        generation_b.epoch().device_generation,
        generation_a.epoch().device_generation
    );

    let second = lifecycle
        .with_generation_checked(generation_b, |lease| {
            with_demo(lease, |graph, demo| {
                let state = sentinel(graph);
                // First real resized frame reconciles prior intent; expired job cannot
                // adopt a config that had no native owner submission.
                let frame =
                    checked_step(&mut runtime, graph, demo, &state, SubmitMode::Actual).unwrap();
                assert_eq!(frame.session, epoch);
                assert_eq!(frame.revision, 3);
                assert_eq!(frame.frame, frame_before_resize + 1);
                assert!(frame.original_selected && !frame.master_requested && !frame.demo_drawn);
                assert_eq!(
                    current(&pump(
                        &mut runtime,
                        graph,
                        demo,
                        &state,
                        (12, Some(epoch), Command::GetConfig),
                        SubmitMode::Actual,
                    )),
                    off
                );
                let old_rev = pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (
                        13,
                        Some(epoch),
                        Command::ApplyConfig {
                            expected_revision: 2,
                            config: on.clone(),
                        },
                    ),
                    SubmitMode::Actual,
                );
                assert_error(&old_rev, ErrorCode::Conflict, 3);
                let actual = pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (
                        14,
                        Some(epoch),
                        Command::ApplyConfig {
                            expected_revision: 3,
                            config: on.clone(),
                        },
                    ),
                    SubmitMode::Actual,
                );
                match actual.response.reply() {
                    Reply::AppliedConfig { frame_id, config } if config == &on => {
                        assert_frame(&actual, *frame_id, 4, true, graph)
                    }
                    other => panic!("actual resized graph ACK expected: {other:?}"),
                }
                assert_eq!(runtime.revision(), 4);
                let (revision, config) =
                    stress_config_transitions(&mut runtime, graph, demo, &state, epoch, &on);
                // Independent test-only identity witness, not a retained
                // arena/renderer reference. Drop it before new device work.
                (revision, config, identity(graph.device()).unwrap())
            })
            .unwrap()
        })
        .unwrap();
    assert_eq!(second.retired_arena.native_refs, 0);
    let state = planned_device_next(&lifecycle, generation_b, &second).unwrap();
    let (prior_revision, prior_config, previous_device) = second.value;
    assert_eq!(prior_revision, 104);
    assert_eq!(runtime.revision(), prior_revision);
    assert!(prior_config.preset().master_requested());
    let before_replacement = runtime.submitted_frames();

    // Explicit healthy planned replacement of the actual owned D3D11
    // device, while the same authoritative RuntimeOwner/server is idle.
    // The test separately holds only the old device's canonical identity.
    planned_suspend_device(&mut lifecycle, state).unwrap();
    assert_eq!(lifecycle.phase(), Phase::Suspended);
    assert!(lifecycle.state().is_none() && lifecycle.generation().is_none());
    assert!(lifecycle.last_fault().is_none());
    assert!(server.is_running());
    assert!(matches!(
        lifecycle.check_health(state),
        Err(LifecycleError::StaleState)
    ));
    assert!(matches!(
        lifecycle.with_generation_checked::<()>(generation_b, |_| panic!(
            "retired device graph resumed"
        )),
        Err(LifecycleError::StaleGeneration)
    ));

    // Synchronously observe the real no-device request deadline before
    // any next native creation. No owner pump, no successful ACK or adoption.
    let no_device = transport::request(
        &Request::new(
            17,
            Some(epoch),
            Command::ApplyConfig {
                expected_revision: prior_revision,
                config: off.clone(),
            },
        )
        .unwrap(),
    );
    match no_device {
        Ok(response) => {
            assert_eq!(
                (
                    response.request_id(),
                    response.session(),
                    response.runtime_revision()
                ),
                (17, epoch, prior_revision)
            );
            assert!(matches!(
                response.reply(),
                Reply::Error {
                    code: ErrorCode::Timeout | ErrorCode::Uncertain
                }
            ));
        }
        Err(error) => assert!(matches!(
            error,
            TransportError::Timeout | TransportError::Uncertain
        )),
    }
    assert_eq!(
        (
            runtime.session(),
            runtime.revision(),
            runtime.submitted_frames()
        ),
        (epoch, prior_revision, before_replacement)
    );
    require_no_device(&lifecycle).unwrap();

    let new_state = start_planned_device(&mut lifecycle, Driver::Warp, Some(state)).unwrap();
    assert_eq!(new_state.revision(), 1);
    assert_eq!(new_state.device_generation(), state.device_generation() + 1);
    let replacement_generation =
        configure_planned_device(&mut lifecycle, new_state, b, Some((state, generation_b)))
            .unwrap();
    assert_eq!(replacement_generation.layout(), generation_b.layout());
    assert_eq!(
        replacement_generation.epoch().device_owner,
        generation_b.epoch().device_owner
    );
    assert_eq!(
        replacement_generation.epoch().device_generation,
        generation_b.epoch().device_generation + 1
    );
    assert_ne!(replacement_generation.epoch(), generation_b.epoch());
    let replacement = lifecycle
        .with_generation_checked(replacement_generation, |lease| {
            with_demo(lease, |graph, demo| {
                // Both actual objects are live only for this fixture identity
                // comparison; no inference from a recycled raw COM address.
                assert_ne!(identity(graph.device()).unwrap(), previous_device);
                drop(previous_device);
                let state = sentinel(graph);
                let frame =
                    checked_step(&mut runtime, graph, demo, &state, SubmitMode::Actual).unwrap();
                assert_eq!(
                    (frame.session, frame.revision, frame.frame, frame.epoch),
                    (
                        epoch,
                        prior_revision,
                        before_replacement + 1,
                        replacement_generation.epoch()
                    )
                );
                assert!(frame.master_requested && frame.demo_drawn && !frame.original_selected);
                let current_after_replacement = pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (18, Some(epoch), Command::GetConfig),
                    SubmitMode::Actual,
                );
                assert_eq!(
                    current_after_replacement.response.runtime_revision(),
                    prior_revision
                );
                assert_eq!(current(&current_after_replacement), prior_config);

                // Same live IPC session adopts a new exact OFF config only
                // at an actual native original consumer frame on the new device.
                let off_ack = pump(
                    &mut runtime,
                    graph,
                    demo,
                    &state,
                    (
                        19,
                        Some(epoch),
                        Command::ApplyConfig {
                            expected_revision: prior_revision,
                            config: off.clone(),
                        },
                    ),
                    SubmitMode::Actual,
                );
                match off_ack.response.reply() {
                    Reply::AppliedConfig { frame_id, config } if config == &off => {
                        assert_frame(&off_ack, *frame_id, prior_revision + 1, false, graph);
                    }
                    other => panic!("actual new-device OFF ACK expected: {other:?}"),
                }
                assert_eq!(runtime.revision(), prior_revision + 1);
                runtime.revision()
            })
            .unwrap()
        })
        .unwrap();
    let state = planned_device_next(&lifecycle, replacement_generation, &replacement).unwrap();
    let prior_revision = replacement.value;
    assert_eq!(prior_revision, 105);
    assert!(server.is_running());
    use std::io::Write;
    writeln!(
        std::io::stdout().lock(),
        "OWNED_GRAPH_PLANNED_DEVICE_OK old_device_generation={} new_device_generation={} same_runtime=true paused_submissions=0 prior_revision=104 current_revision={prior_revision} different_live_native_identity=true stale_state_generation_refused=true actual_on_off_pixels_state_ack=true scope=owned_warp_reference_copy",
        generation_b.epoch().device_generation, replacement_generation.epoch().device_generation
    ).unwrap();
    server.stop().unwrap();
    assert!(matches!(
        transport::request(&Request::new(15, None, Command::GetStatus).unwrap()),
        Err(TransportError::Unavailable)
    ));
    drop(runtime);

    // Explicit fresh runtime/server epoch; no old session request can mutate
    // this new authoritative baseline. Native graph generation is also new.
    let (mut fresh, handle) = RuntimeOwner::new().unwrap();
    assert_ne!(fresh.session(), epoch);
    let generation_c = configure_demo_generation(
        &mut lifecycle,
        state,
        a,
        Some(replacement_generation.epoch()),
    )
    .unwrap();
    let third = lifecycle
        .with_generation_checked(generation_c, |lease| {
            with_demo(lease, |graph, demo| {
                let state = sentinel(graph);
                let first =
                    checked_step(&mut fresh, graph, demo, &state, SubmitMode::Actual).unwrap();
                assert_eq!(first.frame, 1);
                assert_eq!(first.revision, 0);
                assert!(first.original_selected);
                let server = OwnedServer::start(handle).unwrap();
                let stale = pump(
                    &mut fresh,
                    graph,
                    demo,
                    &state,
                    (
                        16,
                        Some(epoch),
                        Command::ApplyConfig {
                            expected_revision: prior_revision,
                            config: on,
                        },
                    ),
                    SubmitMode::Actual,
                );
                assert_error(&stale, ErrorCode::SessionMismatch, 0);
                assert_ne!(stale.response.session(), epoch);
                assert_eq!(fresh.revision(), 0);
                server.stop().unwrap();
            })
            .unwrap()
        })
        .unwrap();
    assert_eq!(third.retired_arena.native_refs, 0);
    checked_next(&third).unwrap();
    lifecycle.shutdown();
}
