//! Pure allowlist conversion of an already authenticated common frame receipt.
//! No native identity/authentication, inferred GPU duration or game authority.
use gge_core::adaptive_budget::{GpuEvidence, InvalidTiming, Unavailable};
use gge_ipc::diagnostics::{DiscardReason, QueryUnavailable, RawGpuOutcome, SkipReason};
use gge_profiler::Sample;
use gge_profiler::frame_query::{Aggregate, FrameStatus, PassTiming, Reject, Skip};

pub fn raw_pass(timing: PassTiming) -> RawGpuOutcome {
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
pub fn unavailable_pass() -> RawGpuOutcome {
    RawGpuOutcome::Unavailable {
        reason: QueryUnavailable::SubmissionUnavailable,
    }
}
pub fn gpu(sample: Aggregate) -> GpuEvidence {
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
pub fn exact_sample_contains(aggregate: Sample, pass: Sample) -> bool {
    aggregate.frame == pass.frame
        && aggregate.frequency_hz == pass.frequency_hz
        && aggregate.frequency_hz != 0
        && aggregate.start_tick <= pass.start_tick
        && pass.start_tick <= pass.end_tick
        && pass.end_tick <= aggregate.end_tick
}
