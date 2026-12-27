//! Bounded optional diagnostics of the *actual* owned exposure peer. One
//! common native disjoint ring, no hot-path readback or query wait. Captured
//! attempt ordinals are local export keys, not runtime frame IDs or game FPS.
use super::{COLD, Error, Kind, OFF, Submission, WARM};
use crate::owned_timing_projection::{exact_sample_contains, raw_pass, unavailable_pass};
use gge_core::execution_plan::{GraphEpoch, PlanId};
use gge_gfx_d3d11::{
    graph_executor::{
        GraphExecutor, GraphProfiler, NativeBinding, NativeFrameReceipt, ProfileError,
        ProfileSubmission, ProfiledFrame,
    },
    resources::OwnedResources,
};
use gge_ipc::{
    diagnostics::{
        AdapterClass, AdapterInfo, Backend, FeatureLevel, LabReport, LabUnavailable,
        QueryUnavailable, RawGpuOutcome, RawGpuSample, RuntimeReport, RuntimeUnavailable,
        SkipReason, export_json,
    },
    protocol::{
        OwnedGpuAttempt, OwnedGpuAttemptOutcome, OwnedGpuBackend, OwnedGpuCaptureState,
        OwnedGpuFreshness, OwnedGpuReceipt, OwnedGpuRoute, OwnedGpuSample, OwnedGpuSnapshot,
    },
};
use gge_presets::EffectId;
use gge_profiler::{
    Sample,
    d3d11::describe_adapter,
    frame_query::{
        Aggregate, FrameReceipt, FrameStatus, PassKey, PassTiming, Reject,
        d3d11::{Admission, FramePoll, InitError},
    },
    report::{Backend as NativeBackend, FeatureLevel as NativeFeature},
};
use std::{
    collections::VecDeque,
    io::Write,
    time::{Duration, Instant},
};
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

pub(super) const MAX_ACTIVE: u8 = 32;
const MAX_ATTEMPTS: usize = 64;
const SLOTS: usize = 4;
const LANES: usize = 3;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Stop {
    Waiting,
    Collecting,
    ActiveTarget,
    AttemptCap,
    OwnerStopped,
}
#[derive(Clone, Copy, Debug)]
struct Attempt {
    intended: u64,
    kind: Option<Kind>,
    accepted: Option<Submission>,
    timing: Option<ProfileSubmission>,
    raw: [RawGpuOutcome; LANES],
    aggregate: RawGpuOutcome,
    rejection: Option<Reject>,
}
fn skipped(reason: SkipReason) -> RawGpuOutcome {
    RawGpuOutcome::Skipped { reason }
}
fn unavailable(reason: QueryUnavailable) -> RawGpuOutcome {
    RawGpuOutcome::Unavailable { reason }
}
fn raw_aggregate(a: Aggregate) -> RawGpuOutcome {
    match a {
        Aggregate::Interval(s) => raw_pass(PassTiming::Interval(s)),
        Aggregate::Discarded(r) => raw_pass(PassTiming::Discarded(r)),
    }
}
fn unavailable_native(hr: i32, abandoned: bool) -> QueryUnavailable {
    if hr < 0 {
        if abandoned {
            QueryUnavailable::AbandonedNativeQueryFailure { hresult: hr }
        } else {
            QueryUnavailable::NativeQueriesUnavailable { hresult: hr }
        }
    } else {
        QueryUnavailable::SubmissionUnavailable
    }
}
fn init_reason(error: ProfileError) -> QueryUnavailable {
    match error {
        ProfileError::RingInit(InitError::SlotCount) => QueryUnavailable::InitSlotCountOutOfRange,
        ProfileError::RingInit(InitError::DeferredContext) => {
            QueryUnavailable::InitNotImmediateContext
        }
        ProfileError::RingInit(InitError::MissingQuery) => QueryUnavailable::InitMissingQuery,
        ProfileError::RingInit(InitError::Native(hresult)) if hresult < 0 => {
            QueryUnavailable::InitNativeFailure { hresult }
        }
        _ => QueryUnavailable::SubmissionUnavailable,
    }
}
fn adapter(device: &ID3D11Device, backend: Backend) -> Result<AdapterInfo, Error> {
    let actual = describe_adapter(
        device,
        match backend {
            Backend::Warp => NativeBackend::Warp,
            Backend::Hardware => NativeBackend::Hardware,
        },
    )
    .map_err(|_| Error::ProfileCapture)?;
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
    AdapterInfo::new(backend, m.software, fl, class).map_err(|_| Error::ProfileCapture)
}
fn keys() -> [PassKey; LANES] {
    std::array::from_fn(|i| PassKey::new(1, i as u8).unwrap())
}

/// Read-only state of the finite owned graph capture, not a game/dashboard FPS.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LiveGpuState {
    Disabled,
    OwnerPoisoned,
    WaitingForAuto,
    Collecting,
    ActiveTarget,
    AttemptCap,
    OwnerStopped,
    Retired(QueryUnavailable),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LiveGpuFreshness {
    ExactAcceptedFrame,
    EarlierSameRevisionAndRoute,
    Historical,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LiveGpuAttempt {
    pub ordinal: usize,
    pub intended_frame: u64,
    pub accepted: Option<Submission>,
    pub outcome: RawGpuOutcome,
}

/// A calibrated aggregate from one exact accepted local owner receipt. Never
/// a whole-GPU utilization estimate, Present duration, sum of passes or FPS.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LiveGpuInterval {
    receipt: Submission,
    sample: Sample,
    elapsed_ns: u128,
    freshness: LiveGpuFreshness,
}
impl LiveGpuInterval {
    pub fn receipt(self) -> Submission {
        self.receipt
    }
    pub fn sample(self) -> Sample {
        self.sample
    }
    pub fn elapsed_ns(self) -> u128 {
        self.elapsed_ns
    }
    pub fn freshness(self) -> LiveGpuFreshness {
        self.freshness
    }
}

/// A value copy of the bounded already settled ledger. The last attempted
/// outcome (which can be pending/skipped/refused) and the last genuine
/// calibrated sample stay separate. No runtime session identity is exported.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LiveGpuMetrics {
    pub state: LiveGpuState,
    pub backend: Option<Backend>,
    pub latest_attempt: Option<LiveGpuAttempt>,
    pub latest_calibrated: Option<LiveGpuInterval>,
}
pub(super) fn gpu_route(kind: Kind) -> OwnedGpuRoute {
    match kind {
        Kind::Original => OwnedGpuRoute::Original,
        Kind::Cold => OwnedGpuRoute::Cold,
        Kind::Warm => OwnedGpuRoute::Warm,
    }
}
fn gpu_receipt(receipt: Submission) -> OwnedGpuReceipt {
    OwnedGpuReceipt {
        frame_id: receipt.frame(),
        revision: receipt.revision(),
        route: gpu_route(receipt.kind()),
    }
}

impl LiveGpuMetrics {
    pub(super) fn silent(state: LiveGpuState, backend: Option<Backend>) -> Self {
        Self {
            state,
            backend,
            latest_attempt: None,
            latest_calibrated: None,
        }
    }

    /// Convert only the existing settled owner projection to the separate
    /// optional IPC snapshot. A poisoned or internally inconsistent result
    /// cannot be published. No new query, poll or native authority.
    pub(super) fn wire_snapshot(self, receipt: Submission) -> Option<OwnedGpuSnapshot> {
        let capture_state = match self.state {
            LiveGpuState::Disabled => OwnedGpuCaptureState::Disabled,
            LiveGpuState::OwnerPoisoned => return None,
            LiveGpuState::WaitingForAuto => OwnedGpuCaptureState::WaitingForAuto,
            LiveGpuState::Collecting => OwnedGpuCaptureState::Collecting,
            LiveGpuState::ActiveTarget => OwnedGpuCaptureState::ActiveTarget,
            LiveGpuState::AttemptCap => OwnedGpuCaptureState::AttemptCap,
            LiveGpuState::OwnerStopped => OwnedGpuCaptureState::OwnerStopped,
            LiveGpuState::Retired(_) => OwnedGpuCaptureState::Retired,
        };
        let latest_attempt = match self.latest_attempt {
            Some(attempt) => Some(OwnedGpuAttempt {
                ordinal: u8::try_from(attempt.ordinal).ok()?,
                intended_frame: attempt.intended_frame,
                accepted: attempt.accepted.map(gpu_receipt),
                outcome: match attempt.outcome {
                    RawGpuOutcome::Interval { .. } => OwnedGpuAttemptOutcome::Calibrated,
                    RawGpuOutcome::Pending => OwnedGpuAttemptOutcome::Pending,
                    RawGpuOutcome::Discarded { .. } => OwnedGpuAttemptOutcome::Discarded,
                    RawGpuOutcome::Skipped { .. } => OwnedGpuAttemptOutcome::Skipped,
                    RawGpuOutcome::Unavailable { .. } => OwnedGpuAttemptOutcome::Unavailable,
                },
            }),
            None => None,
        };
        let latest_calibrated = match self.latest_calibrated {
            Some(interval) => {
                let accepted = interval.receipt();
                let raw = interval.sample();
                if raw.frame != accepted.frame() {
                    return None;
                }
                let sample = OwnedGpuSample {
                    frame_id: accepted.frame(),
                    revision: accepted.revision(),
                    route: gpu_route(accepted.kind()),
                    start_tick: raw.start_tick,
                    end_tick: raw.end_tick,
                    frequency_hz: raw.frequency_hz,
                    freshness: match interval.freshness() {
                        LiveGpuFreshness::ExactAcceptedFrame => {
                            OwnedGpuFreshness::ExactAcceptedFrame
                        }
                        LiveGpuFreshness::EarlierSameRevisionAndRoute => {
                            OwnedGpuFreshness::EarlierSameRevisionAndRoute
                        }
                        LiveGpuFreshness::Historical => OwnedGpuFreshness::Historical,
                    },
                };
                if sample.elapsed_ns() != Some(interval.elapsed_ns()) {
                    return None;
                }
                Some(sample)
            }
            None => None,
        };
        let snapshot = OwnedGpuSnapshot {
            frame_id: receipt.frame(),
            revision: receipt.revision(),
            route: gpu_route(receipt.kind()),
            backend: self.backend.map(|backend| match backend {
                Backend::Hardware => OwnedGpuBackend::Hardware,
                Backend::Warp => OwnedGpuBackend::Warp,
            }),
            capture_state,
            latest_attempt,
            latest_calibrated,
        };
        snapshot.is_valid().then_some(snapshot)
    }

    /// Closed local diagnostic receipt, not the RuntimeOwner wire protocol.
    /// Call outside the measured owner callback. Noncalibrated outcomes have
    /// no duration fields, not fabricated zeros.
    pub fn write_local(self, mut out: impl Write) -> std::io::Result<()> {
        let state = match self.state {
            LiveGpuState::Disabled => "disabled",
            LiveGpuState::OwnerPoisoned => "owner_poisoned",
            LiveGpuState::WaitingForAuto => "waiting_for_auto",
            LiveGpuState::Collecting => "collecting",
            LiveGpuState::ActiveTarget => "active_target",
            LiveGpuState::AttemptCap => "attempt_cap",
            LiveGpuState::OwnerStopped => "owner_stopped",
            LiveGpuState::Retired(_) => "retired",
        };
        let backend = match self.backend {
            Some(Backend::Hardware) => "hardware",
            Some(Backend::Warp) => "warp",
            None => "none",
        };
        write!(
            out,
            "OWNED_EXPOSURE_LIVE_GPU scope=owned_exposure_graph_only_no_present backend={backend} state={state} effects_applied=false game=0"
        )?;
        if let LiveGpuState::Retired(reason) = self.state {
            write!(out, " capture_unavailable={reason:?}")?;
        }
        let route = |kind| match kind {
            Kind::Original => "original",
            Kind::Cold => "cold",
            Kind::Warm => "warm",
        };
        if let Some(attempt) = self.latest_attempt {
            write!(
                out,
                " attempt={} intended_frame={} accepted={}",
                attempt.ordinal,
                attempt.intended_frame,
                attempt.accepted.is_some()
            )?;
            if let Some(accepted) = attempt.accepted {
                write!(
                    out,
                    " attempt_accepted_frame={} attempt_revision={} attempt_route={}",
                    accepted.frame(),
                    accepted.revision(),
                    route(accepted.kind())
                )?;
            }
            match attempt.outcome {
                RawGpuOutcome::Interval { .. } => write!(out, " attempt_status=calibrated")?,
                RawGpuOutcome::Pending => write!(out, " attempt_status=pending")?,
                RawGpuOutcome::Discarded { reason } => {
                    write!(out, " attempt_status=discarded attempt_reason={reason:?}")?;
                }
                RawGpuOutcome::Skipped { reason } => {
                    write!(out, " attempt_status=skipped attempt_reason={reason:?}")?;
                }
                RawGpuOutcome::Unavailable { reason } => {
                    write!(out, " attempt_status=unavailable attempt_reason={reason:?}")?;
                }
            }
        } else {
            write!(out, " attempt_status=none")?;
        }
        if let Some(interval) = self.latest_calibrated {
            let freshness = match interval.freshness() {
                LiveGpuFreshness::ExactAcceptedFrame => "exact_accepted_frame",
                LiveGpuFreshness::EarlierSameRevisionAndRoute => "earlier_same_revision_and_route",
                LiveGpuFreshness::Historical => "historical",
            };
            let receipt = interval.receipt();
            let sample = interval.sample();
            write!(
                out,
                " sample_status=calibrated sample_frame={} sample_revision={} sample_route={} sample_freshness={} sample_start_tick={} sample_end_tick={} sample_hz={} sample_elapsed_ns={}",
                receipt.frame(),
                receipt.revision(),
                route(receipt.kind()),
                freshness,
                sample.start_tick,
                sample.end_tick,
                sample.frequency_hz,
                interval.elapsed_ns(),
            )?;
        } else {
            write!(out, " sample_status=unavailable")?;
        }
        writeln!(out)?;
        out.flush()
    }
}

/// Private ledger has exactly one optional GraphProfiler, FIFO pending indices
/// and finite preallocated rows. Native ring identity never leaves this module.
pub(super) struct Capture<'ctx> {
    ring: Option<GraphProfiler<'ctx>>,
    unavailable: QueryUnavailable,
    adapter: AdapterInfo,
    backend: Backend,
    target: u8,
    active: u8,
    stop: Stop,
    current: Option<Attempt>,
    attempts: Vec<Attempt>,
    pending: VecDeque<usize>,
}
impl<'ctx> Capture<'ctx> {
    /// # Safety: caller owns this one actual graph and never opens another
    /// disjoint bracket on its serialized immediate context.
    pub(super) unsafe fn new(
        graph: &GraphExecutor<'ctx>,
        device: &ID3D11Device,
        backend: Backend,
        target: u8,
    ) -> Result<Self, Error> {
        if !(1..=MAX_ACTIVE).contains(&target) {
            return Err(Error::ProfileCapture);
        }
        let adapter = adapter(device, backend)?;
        let mut attempts = Vec::new();
        attempts
            .try_reserve_exact(MAX_ATTEMPTS)
            .map_err(|_| Error::Capacity)?;
        let mut pending = VecDeque::new();
        pending
            .try_reserve_exact(SLOTS)
            .map_err(|_| Error::Capacity)?;
        let (ring, unavailable) = match unsafe { graph.create_profiler(&[OFF, COLD, WARM], SLOTS) }
        {
            Ok(ring) if ring.plan().keys().eq(keys()) => {
                (Some(ring), QueryUnavailable::SubmissionUnavailable)
            }
            Ok(_) => (None, QueryUnavailable::SubmissionUnavailable),
            Err(e) => (None, init_reason(e)),
        };
        Ok(Self {
            ring,
            unavailable,
            adapter,
            backend,
            target,
            active: 0,
            stop: Stop::Waiting,
            current: None,
            attempts,
            pending,
        })
    }
    /// Begin on the first actual Auto candidate. No pre-active idle capture or
    /// hidden query work. During collection record every attempted route; a
    /// refused candidate may reuse its next runtime frame, but not our ordinal.
    pub(super) fn begin(&mut self, frame: u64, kind: Option<Kind>) {
        if self.stop == Stop::Waiting && matches!(kind, Some(Kind::Cold | Kind::Warm)) {
            self.stop = Stop::Collecting;
        }
        if self.stop != Stop::Collecting {
            return;
        }
        if self.current.is_some() || self.attempts.len() >= MAX_ATTEMPTS {
            self.stop = Stop::AttemptCap;
            return;
        }
        self.current = Some(Attempt {
            intended: frame,
            kind,
            accepted: None,
            timing: None,
            raw: [unavailable_pass(); LANES],
            aggregate: unavailable_pass(),
            rejection: None,
        });
    }
    fn set_timing(&mut self, timing: ProfileSubmission) {
        if let Some(row) = &mut self.current {
            row.timing = Some(timing);
        }
    }
    /// Use the actual graph-owned profiler only while collecting a real
    /// attempt. Admission Full/Unavailable must not change actual graph work.
    unsafe fn execute<'frame>(
        &mut self,
        graph: &'frame mut GraphExecutor<'ctx>,
        which: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        arena: Option<&'frame OwnedResources>,
        resources: &'frame [NativeBinding<'frame>],
    ) -> Result<Receipt<'frame>, Error> {
        if self.current.is_some()
            && let Some(ring) = &mut self.ring
        {
            match unsafe {
                graph.execute_profiled_frame(which, epoch, submission, arena, resources, ring)
            } {
                Ok(receipt) => {
                    let timing = receipt.timing();
                    self.set_timing(timing);
                    if let FrameStatus::DeviceLost(hr) = timing.status() {
                        return Err(Error::Native(hr));
                    }
                    Ok(Receipt::Profiled(receipt))
                }
                Err(error) => {
                    if let ProfileError::Graph {
                        timing: Some(timing),
                        ..
                    } = &error
                    {
                        self.set_timing(*timing);
                    }
                    Err(Error::Profile(error))
                }
            }
        } else {
            Ok(Receipt::Plain(unsafe {
                graph.execute_frame(which, epoch, submission, arena, resources)
            }?))
        }
    }
    fn fill(row: &mut Attempt, outcome: RawGpuOutcome) {
        row.raw = [outcome; LANES];
        row.aggregate = outcome;
    }
    /// Called only after the actual RuntimeOwner return (and real consumer),
    /// never when the raw native marker submission alone is returned.
    pub(super) fn settle(&mut self, accepted: Option<Submission>) {
        let Some(mut row) = self.current.take() else {
            return;
        };
        let valid_accept =
            accepted.filter(|r| r.frame() == row.intended && Some(r.kind()) == row.kind);
        row.accepted = valid_accept;
        let mut recorded = false;
        let mut correlation = accepted.is_some() && valid_accept.is_none();
        if let Some(timing) = row.timing {
            if self
                .ring
                .as_ref()
                .is_none_or(|r| r.owner() != timing.owner())
                || timing.frame().get() != row.intended
            {
                correlation = true;
            } else {
                recorded = timing.admission() == Admission::Recorded;
                if row.kind == Some(Kind::Original) && recorded {
                    correlation = true;
                }
            }
        }
        if row.kind.is_none() {
            Self::fill(&mut row, skipped(SkipReason::Unsupported));
        } else if row.accepted.is_none() || correlation {
            Self::fill(&mut row, unavailable_pass());
        } else if let Some(t) = row.timing {
            let outcome = match t.admission() {
                Admission::Recorded => RawGpuOutcome::Pending,
                Admission::NoDispatch => skipped(SkipReason::NoDispatch),
                Admission::Full => skipped(SkipReason::RingFull),
                Admission::DuplicateOrOlder => skipped(SkipReason::DuplicateOrOlder),
                Admission::Unavailable => {
                    unavailable(if let FrameStatus::DeviceLost(hr) = t.status() {
                        unavailable_native(hr, false)
                    } else {
                        self.unavailable
                    })
                }
            };
            Self::fill(&mut row, outcome);
        } else {
            let outcome = if row.kind == Some(Kind::Original) {
                skipped(SkipReason::NoDispatch)
            } else {
                unavailable(self.unavailable)
            };
            Self::fill(&mut row, outcome);
        }
        let index = self.attempts.len();
        if row.accepted.is_some_and(|r| r.kind() != Kind::Original) {
            self.active += 1;
        }
        self.attempts.push(row);
        if recorded {
            if self.pending.len() >= SLOTS {
                correlation = true;
                Self::fill(&mut self.attempts[index], unavailable_pass());
            } else {
                self.pending.push_back(index);
            }
        }
        if correlation {
            self.retire(QueryUnavailable::SubmissionUnavailable);
        }
        if self.active >= self.target {
            self.stop = Stop::ActiveTarget;
        } else if self.attempts.len() >= MAX_ATTEMPTS {
            self.stop = Stop::AttemptCap;
        }
    }
    fn retire(&mut self, reason: QueryUnavailable) {
        for index in self.pending.drain(..) {
            let row = &mut self.attempts[index];
            if row.accepted.is_some() {
                Self::fill(row, unavailable(reason));
            }
        }
        self.ring = None;
        self.unavailable = match reason {
            QueryUnavailable::AbandonedNativeQueryFailure { hresult } => {
                QueryUnavailable::NativeQueriesUnavailable { hresult }
            }
            other => other,
        };
    }
    fn complete(row: &mut Attempt, receipt: FrameReceipt) -> bool {
        let Some(t) = row.timing else {
            return false;
        };
        if receipt.owner() != t.owner()
            || receipt.frame() != t.frame()
            || !receipt.passes().map(|p| p.key).eq(keys())
        {
            return false;
        }
        if row.accepted.is_none() {
            return true;
        } // unacknowledged tombstone, never numeric
        let aggregate = receipt.aggregate();
        match aggregate {
            Aggregate::Interval(a) => {
                if t.status() != FrameStatus::Complete
                    || a.frame != row.intended
                    || a.elapsed_ns().is_none()
                {
                    return false;
                }
                let mut last = a.start_tick;
                for (i, p) in receipt.passes().enumerate() {
                    let PassTiming::Interval(s) = p.timing else {
                        return false;
                    };
                    if !exact_sample_contains(a, s) || last > s.start_tick {
                        return false;
                    }
                    last = s.end_tick;
                    row.raw[i] = raw_pass(p.timing);
                }
                row.aggregate = raw_aggregate(aggregate);
            }
            Aggregate::Discarded(reason) => {
                for (i, p) in receipt.passes().enumerate() {
                    if p.timing != PassTiming::Discarded(reason) {
                        return false;
                    }
                    row.raw[i] = raw_pass(p.timing);
                }
                row.aggregate = raw_aggregate(aggregate);
                row.rejection = Some(reason);
            }
        }
        true
    }
    /// One actual oldest DONOTFLUSH query poll after the owner has returned.
    /// Failure quarantines only diagnostics, not the next ordinary graph call.
    pub(super) fn poll(&mut self) {
        if self.pending.is_empty() {
            if self
                .ring
                .as_ref()
                .is_some_and(|ring| ring.pending_count() != 0)
            {
                self.retire(QueryUnavailable::SubmissionUnavailable);
            }
            return;
        }
        let Some(ring) = &mut self.ring else {
            self.retire(QueryUnavailable::SubmissionUnavailable);
            return;
        };
        match ring.poll_oldest() {
            FramePoll::Pending { frame } => {
                let i = self.pending[0];
                if self.attempts[i].timing.is_none_or(|t| t.frame() != frame) {
                    self.retire(QueryUnavailable::SubmissionUnavailable);
                }
            }
            FramePoll::Completed(receipt) => {
                let i = self.pending[0];
                let ok = Self::complete(&mut self.attempts[i], receipt);
                if ok {
                    self.pending.pop_front();
                } else {
                    self.retire(QueryUnavailable::SubmissionUnavailable);
                }
            }
            FramePoll::Unavailable { hresult, abandoned } => {
                let reason = if abandoned == self.pending.len() {
                    unavailable_native(hresult, true)
                } else {
                    QueryUnavailable::SubmissionUnavailable
                };
                self.retire(reason);
            }
            FramePoll::Empty | FramePoll::CorrelationLost { .. } | FramePoll::Quarantined => {
                self.retire(QueryUnavailable::SubmissionUnavailable)
            }
        }
    }
    pub(super) fn backend(&self) -> Backend {
        self.backend
    }

    /// Project only existing accepted, correlated aggregate receipts. No new
    /// native call, query poll, allocation or wait. All rows are bounded by
    /// MAX_ATTEMPTS; a rejected/pending row cannot yield a numeric interval.
    pub(super) fn live_metrics(&self, latest: Option<Submission>) -> LiveGpuMetrics {
        let state = if self.ring.is_none() {
            LiveGpuState::Retired(self.unavailable)
        } else {
            match self.stop {
                Stop::Waiting => LiveGpuState::WaitingForAuto,
                Stop::Collecting => LiveGpuState::Collecting,
                Stop::ActiveTarget => LiveGpuState::ActiveTarget,
                Stop::AttemptCap => LiveGpuState::AttemptCap,
                Stop::OwnerStopped => LiveGpuState::OwnerStopped,
            }
        };
        let latest_attempt = self.attempts.last().map(|row| LiveGpuAttempt {
            ordinal: self.attempts.len() - 1,
            intended_frame: row.intended,
            accepted: row.accepted,
            outcome: row.aggregate,
        });
        let latest_calibrated = self.attempts.iter().rev().find_map(|row| {
            let accepted = row.accepted.filter(|r| {
                r.frame() == row.intended
                    && Some(r.kind()) == row.kind
                    && r.kind() != Kind::Original
            })?;
            let timing = row.timing?;
            if timing.admission() != Admission::Recorded
                || timing.status() != FrameStatus::Complete
                || timing.frame().get() != accepted.frame()
            {
                return None;
            }
            let RawGpuOutcome::Interval {
                start_tick,
                end_tick,
                frequency_hz,
            } = row.aggregate
            else {
                return None;
            };
            // Only complete() writes an interval here after the actual ring
            // owner's same-frame aggregate and all ordered lanes qualified.
            let sample = Sample {
                frame: accepted.frame(),
                start_tick,
                end_tick,
                frequency_hz,
            };
            let elapsed_ns = sample.elapsed_ns()?;
            let freshness = match latest {
                Some(r) if self.ring.is_some() && r == accepted => {
                    LiveGpuFreshness::ExactAcceptedFrame
                }
                Some(r)
                    if self.ring.is_some()
                        && r.frame() > accepted.frame()
                        && r.revision() == accepted.revision()
                        && r.kind() == accepted.kind() =>
                {
                    LiveGpuFreshness::EarlierSameRevisionAndRoute
                }
                _ => LiveGpuFreshness::Historical,
            };
            Some(LiveGpuInterval {
                receipt: accepted,
                sample,
                elapsed_ns,
                freshness,
            })
        });
        LiveGpuMetrics {
            state,
            backend: Some(self.backend),
            latest_attempt,
            latest_calibrated,
        }
    }

    /// Emit one bounded report only after the live owner loop has stopped.
    /// Existing accepted frames already submitted Flush; optional shutdown
    /// polling doesn't flush or wait on a query, and has a cooperative bound.
    pub(super) fn write_report(mut self, mut out: impl Write) -> Result<(), Error> {
        if matches!(self.stop, Stop::Waiting | Stop::Collecting) {
            self.stop = Stop::OwnerStopped;
        }
        let deadline = Instant::now() + Duration::from_millis(100);
        while !self.pending.is_empty() && Instant::now() < deadline {
            self.poll();
            if !self.pending.is_empty() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        if !self.pending.is_empty() {
            self.retire(QueryUnavailable::UnresolvedTeardownTimeout);
        }
        let mut rows = Vec::with_capacity(self.attempts.len() * LANES);
        for (i, r) in self.attempts.iter().enumerate() {
            for (pass, outcome) in r.raw.iter().copied().enumerate() {
                rows.push(RawGpuSample {
                    effect: EffectId::G01,
                    frame_index: i as u64,
                    pass_index: pass as u8,
                    outcome,
                });
            }
        }
        let lab = if rows.is_empty() {
            LabReport::unavailable(LabUnavailable::NotCollected)
        } else {
            LabReport::reported(self.adapter, &rows).map_err(|_| Error::ProfileCapture)?
        };
        let json = export_json(
            &RuntimeReport::unavailable(RuntimeUnavailable::NotRead),
            &lab,
            None,
        )
        .map_err(|_| Error::ProfileCapture)?;
        let accepted_active = self
            .attempts
            .iter()
            .filter(|r| r.accepted.is_some_and(|r| r.kind() != Kind::Original))
            .count();
        writeln!(out,"OWNED_EXPOSURE_PROFILE attempts={} accepted_active={} target={} stop={:?} aggregate_scope=graph_only_no_present",self.attempts.len(),accepted_active,self.target,self.stop).map_err(|_|Error::ProfileCapture)?;
        for (i, row) in self.attempts.iter().enumerate() {
            let accepted = row.accepted;
            write!(
                out,
                "OWNED_EXPOSURE_AGGREGATE attempt={} accepted={} intended_frame={}",
                i,
                accepted.is_some(),
                row.intended
            )
            .map_err(|_| Error::ProfileCapture)?;
            if let Some(r) = accepted {
                write!(out, " frame={} revision={}", r.frame(), r.revision())
                    .map_err(|_| Error::ProfileCapture)?;
            }
            match row.aggregate {
                RawGpuOutcome::Interval {
                    start_tick,
                    end_tick,
                    frequency_hz,
                } => write!(
                    out,
                    " status=interval start_tick={start_tick} end_tick={end_tick} hz={frequency_hz}"
                ),
                RawGpuOutcome::Discarded { reason } => {
                    write!(out, " status=discarded reason={reason:?}")
                }
                RawGpuOutcome::Skipped { reason } => {
                    write!(out, " status=skipped reason={reason:?}")
                }
                RawGpuOutcome::Unavailable { reason } => {
                    write!(out, " status=unavailable reason={reason:?}")
                }
                RawGpuOutcome::Pending => write!(out, " status=pending"),
            }
            .map_err(|_| Error::ProfileCapture)?;
            if let Some(reason) = row.rejection {
                write!(out, " native_reject={reason:?}").map_err(|_| Error::ProfileCapture)?;
            }
            if let Some(t) = row.timing {
                write!(
                    out,
                    " admission={:?} native_status={:?}",
                    t.admission(),
                    t.status()
                )
                .map_err(|_| Error::ProfileCapture)?;
            }
            writeln!(out).map_err(|_| Error::ProfileCapture)?;
        }
        out.write_all(b"OWNED_EXPOSURE_DIAGNOSTICS_JSON ")
            .and_then(|_| out.write_all(&json))
            .and_then(|_| out.write_all(b"\n"))
            .and_then(|_| out.flush())
            .map_err(|_| Error::ProfileCapture)
    }
}

pub(super) enum Receipt<'frame> {
    Plain(NativeFrameReceipt<'frame>),
    Profiled(ProfiledFrame<'frame>),
}
impl Receipt<'_> {
    pub(super) fn native(&self) -> &NativeFrameReceipt<'_> {
        match self {
            Self::Plain(r) => r,
            Self::Profiled(r) => r.native(),
        }
    }
}
/// # Safety: actual same owned graph, current source and exclusive serialized
/// native graph context, with at most this one profiling bracket.
pub(super) unsafe fn execute<'frame, 'ctx>(
    capture: Option<&mut Capture<'ctx>>,
    graph: &'frame mut GraphExecutor<'ctx>,
    which: PlanId,
    epoch: GraphEpoch,
    submission: u64,
    arena: Option<&'frame OwnedResources>,
    resources: &'frame [NativeBinding<'frame>],
) -> Result<Receipt<'frame>, Error> {
    if let Some(capture) = capture {
        unsafe { capture.execute(graph, which, epoch, submission, arena, resources) }
    } else {
        Ok(Receipt::Plain(unsafe {
            graph.execute_frame(which, epoch, submission, arena, resources)
        }?))
    }
}
