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
    accepted: Vec<Submission>,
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
            accepted: Vec::new(),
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
                self.accepted.push(actual);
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
        let arena_stats = lab.arena_stats();
        assert!(arena_stats.active);
        assert_eq!((arena_stats.allocations, arena_stats.logical_bytes), (4, 2348));
        // SAFETY: this fixture's separate owned WARP DeviceSession has only
        // this one optional graph ring, no other open disjoint interval or
        // context alias mutation while the capture/owner runs.
        unsafe { lab.enable_profile(gge_ipc::diagnostics::Backend::Warp, 32) }.unwrap();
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
        verify_profile(lab, &witness);
        assert_eq!(lab.arena_stats(), arena_stats);
        let mut stdout = std::io::stdout().lock();
        writeln!(stdout,"OWNED_IPC_EXPOSURE_OK WARP submitted={} original={} cold={} warm={} refused={} revision=3 hud=absent effects_applied=false",runtime.submitted_frames(),witness.original,witness.cold,witness.warm,witness.refused).unwrap();
        stdout.flush().unwrap();
        Ok(())
    }).unwrap();
}

// One report witness on the same actual existing native peer sequence. It
// checks capture bounds and every emitted numeric lane versus actual accepted
// owner frames; no synthetic query receipts or extra endpoint.
fn verify_profile(lab: &mut Lab<'_>, witness: &Witness) {
    fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
        line.split_whitespace()
            .find_map(|value| value.strip_prefix(key).and_then(|v| v.strip_prefix('=')))
    }
    let mut report = Vec::new();
    lab.write_profile(&mut report).unwrap();
    let text = std::str::from_utf8(&report).unwrap();
    let header = text
        .lines()
        .find(|line| line.starts_with("OWNED_EXPOSURE_PROFILE "))
        .unwrap();
    let attempts = field(header, "attempts").unwrap().parse::<usize>().unwrap();
    let declared_active = field(header, "accepted_active")
        .unwrap()
        .parse::<usize>()
        .unwrap();
    assert!((1..=64).contains(&attempts));
    assert!((1..=32).contains(&declared_active));
    let aggregates: Vec<_> = text
        .lines()
        .filter(|line| line.starts_with("OWNED_EXPOSURE_AGGREGATE "))
        .collect();
    assert_eq!(aggregates.len(), attempts);
    let json: serde_json::Value = serde_json::from_str(
        text.lines()
            .find_map(|line| line.strip_prefix("OWNED_EXPOSURE_DIAGNOSTICS_JSON "))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(json["runtime"]["status"], "unavailable");
    assert_eq!(
        json["lab"]["observation"]["linked_to_runtime_session"],
        false
    );
    assert_eq!(
        json["lab"]["observation"]["is_performance_benchmark"],
        false
    );
    let rows = json["lab"]["observation"]["raw_samples"]
        .as_array()
        .unwrap();
    assert_eq!(rows.len(), attempts * 3);
    let mut accepted_active = 0;
    let mut valid = 0;
    for (i, line) in aggregates.into_iter().enumerate() {
        assert_eq!(field(line, "attempt").unwrap().parse::<usize>().unwrap(), i);
        let actual = if field(line, "accepted") == Some("true") {
            let frame = field(line, "frame").unwrap().parse::<u64>().unwrap();
            let revision = field(line, "revision").unwrap().parse::<u64>().unwrap();
            let actual = witness.accepted[usize::try_from(frame - 1).unwrap()];
            assert_eq!((actual.frame(), actual.revision()), (frame, revision));
            if actual.kind() != Kind::Original {
                accepted_active += 1;
            }
            Some(actual)
        } else {
            assert!(field(line, "frame").is_none());
            None
        };
        let numeric = field(line, "status") == Some("interval");
        let mut interval = None;
        if numeric {
            assert!(actual.is_some_and(|r| r.kind() != Kind::Original));
            let start = field(line, "start_tick").unwrap().parse::<u64>().unwrap();
            let end = field(line, "end_tick").unwrap().parse::<u64>().unwrap();
            let hz = field(line, "hz").unwrap().parse::<u64>().unwrap();
            assert!(start <= end && hz > 0);
            interval = Some((start, end, hz));
            valid += 1;
        } else {
            assert!(
                field(line, "start_tick").is_none()
                    && field(line, "end_tick").is_none()
                    && field(line, "hz").is_none()
            );
        }
        for (pass, row) in rows[i * 3..i * 3 + 3].iter().enumerate() {
            assert_eq!(row["effect"], "G01");
            assert_eq!(row["frame_index"], i.to_string());
            assert_eq!(row["pass_index"], pass);
            let outcome = &row["outcome"];
            if let Some((last, end, hz)) = interval {
                assert_eq!(outcome["status"], "interval");
                let a = outcome["start_tick"]
                    .as_str()
                    .unwrap()
                    .parse::<u64>()
                    .unwrap();
                let b = outcome["end_tick"]
                    .as_str()
                    .unwrap()
                    .parse::<u64>()
                    .unwrap();
                assert!(last <= a && a <= b && b <= end);
                assert_eq!(outcome["frequency_hz"], hz.to_string());
                assert_eq!(
                    outcome["elapsed_ns"],
                    (u128::from(b - a) * 1_000_000_000 / u128::from(hz)).to_string()
                );
                interval = Some((b, end, hz));
            } else {
                assert_ne!(outcome["status"], "interval");
                assert_ne!(outcome["status"], "pending");
                for key in ["start_tick", "end_tick", "frequency_hz", "elapsed_ns"] {
                    assert!(outcome.get(key).is_none());
                }
            }
        }
    }
    assert_eq!(accepted_active, declared_active);
    // Hosted actual WARP must witness a calibrated bracket, not a fictional
    // software FPS result. Other raw invalid/full/skipped rows remain visible.
    assert!(
        valid > 0,
        "actual owned profile had no calibrated accepted interval"
    );
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(&report).unwrap();
    stdout.flush().unwrap();
}
