#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual checked native G01 profiled graph -> separate explicit owner consumer
//! receipt -> common raw timing and adaptive/diagnostic projection. Not IPC or
//! game effect authority. No nested independent native query rings.
#[allow(
    dead_code,
    reason = "Shared actual G01 native fixture; this independent test uses the profiled standalone owner path"
)]
#[path = "owned_runtime_g01/native.rs"]
mod native;
use gge_core::{
    adaptive_budget::{
        Adapter, Controller, Decision, GpuEvidence, Hold, MemoryEvidence, Mode, Settings, StateKey,
        Tier, Timing, Unavailable,
    },
    execution_plan::GraphEpoch,
};
use gge_gfx_d3d11::{
    device_session::{DeviceSession, Driver},
    graph_executor::{GraphProfiler, ProfileSubmission},
};
use gge_ipc::diagnostics::{
    AdapterClass, AdapterInfo, Backend, FeatureLevel, LabReport, QueryUnavailable, RawGpuOutcome,
    RawGpuSample, RuntimeReport, RuntimeUnavailable, SkipReason, export_json,
};
use gge_presets::{BuiltinProfile, EffectId, Preset, ToneMapping};
use gge_profiler::{
    Sample,
    frame_query::{
        Aggregate, FrameOwner, FrameReceipt, FrameStatus, PassKey, PassTiming,
        d3d11::{Admission, FramePoll},
    },
};
use native::{Error, Lab, NativeObservation, Oracle, Route, Setup, State, SubmitMode};
use std::{
    collections::VecDeque,
    io::Write,
    num::NonZeroU64,
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::{
        Direct3D::{D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1},
        Direct3D11::ID3D11Device,
        Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice},
    },
    core::Interface,
};
const LANES: usize = 4;
const SLOTS: usize = 2;
const MAX_ATTEMPTS: usize = 8;
fn n(v: u64) -> NonZeroU64 {
    NonZeroU64::new(v).unwrap()
}
fn key(ordinal: u8) -> PassKey {
    PassKey::new(1, ordinal).unwrap()
}
fn config(master: bool) -> Preset {
    let source = Preset::builtin(BuiltinProfile::Natural)
        .unwrap()
        .migrate_v2();
    let mut json: serde_json::Value = serde_json::from_slice(&source.to_json().unwrap()).unwrap();
    json["master_enabled"] = serde_json::json!(master);
    json["effects"]["post"]["enabled"] = serde_json::json!(true);
    json["effects"]["post"]["tone_mapping"] = serde_json::json!(ToneMapping::Auto);
    Preset::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
}
fn adapter(device: &ID3D11Device) -> AdapterInfo {
    let a: IDXGIAdapter1 = unsafe { device.cast::<IDXGIDevice>().unwrap().GetAdapter() }
        .unwrap()
        .cast()
        .unwrap();
    assert_ne!(
        unsafe { a.GetDesc1().unwrap() }.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32,
        0
    );
    let feature = match unsafe { device.GetFeatureLevel() } {
        D3D_FEATURE_LEVEL_11_0 => FeatureLevel::L11_0,
        D3D_FEATURE_LEVEL_11_1 => FeatureLevel::L11_1,
        other => panic!("actual native feature {other:?}"),
    };
    AdapterInfo::new(Backend::Warp, true, feature, AdapterClass::NotReported).unwrap()
}
fn settings() -> Settings {
    Settings {
        enabled: true,
        mode: Mode::Adaptive,
        requested_tier: Tier::Ultra,
        target_gpu_ns: n(1_000_000),
        max_owned_logical_bytes: n(8 * 1024 * 1024),
    }
}
/// This is the independent local *owned consumer* acknowledgement, not a
/// synthetic RuntimeOwner session/revision, Present or physical completion.
/// The test owner constructs it only after the actual sealed native consumer
/// result and exact device/epoch/work assertions. Timing receipt alone cannot.
#[derive(Clone, Copy, Debug)]
struct Ack {
    native: NativeObservation,
    state: StateKey,
    logical_bytes: u64,
}
#[derive(Clone, Copy, Debug)]
struct Attempt {
    timing: ProfileSubmission,
    ack: Option<Ack>,
}
struct Owner {
    epoch: GraphEpoch,
    frame: u64,
    revision: u64,
    preset: Option<Preset>,
    poisoned: bool,
}
impl Owner {
    fn new(epoch: GraphEpoch) -> Self {
        Self {
            epoch,
            frame: 0,
            revision: 0,
            preset: None,
            poisoned: false,
        }
    }
    fn submit<'a>(
        &mut self,
        lab: &mut Lab<'a>,
        oracle: &mut Oracle,
        old: &State,
        profiler: &mut GraphProfiler<'a>,
        preset: &Preset,
        mode: SubmitMode,
    ) -> Attempt {
        assert!(!self.poisoned);
        let frame = self.frame.checked_add(1).unwrap();
        let next_revision =
            self.revision + u64::from(self.preset.as_ref().is_some_and(|p| p != preset));
        let before = lab.counts();
        let mut timing = None;
        let result = lab.submit_profiled(frame, preset, mode, profiler, &mut timing);
        old.exact(&lab.state());
        let ack = match result {
            Ok(native) => {
                assert_eq!(
                    (native.epoch(), native.frame(), native.master()),
                    (self.epoch, frame, preset.master_requested())
                );
                assert_eq!(
                    native.work(),
                    if native.route() == Route::Off {
                        (0, 0)
                    } else {
                        (2, 2)
                    }
                );
                oracle.verify_native(lab, native);
                // The exact config revision belongs to this local test owner
                // and is committed only after the separate actual consumer.
                self.frame = frame;
                self.revision = next_revision;
                self.preset = Some(preset.clone());
                let state = StateKey {
                    device_epoch: n(self.epoch.device_generation),
                    graph_generation: n(self.epoch.resource_generation),
                    config_revision: self.revision,
                    quality_revision: 0,
                    adapter: Adapter::Warp,
                    active_tier: Tier::Quality,
                };
                Some(Ack {
                    native,
                    state,
                    logical_bytes: lab.arena_logical_bytes(),
                })
            }
            Err(e) => {
                assert_eq!(mode, SubmitMode::FailBeforeBoundaryIfAuto);
                assert_eq!(e, Error::InjectedBeforeBoundary);
                assert_eq!(lab.counts(), (before.0 + 2, before.1 + 2));
                assert!(lab.poisoned());
                let after = lab.native_snapshot();
                assert_eq!(after.consumer_hdr, oracle.snapshot.consumer_hdr);
                assert_eq!(after.consumer_sdr, oracle.snapshot.consumer_sdr);
                self.poisoned = true;
                None
            }
        };
        let timing = timing.expect("actual native graph profile attempt");
        assert_eq!(
            (timing.owner(), timing.frame()),
            (profiler.owner(), n(frame))
        );
        if let Some(ack) = ack {
            assert_eq!(
                timing.status(),
                if ack.native.route() == Route::Off {
                    FrameStatus::NoDispatch
                } else {
                    FrameStatus::Complete
                }
            );
        } else {
            assert_eq!(
                timing.status(),
                FrameStatus::Complete,
                "actual graph completed before explicit consumer failure"
            );
        }
        Attempt { timing, ack }
    }
}
/// Fixed-capacity FIFO in submission order, including immediate OFF/full rows.
/// Never poll a later timing over the oldest; never observe immediate full
/// timing ahead of pending earlier owner evidence. No unacknowledged numeric.
struct Evidence {
    owner: FrameOwner,
    queued: VecDeque<Attempt>,
    rows: Vec<RawGpuSample>,
    last: u64,
    adapted: Vec<u64>,
    aggregate_ns: Vec<u128>,
    unacknowledged: usize,
}
impl Evidence {
    fn new(profiler: &GraphProfiler<'_>) -> Self {
        assert!(profiler.plan().keys().eq((0..LANES as u8).map(key)));
        Self {
            owner: profiler.owner(),
            queued: VecDeque::with_capacity(MAX_ATTEMPTS),
            rows: Vec::with_capacity(MAX_ATTEMPTS * LANES),
            last: 0,
            adapted: Vec::with_capacity(MAX_ATTEMPTS),
            aggregate_ns: Vec::with_capacity(MAX_ATTEMPTS),
            unacknowledged: 0,
        }
    }
    fn push(&mut self, attempt: Attempt) {
        assert_eq!(attempt.timing.owner(), self.owner);
        assert_eq!(attempt.timing.frame().get(), self.last + 1);
        assert!(self.queued.len() < MAX_ATTEMPTS && self.last < MAX_ATTEMPTS as u64);
        assert!(
            attempt
                .ack
                .is_none_or(|a| a.native.frame() == attempt.timing.frame().get())
        );
        self.last = attempt.timing.frame().get();
        self.queued.push_back(attempt);
    }
    fn append(&mut self, frame: u64, outcomes: [RawGpuOutcome; LANES]) {
        assert!(self.rows.len() + LANES <= MAX_ATTEMPTS * LANES);
        for (i, outcome) in outcomes.into_iter().enumerate() {
            self.rows.push(RawGpuSample {
                effect: EffectId::G01,
                frame_index: frame,
                pass_index: i as u8,
                outcome,
            });
        }
    }
    fn project(
        &mut self,
        attempt: Attempt,
        receipt: Option<FrameReceipt>,
        policy: &mut Controller,
    ) {
        let frame = attempt.timing.frame();
        let (gpu, rows) = match attempt.timing.admission() {
            Admission::NoDispatch => {
                assert!(receipt.is_none());
                assert_eq!(attempt.ack.unwrap().native.route(), Route::Off);
                (
                    GpuEvidence::Unavailable(Unavailable::NoDispatch),
                    [RawGpuOutcome::Skipped {
                        reason: SkipReason::EffectDisabled,
                    }; LANES],
                )
            }
            Admission::Full => {
                assert!(receipt.is_none());
                assert_eq!(attempt.ack.unwrap().native.work(), (2, 2));
                (
                    GpuEvidence::Unavailable(Unavailable::RingFull),
                    [RawGpuOutcome::Skipped {
                        reason: SkipReason::RingFull,
                    }; LANES],
                )
            }
            Admission::Recorded => {
                let receipt = receipt.expect("actual oldest native result");
                assert_eq!((receipt.owner(), receipt.frame()), (self.owner, frame));
                // For this mandatory WARP fixture require actual calibrated
                // complete native intervals; absence is failure, never invented
                // sample. Independently validate the raw integer relationships.
                let Aggregate::Interval(aggregate) = receipt.aggregate() else {
                    panic!(
                        "actual common aggregate unavailable {:?}",
                        receipt.aggregate()
                    );
                };
                assert_eq!(aggregate.frame, frame.get());
                let total = calibrate(aggregate);
                assert!(total > 0);
                let mut outcomes = [RawGpuOutcome::Pending; LANES];
                let mut previous = aggregate.start_tick;
                assert_eq!(receipt.passes().len(), LANES);
                for (i, pass) in receipt.passes().enumerate() {
                    assert_eq!(pass.key, key(i as u8));
                    let PassTiming::Interval(s) = pass.timing else {
                        panic!("actual marker {:?}", pass.timing);
                    };
                    assert_eq!(
                        (s.frame, s.frequency_hz),
                        (aggregate.frame, aggregate.frequency_hz)
                    );
                    assert!(s.start_tick >= previous && s.end_tick <= aggregate.end_tick);
                    previous = s.end_tick;
                    assert!(calibrate(s) <= total);
                    outcomes[i] = raw(s);
                }
                if attempt.ack.is_none() {
                    // A real calibrated timing exists, but the owner never
                    // accepted its consumer boundary. Drop every numeric value
                    // from outward diagnostic/policy evidence.
                    self.unacknowledged += 1;
                    (
                        GpuEvidence::Unavailable(Unavailable::Abandoned),
                        [RawGpuOutcome::Unavailable {
                            reason: QueryUnavailable::SubmissionUnavailable,
                        }; LANES],
                    )
                } else {
                    self.aggregate_ns.push(total);
                    (
                        GpuEvidence::Interval {
                            start_tick: aggregate.start_tick,
                            end_tick: aggregate.end_tick,
                            frequency_hz: aggregate.frequency_hz,
                        },
                        outcomes,
                    )
                }
            }
            other => panic!("actual native profiling admission {other:?}"),
        };
        self.append(frame.get(), rows);
        if let Some(ack) = attempt.ack {
            // Old config transition may itself have a genuine timing receipt,
            // but never advances the current adaptive state or proposal. The
            // policy starts at the actual owner config-adoption boundary.
            if ack.state == policy.active() && policy.last_frame().is_none_or(|prior| frame > prior)
            {
                let result = policy
                    .observe(gge_core::adaptive_budget::Observation {
                        state: ack.state,
                        frame,
                        gpu,
                        memory: MemoryEvidence {
                            owned_logical_bytes: Some(ack.logical_bytes),
                            process: None,
                        },
                    })
                    .unwrap();
                assert_eq!(result.frame, frame);
                assert_eq!(result.decision, Decision::Hold(Hold::SoftwareAdapter));
                assert!(policy.pending().is_none());
                match gpu {
                    GpuEvidence::Interval { .. } => {
                        assert_eq!(
                            result.timing,
                            Timing::ReportedNs(*self.aggregate_ns.last().unwrap())
                        )
                    }
                    GpuEvidence::Unavailable(Unavailable::RingFull) => {
                        assert_eq!(result.timing, Timing::Unavailable(Unavailable::RingFull))
                    }
                    other => panic!("unexpected current policy evidence {other:?}"),
                }
                self.adapted.push(frame.get());
            }
        }
    }
    fn drain(&mut self, profiler: &mut GraphProfiler<'_>, policy: &mut Controller) {
        assert_eq!(profiler.owner(), self.owner);
        let deadline = Instant::now() + Duration::from_secs(8);
        while let Some(attempt) = self.queued.front().copied() {
            let receipt = if attempt.timing.admission() == Admission::Recorded {
                loop {
                    assert!(
                        Instant::now() < deadline,
                        "bounded actual oldest DONOTFLUSH poll"
                    );
                    match profiler.poll_oldest() {
                        FramePoll::Completed(receipt) => break Some(receipt),
                        FramePoll::Pending { frame } => {
                            assert_eq!(frame, attempt.timing.frame());
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        other => panic!("actual common ring result {other:?}"),
                    }
                }
            } else {
                None
            };
            self.queued.pop_front();
            self.project(attempt, receipt, policy);
        }
        assert_eq!(profiler.pending_count(), 0);
        assert_eq!(profiler.poll_oldest(), FramePoll::Empty);
    }
}
fn calibrate(s: Sample) -> u128 {
    assert!(s.frequency_hz > 0 && s.end_tick >= s.start_tick);
    let independent =
        u128::from(s.end_tick - s.start_tick) * 1_000_000_000 / u128::from(s.frequency_hz);
    assert_eq!(s.elapsed_ns(), Some(independent));
    independent
}
fn raw(s: Sample) -> RawGpuOutcome {
    RawGpuOutcome::Interval {
        start_tick: s.start_tick,
        end_tick: s.end_tick,
        frequency_hz: s.frequency_hz,
    }
}

#[test]
fn actual_profiled_checked_g01_aggregate_and_four_lanes_only_after_owner_boundary() {
    let started = Instant::now();
    let off = config(false);
    let auto = config(true);
    let mut device = DeviceSession::<()>::new().unwrap();
    let ticket = device
        .start_with(Driver::Warp, |_, _| Ok::<(), ()>(()))
        .unwrap();
    let (old_owner, epoch) = device
        .with_current(ticket, |_, d, c| {
            let adapter = adapter(d);
            let setup = Setup::new(d, c, 1, ticket.generation());
            let epoch = setup.epoch();
            let state = setup.initial_sentinel(d, c);
            let mut lab = setup.attach(d, c);
            let mut oracle = Oracle::new(&lab);
            let mut profiler = lab.profiler(SLOTS);
            let mut owner = Owner::new(epoch);
            let mut evidence = Evidence::new(&profiler);
            let first = owner.submit(
                &mut lab,
                &mut oracle,
                &state,
                &mut profiler,
                &off,
                SubmitMode::Normal,
            );
            assert_eq!(first.timing.admission(), Admission::NoDispatch);
            assert_eq!(profiler.pending_count(), 0);
            assert_eq!(first.ack.unwrap().native.route(), Route::Off);
            evidence.push(first);
            let cold = owner.submit(
                &mut lab,
                &mut oracle,
                &state,
                &mut profiler,
                &auto,
                SubmitMode::Normal,
            );
            assert_eq!(cold.timing.admission(), Admission::Recorded);
            let accepted = cold.ack.unwrap();
            assert_eq!(accepted.native.route(), Route::Cold);
            assert_eq!(accepted.state.config_revision, 1);
            assert!(accepted.logical_bytes > 0);
            evidence.push(cold);
            // Start policy after actual config adoption: the COLD transition
            // timing remains raw diagnostics but cannot seed the new state's streak.
            let mut policy =
                Controller::new(settings(), accepted.state, Some(n(accepted.native.frame())))
                    .unwrap();
            let warm = owner.submit(
                &mut lab,
                &mut oracle,
                &state,
                &mut profiler,
                &auto,
                SubmitMode::Normal,
            );
            assert_eq!(warm.timing.admission(), Admission::Recorded);
            assert_eq!(warm.ack.unwrap().native.route(), Route::Warm);
            evidence.push(warm);
            assert_eq!(profiler.pending_count(), SLOTS);
            let full = owner.submit(
                &mut lab,
                &mut oracle,
                &state,
                &mut profiler,
                &auto,
                SubmitMode::Normal,
            );
            assert_eq!(full.timing.admission(), Admission::Full);
            assert_eq!(full.ack.unwrap().native.route(), Route::Warm);
            evidence.push(full);
            assert_eq!(profiler.pending_count(), SLOTS);
            assert_eq!((owner.frame, owner.revision), (4, 1));
            assert_eq!(policy.last_frame(), Some(n(2)));
            evidence.drain(&mut profiler, &mut policy);
            assert_eq!(evidence.adapted, [3, 4]);
            assert_eq!(evidence.aggregate_ns.len(), 2);
            assert_eq!(policy.last_frame(), Some(n(4)));
            assert_eq!(policy.active(), accepted.state);

            let before = lab.counts();
            let failed = owner.submit(
                &mut lab,
                &mut oracle,
                &state,
                &mut profiler,
                &auto,
                SubmitMode::FailBeforeBoundaryIfAuto,
            );
            assert_eq!(failed.timing.admission(), Admission::Recorded);
            assert!(failed.ack.is_none());
            assert!(owner.poisoned);
            assert_eq!((owner.frame, owner.revision), (4, 1));
            assert_eq!(lab.counts(), (before.0 + 2, before.1 + 2));
            evidence.push(failed);
            evidence.drain(&mut profiler, &mut policy);
            assert_eq!(evidence.unacknowledged, 1);
            assert_eq!(evidence.aggregate_ns.len(), 2);
            assert_eq!(evidence.adapted, [3, 4]);
            assert_eq!(policy.last_frame(), Some(n(4)));
            assert!(policy.pending().is_none());
            let before = lab.counts();
            let mut attempt = None;
            assert_eq!(
                lab.submit_profiled(5, &auto, SubmitMode::Normal, &mut profiler, &mut attempt),
                Err(Error::Poisoned)
            );
            assert!(attempt.is_none());
            assert_eq!(lab.counts(), before);
            state.exact(&lab.state());
            assert_eq!(evidence.rows.len(), 5 * LANES);
            let report = LabReport::reported(adapter, &evidence.rows).unwrap();
            let bytes = export_json(
                &RuntimeReport::unavailable(RuntimeUnavailable::NotRead),
                &report,
                None,
            )
            .unwrap();
            let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let rows = json["lab"]["observation"]["raw_samples"]
                .as_array()
                .unwrap();
            assert_eq!(json["runtime"]["status"], "unavailable");
            assert_eq!(json["game"]["fps"], "unavailable");
            assert_eq!(rows.len(), 20);
            for (i, row) in rows.iter().enumerate() {
                assert_eq!(row["effect"], "G01");
                assert_eq!(row["frame_index"], ((i / LANES) + 1).to_string());
                assert_eq!(row["pass_index"], (i % LANES) as u64);
                let output = &row["outcome"];
                if (4..12).contains(&i) {
                    assert_eq!(output["status"], "interval");
                    assert!(output.get("frequency_hz").is_some());
                } else {
                    assert!(
                        output.get("start_tick").is_none() && output.get("elapsed_ns").is_none()
                    );
                    assert_eq!(
                        output["status"],
                        if i >= 16 { "unavailable" } else { "skipped" }
                    );
                }
            }
            let mut out = std::io::stdout().lock();
            out.write_all(b"OWNED_PROFILED_G01_DIAGNOSTICS ").unwrap();
            out.write_all(&bytes).unwrap();
            out.write_all(b"\n").unwrap();
            out.flush().unwrap();
            (profiler.owner(), epoch)
        })
        .unwrap();
    // Real retirement, never reuse the poisoned frame/query identity. A fresh
    // exact native generation can again submit only a new original boundary.
    device.suspend(ticket).unwrap();
    let fresh = device
        .start_with(Driver::Warp, |_, _| Ok::<(), ()>(()))
        .unwrap();
    assert_ne!(fresh, ticket);
    device
        .with_current(fresh, |_, d, c| {
            let setup = Setup::new(d, c, 1, fresh.generation());
            let next_epoch = setup.epoch();
            assert_ne!(next_epoch, epoch);
            let old = setup.initial_sentinel(d, c);
            let mut lab = setup.attach(d, c);
            let mut oracle = Oracle::new(&lab);
            let mut profiler = lab.profiler(SLOTS);
            assert_ne!(profiler.owner(), old_owner);
            let mut owner = Owner::new(next_epoch);
            let a = owner.submit(
                &mut lab,
                &mut oracle,
                &old,
                &mut profiler,
                &off,
                SubmitMode::Normal,
            );
            assert_eq!(a.timing.admission(), Admission::NoDispatch);
            assert_eq!(a.ack.unwrap().native.route(), Route::Off);
            assert_eq!(profiler.pending_count(), 0);
        })
        .unwrap();
    device.suspend(fresh).unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(120),
        "cooperative bound only"
    );
    let mut out = std::io::stdout().lock();
    out.write_all(b"OWNED_PROFILED_G01_OK owner_accepted=4 first_generation_unacked=1 aggregate_valid=2 raw_pass_intervals=8 full_preserved=1 off_no_queries=2 adaptive_software_hold=2 current_native_generation_retired=true\n").unwrap();
    out.flush().unwrap();
}
