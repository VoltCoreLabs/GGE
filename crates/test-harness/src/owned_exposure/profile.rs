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
use gge_ipc::diagnostics::{
    AdapterClass, AdapterInfo, Backend, FeatureLevel, LabReport, LabUnavailable, QueryUnavailable,
    RawGpuOutcome, RawGpuSample, RuntimeReport, RuntimeUnavailable, SkipReason, export_json,
};
use gge_presets::EffectId;
use gge_profiler::{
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

/// Private ledger has exactly one optional GraphProfiler, FIFO pending indices
/// and finite preallocated rows. Native ring identity never leaves this module.
pub(super) struct Capture<'ctx> {
    ring: Option<GraphProfiler<'ctx>>,
    unavailable: QueryUnavailable,
    adapter: AdapterInfo,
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
