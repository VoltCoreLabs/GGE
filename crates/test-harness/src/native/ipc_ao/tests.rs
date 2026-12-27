//! Actual serial same-user WARP witness reuses the existing independent AO
//! chart oracle and test-only strict compiler; live owner never compiles.
use super::*;
use gge_ipc::{
    protocol::{Availability, Command, ConfigDocument, ErrorCode, Reply, Request},
    transport,
};
use gge_presets::{BuiltinProfile, EffectId, Preset};
use gge_shader_pack::Layout;
use gge_test_harness::owned_ao::{BIAS, COLOR, FAR, H, LIGHT, NEAR, PIXELS, RADIUS, TAN, W};
use std::time::Instant;
use windows::core::s;
#[path = "../../../tests/ao_checked_graph/compiler.rs"]
mod compiler;
#[path = "../../../tests/ao_checked_graph/oracle.rs"]
mod oracle;
fn bundle(dir: &std::path::Path) {
    const COMMON: &str = include_str!("../../../../../shaders/ao/ao_common.hlsli");
    let sources = [
        include_str!("../../../../../shaders/ao/ao_reconstruct_cs.hlsl"),
        include_str!("../../../../../shaders/ao/ao_temporal_cs.hlsl"),
        include_str!("../../../../../shaders/ao/ao_ambient_composite_cs.hlsl"),
        include_str!("../../../../../shaders/ao/owned_geometry_ps.hlsl"),
    ];
    let entries = [
        s!("CSAoReconstruct"),
        s!("CSAoTemporal"),
        s!("CSAoAmbientComposite"),
        s!("PSOwnedGeometry"),
    ];
    let profiles = [s!("cs_5_0"), s!("cs_5_0"), s!("cs_5_0"), s!("ps_5_0")];
    for (((spec, source), entry), profile) in Layout::AoRuntimeLab
        .specs()
        .iter()
        .zip(sources)
        .zip(entries)
        .zip(profiles)
    {
        let source = source.replace("#include \"ao_common.hlsli\"", COMMON);
        assert!(!source.contains("#include"));
        std::fs::write(
            dir.join(spec.file),
            compiler::compile_native(&source, entry, profile),
        )
        .unwrap();
    }
    std::fs::write(
        dir.join("manifest.json"),
        gge_shader_pack::offline_manifest(dir, Layout::AoRuntimeLab).unwrap(),
    )
    .unwrap();
}
fn config(master: bool, enabled: bool, strength: f64) -> ConfigDocument {
    let base = Preset::builtin(BuiltinProfile::Natural).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&base.to_json().unwrap()).unwrap();
    json["master_enabled"] = serde_json::json!(master);
    json["effects"]["ao"]["enabled"] = serde_json::json!(enabled);
    json["effects"]["ao"]["intensity"] = serde_json::json!(strength);
    ConfigDocument::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
}
fn step(
    lab: &mut Lab<'_>,
    runtime: &mut RuntimeOwner,
) -> Option<gge_test_harness::owned_ao::Submission> {
    let prior = (
        runtime.submitted_frames(),
        runtime.revision(),
        lab.counts(),
        lab.latest(),
    );
    match lab.submit_frame(runtime) {
        Ok(receipt) => {
            assert_eq!(
                (receipt.frame(), receipt.revision()),
                (prior.0 + 1, runtime.revision())
            );
            let capture = lab.readback().unwrap();
            assert_eq!(capture.receipt(), receipt);
            assert_eq!(capture.pixels().len(), PIXELS);
            match receipt.route() {
                AoRoute::Original => {
                    assert_eq!(lab.counts(), prior.2);
                    assert!(capture.depth().is_none());
                    assert!(
                        capture
                            .pixels()
                            .iter()
                            .all(|p| p.map(f32::to_bits) == COLOR.map(f32::to_bits))
                    );
                }
                AoRoute::Active { strength } => {
                    assert_eq!(lab.counts(), (prior.2.0 + 3, prior.2.1 + 1));
                    let depth = capture.depth().unwrap();
                    assert_eq!(depth.len(), PIXELS);
                    let mut contact = 0;
                    for (i, pixel) in capture.pixels().iter().enumerate() {
                        let (x, y) = (i % W as usize, i / W as usize);
                        let sky = y < 3;
                        let caster = (12..=17).contains(&x) && (8..=18).contains(&y);
                        if sky {
                            assert_eq!(depth[i], 1.);
                        } else {
                            assert!(
                                (oracle::z64(depth[i]) - if caster { 3.45 } else { 4. }).abs()
                                    < 2e-4
                            );
                        }
                        let (factor, _) = oracle::expected(i, depth, strength);
                        let expected = std::array::from_fn(|k| {
                            if k == 3 {
                                f64::from(COLOR[k])
                            } else {
                                f64::from(COLOR[k]) - f64::from(LIGHT[k]) * (1. - factor[0])
                            }
                        });
                        oracle::close(*pixel, expected, 3e-4);
                        assert_eq!(pixel[3].to_bits(), COLOR[3].to_bits());
                        if sky {
                            assert_eq!(pixel.map(f32::to_bits), COLOR.map(f32::to_bits));
                        }
                        if pixel[0] < COLOR[0] - 0.0001 {
                            contact += 1;
                        }
                    }
                    assert!(contact > 0, "actual nonneutral owned AO");
                }
            }
            Some(receipt)
        }
        Err(e) if e.is_request_refusal() => {
            assert_eq!(
                (
                    runtime.submitted_frames(),
                    runtime.revision(),
                    lab.counts(),
                    lab.latest()
                ),
                prior
            );
            assert_eq!(lab.readback().unwrap().receipt(), prior.3.unwrap());
            None
        }
        Err(e) => panic!("actual AO owner failure {e:?}"),
    }
}
type NativeReceipt = gge_test_harness::owned_ao::Submission;
fn pump(
    lab: &mut Lab<'_>,
    runtime: &mut RuntimeOwner,
    id: u64,
    command: Command,
    mut observe: impl FnMut(Option<NativeReceipt>),
) -> gge_ipc::protocol::Response {
    exchange(runtime, id, command, |runtime| observe(step(lab, runtime)))
}
fn exchange(
    runtime: &mut RuntimeOwner,
    id: u64,
    command: Command,
    mut advance: impl FnMut(&mut RuntimeOwner),
) -> gge_ipc::protocol::Response {
    let request = Request::new(id, Some(runtime.session()), command).unwrap();
    std::thread::scope(|scope| {
        let (send, recv) = std::sync::mpsc::sync_channel(1);
        scope.spawn(move || {
            let _ = send.send(transport::request(&request));
        });
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut frames = 0;
        loop {
            if let Ok(response) = recv.try_recv() {
                let r = response.unwrap();
                assert_eq!((r.request_id(), r.session()), (id, runtime.session()));
                return r;
            }
            assert!(
                Instant::now() < deadline && frames < 1024,
                "bounded actual AO owner pump"
            );
            advance(runtime);
            frames += 1;
            std::thread::sleep(Duration::from_millis(1));
        }
    })
}
#[path = "combined_tests.rs"]
mod combined_tests;
pub(in crate::native) fn exercise() {
    let temp = tempfile::tempdir().unwrap();
    bundle(temp.path());
    assert!(gge_shader_pack::verify_ao_owned_bundle(temp.path()).is_err());
    let options = Options {
        warp: true,
        ipc_owned_ao: true,
        ao_bundle: Some(temp.path().to_owned()),
        ..Default::default()
    };
    let mut baseline_balanced = None;
    with_lab(&options,|lab| {
        assert_eq!(lab.bundle_manifest_sha256(),gge_shader_pack::sha256_hex(&std::fs::read(temp.path().join("manifest.json")).unwrap()));
        let (mut owner,handle)=RuntimeOwner::new().unwrap();
        assert_eq!(step(lab,&mut owner).unwrap().route(),AoRoute::Original);
        let server=OwnedServer::start(handle).unwrap();
        for (index,strength) in [0.25,0.75,1.,0.].into_iter().enumerate() {
            let config=config(true,true,strength);
            let revision=index as u64+1;
            let mut first=None;
            let r=pump(lab,&mut owner,revision,Command::ApplyConfig { expected_revision:revision-1,config:config.clone() }, |receipt| {
                let receipt=receipt.expect("valid actual AO intent");
                if receipt.revision()==revision {
                    assert_eq!(receipt.route(),if strength==0. { AoRoute::Original } else { AoRoute::Active { strength:strength as f32 } });
                    first.get_or_insert(receipt.frame());
                }
            });
            assert_eq!(r.runtime_revision(),revision);
            assert!(matches!(r.reply(),Reply::AppliedConfig { frame_id,config:c } if c==&config && Some(*frame_id)==first));
            if index==2 {
                baseline_balanced=Some(lab.readback().unwrap().pixels().to_vec());
                let caps=pump(lab,&mut owner,11,Command::GetCapabilities,|_|{});
                assert!(matches!(caps.reply(),Reply::Capabilities { effects } if effects.len()==11
                    && effects.iter().all(|e|e.availability==Availability::Unavailable && !e.applied)
                    && effects.iter().any(|e|e.effect==EffectId::G02 && e.requested && e.effective)));
                let before=lab.readback().unwrap();
                let mut refused=0;
                let invalid=config_with_underflow();
                let r=pump(lab,&mut owner,12,Command::ApplyConfig { expected_revision:revision,config:invalid }, |r| { if r.is_none() { refused+=1; } });
                assert_eq!(r.runtime_revision(),revision);
                assert!(matches!(r.reply(),Reply::Error { code:ErrorCode::Unavailable }));
                assert_eq!(refused,1);
                assert_eq!(lab.readback().unwrap().pixels(),before.pixels());
            }
        }
        let before=lab.counts();
        let stale=pump(lab,&mut owner,13,Command::ApplyConfig {
            expected_revision:3, config:config(true,true,1.)
        },|r| { assert_eq!(r.unwrap().route(),AoRoute::Original); });
        assert_eq!(stale.runtime_revision(),4);
        assert!(matches!(stale.reply(),Reply::Error { code:ErrorCode::Conflict }));
        assert_eq!(lab.counts(),before);
        // Real foreign runtime cannot borrow a live AO owner. No native work.
        let (mut foreign,_)=RuntimeOwner::new().unwrap();
        let before=(lab.latest(),lab.counts());
        assert!(matches!(lab.submit_frame(&mut foreign),Err(gge_test_harness::owned_ao::Error::Foreign)));
        assert_eq!((lab.latest(),lab.counts()),before);
        server.stop().unwrap();
        use std::io::Write;
        writeln!(std::io::stdout().lock(),"OWNED_IPC_AO_OK rev={} submitted={} dispatches={} draws={} history=cold effects_applied=0",owner.revision(),owner.submitted_frames(),lab.counts().0,lab.counts().1).unwrap();
        Ok(())
    }).unwrap();
    // Same actual verified development bundle; explicit independent own
    // hardware/software budget owner never opens a pipe or changes the old
    // peer's preset. WARP cannot be used to fabricate adaptive changes.
    use gge_core::adaptive_budget::{Mode, Tier};
    use gge_test_harness::owned_ao::adaptive::{self, Options as BudgetOptions, Workload};
    use std::num::NonZeroU64;
    let n = |v| NonZeroU64::new(v).unwrap();
    let mut low_pixels = None;
    let mut high_pixels = None;
    for (mode, requested, actual, kernel) in [
        (Mode::Manual, Tier::Performance, Tier::Performance, [4, 2]),
        (Mode::Manual, Tier::Balanced, Tier::Balanced, [8, 2]),
        (Mode::Manual, Tier::Quality, Tier::Quality, [8, 4]),
        (Mode::Adaptive, Tier::Quality, Tier::Performance, [4, 2]),
    ] {
        let options = BudgetOptions {
            driver: Driver::Warp,
            workload: Workload::Active {
                mode,
                requested,
                target_ns: n(1_500_000),
            },
            working_set_limit: n(1_000_000),
            frames: 10,
        };
        let mut out = Vec::new();
        let receipt = adaptive::run(options, Some(temp.path()), &mut out).unwrap();
        assert_eq!(
            (
                receipt.frames,
                receipt.draws,
                receipt.dispatches,
                receipt.owner_copies
            ),
            (10, 10, 30, 10)
        );
        assert_eq!(
            (
                receipt.active_tier,
                receipt.quality_revision,
                receipt.adopted,
                receipt.refused
            ),
            (Some(actual), 0, 0, 0)
        );
        assert_eq!(receipt.working_set_bytes, adaptive::ACTIVE_BYTES);
        let depth = receipt.final_depth.as_ref().unwrap();
        for (i, pixel) in receipt.final_pixels.iter().enumerate() {
            let (factor, _) = oracle::expected_kernel(i, depth, None, kernel, 1.);
            let expected = std::array::from_fn(|k| {
                if k == 3 {
                    f64::from(COLOR[k])
                } else {
                    f64::from(COLOR[k]) - f64::from(LIGHT[k]) * (1. - factor[0])
                }
            });
            oracle::close(*pixel, expected, 3e-4);
        }
        let log = std::str::from_utf8(&out).unwrap();
        assert!(log.contains("GGE_AO_BUDGET_DONE") && !log.contains(",Proposed,"));
        if mode == Mode::Adaptive {
            // Only count actual terminal policy decisions. Pending or absent
            // samples do not become fabricated WARP holds.
            assert_eq!(
                receipt.software_holds,
                log.lines()
                    .filter(|l| l.contains(",Hold,SoftwareAdapter"))
                    .count() as u64
            );
        } else {
            match actual {
                Tier::Performance => low_pixels = Some(receipt.final_pixels),
                Tier::Balanced => assert_eq!(
                    receipt.final_pixels.as_slice(),
                    baseline_balanced.as_deref().unwrap()
                ),
                Tier::Quality => high_pixels = Some(receipt.final_pixels),
                Tier::Ultra => unreachable!(),
            }
        }
        use std::io::Write;
        std::io::stdout().lock().write_all(&out).unwrap();
    }
    assert_ne!(
        low_pixels.unwrap(),
        high_pixels.unwrap(),
        "actual distinct AO kernel response"
    );
    let mut out = Vec::new();
    let off_options = BudgetOptions {
        driver: Driver::Warp,
        workload: Workload::Off,
        working_set_limit: n(adaptive::OFF_BYTES),
        frames: 2,
    };
    let off = adaptive::run(off_options, None, &mut out).unwrap();
    assert_eq!(
        (off.frames, off.working_set_bytes, off.owner_copies),
        (2, adaptive::OFF_BYTES, 2)
    );
    assert_eq!(
        (
            off.active_tier,
            off.draws,
            off.dispatches,
            off.valid_aggregate,
            off.unresolved
        ),
        (None, 0, 0, 0, 0)
    );
    assert!(
        off.final_pixels
            .iter()
            .all(|p| p.map(f32::to_bits) == COLOR.map(f32::to_bits))
    );
    assert!(off.final_depth.is_none());
    assert!(
        !std::str::from_utf8(&out)
            .unwrap()
            .contains("GGE_AO_BUDGET_TIMING")
    );
    use std::io::Write;
    std::io::stdout().lock().write_all(&out).unwrap();
    out.clear();
    assert!(
        adaptive::run(
            BudgetOptions {
                working_set_limit: n(adaptive::OFF_BYTES - 1),
                ..off_options
            },
            None,
            &mut out
        )
        .is_err()
    );
    assert!(out.is_empty(), "cap refusal occurs before native setup");
    // Same fixed endpoint, only after standalone AO server has stopped. Reuse
    // this actual verified offline bundle, no additional shader compilation.
    combined_tests::exercise(&Options {
        warp: true,
        ipc_owned_ao: true,
        with_auto_exposure: true,
        ao_bundle: Some(temp.path().to_owned()),
        ..Default::default()
    });
    // Valid hash/stage alone is not the native geometry ABI. After stopping
    // the actual peer replace only this fixture's PS with the real reference
    // copy PS and regenerate its manifest. Reflection must refuse before any
    // native graph/consumer/endpoint admission.
    std::fs::write(
        temp.path().join(Layout::AoRuntimeLab.specs()[3].file),
        include_bytes!("../../../../../shaders/post/reference-sm5/copy_ps.dxbc"),
    )
    .unwrap();
    std::fs::write(
        temp.path().join("manifest.json"),
        gge_shader_pack::offline_manifest(temp.path(), Layout::AoRuntimeLab).unwrap(),
    )
    .unwrap();
    gge_shader_pack::verify_ao_runtime_bundle(temp.path()).unwrap();
    assert_eq!(
        with_lab(&options, |_| -> Result<(), String> {
            panic!("wrong actual PS ABI was admitted")
        })
        .unwrap_err(),
        "owned AO setup: ShaderAbi"
    );
}
fn config_with_underflow() -> ConfigDocument {
    config(true, true, 1e-100)
}
