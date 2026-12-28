//! Sequential actual G07 peer, part of the existing named native IPC parent.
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
use gge_shader_pack::{FogOwnedPack, fog, weather_light as wl};
use gge_test_harness::owned_fog::{self, Lab, Submission, W};
use std::time::{Duration, Instant};
use windows::core::s;

struct Witness {
    active: u64,
    first: [Option<Submission>; 4],
    clear: Option<[[f32; 4]; owned_fog::COUNT]>,
    midpoint: bool,
    endpoint: bool,
}
impl Witness {
    fn step(&mut self, lab: &mut Lab<'_>, owner: &mut RuntimeOwner) {
        let count = lab.counts();
        let frame = owner.submitted_frames() + 1;
        let receipt = lab.submit_frame(owner).unwrap();
        assert_eq!((receipt.frame, receipt.revision), (frame, owner.revision()));
        assert_eq!(lab.latest(), Some(receipt));
        let actual = lab.readback().unwrap();
        let pixels = owned_fog::chart();
        if let Some(work) = receipt.work {
            self.active += 1;
            let n = self.active;
            let phase = if n <= 2 {
                1.
            } else {
                (n.saturating_sub(3) as f64 / 4.).min(1.)
            };
            let t = if n <= 2 { 0. } else { phase };
            let smooth = t * t * (3. - 2. * t);
            let density = 0.0025f64 + (0.075 - 0.0025) * smooth;
            assert_eq!(work.progress(), phase);
            assert!((f64::from(work.sigma()) - density).abs() < 1e-8);
            let authored = work.frame();
            assert_eq!(authored.weather.geometry.clock_ns, frame * wl::SECOND_NS);
            assert_eq!(authored.weather.solar_ns, 12 * 3600 * wl::SECOND_NS);
            assert_eq!(
                authored.weather.target,
                Some(if n <= 2 {
                    wl::Weather::Clear
                } else {
                    wl::Weather::Fog
                })
            );
            assert_eq!(authored.settings.quality.steps(), 32);
            for (i, (actual, source)) in actual.iter().zip(pixels).enumerate() {
                let reference = fog::evaluate(work, [i as u32 % W, i as u32 / W], source).unwrap();
                for (a, b) in actual[..3].iter().zip(reference.color) {
                    assert!(a.is_finite() && (f64::from(*a) - b).abs() <= 0.0007);
                }
                assert_eq!(actual[3].to_bits(), source.original[3].to_bits());
                assert_eq!(reference.diagnostic[2], 1.);
            }
            if n == 1 {
                self.clear = Some(actual);
            }
            if n == 5 || n == 7 {
                let clear = self.clear.unwrap();
                assert!(
                    actual
                        .iter()
                        .zip(clear)
                        .any(|(a, b)| a[..3].iter().zip(b).any(|(x, y)| (*x - y).abs() > 0.001))
                );
                self.midpoint |= n == 5;
                self.endpoint |= n == 7;
            }
            assert_eq!(lab.counts(), (count.0 + 1, count.1));
        } else {
            self.active = 0;
            self.clear = None;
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
        lab: &mut Lab<'_>,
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
            panic!("bounded owned fog IPC pump")
        })
    }
    fn apply(
        &mut self,
        lab: &mut Lab<'_>,
        owner: &mut RuntimeOwner,
        id: u64,
        revision: u64,
        enabled: bool,
    ) {
        let preset = Preset::builtin(BuiltinProfile::Natural)
            .unwrap()
            .with_setting(Setting::Master, Value::Bool(enabled))
            .unwrap()
            .with_setting(Setting::Enabled(EffectId::G07), Value::Bool(true))
            .unwrap();
        let config = ConfigDocument::from_preset(&preset).unwrap();
        let response = self.pump(
            lab,
            owner,
            id,
            Command::ApplyConfig {
                expected_revision: revision - 1,
                config: config.clone(),
            },
        );
        let first = self.first[revision as usize].unwrap();
        assert_eq!(response.runtime_revision(), revision);
        assert!(
            matches!(response.reply(), Reply::AppliedConfig { frame_id, config: c } if *frame_id == first.frame && c == &config)
        );
        assert_eq!(first.work.is_some(), enabled);
        if let Some(work) = first.work {
            assert_eq!(work.frame().weather.target, Some(wl::Weather::Clear));
            assert!((f64::from(work.sigma()) - 0.0025).abs() < 1e-8);
        }
    }
}
pub(super) fn exercise() {
    // Same exact old G07 shader, compiled only in this test with the existing
    // shared strict native test compiler. Production requires verified bundle.
    let pack = FogOwnedPack {
        volume: crate::native::test_compiler::compile_native(
            include_str!("../../../../../../shaders/fog/fog_volume_cs.hlsl"),
            s!("CSFogVolume"),
            s!("cs_5_0"),
        )
        .into_boxed_slice(),
    };
    unsafe { owned_fog::with_owner(Driver::Warp, &pack, |lab| {
        let (mut owner, handle) = RuntimeOwner::new().unwrap();
        let mut witness = Witness { active: 0, first: [None; 4], clear: None, midpoint: false, endpoint: false };
        witness.step(lab, &mut owner);
        assert_eq!(lab.counts(), (0, 0));
        let server = OwnedServer::start(handle).unwrap();
        witness.apply(lab, &mut owner, 1, 1, true);
        while witness.active < 7 { witness.step(lab, &mut owner); }
        assert!(witness.midpoint && witness.endpoint);
        let caps = witness.pump(lab, &mut owner, 2, Command::GetCapabilities);
        assert!(matches!(caps.reply(), Reply::Capabilities { effects }
            if effects.len() == 11 && effects.iter().all(|e| e.availability == Availability::Unavailable && !e.applied)
            && effects.iter().any(|e| e.effect == EffectId::G07 && e.requested && e.effective)));
        witness.apply(lab, &mut owner, 3, 2, false);
        assert_eq!(witness.active, 0);
        witness.apply(lab, &mut owner, 4, 3, true);
        server.stop().unwrap();
        println!("OWNED_IPC_FOG_PEER_OK WARP actual_depth_planes=2 transition_midpoint=true transition_endpoint=true raw_off=true reactivate_clear=true revision=3 scope=owned_no_game effects_applied=false");
        Ok(())
    }) }.unwrap();
}
