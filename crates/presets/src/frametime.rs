//! Exact arithmetic for imported, caller-reported Legacy *presentation*
//! boundaries, not DXGI API-call timing. No recorder, file I/O, game access,
//! authentication, or benchmark/acceptance result. The public analysed report
//! can only be obtained through the complete-window validation below.

use crate::quality_profiles::{
    Digest, MAX_PRESENT_INTERVALS, MAX_ROUNDS, MAX_WARMUP_NS, MAX_WINDOW_NS, MIN_WARMUP_NS,
    MIN_WINDOW_NS, REQUIRED_COMPLETE_ROUNDS,
};
use sha2::{Digest as _, Sha256};
use std::cmp::Ordering;

const NS_PER_SECOND: u128 = 1_000_000_000;
pub const MAX_CLOCK_HZ: u64 = 1_000_000_000;

/// The claimed source/measurement kind, never inferred from an adapter name,
/// file extension or caller-supplied rate. Ineligible sources cannot yield FPS.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    ReportedLegacyPresentation,
    LegacyApiCallOnly,
    OwnedWarp,
    OwnedHardware,
    Unknown,
}

/// One reported condition group includes the actual mode, scene, settings and
/// environment. The digest is caller-reported, not a proof of matching.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Vanilla,
    GgeOff,
    Performance,
    Balanced,
    Quality,
    Ultra,
    Enb,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaptureState {
    Complete,
    Interrupted,
    LostEvents,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoundaryState {
    Presented,
    Dropped,
    Occluded,
    Missing,
    Failed,
    Unknown,
}

/// Explicit full-window declaration. Clock label is report-local and nonzero.
/// Anchor and end refer to actual presentation boundaries in that clock; an
/// API call, recorded-but-not-presented frame or guessed boundary is not one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Header {
    pub source: Source,
    pub mode: Mode,
    pub cohort: Digest,
    pub attempt_receipt: Digest,
    pub ordinal: u32,
    pub capture: CaptureState,
    pub warmup_ns: u64,
    pub clock_id: u64,
    pub clock_hz: u64,
    pub anchor_sequence: u64,
    pub anchor_tick: u64,
    pub final_tick: u64,
    pub intervals: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Boundary {
    pub clock_id: u64,
    pub sequence: u64,
    pub tick: u64,
    pub state: BoundaryState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TraceFailure {
    IneligibleSource(Source),
    IncompleteCapture(CaptureState),
    InvalidClock,
    InvalidWarmup,
    InvalidIntervalCount,
    WrongBoundaryCount,
    AnchorOrEndMismatch,
    SequenceOverflow,
    WrongClock(usize),
    NonconsecutiveSequence(usize),
    UnqualifiedBoundary(usize, BoundaryState),
    NonincreasingTick(usize),
    WindowTooShort,
    WindowTooLong,
    Allocation,
    Arithmetic,
}

/// Exact nonnegative rational in the metric's stated unit, always reduced.
/// There is no public constructor of an arbitrary analysed metric.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ratio {
    numerator: u128,
    denominator: u128,
}
impl Ratio {
    const ZERO: Self = Self {
        numerator: 0,
        denominator: 1,
    };
    fn new(numerator: u128, denominator: u128) -> Option<Self> {
        if denominator == 0 {
            return None;
        }
        let (mut a, mut b) = (numerator, denominator);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        Some(Self {
            numerator: numerator / a,
            denominator: denominator / a,
        })
    }
    fn average(self, rhs: Self) -> Option<Self> {
        let n = self
            .numerator
            .checked_mul(rhs.denominator)?
            .checked_add(rhs.numerator.checked_mul(self.denominator)?)?;
        let d = self
            .denominator
            .checked_mul(rhs.denominator)?
            .checked_mul(2)?;
        Self::new(n, d)
    }
    pub const fn numerator(self) -> u128 {
        self.numerator
    }
    pub const fn denominator(self) -> u128 {
        self.denominator
    }
}
impl Ord for Ratio {
    fn cmp(&self, rhs: &Self) -> Ordering {
        // Compare continued fractions. Unlike cross-products this remains exact
        // even for the wider reduced ratios returned by a cohort median.
        let (mut a, mut b, mut c, mut d) = (
            self.numerator,
            self.denominator,
            rhs.numerator,
            rhs.denominator,
        );
        let mut reversed = false;
        loop {
            let order = (a / b).cmp(&(c / d));
            if order != Ordering::Equal {
                return if reversed { order.reverse() } else { order };
            }
            let (r, s) = (a % b, c % d);
            if r == 0 || s == 0 {
                let order = r.cmp(&s);
                return if reversed { order.reverse() } else { order };
            }
            (a, b, c, d) = (b, r, d, s);
            reversed = !reversed;
        }
    }
}
impl PartialOrd for Ratio {
    fn partial_cmp(&self, rhs: &Self) -> Option<Ordering> {
        Some(self.cmp(rhs))
    }
}

/// Durations are exact rational nanoseconds; rates are intervals/second.
/// Counts are unitless. No rounding to display precision during analysis.
#[repr(usize)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Metric {
    Intervals,
    DurationNs,
    Fps,
    MedianNs,
    P95Ns,
    P99Ns,
    LowOnePercentFps,
    WorstNs,
    Over33Ms,
    Over50Ms,
}
impl Metric {
    pub const ALL: [Self; 10] = [
        Self::Intervals,
        Self::DurationNs,
        Self::Fps,
        Self::MedianNs,
        Self::P95Ns,
        Self::P99Ns,
        Self::LowOnePercentFps,
        Self::WorstNs,
        Self::Over33Ms,
        Self::Over50Ms,
    ];
}
const METRICS: usize = Metric::ALL.len();

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RunMetrics {
    values: [Ratio; METRICS],
    slowest_count: u64,
    slowest_ticks: u64,
}
impl RunMetrics {
    pub fn value(&self, metric: Metric) -> Ratio {
        self.values[metric as usize]
    }
    pub const fn slowest_count(&self) -> u64 {
        self.slowest_count
    }
    pub const fn slowest_ticks(&self) -> u64 {
        self.slowest_ticks
    }
}

/// SHA-256 of the analyser's exact canonical tick-frequency/sequence/timestamp
/// values (not an original capture-file digest or an authentication token).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompleteRun {
    boundary_digest: Digest,
    metrics: RunMetrics,
}
impl CompleteRun {
    pub const fn boundary_digest(&self) -> Digest {
        self.boundary_digest
    }
    pub const fn metrics(&self) -> &RunMetrics {
        &self.metrics
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    Complete(Box<CompleteRun>),
    Incomplete(TraceFailure),
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReportedRun {
    header: Header,
    outcome: Outcome,
}
impl ReportedRun {
    pub const fn header(&self) -> &Header {
        &self.header
    }
    pub const fn outcome(&self) -> &Outcome {
        &self.outcome
    }
}

/// Fail closed for the whole run: an ineligible, interrupted, incomplete or
/// ambiguous timeline has a typed refusal and *no* metric values. The caller
/// retains the input boundary rows; nothing is trimmed, interpolated or hidden.
pub fn analyze(header: Header, boundaries: &[Boundary]) -> ReportedRun {
    let outcome = match analyze_complete(header, boundaries) {
        Ok(run) => Outcome::Complete(Box::new(run)),
        Err(failure) => Outcome::Incomplete(failure),
    };
    ReportedRun { header, outcome }
}
fn analyze_complete(header: Header, boundaries: &[Boundary]) -> Result<CompleteRun, TraceFailure> {
    use TraceFailure as F;
    if header.source != Source::ReportedLegacyPresentation {
        return Err(F::IneligibleSource(header.source));
    }
    if header.capture != CaptureState::Complete {
        return Err(F::IncompleteCapture(header.capture));
    }
    if header.clock_id == 0 || header.clock_hz == 0 || header.clock_hz > MAX_CLOCK_HZ {
        return Err(F::InvalidClock);
    }
    if !(MIN_WARMUP_NS..=MAX_WARMUP_NS).contains(&header.warmup_ns) {
        return Err(F::InvalidWarmup);
    }
    if !(1..=MAX_PRESENT_INTERVALS).contains(&header.intervals) {
        return Err(F::InvalidIntervalCount);
    }
    let count = usize::try_from(header.intervals).map_err(|_| F::InvalidIntervalCount)?;
    if boundaries.len() != count.checked_add(1).ok_or(F::InvalidIntervalCount)? {
        return Err(F::WrongBoundaryCount);
    }
    header
        .anchor_sequence
        .checked_add(header.intervals)
        .ok_or(F::SequenceOverflow)?;
    if boundaries.first().map(|b| b.tick) != Some(header.anchor_tick)
        || boundaries.last().map(|b| b.tick) != Some(header.final_tick)
    {
        return Err(F::AnchorOrEndMismatch);
    }
    // Prove all rows before reserving memory for sorting. An invalid trace
    // cannot yield a misleading complete prefix or a partial timing summary.
    let mut hash = Sha256::new();
    hash.update(b"GGE reported presentation boundaries v1\0");
    hash.update(header.clock_hz.to_le_bytes());
    hash.update(header.intervals.to_le_bytes());
    for (i, b) in boundaries.iter().enumerate() {
        if b.clock_id != header.clock_id {
            return Err(F::WrongClock(i));
        }
        if b.sequence != header.anchor_sequence + i as u64 {
            return Err(F::NonconsecutiveSequence(i));
        }
        if b.state != BoundaryState::Presented {
            return Err(F::UnqualifiedBoundary(i, b.state));
        }
        if i != 0 && b.tick <= boundaries[i - 1].tick {
            return Err(F::NonincreasingTick(i));
        }
        // Exclude the caller's receipt/cohort/clock labels so retagging an exact
        // reused timeline does not create another independent complete attempt.
        hash.update(b.sequence.to_le_bytes());
        hash.update(b.tick.to_le_bytes());
    }
    let ticks = header.final_tick - header.anchor_tick;
    let scaled = u128::from(ticks) * NS_PER_SECOND;
    let hz = u128::from(header.clock_hz);
    if scaled < u128::from(MIN_WINDOW_NS) * hz {
        return Err(F::WindowTooShort);
    }
    if scaled > u128::from(MAX_WINDOW_NS) * hz {
        return Err(F::WindowTooLong);
    }

    let mut intervals = Vec::new();
    intervals
        .try_reserve_exact(count)
        .map_err(|_| F::Allocation)?;
    intervals.extend(boundaries.windows(2).map(|p| p[1].tick - p[0].tick));
    let metrics = from_intervals(&mut intervals, header.clock_hz).ok_or(F::Arithmetic)?;
    let boundary_digest = Digest::new(hash.finalize().into()).map_err(|_| F::Arithmetic)?;
    Ok(CompleteRun {
        boundary_digest,
        metrics,
    })
}

/// The arithmetic helper is private. All production callers first prove a
/// bounded complete window, and tests can check the existing short Q01 oracles
/// without pretending their durations meet that acceptance precondition.
fn from_intervals(intervals: &mut [u64], hz: u64) -> Option<RunMetrics> {
    if intervals.is_empty() || hz == 0 || intervals.contains(&0) {
        return None;
    }
    let count = intervals.len();
    let n = u128::try_from(count).ok()?;
    let freq = u128::from(hz);
    let total = intervals.iter().try_fold(0u64, |a, b| a.checked_add(*b))?;
    let ns = |ticks: u64| Ratio::new(u128::from(ticks) * NS_PER_SECOND, freq);
    let over = |ms: u128| {
        intervals
            .iter()
            .filter(|&&ticks| u128::from(ticks) * 1_000 > ms * freq)
            .count()
    };
    let (over33, over50) = (over(33), over(50));
    intervals.sort_unstable();
    let tail_count = count.div_ceil(100);
    let tail_ticks = intervals[count - tail_count..]
        .iter()
        .try_fold(0u64, |a, b| a.checked_add(*b))?;
    let rank = |percent: usize| {
        count
            .checked_mul(percent)
            .and_then(|v| v.div_ceil(100).checked_sub(1))
            .and_then(|i| intervals.get(i).copied())
            .and_then(ns)
    };
    let middle_ticks = u128::from(intervals[(count - 1) / 2]) + u128::from(intervals[count / 2]);
    Some(RunMetrics {
        values: [
            Ratio::new(n, 1)?,
            ns(total)?,
            Ratio::new(n.checked_mul(freq)?, u128::from(total))?,
            Ratio::new(middle_ticks * NS_PER_SECOND, freq.checked_mul(2)?)?,
            rank(95)?,
            rank(99)?,
            Ratio::new(
                u128::try_from(tail_count).ok()?.checked_mul(freq)?,
                u128::from(tail_ticks),
            )?,
            ns(*intervals.last()?)?,
            Ratio::new(over33 as u128, 1)?,
            Ratio::new(over50 as u128, 1)?,
        ],
        slowest_count: tail_count as u64,
        slowest_ticks: tail_ticks,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SummaryError {
    AttemptCount,
    MixedCohort,
    NonincreasingOrdinal,
    ReusedReceipt,
    ReusedBoundaryTrace,
    Arithmetic,
    Allocation,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FailedAttempt {
    pub ordinal: u32,
    pub receipt: Digest,
    pub reason: TraceFailure,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MetricRange {
    min: Ratio,
    median: Ratio,
    max: Ratio,
}
impl MetricRange {
    const EMPTY: Self = Self {
        min: Ratio::ZERO,
        median: Ratio::ZERO,
        max: Ratio::ZERO,
    };
    pub const fn min(self) -> Ratio {
        self.min
    }
    pub const fn median(self) -> Ratio {
        self.median
    }
    pub const fn max(self) -> Ratio {
        self.max
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CohortReport {
    mode: Mode,
    cohort: Digest,
    total_attempts: usize,
    completed: usize,
    failures: Vec<FailedAttempt>,
    ranges: Option<[MetricRange; METRICS]>,
}
impl CohortReport {
    pub const fn mode(&self) -> Mode {
        self.mode
    }
    pub const fn cohort(&self) -> Digest {
        self.cohort
    }
    pub const fn total_attempts(&self) -> usize {
        self.total_attempts
    }
    pub const fn completed(&self) -> usize {
        self.completed
    }
    pub fn failures(&self) -> &[FailedAttempt] {
        &self.failures
    }
    /// None means fewer than the required independent complete runs. Failure
    /// records remain available. No metric is calculated by pooling intervals.
    pub fn range(&self, metric: Metric) -> Option<MetricRange> {
        self.ranges.as_ref().map(|v| v[metric as usize])
    }
}

/// Summarise one reported scene/mode cohort in chronological attempt order.
/// Distinct receipt and exact canonical complete-timeline digest are necessary
/// replay checks, not proof independent recordings actually occurred. No
/// across-mode or ENB ratio is produced.
pub fn summarize(reports: &[ReportedRun]) -> Result<CohortReport, SummaryError> {
    use SummaryError as E;
    if !(1..=MAX_ROUNDS).contains(&reports.len()) {
        return Err(E::AttemptCount);
    }
    let head = reports[0].header;
    let mut failures = Vec::new();
    failures
        .try_reserve_exact(reports.len())
        .map_err(|_| E::Allocation)?;
    let mut complete = 0;
    for (i, r) in reports.iter().enumerate() {
        if r.header.mode != head.mode || r.header.cohort != head.cohort {
            return Err(E::MixedCohort);
        }
        if i != 0 && r.header.ordinal <= reports[i - 1].header.ordinal {
            return Err(E::NonincreasingOrdinal);
        }
        for earlier in &reports[..i] {
            if r.header.attempt_receipt == earlier.header.attempt_receipt {
                return Err(E::ReusedReceipt);
            }
            if let (Outcome::Complete(x), Outcome::Complete(y)) = (&r.outcome, &earlier.outcome)
                && x.boundary_digest == y.boundary_digest
            {
                return Err(E::ReusedBoundaryTrace);
            }
        }
        match r.outcome {
            Outcome::Complete(_) => complete += 1,
            Outcome::Incomplete(reason) => failures.push(FailedAttempt {
                ordinal: r.header.ordinal,
                receipt: r.header.attempt_receipt,
                reason,
            }),
        }
    }
    let ranges = if complete >= REQUIRED_COMPLETE_ROUNDS {
        let mut ranges = [MetricRange::EMPTY; METRICS];
        for metric in Metric::ALL {
            let mut values = [Ratio::ZERO; MAX_ROUNDS];
            let mut n = 0;
            for r in reports {
                if let Outcome::Complete(ref run) = r.outcome {
                    values[n] = run.metrics.value(metric);
                    n += 1;
                }
            }
            let xs = &mut values[..n];
            xs.sort_unstable();
            ranges[metric as usize] = MetricRange {
                min: xs[0],
                median: xs[(n - 1) / 2].average(xs[n / 2]).ok_or(E::Arithmetic)?,
                max: xs[n - 1],
            };
        }
        Some(ranges)
    } else {
        None
    };
    Ok(CohortReport {
        mode: head.mode,
        cohort: head.cohort,
        total_attempts: reports.len(),
        completed: complete,
        failures,
        ranges,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_q01_short_arithmetic_oracles_are_not_accepted_capture_windows() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/qa/frametime-oracles.json"
        ))
        .unwrap();
        assert_eq!(fixture["kind"], "synthetic_math_oracle_not_benchmark");
        let cases = fixture["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 2);
        // Independently calculated exact rationals from the normative QA fixture.
        let expected = [
            [
                (100, 1),
                (1_080_000_000, 1),
                (2500, 27),
                (10_000_000, 1),
                (10_000_000, 1),
                (40_000_000, 1),
                (50, 3),
                (60_000_000, 1),
                (2, 1),
                (1, 1),
            ],
            [
                (101, 1),
                (967_000_000, 1),
                (101_000, 967),
                (8_000_000, 1),
                (8_000_000, 1),
                (50_000_000, 1),
                (40, 3),
                (100_000_000, 1),
                (2, 1),
                (1, 1),
            ],
        ];
        for (case, expected) in cases.iter().zip(expected) {
            let mut intervals = Vec::new();
            for run in case["interval_runs"].as_array().unwrap() {
                let ms = run["ms"].as_u64().unwrap();
                let count = run["count"].as_u64().unwrap();
                intervals.extend(std::iter::repeat_n(ms, count as usize));
            }
            let m = from_intervals(&mut intervals, 1000).unwrap();
            for (metric, (n, d)) in Metric::ALL.into_iter().zip(expected) {
                let actual = m.value(metric);
                assert_eq!((actual.numerator(), actual.denominator()), (n, d));
            }
            assert!(
                m.value(Metric::DurationNs) < Ratio::new(u128::from(MIN_WINDOW_NS), 1).unwrap()
            );
        }
    }

    #[test]
    fn rational_order_does_not_cross_multiply_overflow() {
        let a = Ratio::new(u128::MAX, u128::MAX - 1).unwrap();
        let b = Ratio::new(u128::MAX - 1, u128::MAX - 2).unwrap();
        assert!(a < b && b > a);
        assert!(Ratio::new(1, u128::MAX).unwrap() > Ratio::ZERO);
        assert_eq!(Ratio::new(42, 14), Ratio::new(3, 1));
        assert_eq!(
            Ratio::new(1, 3).unwrap().average(Ratio::new(5, 7).unwrap()),
            Ratio::new(11, 21)
        );
        assert_eq!(a.average(b), None);
        assert!(from_intervals(&mut [u64::MAX, 1], 1).is_none());
        assert!(from_intervals(&mut [1, 0], 1).is_none());
    }
}
