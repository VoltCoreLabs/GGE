//! Bounded whole-frame + ordered per-pass timestamp receipt using one common
//! disjoint domain. Portable plan/receipt validation; no measurement authority.
use crate::Sample;
use std::num::NonZeroU64;

pub const MAX_PASSES: usize = 16;
pub const MAX_FRAME_SLOTS: usize = 8;

/// Stable closed grid of intended G01..G11 effect IDs and local pass ordinal.
/// The trusted native owner attests that the supplied pass really is that work;
/// the timestamp API cannot infer effect identity from native commands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PassKey {
    effect: u8,
    ordinal: u8,
}
impl PassKey {
    pub fn new(effect: u8, ordinal: u8) -> Option<Self> {
        (1..=11)
            .contains(&effect)
            .then_some(Self { effect, ordinal })
            .filter(|k| k.ordinal < 16)
    }
    pub fn effect(self) -> u8 {
        self.effect
    }
    pub fn ordinal(self) -> u8 {
        self.ordinal
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Skip {
    Disabled,
    InputUnavailable,
    Unsupported,
    NoDispatch,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lane {
    Active,
    Skipped(Skip),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlanError {
    Empty,
    TooMany,
    Duplicate,
    ScheduleCount,
    ForeignSchedule,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plan {
    keys: [Option<PassKey>; MAX_PASSES],
    len: usize,
}
impl Plan {
    pub fn new(keys: &[PassKey]) -> Result<Self, PlanError> {
        if keys.is_empty() {
            return Err(PlanError::Empty);
        }
        if keys.len() > MAX_PASSES {
            return Err(PlanError::TooMany);
        }
        let mut plan = Self {
            keys: [None; MAX_PASSES],
            len: keys.len(),
        };
        for (i, key) in keys.iter().copied().enumerate() {
            if keys[..i].contains(&key) {
                return Err(PlanError::Duplicate);
            }
            plan.keys[i] = Some(key);
        }
        Ok(plan)
    }
    pub fn keys(&self) -> impl ExactSizeIterator<Item = PassKey> + '_ {
        self.keys[..self.len]
            .iter()
            .map(|k| k.expect("qualified plan key"))
    }
    pub fn len(self) -> usize {
        self.len
    }
    pub fn is_empty(self) -> bool {
        false
    }
    pub fn schedule(self, lanes: &[Lane]) -> Result<Schedule, PlanError> {
        if lanes.len() != self.len {
            return Err(PlanError::ScheduleCount);
        }
        let mut s = Schedule {
            plan: self,
            lanes: [None; MAX_PASSES],
        };
        for (i, lane) in lanes.iter().copied().enumerate() {
            s.lanes[i] = Some(lane);
        }
        Ok(s)
    }
}
/// Exact per-frame schedule including explicit no-work rows. The caller cannot
/// omit a lane, substitute another key or reuse a schedule from another plan.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Schedule {
    plan: Plan,
    lanes: [Option<Lane>; MAX_PASSES],
}
impl Schedule {
    pub fn plan(self) -> Plan {
        self.plan
    }
    pub fn lanes(&self) -> impl ExactSizeIterator<Item = (PassKey, Lane)> + '_ {
        self.plan.keys().zip(
            self.lanes[..self.plan.len]
                .iter()
                .map(|l| l.expect("qualified schedule lane")),
        )
    }
    pub fn active_count(self) -> usize {
        self.lanes().filter(|(_, l)| *l == Lane::Active).count()
    }
    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    fn next_active(self, from: usize) -> Option<usize> {
        (from..self.plan.len).find(|&i| self.lanes[i] == Some(Lane::Active))
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameStatus {
    Complete,
    NoDispatch,
    CallbackFailed,
    CallbackUnwound,
    PassFailed,
    PassUnwound,
    WrongOrder,
    Incomplete,
    DeviceLost(i32),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reject {
    Frame(FrameStatus),
    ClockDisjoint,
    ZeroFrequency,
    ReversedAggregate,
    MissingOrUnexpectedMarker,
    MarkerOrderOrContainment,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Aggregate {
    Interval(Sample),
    Discarded(Reject),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PassTiming {
    Interval(Sample),
    Skipped(Skip),
    Discarded(Reject),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PassReceipt {
    pub key: PassKey,
    pub timing: PassTiming,
}
/// Process-local opaque recorder identity. It is not a native owner ACK or
/// persistent/diagnostic export identity. Only native ring setup creates it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameOwner(NonZeroU64);
/// Immutable raw calibrated frame receipt. A consumer must independently bind
/// this exact ring identity and frame to the actual successful owner submission;
/// native timestamps alone are not authorization for a runtime mutation.
/// ```compile_fail
/// use gge_profiler::frame_query::FrameReceipt;
/// fn forge(r: &mut FrameReceipt) { r.frame = std::num::NonZeroU64::MIN; }
/// ```
/// ```compile_fail
/// use gge_profiler::frame_query::{Aggregate, FrameReceipt, Reject};
/// fn forge(r: &mut FrameReceipt) { r.aggregate = Aggregate::Discarded(Reject::ZeroFrequency); }
/// ```
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameReceipt {
    owner: FrameOwner,
    frame: NonZeroU64,
    aggregate: Aggregate,
    passes: [Option<PassReceipt>; MAX_PASSES],
    len: usize,
}
impl FrameReceipt {
    pub fn owner(&self) -> FrameOwner {
        self.owner
    }
    pub fn frame(&self) -> NonZeroU64 {
        self.frame
    }
    pub fn aggregate(&self) -> Aggregate {
        self.aggregate
    }
    pub fn passes(&self) -> impl ExactSizeIterator<Item = PassReceipt> + '_ {
        self.passes[..self.len]
            .iter()
            .map(|p| p.expect("qualified receipt lane"))
    }
}
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Markers {
    clock_hz: u64,
    disjoint: bool,
    aggregate: [u64; 2],
    lanes: [Option<[u64; 2]>; MAX_PASSES],
}
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn discard(
    owner: FrameOwner,
    frame: NonZeroU64,
    schedule: Schedule,
    reason: Reject,
) -> FrameReceipt {
    let mut r = FrameReceipt {
        owner,
        frame,
        aggregate: Aggregate::Discarded(reason),
        passes: [None; MAX_PASSES],
        len: schedule.plan.len,
    };
    for (i, (key, lane)) in schedule.lanes().enumerate() {
        r.passes[i] = Some(PassReceipt {
            key,
            timing: match lane {
                Lane::Skipped(s) => PassTiming::Skipped(s),
                Lane::Active => PassTiming::Discarded(reason),
            },
        });
    }
    r
}
/// Single calibrated, ordered frame receipt. No partial numeric evidence if
/// *any* active marker is invalid. Equal raw ticks are valid measured resolution.
/// Aggregate is never derived by summing pass durations; unmarked work gaps
/// remain part of the actual aggregate bracket.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn classify(
    owner: FrameOwner,
    frame: NonZeroU64,
    schedule: Schedule,
    status: FrameStatus,
    m: Markers,
) -> FrameReceipt {
    let rejected = |r| discard(owner, frame, schedule, r);
    if status != FrameStatus::Complete {
        return rejected(Reject::Frame(status));
    }
    if schedule.active_count() == 0 {
        return rejected(Reject::Frame(FrameStatus::NoDispatch));
    }
    if m.disjoint {
        return rejected(Reject::ClockDisjoint);
    }
    if m.clock_hz == 0 {
        return rejected(Reject::ZeroFrequency);
    }
    let [first, last] = m.aggregate;
    if first > last {
        return rejected(Reject::ReversedAggregate);
    }
    let sample = |start_tick, end_tick| Sample {
        frame: frame.get(),
        start_tick,
        end_tick,
        frequency_hz: m.clock_hz,
    };
    let mut r = FrameReceipt {
        owner,
        frame,
        aggregate: Aggregate::Interval(sample(first, last)),
        passes: [None; MAX_PASSES],
        len: schedule.plan.len,
    };
    let mut previous = first;
    for (i, (key, lane)) in schedule.lanes().enumerate() {
        let timing = match (lane, m.lanes[i]) {
            (Lane::Skipped(s), None) => PassTiming::Skipped(s),
            (Lane::Active, Some([start, end])) => {
                if previous > start || start > end || end > last {
                    return rejected(Reject::MarkerOrderOrContainment);
                }
                previous = end;
                PassTiming::Interval(sample(start, end))
            }
            _ => return rejected(Reject::MissingOrUnexpectedMarker),
        };
        r.passes[i] = Some(PassReceipt { key, timing });
    }
    if m.lanes[schedule.plan.len..].iter().any(Option::is_some) {
        return rejected(Reject::MissingOrUnexpectedMarker);
    }
    r
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod d3d11;

#[cfg(test)]
mod tests;
