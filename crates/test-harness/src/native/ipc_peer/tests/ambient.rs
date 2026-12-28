//! Independent actual G04 peer and f64 pixels, in the existing IPC parent.
use gge_gfx_d3d11::device_session::Driver;
use gge_ipc::{
    protocol::{Availability, Command, ConfigDocument, Reply, Request, Response},
    runtime::RuntimeOwner,
    transport::{self, OwnedServer},
};
use gge_presets::{
    BuiltinProfile, EffectId, Preset,
    parameter_edit::{Setting, Value},
};
use gge_shader_pack::{Layout, offline_manifest};
use gge_test_harness::owned_fog::ambient::{self, AmbientLab, AmbientSubmission, Selection};
use std::time::{Duration, Instant};
use windows::core::s;

struct Witness {
    first: [Option<AmbientSubmission>; 4],
}
impl Witness {
    fn step(&mut self, lab: &mut AmbientLab<'_>, owner: &mut RuntimeOwner) {
        let count = lab.counts();
        let frame = owner.submitted_frames() + 1;
        let receipt = lab.submit_frame(owner).unwrap();
        assert_eq!((receipt.frame, receipt.revision), (frame, owner.revision()));
        assert_eq!(lab.latest(), Some(receipt));
        let actual = lab.readback().unwrap();
        let pixels = ambient::authored_chart();
        if receipt.selection == Selection::Ambient {
            let mut gain = false;
            let mut loss = false;
            let mut cancellation = false;
            // Independent analytic f64 Lambert/cosine integral with the fixed
            // authored upper/lower incident radiance and 0.75 strength.
            for (i, (actual, source)) in actual.iter().zip(pixels).enumerate() {
                let upper = 0.5 * (1. + f64::from(source.normal[1]));
                let lower = 1. - upper;
                for (lane, a) in actual[..3].iter().enumerate() {
                    let target = f64::from(source.albedo[lane])
                        * (upper * f64::from(source.visibility[0]) * [1., 0.5, 0.25][lane]
                            + lower * f64::from(source.visibility[1]) * [0.25, 0.5, 1.][lane]);
                    let base = f64::from(source.original[lane]);
                    let expected =
                        (base + 0.75 * (target - f64::from(source.prior[lane]))).clamp(0., 64.);
                    assert!(a.is_finite() && (f64::from(*a) - expected).abs() <= 2e-6);
                    gain |= *a > source.original[lane] + 0.001;
                    loss |= *a < source.original[lane] - 0.001;
                }
                assert_eq!(actual[3].to_bits(), source.original[3].to_bits());
                if i == ambient::CANCELLATION {
                    assert_eq!(actual.map(f32::to_bits), source.original.map(f32::to_bits));
                    cancellation = true;
                }
            }
            assert!(gain && loss && cancellation);
            assert_eq!(lab.counts(), (count.0 + 1, count.1));
        } else {
            assert_eq!(
                actual.map(|p| p.map(f32::to_bits)),
                pixels.map(|p| p.original.map(f32::to_bits))
            );
            assert_eq!(lab.counts(), count);
        }
        self.first[usize::try_from(receipt.revision).unwrap()].get_or_insert(receipt);
    }
    fn pump(
        &mut self,
        lab: &mut AmbientLab<'_>,
        owner: &mut RuntimeOwner,
        id: u64,
        command: Command,
    ) -> Response {
        let request = Request::new(id, Some(owner.session()), command).unwrap();
        std::thread::scope(|scope| {
            let (send, receive) = std::sync::mpsc::sync_channel(1);
            scope.spawn(move || {
                let _ = send.send(transport::request(&request));
            });
            let deadline = Instant::now() + Duration::from_secs(8);
            for _ in 0..1024 {
                if let Ok(response) = receive.try_recv() {
                    let response = response.unwrap();
                    assert_eq!(
                        (response.request_id(), response.session()),
                        (id, owner.session())
                    );
                    return response;
                }
                assert!(Instant::now() < deadline);
                self.step(lab, owner);
                std::thread::sleep(Duration::from_millis(1));
            }
            panic!("bounded owned hemisphere IPC pump")
        })
    }
}
pub(super) fn exercise() {
    // No production compiler or raw shader constructor. Compile the exact
    // old reviewed shader only here, then exercise the actual verified bundle
    // reader using the existing canonical manifest codec in a private tempdir.
    const SHADER: &str = include_str!("../../../../../../shaders/gi/hemisphere_ambient_cs.hlsl");
    const COMMON: &str = include_str!("../../../../../../shaders/gi/diffuse_common.hlsli");
    let include = "#include \"diffuse_common.hlsli\"";
    assert_eq!(SHADER.matches(include).count(), 1);
    let source = SHADER.replacen(include, COMMON, 1);
    assert!(!source.contains("#include"));
    let bytes = crate::native::test_compiler::compile_native(
        &source,
        s!("CSHemisphereAmbient"),
        s!("cs_5_0"),
    );
    let directory = tempfile::tempdir().unwrap();
    let layout = Layout::HemisphereAmbientOwnedLab;
    std::fs::write(directory.path().join(layout.specs()[0].file), bytes).unwrap();
    let manifest = offline_manifest(directory.path(), layout).unwrap();
    std::fs::write(directory.path().join("manifest.json"), manifest).unwrap();
    // SAFETY: actual exact reviewed literal shader compiled above with the
    // existing strict FXC helper and canonical verified test manifest. This
    // private WARP owner stops its endpoint before returning.
    unsafe { ambient::with_bundle(Driver::Warp, directory.path(), |lab| {
        let (mut owner, handle) = RuntimeOwner::new().unwrap();
        let mut witness = Witness { first: [None; 4] };
        witness.step(lab, &mut owner);
        assert_eq!(lab.counts(), (0, 0));
        let server = OwnedServer::start(handle).unwrap();
        for (i, (master, hemi, ssgi, expected)) in [
            (true, true, false, Selection::Ambient),
            (true, false, true, Selection::Original),
            (false, true, false, Selection::Original),
        ].into_iter().enumerate() {
            let revision = i as u64 + 1;
            let preset = Preset::builtin(BuiltinProfile::Natural).unwrap()
                .with_setting(Setting::Master, Value::Bool(master)).unwrap()
                .with_setting(Setting::Enabled(EffectId::G04), Value::Bool(hemi)).unwrap()
                .with_setting(Setting::Enabled(EffectId::G03), Value::Bool(ssgi)).unwrap();
            let config = ConfigDocument::from_preset(&preset).unwrap();
            let response = witness.pump(lab, &mut owner, revision * 2 - 1, Command::ApplyConfig {
                expected_revision: revision - 1, config: config.clone(),
            });
            let first = witness.first[i + 1].unwrap();
            assert_eq!(response.runtime_revision(), revision);
            assert!(matches!(response.reply(), Reply::AppliedConfig { frame_id, config: c } if *frame_id == first.frame && c == &config));
            assert_eq!(first.selection, expected);
            if expected == Selection::Ambient {
                let caps = witness.pump(lab, &mut owner, revision * 2, Command::GetCapabilities);
                assert!(matches!(caps.reply(), Reply::Capabilities { effects }
                    if effects.len() == 11 && effects.iter().all(|e| e.availability == Availability::Unavailable && !e.applied)
                    && effects.iter().any(|e| e.effect == EffectId::G04 && e.requested && e.effective)));
            }
        }
        server.stop().unwrap();
        println!("OWNED_IPC_HEMISPHERE_OK WARP actual_owned_additive_component=true gain_loss_cancellation=true raw_off=true ssgi_only_original=true revision=3 scope=owned_no_game effects_applied=false");
        Ok(())
    }) }.unwrap();
}
