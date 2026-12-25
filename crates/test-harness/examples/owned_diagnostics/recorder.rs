//! Bounded, report-local ledger. No native handle, runtime peer, path or clock.
//! Native adapter is the only production producer of query outcomes; pure tests
//! inject typed events to verify admission/correlation, not GPU execution.
use gge_ipc::diagnostics::{
    AdapterInfo, DiagnosticError, DiscardReason, LabReport, MAX_PASS_INDEX, MAX_RAW_SAMPLES,
    QueryUnavailable, RawGpuOutcome, RawGpuSample, SkipReason,
};
use gge_presets::EffectId;
use gge_profiler::{Discard, Poll};
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) const MAX_LANES: usize = 8;
pub(super) const MAX_PENDING: usize = 32;
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Pass {
    pub effect: EffectId,
    pub ordinal: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct FrameTicket {
    owner: u64,
    epoch: NonZeroU64,
    frame: u64,
}
impl FrameTicket {
    pub fn frame(self) -> u64 {
        self.frame
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    InvalidSetup,
    Allocation,
    Exhausted,
    ActiveFrame,
    StaleFrame,
    ForeignOrStaleTicket,
    UnknownPass,
    DuplicatePass,
    FailedFrame,
    IncompleteFrame,
    Correlation,
    #[cfg(all(windows, target_arch = "x86_64"))]
    Native(i32),
    #[cfg(all(windows, target_arch = "x86_64"))]
    ShaderPack,
    Diagnostic(DiagnosticError),
}

impl std::fmt::Display for Error {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "owned diagnostics: {self:?}")
    }
}
impl std::error::Error for Error {}

#[cfg(all(windows, target_arch = "x86_64"))]
impl From<windows::core::Error> for Error {
    fn from(value: windows::core::Error) -> Self {
        Self::Native(value.code().0)
    }
}

impl From<DiagnosticError> for Error {
    fn from(value: DiagnosticError) -> Self {
        Self::Diagnostic(value)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Admission {
    pub lane: usize,
    pub row: Option<usize>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RecordStatus {
    Queued,
    Skipped(SkipReason),
    Unavailable(QueryUnavailable),
    ReportFull,
}

#[derive(Clone, Copy)]
struct Active {
    ticket: FrameTicket,
    seen: u8,
    settled: u8,
    reserved: [Option<usize>; MAX_LANES],
    first_row: usize,
    failed: bool,
}
#[derive(Clone, Copy)]
struct Row {
    frame: u64,
    lane: usize,
    acknowledged: bool,
    recorded: bool,
    outcome: RawGpuOutcome,
}

struct Lane {
    pass: Pass,
    pending: [usize; MAX_PENDING],
    head: usize,
    used: usize,
}
impl Lane {
    fn new(pass: Pass) -> Self {
        Self {
            pass,
            pending: [0; MAX_PENDING],
            head: 0,
            used: 0,
        }
    }
    fn front(&self) -> Option<usize> {
        (self.used != 0).then(|| self.pending[self.head])
    }
    fn push(&mut self, row: usize, limit: usize) -> Result<(), Error> {
        if self.used >= limit || limit > MAX_PENDING {
            return Err(Error::Correlation);
        }
        self.pending[(self.head + self.used) % MAX_PENDING] = row;
        self.used += 1;
        Ok(())
    }
    fn pop(&mut self) -> Option<usize> {
        let row = self.front()?;
        self.head = (self.head + 1) % MAX_PENDING;
        self.used -= 1;
        Some(row)
    }
}

pub(super) struct Ledger {
    owner: u64,
    epoch: NonZeroU64,
    last_frame: Option<u64>,
    active: Option<Active>,
    lanes: Vec<Lane>,
    slots: usize,
    maximum_rows: usize,
    rows: Vec<Row>,
}

impl Ledger {
    pub fn new(
        epoch: NonZeroU64,
        passes: &[Pass],
        slots: usize,
        maximum_rows: usize,
    ) -> Result<Self, Error> {
        if passes.is_empty()
            || passes.len() > MAX_LANES
            || slots == 0
            || slots
                .checked_mul(passes.len())
                .is_none_or(|n| n > MAX_PENDING)
            || !(1..=MAX_RAW_SAMPLES).contains(&maximum_rows)
            || passes
                .iter()
                .enumerate()
                .any(|(i, pass)| pass.ordinal > MAX_PASS_INDEX || passes[..i].contains(pass))
        {
            return Err(Error::InvalidSetup);
        }
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .map_err(|_| Error::Exhausted)?;
        let mut lanes = Vec::new();
        lanes
            .try_reserve_exact(passes.len())
            .map_err(|_| Error::Allocation)?;
        lanes.extend(passes.iter().copied().map(Lane::new));
        let mut rows = Vec::new();
        rows.try_reserve_exact(maximum_rows)
            .map_err(|_| Error::Allocation)?;
        Ok(Self {
            owner,
            epoch,
            last_frame: None,
            active: None,
            lanes,
            slots,
            maximum_rows,
            rows,
        })
    }

    pub fn begin(&mut self, frame: u64) -> Result<FrameTicket, Error> {
        if self.active.is_some() {
            return Err(Error::ActiveFrame);
        }
        if self.last_frame.is_some_and(|last| frame <= last) {
            return Err(Error::StaleFrame);
        }
        let ticket = FrameTicket {
            owner: self.owner,
            epoch: self.epoch,
            frame,
        };
        self.last_frame = Some(frame);
        self.active = Some(Active {
            ticket,
            seen: 0,
            settled: 0,
            reserved: [None; MAX_LANES],
            first_row: self.rows.len(),
            failed: false,
        });
        Ok(ticket)
    }

    fn exact(&self, ticket: FrameTicket) -> Result<Active, Error> {
        self.active
            .filter(|active| active.ticket == ticket)
            .ok_or(Error::ForeignOrStaleTicket)
    }

    /// Consume each configured effect/pass at most once per exact real frame.
    /// Full report capacity stops sampling, never authorizes extra native work
    /// or silently evicts older rows/queued queries.
    pub fn admit(&mut self, ticket: FrameTicket, pass: Pass) -> Result<Admission, Error> {
        let active = self.exact(ticket)?;
        if active.failed {
            return Err(Error::FailedFrame);
        }
        let lane = self
            .lanes
            .iter()
            .position(|lane| lane.pass == pass)
            .ok_or(Error::UnknownPass)?;
        let bit = 1u8 << lane;
        if active.seen & bit != 0 {
            return Err(Error::DuplicatePass);
        }
        self.active.as_mut().expect("exact active").seen |= bit;
        let row = if self.rows.len() == self.maximum_rows {
            None
        } else {
            let at = self.rows.len();
            self.rows.push(Row {
                frame: ticket.frame,
                lane,
                acknowledged: false,
                recorded: false,
                outcome: RawGpuOutcome::Unavailable {
                    reason: QueryUnavailable::SubmissionUnavailable,
                },
            });
            Some(at)
        };
        self.active.as_mut().expect("exact active").reserved[lane] = row;
        Ok(Admission { lane, row })
    }

    pub fn record(
        &mut self,
        ticket: FrameTicket,
        admission: Admission,
        status: RecordStatus,
        failed: bool,
    ) -> Result<(), Error> {
        let active = self.exact(ticket)?;
        if admission.lane >= self.lanes.len() {
            return Err(Error::Correlation);
        }
        let bit = 1u8 << admission.lane;
        if active.seen & bit == 0
            || active.settled & bit != 0
            || active.reserved[admission.lane] != admission.row
        {
            return Err(Error::Correlation);
        }
        if let Some(row_index) = admission.row {
            let row = self.rows.get_mut(row_index).ok_or(Error::Correlation)?;
            if row.frame != ticket.frame || row.lane != admission.lane || row.recorded {
                return Err(Error::Correlation);
            }
            row.outcome = match status {
                RecordStatus::Queued => {
                    self.lanes[admission.lane].push(row_index, self.slots)?;
                    RawGpuOutcome::Pending
                }
                RecordStatus::Skipped(reason) => RawGpuOutcome::Skipped { reason },
                RecordStatus::Unavailable(reason) => RawGpuOutcome::Unavailable { reason },
                RecordStatus::ReportFull => return Err(Error::Correlation),
            };
            row.recorded = true;
        } else if status != RecordStatus::ReportFull {
            return Err(Error::Correlation);
        }
        // Report-full passes still settle their exact admission without adding
        // a row. A forgotten/admitted-but-not-recorded pass may not acquire ACK.
        let current = self.active.as_mut().expect("exact active");
        current.settled |= bit;
        current.failed |= failed;
        Ok(())
    }

    pub fn can_submit(&self, ticket: FrameTicket) -> Result<(), Error> {
        let active = self.exact(ticket)?;
        if active.failed {
            return Err(Error::FailedFrame);
        }
        let all_lanes = ((1u16 << self.lanes.len()) - 1) as u8;
        if active.seen != all_lanes
            || active.settled != all_lanes
            || self.rows[active.first_row..]
                .iter()
                .any(|row| !row.recorded)
        {
            return Err(Error::IncompleteFrame);
        }
        Ok(())
    }

    /// A frame ACK is not presentation or GPU completion. It is the exact
    /// actual owner submission boundary. A failed/unwound/unacknowledged
    /// frame cannot produce a reported numeric interval even if queries resolve.
    pub fn finish(&mut self, ticket: FrameTicket, acknowledged: bool) -> Result<(), Error> {
        let active = self.exact(ticket)?;
        let admission = if acknowledged {
            self.can_submit(ticket)
        } else {
            Ok(())
        };
        let accepted = acknowledged && admission.is_ok();
        for row in &mut self.rows[active.first_row..] {
            row.acknowledged = accepted;
        }
        self.active = None;
        admission
    }

    pub fn pending_count(&self, lane: usize) -> usize {
        self.lanes[lane].used
    }
    pub fn total_pending(&self) -> usize {
        self.lanes.iter().map(|lane| lane.used).sum()
    }
    pub fn idle(&self) -> Result<(), Error> {
        if self.active.is_some() {
            Err(Error::ActiveFrame)
        } else {
            Ok(())
        }
    }

    /// Quarantine only this lane. All exact outstanding rows become typed
    /// unavailable; no unresolved query is recycled or assigned to another key.
    pub fn fail_lane(&mut self, lane: usize, reason: QueryUnavailable) {
        while let Some(row) = self.lanes[lane].pop() {
            self.rows[row].outcome = RawGpuOutcome::Unavailable { reason };
        }
    }

    /// Process exactly the oldest query receipt of one lane. Enforce frame key,
    /// queue count, positive-frequency/nonreversed ticks and typed native error.
    /// Returns the reason the native lane must be quarantined, if any.
    pub fn poll(&mut self, lane: usize, poll: Poll) -> Result<Option<QueryUnavailable>, Error> {
        self.idle()?;
        let expected = self.lanes[lane].front();
        if let Poll::Unavailable { hresult, abandoned } = poll {
            let reason = if hresult < 0 {
                QueryUnavailable::AbandonedNativeQueryFailure { hresult }
            } else {
                // Unexpected successful HRESULT is not a native failure number
                // eligible for the allowlist. Preserve unavailability, not a fake code.
                QueryUnavailable::SubmissionUnavailable
            };
            let matches = abandoned == self.pending_count(lane) && abandoned != 0;
            self.fail_lane(
                lane,
                if matches {
                    reason
                } else {
                    QueryUnavailable::SubmissionUnavailable
                },
            );
            return if matches {
                Ok(Some(reason))
            } else {
                Err(Error::Correlation)
            };
        }
        if matches!(poll, Poll::Empty) {
            return if expected.is_none() {
                Ok(None)
            } else {
                Err(Error::Correlation)
            };
        }
        let row_index = expected.ok_or(Error::Correlation)?;
        let row = self.rows[row_index];
        let (frame, outcome) = match poll {
            Poll::Pending { frame } => {
                return if frame == row.frame {
                    Ok(None)
                } else {
                    Err(Error::Correlation)
                };
            }
            Poll::Ready(sample) if sample.elapsed_ns().is_some() => (
                sample.frame,
                RawGpuOutcome::Interval {
                    start_tick: sample.start_tick,
                    end_tick: sample.end_tick,
                    frequency_hz: sample.frequency_hz,
                },
            ),
            Poll::Discarded { frame, reason } => (
                frame,
                RawGpuOutcome::Discarded {
                    reason: match reason {
                        Discard::ClockDisjoint => DiscardReason::ClockDisjoint,
                        Discard::ZeroFrequency => DiscardReason::ZeroFrequency,
                        Discard::ReversedTicks => DiscardReason::ReversedTicks,
                        Discard::PassFailed => DiscardReason::PassFailed,
                        Discard::PassUnwound => DiscardReason::PassUnwound,
                    },
                },
            ),
            _ => return Err(Error::Correlation),
        };
        if frame != row.frame || row.lane != lane {
            return Err(Error::Correlation);
        }
        assert_eq!(self.lanes[lane].pop(), Some(row_index));
        self.rows[row_index].outcome = outcome;
        Ok(None)
    }

    /// Setup/diagnostic export path only. Stable bounded allowlist projection;
    /// identities, callbacks, ticket epochs and raw native data not in the schema
    /// never leave the ledger. No successful numeric sample from an unacked frame.
    pub fn snapshot(&self, adapter: AdapterInfo, timed_out: bool) -> Result<LabReport, Error> {
        self.idle()?;
        let mut samples = Vec::new();
        samples
            .try_reserve_exact(self.rows.len())
            .map_err(|_| Error::Allocation)?;
        for row in &self.rows {
            let pass = self.lanes[row.lane].pass;
            let outcome = if !row.acknowledged {
                match row.outcome {
                    RawGpuOutcome::Discarded {
                        reason: DiscardReason::PassFailed | DiscardReason::PassUnwound,
                    } => row.outcome,
                    _ => RawGpuOutcome::Unavailable {
                        reason: QueryUnavailable::SubmissionUnavailable,
                    },
                }
            } else if timed_out && row.outcome == RawGpuOutcome::Pending {
                RawGpuOutcome::Unavailable {
                    reason: QueryUnavailable::UnresolvedTeardownTimeout,
                }
            } else {
                row.outcome
            };
            samples.push(RawGpuSample {
                effect: pass.effect,
                frame_index: row.frame,
                pass_index: pass.ordinal,
                outcome,
            });
        }
        samples.sort_unstable_by_key(|sample| {
            let effect = EffectId::ALL
                .iter()
                .position(|id| *id == sample.effect)
                .unwrap();
            (effect, sample.frame_index, sample.pass_index)
        });
        Ok(LabReport::reported(adapter, &samples)?)
    }
}

#[cfg(test)]
#[path = "recorder/tests.rs"]
mod tests;
