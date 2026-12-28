//! One additional real native witness in the existing serialized pipe parent.
//! Uses the actual CLI's owner preparation and unchanged independent f64 oracle.
use super::*;
use gge_ipc::{
    diagnostics::RawGpuOutcome,
    protocol::{
        Availability, Command, ConfigDocument, ErrorCode, OwnedGpuBackend, OwnedGpuObservation,
        OwnedGpuRoute, OwnedGpuSnapshot, Reply, Request, Response,
    },
    transport,
};
use gge_presets::{BuiltinProfile, EffectId, Preset};
use gge_test_harness::owned_exposure::{
    COUNT, LiveGpuFreshness, LiveGpuState, Submission, source_pixels,
};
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
    gpu_read: Option<(u64, OwnedGpuSnapshot)>,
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
            gpu_read: None,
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
        assert_eq!(lab.gpu_metrics_snapshot().state, LiveGpuState::Disabled);
        // SAFETY: this fixture's separate owned WARP DeviceSession has only
        // this one optional graph ring, no other open disjoint interval or
        // context alias mutation while the capture/owner runs.
        unsafe { lab.enable_profile(gge_ipc::diagnostics::Backend::Warp, 32) }.unwrap();
        let (mut runtime, handle) = RuntimeOwner::new().unwrap();
        let mut witness = Witness::new();
        witness.step(lab, &mut runtime);
        assert_eq!(witness.original, 1);
        let initial_gpu = lab.gpu_metrics_snapshot();
        assert_eq!(initial_gpu.state, LiveGpuState::WaitingForAuto);
        assert!(initial_gpu.latest_calibrated.is_none());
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

        // A separate known-session read is served on the next actual owner
        // frame, from the exact previous accepted post-settle snapshot.
        let gpu = witness.pump(lab, &mut runtime, 7, Command::GetOwnedExposureGpuMetricsV1);
        assert_eq!(gpu.runtime_revision(), 1);
        let Reply::OwnedExposureGpuMetricsV1 {
            read_frame,
            observation: OwnedGpuObservation::Settled { snapshot },
        } = gpu.reply()
        else {
            panic!("missing prior settled owned GPU observation");
        };
        assert_eq!(snapshot.frame_id.checked_add(1), Some(*read_frame));
        assert_eq!(snapshot.revision, gpu.runtime_revision());
        assert_eq!(snapshot.backend, Some(OwnedGpuBackend::Warp));
        let read = witness.accepted[usize::try_from(*read_frame - 1).unwrap()];
        let prior = witness.accepted[usize::try_from(snapshot.frame_id - 1).unwrap()];
        let route = |kind| match kind {
            Kind::Original => OwnedGpuRoute::Original,
            Kind::Cold => OwnedGpuRoute::Cold,
            Kind::Warm => OwnedGpuRoute::Warm,
        };
        assert_eq!((read.frame(), read.revision()), (*read_frame, snapshot.revision));
        assert_eq!(
            (prior.frame(), prior.revision(), route(prior.kind())),
            (snapshot.frame_id, snapshot.revision, snapshot.route)
        );
        if let Some(sample) = snapshot.latest_calibrated {
            let accepted = witness.accepted[usize::try_from(sample.frame_id - 1).unwrap()];
            assert_eq!(
                (accepted.frame(), accepted.revision(), route(accepted.kind())),
                (sample.frame_id, sample.revision, sample.route)
            );
        }
        witness.gpu_read = Some((*read_frame, *snapshot));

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
    post_peer();
}

// One report witness on the same actual existing native peer sequence. It
// checks capture bounds and every emitted numeric lane versus actual accepted
// owner frames; no synthetic query receipts or extra endpoint.
fn verify_profile(lab: &mut Lab<'_>, witness: &Witness) {
    fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
        line.split_whitespace()
            .find_map(|value| value.strip_prefix(key).and_then(|v| v.strip_prefix('=')))
    }
    // Read without draining or polling. A pending live result is legitimate;
    // any number actually shown must match the later exact native report.
    let live = lab.gpu_metrics_snapshot();
    assert_eq!(live.backend, Some(gge_ipc::diagnostics::Backend::Warp));
    assert!(live.latest_attempt.is_some());
    // An interval already copied from the settled ledger must appear in
    // the projection. Do not require a query that is still pending here
    // to have resolved before the existing teardown report drains it.
    if let Some(attempt) = live.latest_attempt
        && let RawGpuOutcome::Interval {
            start_tick,
            end_tick,
            frequency_hz,
        } = attempt.outcome
    {
        let reading = live
            .latest_calibrated
            .expect("settled calibrated latest attempt must be projected");
        assert_eq!(Some(reading.receipt()), attempt.accepted);
        assert_eq!(
            (
                reading.sample().start_tick,
                reading.sample().end_tick,
                reading.sample().frequency_hz
            ),
            (start_tick, end_tick, frequency_hz)
        );
    }
    if let Some(reading) = live.latest_calibrated {
        // Independent expected currentness from the actual accepted owner
        // witness, not from the display label or later drained query report.
        let current = witness.last.unwrap();
        let receipt = reading.receipt();
        assert!(receipt.frame() <= current.frame());
        assert_ne!(receipt.kind(), Kind::Original);
        let expected = if matches!(live.state, LiveGpuState::Retired(_)) {
            LiveGpuFreshness::Historical
        } else if receipt == current {
            LiveGpuFreshness::ExactAcceptedFrame
        } else if receipt.revision() == current.revision() && receipt.kind() == current.kind() {
            LiveGpuFreshness::EarlierSameRevisionAndRoute
        } else {
            LiveGpuFreshness::Historical
        };
        assert_eq!(reading.freshness(), expected);
    }
    let mut local = Vec::new();
    live.write_local(&mut local).unwrap();
    let local = std::str::from_utf8(&local).unwrap();
    assert!(
        local.starts_with("OWNED_EXPOSURE_LIVE_GPU scope=owned_exposure_graph_only_no_present")
    );
    assert_eq!(
        local.contains("sample_elapsed_ns="),
        live.latest_calibrated.is_some()
    );
    let mut live_interval_seen = live.latest_calibrated.is_none();
    let mut live_attempt_seen = live.latest_attempt.is_none();
    let (read_frame, wire_snapshot) = witness.gpu_read.expect("actual optional pipe read");
    let mut wire_interval_seen = wire_snapshot.latest_calibrated.is_none();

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
        if let Some(attempt) = live.latest_attempt
            && attempt.ordinal == i
        {
            assert_eq!(attempt.accepted, actual);
            assert_eq!(
                attempt.intended_frame,
                field(line, "intended_frame")
                    .unwrap()
                    .parse::<u64>()
                    .unwrap()
            );
            live_attempt_seen = true;
        }
        let numeric = field(line, "status") == Some("interval");
        let mut interval = None;
        if numeric {
            assert!(actual.is_some_and(|r| r.kind() != Kind::Original));
            let start = field(line, "start_tick").unwrap().parse::<u64>().unwrap();
            let end = field(line, "end_tick").unwrap().parse::<u64>().unwrap();
            let hz = field(line, "hz").unwrap().parse::<u64>().unwrap();
            assert!(start <= end && hz > 0);
            if let Some(live_sample) = live.latest_calibrated
                && actual == Some(live_sample.receipt())
            {
                let sample = live_sample.sample();
                assert_eq!(
                    (
                        sample.frame,
                        sample.start_tick,
                        sample.end_tick,
                        sample.frequency_hz
                    ),
                    (live_sample.receipt().frame(), start, end, hz)
                );
                assert_eq!(
                    live_sample.elapsed_ns(),
                    u128::from(end - start) * 1_000_000_000 / u128::from(hz)
                );
                live_interval_seen = true;
            }
            if let Some(sample) = wire_snapshot.latest_calibrated
                && actual.is_some_and(|r| r.frame() == sample.frame_id)
            {
                assert_eq!(
                    (sample.start_tick, sample.end_tick, sample.frequency_hz),
                    (start, end, hz)
                );
                assert_eq!(
                    sample.elapsed_ns(),
                    Some(u128::from(end - start) * 1_000_000_000 / u128::from(hz))
                );
                wire_interval_seen = true;
            }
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
    assert!(live_attempt_seen && live_interval_seen && wire_interval_seen);
    assert_eq!(accepted_active, declared_active);
    // Hosted actual WARP must witness a calibrated bracket, not a fictional
    // software FPS result. Other raw invalid/full/skipped rows remain visible.
    assert!(
        valid > 0,
        "actual owned profile had no calibrated accepted interval"
    );
    let mut stdout = std::io::stdout().lock();
    // Exactly the local bytes captured before teardown, after positive
    // samples (if any) have been checked against the actual owner report.
    let live_status = if live.latest_calibrated.is_some() {
        "calibrated"
    } else {
        "unavailable"
    };
    writeln!(
        stdout,
        "OWNED_EXPOSURE_LIVE_GPU_WITNESS sample_phase=pre_teardown status={live_status}"
    )
    .unwrap();
    stdout.write_all(local.as_bytes()).unwrap();
    let wire_status = if wire_snapshot.latest_calibrated.is_some() {
        "calibrated"
    } else {
        "unavailable"
    };
    write!(
        stdout,
        "OWNED_EXPOSURE_GPU_IPC_WITNESS scope=owned_exposure_graph_only_no_present backend=warp read_frame={read_frame} snapshot_frame={} revision={} sample_status={wire_status}",
        wire_snapshot.frame_id,
        wire_snapshot.revision,
    )
    .unwrap();
    if let Some(sample) = wire_snapshot.latest_calibrated {
        write!(
            stdout,
            " sample_frame={} sample_revision={} sample_route={:?} sample_freshness={:?} sample_start_tick={} sample_end_tick={} sample_hz={} sample_elapsed_ns={}",
            sample.frame_id,
            sample.revision,
            sample.route,
            sample.freshness,
            sample.start_tick,
            sample.end_tick,
            sample.frequency_hz,
            sample.elapsed_ns().unwrap()
        )
        .unwrap();
    }
    writeln!(stdout).unwrap();
    stdout.write_all(&report).unwrap();
    stdout.flush().unwrap();
}

// Sequential explicit second owner after the original Auto-only peer and
// its server/device/profile have all been dropped. Same native parent test.
fn post_peer() {
    use gge_test_harness::owned_exposure::post::{PostKind, PostLab, PostSetup, PostSubmission};
    struct PostWitness {
        prior_meter: Option<f64>,
        first: [Option<PostSubmission>; 5],
        neutral_distinct: bool,
    }
    impl PostWitness {
        fn step(&mut self, lab: &mut PostLab<'_>, owner: &mut RuntimeOwner) {
            let frame = owner.submitted_frames() + 1;
            let prior = lab.counts();
            let receipt = lab.submit_frame(owner).unwrap();
            assert_eq!((receipt.frame, receipt.revision), (frame, owner.revision()));
            assert_eq!(lab.latest(), Some(receipt));
            let pixels = source_pixels(frame);
            let captured = lab.readback().unwrap();
            assert_eq!(captured.receipt, receipt);
            let after = lab.counts();
            match receipt.kind {
                PostKind::Original => {
                    let raw: Vec<u8> = pixels
                        .into_iter()
                        .flatten()
                        .flat_map(f32::to_le_bytes)
                        .collect();
                    assert_eq!(captured.bytes, raw);
                    self.prior_meter = None;
                    assert_eq!(after, prior);
                }
                PostKind::Neutral => {
                    assert_eq!(captured.bytes.len(), COUNT * 4);
                    for (actual, source) in captured.bytes.as_chunks::<4>().0.iter().zip(pixels) {
                        let expected = crate::native::preview::reference_code(source).unwrap();
                        assert!(
                            actual[..3]
                                .iter()
                                .zip(expected)
                                .all(|(a, b)| a.abs_diff(b) <= 1)
                        );
                        assert_eq!(actual[3], expected[3]);
                    }
                    // Compare independently with the existing Auto cold oracle;
                    // a real neutral frame is not a relabelled Auto result.
                    let neutral = crate::native::preview::reference_code(pixels[0]).unwrap()[0];
                    let (_, _, automatic) = oracle(pixels[0][0], None);
                    if neutral.abs_diff(automatic) > 2 {
                        assert!(captured.bytes[0].abs_diff(automatic) > 1);
                        self.neutral_distinct = true;
                    }
                    self.prior_meter = None;
                    assert_eq!(
                        (after.auto_dispatches, after.auto_draws, after.neutral_draws),
                        (
                            prior.auto_dispatches,
                            prior.auto_draws,
                            prior.neutral_draws + 1
                        )
                    );
                }
                PostKind::AutoCold | PostKind::AutoWarm => {
                    assert_eq!(
                        receipt.kind,
                        if self.prior_meter.is_none() {
                            PostKind::AutoCold
                        } else {
                            PostKind::AutoWarm
                        }
                    );
                    let (_, meter, code) = oracle(pixels[0][0], self.prior_meter);
                    self.prior_meter = Some(meter[0]);
                    assert_eq!(captured.bytes.len(), COUNT * 4);
                    for (actual, source) in captured.bytes.as_chunks::<4>().0.iter().zip(pixels) {
                        assert!(actual[..3].iter().all(|v| v.abs_diff(code) <= 1));
                        assert_eq!(actual[3], (source[3] * 255.).round() as u8);
                    }
                    assert_eq!(
                        (after.auto_dispatches, after.auto_draws, after.neutral_draws),
                        (
                            prior.auto_dispatches + 2,
                            prior.auto_draws + 1,
                            prior.neutral_draws
                        )
                    );
                }
            }
            self.first[usize::try_from(receipt.revision).unwrap()].get_or_insert(receipt);
        }
        fn pump(
            &mut self,
            lab: &mut PostLab<'_>,
            owner: &mut RuntimeOwner,
            id: u64,
            command: Command,
        ) -> Response {
            let request = Request::new(id, Some(owner.session()), command).unwrap();
            std::thread::scope(|scope| {
                let (send, recv) = std::sync::mpsc::sync_channel(1);
                scope.spawn(move || {
                    let _ = send.send(transport::request(&request));
                });
                let deadline = Instant::now() + Duration::from_secs(8);
                for _ in 0..1024 {
                    if let Ok(response) = recv.try_recv() {
                        let response = response.unwrap();
                        assert_eq!(
                            (response.request_id(), response.session()),
                            (id, owner.session())
                        );
                        return response;
                    }
                    assert!(Instant::now() < deadline, "bounded owned post pump");
                    self.step(lab, owner);
                    std::thread::sleep(Duration::from_millis(1));
                }
                panic!("bounded owned post pump");
            })
        }
    }

    let mut device = DeviceSession::<()>::new().unwrap();
    let ticket = device
        .start_with(Driver::Warp, |_, _| Ok::<(), String>(()))
        .unwrap();
    device.with_current(ticket, |_, d, c| {
        let dxgi = d.cast::<IDXGIDevice>().unwrap();
        let adapter: IDXGIAdapter1 = unsafe { dxgi.GetAdapter() }.unwrap().cast().unwrap();
        assert_ne!(unsafe { adapter.GetDesc1() }.unwrap().Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32, 0);
        let mut setup = unsafe { PostSetup::new(d, ticket.generation()) }.unwrap();
        let mut lab = unsafe { setup.attach(c) }.unwrap();
        let (mut owner, handle) = RuntimeOwner::new().unwrap();
        let mut witness = PostWitness { prior_meter: None, first: [None; 5], neutral_distinct: false };
        witness.step(&mut lab, &mut owner);
        assert_eq!(lab.latest().unwrap().kind, PostKind::Original);
        let server = OwnedServer::start(handle).unwrap();
        for (index, (candidate, kind)) in [
            (config(true, true, "auto"), PostKind::AutoCold),
            (config(true, true, "neutral"), PostKind::Neutral),
            (config(true, true, "auto"), PostKind::AutoCold),
            (config(false, true, "neutral"), PostKind::Original),
        ].into_iter().enumerate() {
            let revision = index as u64 + 1;
            let response = witness.pump(&mut lab, &mut owner, revision, Command::ApplyConfig {
                expected_revision: revision - 1, config: candidate.clone(),
            });
            assert_eq!(response.runtime_revision(), revision);
            let first = witness.first[index + 1].unwrap();
            assert!(matches!(response.reply(), Reply::AppliedConfig { frame_id, config }
                if *frame_id == first.frame && config == &candidate));
            assert_eq!(first.kind, kind);
            if kind == PostKind::AutoCold {
                witness.step(&mut lab, &mut owner);
                assert_eq!(lab.latest().unwrap().kind, PostKind::AutoWarm);
            } else if kind == PostKind::Neutral {
                // Three successive chart values guarantee a non-vacuous
                // distinction even if the ACK lands on the middle gray.
                for _ in 0..2 {
                    witness.step(&mut lab, &mut owner);
                    assert_eq!(lab.latest().unwrap().kind, PostKind::Neutral);
                }
                assert!(witness.neutral_distinct);
            }
        }
        let caps = witness.pump(&mut lab, &mut owner, 5, Command::GetCapabilities);
        assert!(matches!(caps.reply(), Reply::Capabilities { effects }
            if effects.len() == 11 && effects.iter().all(|e| e.availability == Availability::Unavailable && !e.applied)));
        server.stop().unwrap();
        println!("OWNED_IPC_POST_PEER_OK WARP original=raw neutral=actual_sdr1 auto=actual2dispatch1draw resume=cold_then_warm revision=4 hud=absent effects_applied=false");
    }).unwrap();
    device.shutdown();
}
