//! Pure allowlist conversion of an already authenticated common frame receipt.
//! No native identity/authentication, inferred GPU duration or game authority.
use gge_core::adaptive_budget::{GpuEvidence, InvalidTiming, Unavailable};
use gge_ipc::diagnostics::{DiscardReason, QueryUnavailable, RawGpuOutcome, SkipReason};
use gge_profiler::Sample;
use gge_profiler::frame_query::{Aggregate, FrameStatus, PassTiming, Reject, Skip};

pub(super) fn raw_pass(timing: PassTiming) -> RawGpuOutcome {
    match timing {
        PassTiming::Interval(s) => RawGpuOutcome::Interval {
            start_tick: s.start_tick,
            end_tick: s.end_tick,
            frequency_hz: s.frequency_hz,
        },
        PassTiming::Skipped(reason) => RawGpuOutcome::Skipped {
            reason: match reason {
                Skip::Disabled => SkipReason::EffectDisabled,
                Skip::InputUnavailable => SkipReason::InputUnavailable,
                Skip::Unsupported => SkipReason::Unsupported,
                Skip::NoDispatch => SkipReason::NoDispatch,
            },
        },
        PassTiming::Discarded(reason) => match reason {
            Reject::ClockDisjoint => RawGpuOutcome::Discarded {
                reason: DiscardReason::ClockDisjoint,
            },
            Reject::ZeroFrequency => RawGpuOutcome::Discarded {
                reason: DiscardReason::ZeroFrequency,
            },
            Reject::ReversedAggregate => RawGpuOutcome::Discarded {
                reason: DiscardReason::ReversedTicks,
            },
            Reject::Frame(FrameStatus::PassFailed | FrameStatus::CallbackFailed) => {
                RawGpuOutcome::Discarded {
                    reason: DiscardReason::PassFailed,
                }
            }
            Reject::Frame(FrameStatus::PassUnwound | FrameStatus::CallbackUnwound) => {
                RawGpuOutcome::Discarded {
                    reason: DiscardReason::PassUnwound,
                }
            }
            // Marker containment/order is not necessarily a reversed individual
            // timestamp. Preserve the native Reject in the separate aggregate
            // receipt; existing diagnostic schema reports unavailable, not a
            // made-up HRESULT or a mislabeled numeric reason.
            _ => unavailable_pass(),
        },
    }
}
pub(super) fn unavailable_pass() -> RawGpuOutcome {
    RawGpuOutcome::Unavailable {
        reason: QueryUnavailable::SubmissionUnavailable,
    }
}
pub(super) fn gpu(sample: Aggregate) -> GpuEvidence {
    match sample {
        Aggregate::Interval(s) => GpuEvidence::Interval {
            start_tick: s.start_tick,
            end_tick: s.end_tick,
            frequency_hz: s.frequency_hz,
        },
        Aggregate::Discarded(reason) => match reason {
            Reject::ClockDisjoint => GpuEvidence::Unavailable(Unavailable::ClockDisjoint),
            Reject::ZeroFrequency => GpuEvidence::Invalid(InvalidTiming::ZeroFrequency),
            Reject::ReversedAggregate => GpuEvidence::Invalid(InvalidTiming::ReversedTicks),
            Reject::Frame(FrameStatus::PassFailed | FrameStatus::CallbackFailed) => {
                GpuEvidence::Unavailable(Unavailable::PassFailed)
            }
            Reject::Frame(FrameStatus::PassUnwound | FrameStatus::CallbackUnwound) => {
                GpuEvidence::Unavailable(Unavailable::PassUnwound)
            }
            Reject::Frame(FrameStatus::NoDispatch) => {
                GpuEvidence::Unavailable(Unavailable::NoDispatch)
            }
            _ => GpuEvidence::Unavailable(Unavailable::IncompleteScope),
        },
    }
}
pub(super) fn exact_sample_contains(aggregate: Sample, pass: Sample) -> bool {
    aggregate.frame == pass.frame
        && aggregate.frequency_hz == pass.frequency_hz
        && aggregate.frequency_hz != 0
        && aggregate.start_tick <= pass.start_tick
        && pass.start_tick <= pass.end_tick
        && pass.end_tick <= aggregate.end_tick
}
#[cfg(test)]
mod tests {
    use super::*;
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
