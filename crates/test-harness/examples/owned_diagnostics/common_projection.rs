//! Use the same pure allowlist mapping as the actual owned exposure capture.
#[path = "../../src/owned_timing_projection.rs"]
mod shared;
pub(super) use shared::{exact_sample_contains, gpu, raw_pass, unavailable_pass};

#[cfg(test)]
mod tests {
    use super::*;
    use gge_core::adaptive_budget::{GpuEvidence, InvalidTiming, Unavailable};
    use gge_ipc::diagnostics::{RawGpuOutcome, SkipReason};
    use gge_profiler::{
        Sample,
        frame_query::{Aggregate, PassTiming, Reject, Skip},
    };
    fn sample(start: u64, end: u64) -> Sample {
        Sample {
            frame: 7,
            start_tick: start,
            end_tick: end,
            frequency_hz: 3,
        }
    }
    #[test]
    fn typed_projection_separate_aggregate_no_fabricated_timing_or_error_codes() {
        let a = sample(1, 9);
        let p = sample(3, 4);
        assert!(exact_sample_contains(a, p));
        assert!(!exact_sample_contains(a, Sample { frame: 8, ..p }));
        assert!(!exact_sample_contains(
            a,
            Sample {
                frequency_hz: 4,
                ..p
            }
        ));
        assert!(!exact_sample_contains(a, sample(0, 4)));
        assert!(!exact_sample_contains(a, sample(3, 10)));
        assert_eq!(
            gpu(Aggregate::Interval(a)),
            GpuEvidence::Interval {
                start_tick: 1,
                end_tick: 9,
                frequency_hz: 3
            }
        );
        assert_eq!(
            raw_pass(PassTiming::Interval(p)),
            RawGpuOutcome::Interval {
                start_tick: 3,
                end_tick: 4,
                frequency_hz: 3
            }
        );
        assert_eq!(
            gpu(Aggregate::Discarded(Reject::ZeroFrequency)),
            GpuEvidence::Invalid(InvalidTiming::ZeroFrequency)
        );
        assert_eq!(
            gpu(Aggregate::Discarded(Reject::MarkerOrderOrContainment)),
            GpuEvidence::Unavailable(Unavailable::IncompleteScope)
        );
        assert_eq!(
            raw_pass(PassTiming::Discarded(Reject::MarkerOrderOrContainment)),
            unavailable_pass()
        );
        assert_eq!(
            raw_pass(PassTiming::Skipped(Skip::Disabled)),
            RawGpuOutcome::Skipped {
                reason: SkipReason::EffectDisabled
            }
        );
    }
}
