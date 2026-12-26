//! One additional real native witness in the existing serialized pipe parent.
//! Uses the actual CLI's owner preparation and unchanged independent f64 oracle.
use super::*;
use gge_ipc::{
    protocol::{Availability, Command, ConfigDocument, ErrorCode, Reply, Request, Response},
    transport,
};
use gge_presets::{BuiltinProfile, EffectId, Preset};
use gge_test_harness::owned_exposure::{COUNT, Submission, source_pixels};
#[path = "../../../tests/owned_runtime_g01/oracle.rs"]
mod oracle_support;
use oracle_support::oracle;
use std::{io::Write, time::Instant};
struct Witness {
    previous: Option<f64>,
    last: Option<Submission>,
    bytes: Vec<u8>,
    cold: usize,
    warm: usize,
    original: usize,
    refused: usize,
    first_by_revision: [Option<u64>; 4],
}
impl Witness {
    fn new() -> Self {
        Self {
            previous: None,
            last: None,
            bytes: Vec::new(),
            cold: 0,
            warm: 0,
            original: 0,
            refused: 0,
            first_by_revision: [None; 4],
        }
    }
    fn step(&mut self, lab: &mut Lab<'_>, runtime: &mut RuntimeOwner) {
        let prior = (
            runtime.submitted_frames(),
            runtime.revision(),
            lab.counts(),
            lab.latest(),
        );
        match lab.submit_frame(runtime) {
            Ok(actual) => {
                assert_eq!(
                    (actual.frame(), actual.revision()),
                    (prior.0 + 1, runtime.revision())
                );
                let pixels = source_pixels(actual.frame());
                let capture = lab.readback().unwrap();
                assert_eq!(capture.receipt(), actual);
                match actual.kind() {
                    Kind::Original => {
                        let expected: Vec<u8> = pixels
                            .into_iter()
                            .flatten()
                            .flat_map(f32::to_le_bytes)
                            .collect();
                        assert_eq!(capture.bytes(), expected);
                        assert_eq!(lab.counts(), prior.2);
                        self.previous = None;
                        self.original += 1;
                    }
                    Kind::Cold | Kind::Warm => {
                        assert_eq!(
                            actual.kind(),
                            if self.previous.is_none() {
                                Kind::Cold
                            } else {
                                Kind::Warm
                            }
                        );
                        let (_, meter, code) = oracle(pixels[0][0], self.previous);
                        self.previous = Some(meter[0]);
                        assert_eq!(capture.bytes().len(), COUNT * 4);
                        for (pixel, source) in capture.bytes().as_chunks::<4>().0.iter().zip(pixels)
                        {
                            assert!(pixel[..3].iter().all(|v| v.abs_diff(code) <= 1));
                            assert_eq!(pixel[3], (source[3] * 255.).round() as u8);
                        }
                        assert_eq!(lab.counts(), (prior.2.0 + 2, prior.2.1 + 1));
                        if actual.kind() == Kind::Cold {
                            self.cold += 1
                        } else {
                            self.warm += 1;
                        }
                    }
                }
                self.first_by_revision[usize::try_from(actual.revision()).unwrap()]
                    .get_or_insert(actual.frame());
                self.last = Some(actual);
                self.bytes = capture.bytes().to_vec();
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
                let capture = lab.readback().unwrap();
                assert_eq!(capture.receipt(), self.last.unwrap());
                assert_eq!(capture.bytes(), self.bytes);
                self.refused += 1;
            }
            Err(e) => panic!("actual owned exposure failure {e:?}"),
        }
    }
    fn pump(
        &mut self,
        lab: &mut Lab<'_>,
        runtime: &mut RuntimeOwner,
        id: u64,
        command: Command,
    ) -> Response {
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
                    assert_eq!(r.request_id(), id);
                    assert_eq!(r.session(), runtime.session());
                    return r;
                }
                assert!(
                    Instant::now() < deadline && frames < 1024,
                    "bounded actual owner pump"
                );
                self.step(lab, runtime);
                frames += 1;
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    }
}
fn config(master: bool, post: bool, tone: &str) -> ConfigDocument {
    let base = Preset::builtin(BuiltinProfile::Natural).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&base.to_json().unwrap()).unwrap();
    json["master_enabled"] = serde_json::json!(master);
    json["effects"]["post"] = serde_json::json!({"enabled":post,"tone_mapping":tone});
    ConfigDocument::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
}
pub(in crate::native) fn exercise() {
    let options = Options {
        warp: true,
        ipc_owned_exposure: true,
        ..Default::default()
    };
    with_lab(&options, |lab| {
        let (mut runtime, handle) = RuntimeOwner::new().unwrap();
        let mut witness = Witness::new();
        witness.step(lab, &mut runtime);
        assert_eq!(witness.original, 1);
        let server = OwnedServer::start(handle).unwrap();
        let on = config(true, true, "auto");
        let neutral = config(true, true, "neutral");
        let off = config(false, true, "auto");

        let r = witness.pump(lab, &mut runtime, 1, Command::ApplyConfig {
            expected_revision: 0, config: on.clone(),
        });
        assert_eq!(r.runtime_revision(), 1);
        assert!(matches!(r.reply(), Reply::AppliedConfig { frame_id, config }
            if config == &on && Some(*frame_id) == witness.first_by_revision[1]));
        let caps = witness.pump(lab, &mut runtime, 2, Command::GetCapabilities);
        assert!(matches!(caps.reply(), Reply::Capabilities { effects }
            if effects.len() == 11
                && effects.iter().all(|e| e.availability == Availability::Unavailable && !e.applied)
                && effects.iter().any(|e| e.effect == EffectId::G01 && e.requested && e.effective)));
        assert_eq!(witness.cold, 1);
        assert!(witness.warm > 0);

        let r = witness.pump(lab, &mut runtime, 3, Command::ApplyConfig {
            expected_revision: 1, config: neutral,
        });
        assert_eq!(r.runtime_revision(), 1);
        assert!(matches!(r.reply(), Reply::Error { code: ErrorCode::Unavailable }));
        assert_eq!(witness.refused, 1);
        let r = witness.pump(lab, &mut runtime, 4, Command::GetConfig);
        assert!(matches!(r.reply(), Reply::Config { config } if config == &on));
        assert_eq!(r.runtime_revision(), 1);

        let r = witness.pump(lab, &mut runtime, 5, Command::ApplyConfig {
            expected_revision: 1, config: off.clone(),
        });
        assert_eq!(r.runtime_revision(), 2);
        assert!(matches!(r.reply(), Reply::AppliedConfig { frame_id, config }
            if config == &off && Some(*frame_id) == witness.first_by_revision[2]));
        assert_eq!(witness.last.unwrap().kind(), Kind::Original);
        let r = witness.pump(lab, &mut runtime, 6, Command::ApplyConfig {
            expected_revision: 2, config: on.clone(),
        });
        assert_eq!(r.runtime_revision(), 3);
        assert!(matches!(r.reply(), Reply::AppliedConfig { frame_id, config }
            if config == &on && Some(*frame_id) == witness.first_by_revision[3]));
        assert_eq!(witness.cold, 2);

        server.stop().unwrap();
        let mut stdout = std::io::stdout().lock();
        writeln!(stdout,"OWNED_IPC_EXPOSURE_OK WARP submitted={} original={} cold={} warm={} refused={} revision=3 hud=absent effects_applied=false",runtime.submitted_frames(),witness.original,witness.cold,witness.warm,witness.refused).unwrap();
        stdout.flush().unwrap();
        Ok(())
    }).unwrap();
}
