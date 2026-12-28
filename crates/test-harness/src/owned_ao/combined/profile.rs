//! One optional, finite real combined-graph marker capture. The single
//! native ring measures only the equal BothCold/BothWarm schedules; no
//! projection from a different route, game session or consumer interval.
use super::*;
use crate::owned_timing_projection::{exact_sample_contains, raw_pass, unavailable_pass};
use gge_ipc::diagnostics::{
    AdapterClass, AdapterInfo, Backend, FeatureLevel, LabReport, LabUnavailable, QueryUnavailable,
    RawGpuOutcome, RawGpuSample, RuntimeReport, RuntimeUnavailable, SkipReason, export_json,
};
use gge_presets::EffectId;
use gge_profiler::{
    d3d11::describe_adapter,
    frame_query::{
        Aggregate, FrameReceipt, FrameStatus, PassKey, PassTiming,
        d3d11::{Admission, FramePoll, InitError},
    },
    report::{Backend as NativeBackend, FeatureLevel as NativeFeature},
};
use std::{
    collections::VecDeque,
    io::Write,
    time::{Duration, Instant},
};

pub const MAX_COMBINED_PROFILE_FRAMES: u8 = 16;
const SLOTS: usize = 4;
const LANES: usize = 6;
fn keys() -> [PassKey; LANES] {
    std::array::from_fn(|i| PassKey::new(if i < 3 { 2 } else { 1 }, (i % 3) as u8).unwrap())
}
fn unavailable(reason: QueryUnavailable) -> RawGpuOutcome {
    RawGpuOutcome::Unavailable { reason }
}
fn skipped(reason: SkipReason) -> RawGpuOutcome {
    RawGpuOutcome::Skipped { reason }
}
fn native_unavailable(hr: i32, abandoned: bool) -> QueryUnavailable {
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
fn init_unavailable(reason: InitError) -> QueryUnavailable {
    match reason {
        InitError::SlotCount => QueryUnavailable::InitSlotCountOutOfRange,
        InitError::DeferredContext => QueryUnavailable::InitNotImmediateContext,
        InitError::MissingQuery => QueryUnavailable::InitMissingQuery,
        InitError::Native(hresult) if hresult < 0 => {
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

/// Counts only accepted owner frames while the explicit capture was open.
/// Excluded routes continue their real native work with no profile markers.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CombinedProfileProgress {
    pub target: u8,
    pub captured_both: u8,
    pub excluded_original: u64,
    pub excluded_ao: u64,
    pub excluded_auto: u64,
}
impl CombinedProfileProgress {
    pub fn target_reached(self) -> bool {
        self.captured_both == self.target
    }
}
#[derive(Clone, Copy, Debug)]
struct Attempt {
    frame: u64,
    route: Route,
    timing: Option<ProfileSubmission>,
}

/// One accepted immutable local submission and its separately qualified
/// graph-only marker outcomes, in actual native order G02 (0..2) then G01
/// (0..2). A raw query is not an output-consumer or game application receipt.
#[derive(Clone, Copy, Debug)]
pub struct CombinedProfileRow {
    submission: Submission,
    timing: Option<ProfileSubmission>,
    passes: [RawGpuOutcome; LANES],
    aggregate: RawGpuOutcome,
}
impl CombinedProfileRow {
    pub fn submission(self) -> Submission {
        self.submission
    }
    pub fn passes(self) -> [RawGpuOutcome; LANES] {
        self.passes
    }
    pub fn aggregate(self) -> RawGpuOutcome {
        self.aggregate
    }
    fn fill(&mut self, outcome: RawGpuOutcome) {
        self.passes = [outcome; LANES];
        self.aggregate = outcome;
    }
}

pub struct CombinedProfileReport {
    progress: CombinedProfileProgress,
    rows: Vec<CombinedProfileRow>,
    adapter: AdapterInfo,
    backend: Backend,
    retired: Option<QueryUnavailable>,
}
impl CombinedProfileReport {
    pub fn progress(&self) -> CombinedProfileProgress {
        self.progress
    }
    pub fn rows(&self) -> &[CombinedProfileRow] {
        &self.rows
    }
    /// Exact existing importable bounded diagnostic envelope. The whole
    /// native graph interval is deliberately not substituted for an effect
    /// pass or encoded as a sum; local aggregate receipt is separate.
    pub fn json(&self) -> Result<Vec<u8>, Error> {
        let mut samples = Vec::new();
        samples
            .try_reserve_exact(self.rows.len() * LANES)
            .map_err(|_| Error::Capacity)?;
        // Canonical existing schema order (effect, actual accepted frame,
        // stage), not native execution order.
        for (effect, offset) in [(EffectId::G01, 3), (EffectId::G02, 0)] {
            for row in &self.rows {
                for (i, outcome) in row.passes[offset..offset + 3].iter().copied().enumerate() {
                    samples.push(RawGpuSample {
                        effect,
                        frame_index: row.submission.frame(),
                        pass_index: i as u8,
                        outcome,
                    });
                }
            }
        }
        let lab = if samples.is_empty() {
            LabReport::unavailable(LabUnavailable::NotCollected)
        } else {
            LabReport::reported(self.adapter, &samples).map_err(|_| Error::ProfileCapture)?
        };
        export_json(
            &RuntimeReport::unavailable(RuntimeUnavailable::NotRead),
            &lab,
            None,
        )
        .map_err(|_| Error::ProfileCapture)
    }

    /// Bounded local graph-only aggregate receipt, separate from the
    /// unchanged importable JSON. No native ring/session ID or duration
    /// for anything except one calibrated accepted interval.
    pub fn write_aggregates(&self, mut out: impl Write) -> std::io::Result<()> {
        let backend = match self.backend {
            Backend::Warp => "warp",
            Backend::Hardware => "hardware",
        };
        write!(
            out,
            "OWNED_COMBINED_PROFILE scope=owned_ao_auto_graph_only_no_present backend={backend} target={} captured_both={} excluded_original={} excluded_ao={} excluded_auto={} target_reached={} effects_applied=false game=0",
            self.progress.target,
            self.progress.captured_both,
            self.progress.excluded_original,
            self.progress.excluded_ao,
            self.progress.excluded_auto,
            self.progress.target_reached(),
        )?;
        if let Some(reason) = self.retired {
            write!(out, " capture_unavailable={reason:?}")?;
        }
        writeln!(out)?;
        for row in &self.rows {
            let r = row.submission;
            let meter = match r.route() {
                Route::AoAuto {
                    meter: MeterMode::Cold,
                    ..
                } => "cold",
                Route::AoAuto {
                    meter: MeterMode::Warm,
                    ..
                } => "warm",
                _ => return Err(std::io::ErrorKind::InvalidData.into()),
            };
            write!(
                out,
                "OWNED_COMBINED_AGGREGATE frame={} revision={} meter={meter}",
                r.frame(),
                r.revision()
            )?;
            match row.aggregate {
                RawGpuOutcome::Interval {
                    start_tick,
                    end_tick,
                    frequency_hz,
                } => {
                    let elapsed_ns = u128::from(
                        end_tick
                            .checked_sub(start_tick)
                            .ok_or(std::io::ErrorKind::InvalidData)?,
                    )
                    .checked_mul(1_000_000_000)
                    .and_then(|ns| ns.checked_div(u128::from(frequency_hz)))
                    .ok_or(std::io::ErrorKind::InvalidData)?;
                    write!(
                        out,
                        " status=interval start_tick={start_tick} end_tick={end_tick} hz={frequency_hz} elapsed_ns={elapsed_ns}"
                    )?;
                }
                RawGpuOutcome::Discarded { reason } => {
                    write!(out, " status=discarded reason={reason:?}")?
                }
                RawGpuOutcome::Skipped { reason } => {
                    write!(out, " status=skipped reason={reason:?}")?
                }
                RawGpuOutcome::Unavailable { reason } => {
                    write!(out, " status=unavailable reason={reason:?}")?
                }
                RawGpuOutcome::Pending => write!(out, " status=pending")?,
            }
            if let Some(t) = row.timing {
                write!(
                    out,
                    " admission={:?} native_status={:?}",
                    t.admission(),
                    t.status()
                )?;
            }
            writeln!(out)?;
        }
        out.flush()
    }
}

pub(super) struct Capture<'ctx> {
    ring: Option<GraphProfiler<'ctx>>,
    unavailable: QueryUnavailable,
    adapter: AdapterInfo,
    backend: Backend,
    progress: CombinedProfileProgress,
    rows: Vec<CombinedProfileRow>,
    pending: VecDeque<usize>,
    current: Option<Attempt>,
}
impl<'ctx> Capture<'ctx> {
    /// SAFETY: this exact exclusive serialized native Lab context owns the
    /// graph; no other profiling bracket is open or may interleave.
    pub(super) unsafe fn new(
        graph: &GraphExecutor<'ctx>,
        device: &ID3D11Device,
        backend: Backend,
        target: u8,
    ) -> Result<Self, Error> {
        if !(1..=MAX_COMBINED_PROFILE_FRAMES).contains(&target) {
            return Err(Error::ProfileCapture);
        }
        let adapter = adapter(device, backend)?;
        let mut rows = Vec::new();
        rows.try_reserve_exact(usize::from(target))
            .map_err(|_| Error::Capacity)?;
        let mut pending = VecDeque::new();
        pending
            .try_reserve_exact(SLOTS)
            .map_err(|_| Error::Capacity)?;
        let (ring, unavailable) =
            match unsafe { graph.create_profiler(&[BOTH_COLD, BOTH_WARM], SLOTS) } {
                Ok(ring) if ring.plan().keys().eq(keys()) => {
                    (Some(ring), QueryUnavailable::SubmissionUnavailable)
                }
                Ok(_) => return Err(Error::ProfileCapture),
                Err(ProfileError::RingInit(reason)) => (None, init_unavailable(reason)),
                Err(reason) => return Err(Error::Profile(reason)),
            };
        Ok(Self {
            ring,
            unavailable,
            adapter,
            backend,
            progress: CombinedProfileProgress {
                target,
                ..Default::default()
            },
            rows,
            pending,
            current: None,
        })
    }

    pub(super) fn progress(&self) -> CombinedProfileProgress {
        self.progress
    }

    fn begin(&mut self, frame: u64, route: Route) -> Result<(), Error> {
        if self.current.is_some() {
            return Err(Error::ProfileCapture);
        }
        if !self.progress.target_reached() && matches!(route, Route::AoAuto { .. }) {
            self.current = Some(Attempt {
                frame,
                route,
                timing: None,
            });
        }
        Ok(())
    }

    unsafe fn execute<'frame>(
        &mut self,
        graph: &'frame mut GraphExecutor<'ctx>,
        route: Route,
        epoch: GraphEpoch,
        frame: u64,
        arena: Option<&'frame OwnedResources>,
        resources: &'frame [NativeBinding<'frame>],
    ) -> Result<Receipt<'frame>, Error> {
        self.begin(frame, route)?;
        let which = route.plan();
        if let (Some(attempt), Some(ring)) = (&mut self.current, &mut self.ring) {
            // The producer uploads precede this exact graph bracket, and
            // the actual independent output consumer follows End.
            let receipt = unsafe {
                graph.execute_profiled_frame(which, epoch, frame, arena, resources, ring)
            }
            .map_err(Error::Profile)?;
            let timing = receipt.timing();
            attempt.timing = Some(timing);
            if let FrameStatus::DeviceLost(hr) = timing.status() {
                return Err(Error::Native(hr));
            }
            Ok(Receipt::Profiled(receipt))
        } else {
            Ok(Receipt::Plain(unsafe {
                graph.execute_frame(which, epoch, frame, arena, resources)
            }?))
        }
    }

    /// Real native or protocol failure is terminal for the Lab. Do not keep
    /// a failed candidate's marker attempt as numeric accepted evidence.
    pub(super) fn reject_current(&mut self) {
        self.current = None;
        self.retire(QueryUnavailable::SubmissionUnavailable);
    }

    /// No row is recorded until the actual output Copy/Flush/health and
    /// exact RuntimeOwner acceptance completed and updated Lab::last.
    pub(super) fn settle(&mut self, accepted: Submission) -> Result<(), Error> {
        let Some(attempt) = self.current.take() else {
            if self.progress.target_reached() {
                return Ok(());
            }
            let count = match accepted.route() {
                Route::Original => &mut self.progress.excluded_original,
                Route::Ao { .. } => &mut self.progress.excluded_ao,
                Route::Auto { .. } => &mut self.progress.excluded_auto,
                Route::AoAuto { .. } => return Err(Error::ProfileCapture),
            };
            *count = count.checked_add(1).ok_or(Error::Capacity)?;
            return Ok(());
        };
        if self.progress.target_reached()
            || attempt.frame != accepted.frame()
            || attempt.route != accepted.route()
            || !matches!(accepted.route(), Route::AoAuto { .. })
            || accepted.ao_unavailable().is_some()
            || accepted.g01_unavailable().is_some()
            || self
                .rows
                .last()
                .is_some_and(|row| row.submission.frame() >= accepted.frame())
        {
            self.retire(QueryUnavailable::SubmissionUnavailable);
            return Err(Error::ProfileCapture);
        }
        let mut correlation = false;
        let mut recorded = false;
        let outcome = match attempt.timing {
            Some(t)
                if self.ring.as_ref().is_some_and(|r| r.owner() == t.owner())
                    && t.frame().get() == accepted.frame()
                    && t.status() == FrameStatus::Complete =>
            {
                match t.admission() {
                    Admission::Recorded => {
                        recorded = true;
                        RawGpuOutcome::Pending
                    }
                    Admission::Full => skipped(SkipReason::RingFull),
                    Admission::Unavailable => unavailable(self.unavailable),
                    // A true Both plan cannot be no-dispatch or replayed.
                    Admission::NoDispatch | Admission::DuplicateOrOlder => {
                        correlation = true;
                        unavailable_pass()
                    }
                }
            }
            Some(_) => {
                correlation = true;
                unavailable_pass()
            }
            None if self.ring.is_none() => unavailable(self.unavailable),
            None => {
                correlation = true;
                unavailable_pass()
            }
        };
        let row = CombinedProfileRow {
            submission: accepted,
            timing: attempt.timing,
            passes: [outcome; LANES],
            aggregate: outcome,
        };
        let index = self.rows.len();
        self.rows.push(row);
        self.progress.captured_both += 1;
        if recorded {
            if self.pending.len() >= SLOTS {
                correlation = true;
                self.rows[index].fill(unavailable_pass());
            } else {
                self.pending.push_back(index);
            }
        }
        if correlation
            || self
                .ring
                .as_ref()
                .is_some_and(|r| r.pending_count() != self.pending.len())
        {
            self.retire(QueryUnavailable::SubmissionUnavailable);
        }
        Ok(())
    }

    fn retire(&mut self, reason: QueryUnavailable) {
        for index in self.pending.drain(..) {
            self.rows[index].fill(unavailable(reason));
        }
        self.ring = None;
        self.unavailable = match reason {
            QueryUnavailable::AbandonedNativeQueryFailure { hresult } => {
                QueryUnavailable::NativeQueriesUnavailable { hresult }
            }
            other => other,
        };
    }

    fn complete(row: &mut CombinedProfileRow, receipt: FrameReceipt) -> bool {
        let Some(t) = row.timing else { return false };
        if receipt.owner() != t.owner()
            || receipt.frame() != t.frame()
            || t.frame().get() != row.submission.frame()
            || t.admission() != Admission::Recorded
            || t.status() != FrameStatus::Complete
            || !receipt.passes().map(|p| p.key).eq(keys())
        {
            return false;
        }
        let aggregate = receipt.aggregate();
        let mut passes = [unavailable_pass(); LANES];
        match aggregate {
            Aggregate::Interval(a) => {
                if a.frame != row.submission.frame() || a.elapsed_ns().is_none() {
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
                    passes[i] = raw_pass(p.timing);
                }
                row.aggregate = raw_pass(PassTiming::Interval(a));
            }
            Aggregate::Discarded(reason) => {
                for (i, p) in receipt.passes().enumerate() {
                    if p.timing != PassTiming::Discarded(reason) {
                        return false;
                    }
                    passes[i] = raw_pass(p.timing);
                }
                row.aggregate = raw_pass(PassTiming::Discarded(reason));
            }
        }
        row.passes = passes;
        true
    }

    /// At most one oldest nonblocking DONOTFLUSH poll before a later actual
    /// owner frame. The default unprofiled route does not call this.
    pub(super) fn poll(&mut self) {
        if self.pending.is_empty() {
            if self.ring.as_ref().is_some_and(|r| r.pending_count() != 0) {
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
                if self.rows[i].timing.is_none_or(|t| t.frame() != frame) {
                    self.retire(QueryUnavailable::SubmissionUnavailable);
                }
            }
            FramePoll::Completed(receipt) => {
                let i = self.pending[0];
                if Self::complete(&mut self.rows[i], receipt) {
                    self.pending.pop_front();
                } else {
                    self.retire(QueryUnavailable::SubmissionUnavailable);
                }
            }
            FramePoll::Unavailable { hresult, abandoned } => {
                let reason = if abandoned == self.pending.len() {
                    native_unavailable(hresult, true)
                } else {
                    QueryUnavailable::SubmissionUnavailable
                };
                self.retire(reason);
            }
            FramePoll::Empty | FramePoll::CorrelationLost { .. } | FramePoll::Quarantined => {
                self.retire(QueryUnavailable::SubmissionUnavailable);
            }
        }
        if self
            .ring
            .as_ref()
            .is_some_and(|r| r.pending_count() != self.pending.len())
        {
            self.retire(QueryUnavailable::SubmissionUnavailable);
        }
    }

    pub(super) fn finish(mut self) -> Result<CombinedProfileReport, Error> {
        if self.current.is_some() || self.rows.len() != usize::from(self.progress.captured_both) {
            return Err(Error::ProfileCapture);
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
        let retired = self.ring.is_none().then_some(self.unavailable);
        Ok(CombinedProfileReport {
            progress: self.progress,
            rows: self.rows,
            adapter: self.adapter,
            backend: self.backend,
            retired,
        })
    }
}

pub(super) enum Receipt<'frame> {
    Plain(NativeFrameReceipt<'frame>),
    Profiled(ProfiledFrame<'frame>),
}
impl Receipt<'_> {
    pub(super) fn native(&self) -> &NativeFrameReceipt<'_> {
        match self {
            Self::Plain(receipt) => receipt,
            Self::Profiled(receipt) => receipt.native(),
        }
    }
}

/// # Safety: same exclusive actual graph/owner context and native binding
/// contract as the ordinary checked graph, with at most this one bracket.
pub(super) unsafe fn execute<'frame, 'ctx>(
    capture: Option<&mut Capture<'ctx>>,
    graph: &'frame mut GraphExecutor<'ctx>,
    route: Route,
    epoch: GraphEpoch,
    frame: u64,
    arena: Option<&'frame OwnedResources>,
    resources: &'frame [NativeBinding<'frame>],
) -> Result<Receipt<'frame>, Error> {
    if let Some(capture) = capture {
        unsafe { capture.execute(graph, route, epoch, frame, arena, resources) }
    } else {
        Ok(Receipt::Plain(unsafe {
            graph.execute_frame(route.plan(), epoch, frame, arena, resources)
        }?))
    }
}
