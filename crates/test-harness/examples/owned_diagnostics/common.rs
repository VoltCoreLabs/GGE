//! Opt-in standalone shared-calibration G01 diagnostic bridge. Exact actual
//! frame owner submission is separate from immutable native marker receipt.
//! No runtime connection, filesystem export, hardware benchmark, automatic
//! quality change, arbitrary recipe or game integration.
use crate::{
    common_projection::{exact_sample_contains, gpu, raw_pass, unavailable_pass},
    g01::G01,
};
use gge_core::adaptive_budget::{
    Adapter, Controller, Decision, GpuEvidence, Hold, MemoryEvidence, Mode, Observation, Settings,
    StateKey, Tier, Unavailable,
};
use gge_ipc::diagnostics::{
    AdapterClass, AdapterInfo, Backend, DiscardReason, FeatureLevel, LabReport, QueryUnavailable,
    RawGpuOutcome, RawGpuSample, RuntimeReport, RuntimeUnavailable, SkipReason, export_json,
};
use gge_presets::EffectId;
use gge_profiler::{
    d3d11::describe_adapter,
    frame_query::{
        Aggregate, FrameOwner, FrameReceipt, FrameStatus, Lane, MAX_FRAME_SLOTS, PassKey,
        PassTiming, Plan, Reject, Schedule, Skip,
        d3d11::{Admission, FramePoll, FrameRing, FrameScope},
    },
    report::{Backend as NativeBackend, FeatureLevel as NativeFeature},
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    num::NonZeroU64,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{Direct3D::*, Direct3D11::*, Dxgi::IDXGIAdapter},
    },
    core::Result as WinResult,
};

const MAX_FRAMES: usize = 32;
const LANES: usize = 3;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn n(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).expect("fixed nonzero native frame identity")
}
fn key(ordinal: u8) -> PassKey {
    PassKey::new(1, ordinal).expect("fixed G01 stage")
}
fn plan() -> Plan {
    Plan::new(&[key(0), key(1), key(2)]).expect("fixed three stage plan")
}
fn fixed_schedule(enabled: bool) -> Schedule {
    plan()
        .schedule(
            &[if enabled {
                Lane::Active
            } else {
                Lane::Skipped(Skip::Disabled)
            }; LANES],
        )
        .expect("exact fixed lanes")
}
fn device(warp: bool) -> Result<(ID3D11Device, ID3D11DeviceContext, Backend)> {
    let (mut d, mut c) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            if warp {
                D3D_DRIVER_TYPE_WARP
            } else {
                D3D_DRIVER_TYPE_HARDWARE
            },
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut d),
            None,
            Some(&mut c),
        )
    }
    .map_err(crate::recorder::Error::from)?;
    Ok((
        d.ok_or("actual common G01 device unavailable")?,
        c.ok_or("actual common G01 context unavailable")?,
        if warp {
            Backend::Warp
        } else {
            Backend::Hardware
        },
    ))
}
fn adapter(device: &ID3D11Device, backend: Backend) -> Result<AdapterInfo> {
    let actual = describe_adapter(
        device,
        match backend {
            Backend::Warp => NativeBackend::Warp,
            Backend::Hardware => NativeBackend::Hardware,
        },
    )
    .map_err(|e| format!("actual common adapter qualification: {e:?}"))?;
    let m = actual.metadata();
    let fl = match m.feature_level {
        NativeFeature::L11_0 => FeatureLevel::L11_0,
        NativeFeature::L11_1 => FeatureLevel::L11_1,
    };
    let class = match (
        backend,
        u16::try_from(m.vendor_id),
        u16::try_from(m.device_id),
    ) {
        (Backend::Hardware, Ok(vendor_id), Ok(device_id)) if vendor_id != 0 && device_id != 0 => {
            AdapterClass::Pci {
                vendor_id,
                device_id,
            }
        }
        _ => AdapterClass::NotReported,
    };
    Ok(AdapterInfo::new(backend, m.software, fl, class)?)
}
fn policy(backend: Backend) -> Result<Controller> {
    // Fixed developer G01 recipe has no adaptive native quality actuator.
    // WARP exercises adaptive mapper's explicit software Hold. Hardware CLI
    // uses Manual and cannot silently propose a different unimplemented recipe.
    Ok(Controller::new(
        Settings {
            enabled: true,
            mode: if backend == Backend::Warp {
                Mode::Adaptive
            } else {
                Mode::Manual
            },
            requested_tier: Tier::Balanced,
            target_gpu_ns: n(1_500_000),
            max_owned_logical_bytes: n(400 * 1024 * 1024),
        },
        StateKey {
            device_epoch: n(1),
            graph_generation: n(1),
            config_revision: 0,
            quality_revision: 0,
            adapter: if backend == Backend::Warp {
                Adapter::Warp
            } else {
                Adapter::Hardware
            },
            active_tier: Tier::Balanced,
        },
        None,
    )
    .map_err(|e| format!("fixed policy setup: {e:?}"))?)
}
#[derive(Clone, Copy, Debug)]
struct Entry {
    frame: NonZeroU64,
    schedule: Schedule,
    state: StateKey,
    admission: Admission,
    status: FrameStatus,
    ack: bool,
    receipt: Option<FrameReceipt>,
    unavailable: Option<QueryUnavailable>,
}
#[derive(Debug)]
struct Submitted {
    render: WinResult<()>,
    ack: bool,
    admission: Admission,
    status: FrameStatus,
}
struct Bridge<'a> {
    device: ID3D11Device,
    ctx: &'a ID3D11DeviceContext,
    ring: FrameRing<'a>,
    owner: FrameOwner,
    adapter: AdapterInfo,
    policy: Controller,
    frames: Vec<Entry>,
    pending: VecDeque<usize>,
    retired: bool,
    correlation_lost: bool,
}
impl<'a> Bridge<'a> {
    /// Genuine explicitly owned local context. Exactly one common disjoint ring;
    /// never invoke the independent single-lane/budget recorder concurrently.
    unsafe fn new(ctx: &'a ID3D11DeviceContext, backend: Backend, slots: usize) -> Result<Self> {
        let d = unsafe { ctx.GetDevice() }.map_err(crate::recorder::Error::from)?;
        let adapter = adapter(&d, backend)?;
        let policy = policy(backend)?;
        let ring = unsafe { FrameRing::new(ctx, plan(), slots) }
            .map_err(|e| format!("common native ring: {e:?}"))?;
        let owner = ring.owner();
        let mut frames = Vec::new();
        let mut pending = VecDeque::new();
        frames.try_reserve_exact(MAX_FRAMES)?;
        pending.try_reserve_exact(MAX_FRAME_SLOTS)?;
        Ok(Self {
            device: d,
            ctx,
            ring,
            owner,
            adapter,
            policy,
            frames,
            pending,
            retired: false,
            correlation_lost: false,
        })
    }
    fn lose_correlation(&mut self) {
        self.retired = true;
        self.correlation_lost = true;
    }
    fn enqueue(&mut self, entry: Entry) -> Result<()> {
        if self.correlation_lost || self.frames.len() == MAX_FRAMES {
            self.lose_correlation();
            return Err("bounded common report cannot correlate submission".into());
        }
        if entry.admission == Admission::Recorded {
            if self.pending.len() >= MAX_FRAME_SLOTS
                || self.ring.pending_count() != self.pending.len() + 1
            {
                self.lose_correlation();
                return Err("common submission queue correlation".into());
            }
            self.pending.push_back(self.frames.len());
        } else if self.ring.pending_count() != self.pending.len() {
            self.lose_correlation();
            return Err("common unrecorded submission queue correlation".into());
        }
        self.frames.push(entry);
        Ok(())
    }
    fn submit(&mut self, frame: NonZeroU64, enabled: bool, pipeline: &G01) -> Result<Submitted> {
        self.submit_scope(frame, fixed_schedule(enabled), pipeline, |s| {
            if enabled {
                s.pass(key(0), |c| pipeline.histogram_pass(c))
                    .expect("fixed histogram lane")?;
                s.pass(key(1), |c| pipeline.resolve_pass(c))
                    .expect("fixed reset lane")?;
                s.pass(key(2), |c| pipeline.composite_pass(c))
                    .expect("fixed composite lane")?;
            }
            Ok(())
        })
    }
    fn submit_scope(
        &mut self,
        frame: NonZeroU64,
        schedule: Schedule,
        pipeline: &G01,
        render: impl FnOnce(&mut FrameScope<'_>) -> WinResult<()>,
    ) -> Result<Submitted> {
        if self.retired
            || self.frames.len() == MAX_FRAMES
            || self.frames.last().is_some_and(|last| frame <= last.frame)
            || (schedule != fixed_schedule(true) && schedule != fixed_schedule(false))
        {
            return Err("stale/full/foreign common owner admission".into());
        }
        let before = self.ring.pending_count();
        let state = self.policy.active();
        let result = catch_unwind(AssertUnwindSafe(|| unsafe {
            self.ring.record(frame, schedule, render)
        }));
        let result = match result {
            Ok(Ok(v)) => v,
            Ok(Err(_)) => return Err("common schedule rejected".into()),
            Err(payload) => {
                let admission = if self.ring.pending_count() == before + 1 {
                    Admission::Recorded
                } else {
                    Admission::Unavailable
                };
                // No owner ACK is ever minted for unwind. Preserve actual slot
                // correlation for subsequent teardown, not a fake successful frame.
                if self
                    .enqueue(Entry {
                        frame,
                        schedule,
                        state,
                        admission,
                        status: FrameStatus::CallbackUnwound,
                        ack: false,
                        receipt: None,
                        unavailable: None,
                    })
                    .is_err()
                {
                    self.lose_correlation();
                }
                resume_unwind(payload)
            }
        };
        let mut ack = false;
        let expected = if schedule.active_count() == 0 {
            FrameStatus::NoDispatch
        } else {
            FrameStatus::Complete
        };
        if result.render.is_ok()
            && result.status == expected
            && result.admission != Admission::DuplicateOrOlder
        {
            if expected == FrameStatus::NoDispatch {
                pipeline.baseline(self.ctx);
            }
            // Actual sole offscreen owner submit; never hidden in native query
            // record/poll, no external context. Flush is not GPU completion.
            unsafe { self.ctx.Flush() };
            ack = unsafe { self.device.GetDeviceRemovedReason() }.is_ok();
        }
        let entry = Entry {
            frame,
            schedule,
            state,
            admission: result.admission,
            status: result.status,
            ack,
            receipt: None,
            unavailable: None,
        };
        self.enqueue(entry)?;
        Ok(Submitted {
            render: result.render,
            ack,
            admission: result.admission,
            status: result.status,
        })
    }
    fn accept_receipt(&mut self, receipt: FrameReceipt) -> Result<()> {
        if self.correlation_lost {
            return Err("common native query correlation lost".into());
        }
        let index = *self.pending.front().ok_or("unexpected common receipt")?;
        let e = self
            .frames
            .get(index)
            .ok_or("invalid common receipt index")?;
        if receipt.owner() != self.owner
            || receipt.frame() != e.frame
            || e.receipt.is_some()
            || e.admission != Admission::Recorded
        {
            return Err("foreign/stale common receipt".into());
        }
        if matches!(receipt.aggregate(), Aggregate::Interval(_))
            && e.status != FrameStatus::Complete
        {
            return Err("unqualified owner frame has numeric common receipt".into());
        }
        if receipt.passes().len() != LANES {
            return Err("common lane count mismatch".into());
        }
        for (row, (key, lane)) in receipt.passes().zip(e.schedule.lanes()) {
            if row.key != key {
                return Err("common receipt ordered lane mismatch".into());
            }
            match (receipt.aggregate(), lane, row.timing) {
                (Aggregate::Interval(a), Lane::Active, PassTiming::Interval(s))
                    if a.frame == e.frame.get() && exact_sample_contains(a, s) => {}
                (Aggregate::Discarded(x), Lane::Active, PassTiming::Discarded(y)) if x == y => {}
                (_, Lane::Skipped(x), PassTiming::Skipped(y)) if x == y => {}
                _ => return Err("common calibrated lane/aggregate correlation".into()),
            }
        }
        // Metadata and raw receipt are exact; a real owner ACK remains an
        // independent flag and is required again by report/policy projection.
        self.frames[index].receipt = Some(receipt);
        self.pending.pop_front();
        Ok(())
    }
    fn complete_polled(&mut self, receipt: FrameReceipt) -> Result<()> {
        // The native FIFO already popped this receipt. Any metadata
        // mismatch loses correlation; never allow another callback
        // or subsequent row to be mislabeled under this owner.
        let result = self.accept_receipt(receipt);
        if result.is_err() {
            self.lose_correlation();
        }
        result
    }
    fn poll_once(&mut self) -> Result<()> {
        if self.correlation_lost {
            return Err("common native query correlation lost".into());
        }
        match self.ring.poll_oldest() {
            FramePoll::Empty | FramePoll::Quarantined if self.pending.is_empty() => Ok(()),
            FramePoll::Pending { frame }
                if self
                    .pending
                    .front()
                    .and_then(|&i| self.frames.get(i))
                    .is_some_and(|e| e.frame == frame) =>
            {
                Ok(())
            }
            FramePoll::Completed(receipt) => self.complete_polled(receipt),
            FramePoll::Unavailable { hresult, abandoned }
                if self.pending.len() == abandoned
                    && self.pending.iter().all(|&i| i < self.frames.len()) =>
            {
                let reason = if hresult < 0 {
                    QueryUnavailable::AbandonedNativeQueryFailure { hresult }
                } else {
                    QueryUnavailable::SubmissionUnavailable
                };
                for i in self.pending.drain(..) {
                    self.frames[i].unavailable = Some(reason);
                }
                self.retired = true;
                Ok(())
            }
            _ => {
                self.lose_correlation();
                Err("common native query correlation lost".into())
            }
        }
    }
    fn collect(&mut self) -> Result<()> {
        if self.correlation_lost {
            return Err("common native query correlation lost".into());
        }
        // Explicit teardown-only work, never inside a measurement. It does NOT
        // mint owner ACKs for previously failed/unsubmitted frames.
        unsafe { self.ctx.Flush() };
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.pending.is_empty() && Instant::now() < deadline {
            self.poll_once()?;
            if !self.pending.is_empty() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        if !self.pending.is_empty() {
            for i in self.pending.drain(..) {
                self.frames[i].unavailable = Some(QueryUnavailable::UnresolvedTeardownTimeout);
            }
            self.retired = true;
        }
        Ok(())
    }
    fn report(mut self) -> Result<Vec<u8>> {
        if self.correlation_lost {
            return Err("common native query correlation lost".into());
        }
        if !self.pending.is_empty() {
            return Err("resolve actual bounded receipts before report".into());
        }
        let mut samples = Vec::new();
        samples.try_reserve_exact(self.frames.len() * LANES)?;
        let mut aggregates = Vec::new();
        aggregates.try_reserve_exact(self.frames.len())?;
        for e in &self.frames {
            for (i, (key, lane)) in e.schedule.lanes().enumerate() {
                let outcome = if !e.ack {
                    match e
                        .receipt
                        .and_then(|r| r.passes().nth(i))
                        .map(|r| raw_pass(r.timing))
                    {
                        Some(
                            x @ RawGpuOutcome::Discarded {
                                reason: DiscardReason::PassFailed | DiscardReason::PassUnwound,
                            },
                        ) => x,
                        _ => unavailable_pass(),
                    }
                } else if let Some(raw) = e.receipt.and_then(|r| r.passes().nth(i)) {
                    raw_pass(raw.timing)
                } else if let Lane::Skipped(why) = lane {
                    raw_pass(PassTiming::Skipped(why))
                } else if e.admission == Admission::Full {
                    RawGpuOutcome::Skipped {
                        reason: SkipReason::RingFull,
                    }
                } else {
                    RawGpuOutcome::Unavailable {
                        reason: e
                            .unavailable
                            .unwrap_or(QueryUnavailable::SubmissionUnavailable),
                    }
                };
                samples.push(RawGpuSample {
                    effect: EffectId::G01,
                    frame_index: e.frame.get(),
                    pass_index: key.ordinal(),
                    outcome,
                });
            }
            let (outcome, observed) = if !e.ack {
                self.policy.invalidate_evidence();
                (json!({"status":"unacknowledged"}), None)
            } else {
                let (out, gpu) = if let Some(r) = e.receipt {
                    let aggregate = r.aggregate();
                    let out = match aggregate {
                        Aggregate::Interval(s) => {
                            json!({"status":"interval","start_tick":s.start_tick.to_string(),"end_tick":s.end_tick.to_string(),"frequency_hz":s.frequency_hz.to_string(),"elapsed_ns":s.elapsed_ns().expect("sealed common interval").to_string()})
                        }
                        Aggregate::Discarded(reason) => {
                            json!({"status":"discarded","reason":reject_label(reason)})
                        }
                    };
                    (out, gpu(aggregate))
                } else if e.admission == Admission::NoDispatch {
                    (
                        json!({"status":"no_dispatch"}),
                        GpuEvidence::Unavailable(Unavailable::NoDispatch),
                    )
                } else if e.admission == Admission::Full {
                    (
                        json!({"status":"unavailable","reason":"ring_full"}),
                        GpuEvidence::Unavailable(Unavailable::RingFull),
                    )
                } else {
                    (
                        json!({"status":"unavailable","reason":e.unavailable.unwrap_or(QueryUnavailable::SubmissionUnavailable)}),
                        GpuEvidence::Unavailable(Unavailable::NativeQueryFailure),
                    )
                };
                // Standalone teardown maps actual admitted aggregate receipts in
                // order, no live quality change or fabricated memory. WARP and
                // hardware Manual must never propose a different recipe.
                let decision = self
                    .policy
                    .observe(Observation {
                        state: e.state,
                        frame: e.frame,
                        gpu,
                        memory: MemoryEvidence::default(),
                    })
                    .map_err(|why| format!("common exact aggregate policy: {why:?}"))?;
                let label = match decision.decision {
                    Decision::Hold(Hold::SoftwareAdapter) => "software_adapter_no_change",
                    Decision::Hold(Hold::Manual) => "manual_no_change",
                    _ => return Err("standalone fixed G01 must not propose quality changes".into()),
                };
                (out, Some(label))
            };
            aggregates.push(json!({"frame_index":e.frame.get().to_string(),"owner_submitted":e.ack,"outcome":outcome,"policy":observed,"memory":"unavailable","quality_changed":false}));
        }
        let lab = LabReport::reported(self.adapter, &samples)?;
        let legacy = export_json(
            &RuntimeReport::unavailable(RuntimeUnavailable::NotRead),
            &lab,
            None,
        )?;
        let diagnostic: Value = serde_json::from_slice(&legacy)?;
        let result = serde_json::to_vec(
            &json!({"schema_version":1,"scope":"owned_g01_common_bracket","diagnostics":diagnostic,"aggregate_scopes":aggregates,"not_game_or_benchmark":true}),
        )?;
        if result.len() > gge_ipc::diagnostics::MAX_DIAGNOSTIC_BYTES {
            return Err("bounded common diagnostic report exceeded".into());
        }
        Ok(result)
    }
}
fn reject_label(reason: Reject) -> &'static str {
    match reason {
        Reject::ClockDisjoint => "clock_disjoint",
        Reject::ZeroFrequency => "zero_frequency",
        Reject::ReversedAggregate => "reversed_aggregate",
        Reject::MissingOrUnexpectedMarker => "missing_or_unexpected_marker",
        Reject::MarkerOrderOrContainment => "marker_order_or_containment",
        Reject::Frame(status) => match status {
            FrameStatus::Complete => "invalid_complete_scope",
            FrameStatus::NoDispatch => "no_dispatch",
            FrameStatus::CallbackFailed => "callback_failed",
            FrameStatus::CallbackUnwound => "callback_unwound",
            FrameStatus::PassFailed => "pass_failed",
            FrameStatus::PassUnwound => "pass_unwound",
            FrameStatus::WrongOrder => "wrong_order",
            FrameStatus::Incomplete => "incomplete",
            FrameStatus::DeviceLost(_) => "device_lost",
        },
    }
}

pub(super) fn run(warp: bool) -> Result<Vec<u8>> {
    let (device, ctx, backend) = device(warp)?;
    let pipeline = G01::new(&device)?;
    let mut bridge = unsafe { Bridge::new(&ctx, backend, 2) }?;
    for i in 1..=3 {
        let r = bridge.submit(n(i), true, &pipeline)?;
        r.render.map_err(crate::recorder::Error::from)?;
        if !r.ack || r.status != FrameStatus::Complete {
            return Err("actual G01 owner did not submit".into());
        }
        if i == 3 && r.admission != Admission::Full {
            return Err("expected actual finite common ring-full witness".into());
        }
    }
    #[cfg(test)]
    pipeline.verify_pixels(&device, &ctx);
    let off = bridge.submit(n(4), false, &pipeline)?;
    off.render.map_err(crate::recorder::Error::from)?;
    if !off.ack || off.admission != Admission::NoDispatch || off.status != FrameStatus::NoDispatch {
        return Err("actual owner disabled baseline not submitted".into());
    }
    #[cfg(test)]
    pipeline.verify_baseline(&device, &ctx);
    bridge.collect()?;
    // Explicit additional native frame on reclaimed slots, if the earlier actual
    // teardown was bounded successful. Never reuse unresolved quarantined slots.
    if !bridge.retired {
        let r = bridge.submit(n(5), true, &pipeline)?;
        r.render.map_err(crate::recorder::Error::from)?;
        if !r.ack || r.admission != Admission::Recorded || r.status != FrameStatus::Complete {
            return Err("actual reclaimed common slot/owner submit unavailable".into());
        }
        #[cfg(test)]
        pipeline.verify_pixels(&device, &ctx);
        bridge.collect()?;
    }
    bridge.report()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(bytes: &[u8]) -> Value {
        serde_json::from_slice(bytes).unwrap()
    }
    fn aggregates(v: &Value) -> &[Value] {
        v["aggregate_scopes"].as_array().unwrap()
    }
    fn rows(v: &Value) -> &[Value] {
        v["diagnostics"]["lab"]["observation"]["raw_samples"]
            .as_array()
            .unwrap()
    }
    fn raw(v: &Value, key: &str) -> u128 {
        v[key].as_str().unwrap().parse().unwrap()
    }
    #[test]
    fn actual_common_g01_warp_three_stages_one_calibration_exact_owner_ack_and_no_adaptation() {
        let v = parse(&run(true).expect("actual WARP G01 common bracket"));
        assert_eq!(v["scope"], "owned_g01_common_bracket");
        assert_eq!(v["not_game_or_benchmark"], true);
        assert_eq!(v["diagnostics"]["runtime"]["status"], "unavailable");
        assert_eq!(v["diagnostics"]["game"]["fps"], "unavailable");
        let a = aggregates(&v);
        let samples = rows(&v);
        assert_eq!(a.len(), 5);
        assert_eq!(samples.len(), 15);
        let mut valid = 0;
        for (i, frame) in a.iter().enumerate() {
            let f = i + 1;
            assert_eq!(frame["frame_index"], f.to_string());
            assert_eq!(frame["owner_submitted"], true);
            assert_eq!(frame["policy"], "software_adapter_no_change");
            assert_eq!(frame["quality_changed"], false);
            assert_eq!(frame["memory"], "unavailable");
            let s = &samples[i * 3..i * 3 + 3];
            for (ordinal, row) in s.iter().enumerate() {
                assert_eq!(row["frame_index"], f.to_string());
                assert_eq!(row["effect"], "G01");
                assert_eq!(row["pass_index"], ordinal as u8);
            }
            let outcome = &frame["outcome"];
            if f == 3 {
                assert_eq!(outcome["reason"], "ring_full");
                assert!(s.iter().all(|r| r["outcome"]["reason"] == "ring_full"));
                continue;
            }
            if f == 4 {
                assert_eq!(outcome["status"], "no_dispatch");
                assert!(
                    s.iter()
                        .all(|r| r["outcome"]["reason"] == "effect_disabled")
                );
                continue;
            }
            if outcome["status"] == "interval" {
                valid += 1;
                let a0 = raw(outcome, "start_tick");
                let a1 = raw(outcome, "end_tick");
                let hz = raw(outcome, "frequency_hz");
                assert!(hz > 0 && a0 <= a1);
                assert_eq!(raw(outcome, "elapsed_ns"), (a1 - a0) * 1_000_000_000 / hz);
                let mut last = a0;
                for r in s {
                    let p = &r["outcome"];
                    assert_eq!(p["status"], "interval");
                    let start = raw(p, "start_tick");
                    let end = raw(p, "end_tick");
                    assert_eq!(raw(p, "frequency_hz"), hz);
                    assert!(last <= start && start <= end && end <= a1);
                    assert_eq!(raw(p, "elapsed_ns"), (end - start) * 1_000_000_000 / hz);
                    last = end;
                }
            } else {
                assert_eq!(outcome["status"], "discarded");
                assert_eq!(outcome["reason"], "clock_disjoint");
                assert!(s.iter().all(|r| r["outcome"]["reason"] == "clock_disjoint"
                    && r["outcome"].get("elapsed_ns").is_none()));
            }
        }
        assert!(valid > 0, "no actual native calibrated common G01 receipt");
    }
    #[test]
    fn actual_partial_g01_submission_no_ack_no_numeric_and_later_exact_native_owner() {
        let (d, c, b) = device(true).unwrap();
        let pipeline = G01::new(&d).unwrap();
        let mut bridge = unsafe { Bridge::new(&c, b, 2) }.unwrap();
        let bad = bridge
            .submit_scope(n(1), fixed_schedule(true), &pipeline, |s| {
                s.pass(key(0), |c| pipeline.histogram_pass(c)).unwrap()?;
                Err(windows::core::Error::from_hresult(
                    windows::Win32::Foundation::E_FAIL,
                ))
            })
            .unwrap();
        assert!(bad.render.is_err());
        assert!(!bad.ack);
        assert_eq!(
            (bad.admission, bad.status),
            (Admission::Recorded, FrameStatus::CallbackFailed)
        );
        let good = bridge.submit(n(2), true, &pipeline).unwrap();
        assert!(good.ack);
        good.render.unwrap();
        pipeline.verify_pixels(&d, &c);
        bridge.collect().unwrap();
        let v = parse(&bridge.report().unwrap());
        let a = aggregates(&v);
        let r = rows(&v);
        assert_eq!((a.len(), r.len()), (2, 6));
        assert_eq!(a[0]["owner_submitted"], false);
        assert_eq!(a[0]["outcome"]["status"], "unacknowledged");
        assert!(a[0]["policy"].is_null());
        assert!(
            r[..3]
                .iter()
                .all(|row| row["outcome"].get("elapsed_ns").is_none())
        );
        assert_eq!(a[1]["owner_submitted"], true);
        assert_eq!(a[1]["policy"], "software_adapter_no_change");
    }
    #[test]
    fn actual_foreign_same_frame_ring_receipt_refuses_without_consuming_owned_ack() {
        let (d, c, b) = device(true).unwrap();
        let pipeline = G01::new(&d).unwrap();
        let mut bridge = unsafe { Bridge::new(&c, b, 1) }.unwrap();
        let actual = bridge.submit(n(1), true, &pipeline).unwrap();
        assert!(actual.ack);
        actual.render.unwrap();
        assert_eq!(bridge.pending.len(), 1);
        // Independent same actual context, nonoverlapping bracket in command
        // order. Equal frame/plan metadata is NOT the same native ring owner.
        let mut other = unsafe { FrameRing::new(&c, plan(), 1) }.unwrap();
        assert_ne!(other.owner(), bridge.owner);
        let r = unsafe {
            other.record(n(1), fixed_schedule(true), |s| {
                s.pass(key(0), |c| pipeline.histogram_pass(c)).unwrap()?;
                s.pass(key(1), |c| pipeline.resolve_pass(c)).unwrap()?;
                s.pass(key(2), |c| pipeline.composite_pass(c)).unwrap()
            })
        }
        .unwrap();
        assert_eq!(r.status, FrameStatus::Complete);
        r.render.unwrap();
        unsafe { c.Flush() };
        let deadline = Instant::now() + Duration::from_secs(5);
        let foreign = loop {
            match other.poll_oldest() {
                FramePoll::Completed(row) => break row,
                FramePoll::Pending { .. } if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(1))
                }
                other => panic!("other actual ring receipt: {other:?}"),
            }
        };
        assert_eq!(foreign.frame(), n(1));
        assert_eq!(foreign.owner(), other.owner());
        assert!(bridge.accept_receipt(foreign).is_err());
        assert_eq!(bridge.pending.len(), 1);
        assert!(bridge.frames[0].receipt.is_none());
        bridge.collect().unwrap();
        assert!(bridge.pending.is_empty());
        let legit = bridge.frames[0]
            .receipt
            .expect("actual rightful common receipt");
        assert_eq!((legit.owner(), legit.frame()), (bridge.owner, n(1)));
        assert!(bridge.accept_receipt(legit).is_err());
        assert_eq!(bridge.frames.len(), 1);
        pipeline.verify_pixels(&d, &c);
        let v = parse(&bridge.report().unwrap());
        assert_eq!(aggregates(&v).len(), 1);
        assert_eq!(rows(&v).len(), 3);
    }
    #[test]
    fn actual_mixed_foreign_schedule_refuses_before_work_and_same_frame_remains_admissible() {
        let (d, c, b) = device(true).unwrap();
        let pipeline = G01::new(&d).unwrap();
        pipeline.baseline(&c);
        let mut bridge = unsafe { Bridge::new(&c, b, 1) }.unwrap();
        let mixed = plan()
            .schedule(&[
                Lane::Active,
                Lane::Skipped(Skip::Disabled),
                Lane::Skipped(Skip::Disabled),
            ])
            .unwrap();
        let wrong_skip = plan()
            .schedule(&[Lane::Skipped(Skip::Unsupported); LANES])
            .unwrap();
        let foreign = Plan::new(&[
            PassKey::new(2, 0).unwrap(),
            PassKey::new(2, 1).unwrap(),
            PassKey::new(2, 2).unwrap(),
        ])
        .unwrap()
        .schedule(&[Lane::Active; LANES])
        .unwrap();
        for attempted in [mixed, wrong_skip, foreign] {
            let result = bridge.submit_scope(n(1), attempted, &pipeline, |_| {
                panic!("invalid common G01 schedule must refuse before actual callback")
            });
            assert!(result.is_err());
            assert!(bridge.frames.is_empty() && bridge.pending.is_empty());
            assert_eq!(bridge.ring.pending_count(), 0);
            pipeline.verify_baseline(&d, &c);
        }
        let valid = bridge.submit(n(1), true, &pipeline).unwrap();
        assert_eq!(
            (valid.status, valid.admission, valid.ack),
            (FrameStatus::Complete, Admission::Recorded, true)
        );
        valid.render.unwrap();
        pipeline.verify_pixels(&d, &c);
        bridge.collect().unwrap();
        let report = parse(&bridge.report().unwrap());
        assert_eq!(aggregates(&report).len(), 1);
        assert_eq!(rows(&report).len(), 3);
    }

    #[test]
    fn actual_native_poll_metadata_correlation_loss_retires_before_any_later_work() {
        let (d, c, b) = device(true).unwrap();
        let pipeline = G01::new(&d).unwrap();
        let mut bridge = unsafe { Bridge::new(&c, b, 1) }.unwrap();
        let actual = bridge.submit(n(1), true, &pipeline).unwrap();
        assert!(actual.ack);
        actual.render.unwrap();
        // Inject only private pending metadata corruption after a real native
        // submission. The actual native query FIFO is not altered or faked.
        bridge.frames[0].frame = n(999);
        unsafe { c.Flush() };
        let deadline = Instant::now() + Duration::from_secs(5);
        // Drain the authentic native receipt independently, then invoke the
        // same poll completion path. A Pending mismatch is also terminal;
        // use actual native poll loop first to deterministically exercise
        // consumption of a genuine Completed row.
        let receipt = loop {
            match bridge.ring.poll_oldest() {
                FramePoll::Completed(row) => break row,
                FramePoll::Pending { .. } if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(1))
                }
                other => panic!("actual common receipt correlation witness: {other:?}"),
            }
        };
        assert_eq!(receipt.frame(), n(1));
        assert!(bridge.complete_polled(receipt).is_err());
        assert!(bridge.retired && bridge.correlation_lost);
        assert!(bridge.frames[0].receipt.is_none());
        assert_eq!(bridge.pending.len(), 1);
        let result = bridge.submit_scope(n(1000), fixed_schedule(true), &pipeline, |_| {
            panic!("retired common owner must refuse before native work")
        });
        assert!(result.is_err());
        assert_eq!(bridge.ring.pending_count(), 0);
        // Fatal retirement is distinct from a typed timeout/unavailable result;
        // even retrying native poll/teardown cannot proceed or produce a report.
        assert!(bridge.poll_once().is_err());
        assert!(bridge.collect().is_err());
        pipeline.verify_pixels(&d, &c);
        bridge.pending.clear(); // even a cleared private FIFO cannot re-authorize
        assert!(bridge.report().is_err());
    }
}
