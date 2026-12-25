//! GPU query intervals are not CPU render time, FPS or proof of an optimization.
#![forbid(unsafe_op_in_unsafe_fn)]

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod d3d11;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod owned_budget;

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod memory_freshness {
    use std::time::{Duration, Instant};
    pub(crate) const MAX_AGE: Duration = Duration::from_secs(1);
    // Shared exact predicate for native receipt binding; pure portable witness
    // uses monotonic values without sleeping or inventing a native measurement.
    pub(crate) fn exact<T: Eq>(taken: T, current: T, sampled: Instant, now: Instant) -> bool {
        taken == current
            && now
                .checked_duration_since(sampled)
                .is_some_and(|age| age <= MAX_AGE)
    }
    #[test]
    fn actual_predicate_refuses_each_changed_boundary_and_expired_age() {
        let now = Instant::now();
        let stamp = (Some(1u64), None::<u64>, 7u64, false);
        let boundary = now.checked_add(MAX_AGE).unwrap();
        assert_eq!(boundary.checked_duration_since(now), Some(MAX_AGE));
        assert!(exact(stamp, stamp, now, boundary));
        let after_boundary = MAX_AGE + Duration::from_nanos(1);
        let expired = now.checked_add(after_boundary).unwrap();
        assert_eq!(expired.checked_duration_since(now), Some(after_boundary));
        assert!(!exact(stamp, stamp, now, expired));
        for changed in [
            (Some(999), None, 7, false),
            (Some(1), Some(1), 7, false),
            (Some(1), None, 8, false),
            (Some(1), None, 7, true),
        ] {
            assert!(!exact(stamp, changed, now, now));
        }
        // Windows std's checked_duration_since tolerates a reversed
        // difference within one QueryPerformanceCounter tick as zero.
        // Use a wider actual future witness and prove it is unambiguous,
        // rather than expecting a 1ns reversal to fail on every platform.
        let future = now.checked_add(Duration::from_millis(1)).unwrap();
        assert!(future > now);
        assert!(now.checked_duration_since(future).is_none());
        assert!(!exact(stamp, stamp, future, now));
    }
}

pub mod report;

pub mod frame_query;

/// Raw ticks in a single non-disjoint frequency domain. Equal endpoints are valid:
/// the work fell below the query's resolution, not necessarily zero actual work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Sample {
    pub frame: u64,
    pub start_tick: u64,
    pub end_tick: u64,
    pub frequency_hz: u64,
}

impl Sample {
    /// Floor to integer nanoseconds after differencing, without f64 precision loss.
    /// Returns None for an invalid externally constructed sample.
    pub fn elapsed_ns(self) -> Option<u128> {
        let ticks = self.end_tick.checked_sub(self.start_tick)?;
        (u128::from(ticks) * 1_000_000_000).checked_div(u128::from(self.frequency_hz))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Discard {
    ClockDisjoint,
    ZeroFrequency,
    ReversedTicks,
    PassFailed,
    PassUnwound,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Poll {
    Empty,
    Pending {
        frame: u64,
    },
    Ready(Sample),
    Discarded {
        frame: u64,
        reason: Discard,
    },
    /// A native failure quarantines the ring. Do not recycle its unresolved queries.
    Unavailable {
        hresult: i32,
        abandoned: usize,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Submission {
    Recorded,
    SkippedFull,
    SkippedDuplicateOrOlder,
    Unavailable,
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn classify(frame: u64, frequency: u64, disjoint: bool, start: u64, end: u64) -> Poll {
    let invalid = if disjoint {
        Some(Discard::ClockDisjoint)
    } else if frequency == 0 {
        Some(Discard::ZeroFrequency)
    } else if end < start {
        Some(Discard::ReversedTicks)
    } else {
        None
    };
    match invalid {
        Some(reason) => Poll::Discarded { frame, reason },
        None => Poll::Ready(Sample {
            frame,
            start_tick: start,
            end_tick: end,
            frequency_hz: frequency,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disjoint_invalid_calibration_and_reordered_ticks_emit_no_duration() {
        for (freq, disjoint, start, end, why) in [
            (0, true, 9, 3, Discard::ClockDisjoint),
            (0, false, 1, 2, Discard::ZeroFrequency),
            (1000, false, 2, 1, Discard::ReversedTicks),
        ] {
            assert_eq!(
                classify(41, freq, disjoint, start, end),
                Poll::Discarded {
                    frame: 41,
                    reason: why
                }
            );
        }
    }

    #[test]
    fn integer_difference_keeps_resolution_and_high_raw_tick_values() {
        for (start, end, hz, ns) in [
            (u64::MAX - 3, u64::MAX, 2_000_000, 1500),
            (u64::MAX, u64::MAX, 123, 0),
            (0, u64::MAX, 1, u128::from(u64::MAX) * 1_000_000_000),
            (0, 1, 3, 333_333_333),
        ] {
            let Poll::Ready(s) = classify(4, hz, false, start, end) else {
                panic!("good interval");
            };
            assert_eq!(s.elapsed_ns(), Some(ns));
        }
    }
}
