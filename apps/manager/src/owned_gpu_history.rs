//! Local-only history of explicitly requested owned exposure observations.
//! Never converts read frames or an unavailable outcome into sample timing.
use crate::state::Target;
use gge_ipc::protocol::{
    OwnedGpuAttemptOutcome, OwnedGpuBackend, OwnedGpuCaptureState, OwnedGpuFreshness,
    OwnedGpuRoute, OwnedGpuSample, OwnedGpuSnapshot,
};
use std::collections::VecDeque;

const LIMIT: usize = 32;
pub(crate) const FRAME_SPAN: u16 = 264;
pub(crate) const TIMING_SPAN: u16 = 112;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Calibrated {
    pub backend: OwnedGpuBackend,
    pub sample: OwnedGpuSample,
    pub elapsed_ns: u128,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ReadOutcome {
    Unavailable,
    Refused,
    Settled {
        snapshot_frame: u64,
        backend: Option<OwnedGpuBackend>,
        capture_state: OwnedGpuCaptureState,
        attempt: Option<OwnedGpuAttemptOutcome>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ReadReceipt {
    pub read_frame: Option<u64>,
    pub outcome: ReadOutcome,
}

#[derive(Default)]
pub(crate) struct GpuHistory {
    target: Option<Target>,
    calibrated: VecDeque<Calibrated>,
    reads: VecDeque<ReadReceipt>,
}

fn append<T>(entries: &mut VecDeque<T>, value: T) {
    if entries.len() == LIMIT {
        entries.pop_front();
    }
    entries.push_back(value);
}

impl GpuHistory {
    pub(crate) fn retain_target(&mut self, target: Option<&Target>) {
        if self.target.as_ref() != target {
            *self = Self::default();
            self.target = target.cloned();
        }
    }

    pub(crate) fn samples(&self) -> &VecDeque<Calibrated> {
        &self.calibrated
    }

    pub(crate) fn reads(&self) -> &VecDeque<ReadReceipt> {
        &self.reads
    }

    pub(crate) fn record_unavailable(&mut self, target: &Target, frame: Option<u64>) {
        self.retain_target(Some(target));
        append(
            &mut self.reads,
            ReadReceipt {
                read_frame: frame,
                outcome: if frame.is_some() {
                    ReadOutcome::Unavailable
                } else {
                    ReadOutcome::Refused
                },
            },
        );
    }

    /// The caller already qualified the target, snapshot and new read frame.
    /// A repeated sample can become earlier, but its raw identity cannot change.
    pub(crate) fn record_settled(
        &mut self,
        target: &Target,
        read_frame: u64,
        snapshot: OwnedGpuSnapshot,
    ) -> bool {
        self.retain_target(Some(target));
        if let Some(sample) = snapshot.latest_calibrated {
            let Some(backend) = snapshot.backend else {
                return false;
            };
            // One owned native producer has one accepted route per frame, even
            // when a later snapshot labels its last sample historical. Compare
            // all repeated frames before filtering which may enter the plot.
            if let Some(prior) = self
                .calibrated
                .iter()
                .find(|p| p.sample.frame_id == sample.frame_id)
            {
                if prior.backend != backend
                    || prior.sample.revision != sample.revision
                    || prior.sample.route != sample.route
                    || prior.sample.start_tick != sample.start_tick
                    || prior.sample.end_tick != sample.end_tick
                    || prior.sample.frequency_hz != sample.frequency_hz
                {
                    return false;
                }
            } else if matches!(
                sample.freshness,
                OwnedGpuFreshness::ExactAcceptedFrame
                    | OwnedGpuFreshness::EarlierSameRevisionAndRoute
            ) {
                let Some(elapsed_ns) = sample.elapsed_ns() else {
                    return false;
                };
                if sample.revision != snapshot.revision
                    || sample.route != snapshot.route
                    || !matches!(sample.route, OwnedGpuRoute::Cold | OwnedGpuRoute::Warm)
                {
                    return false;
                }
                // A backward new sample is not a second point.
                if self
                    .calibrated
                    .back()
                    .is_some_and(|p| p.sample.frame_id >= sample.frame_id)
                {
                    return false;
                }
                append(
                    &mut self.calibrated,
                    Calibrated {
                        backend,
                        sample,
                        elapsed_ns,
                    },
                );
            }
        }
        append(
            &mut self.reads,
            ReadReceipt {
                read_frame: Some(read_frame),
                outcome: ReadOutcome::Settled {
                    snapshot_frame: snapshot.frame_id,
                    backend: snapshot.backend,
                    capture_state: snapshot.capture_state,
                    attempt: snapshot.latest_attempt.map(|a| a.outcome),
                },
            },
        );
        true
    }

    pub(crate) fn plot(&self, backend: OwnedGpuBackend, route: OwnedGpuRoute) -> Option<Plot> {
        let series = self
            .calibrated
            .iter()
            .copied()
            .filter(|p| p.backend == backend && p.sample.route == route);
        let first = series.clone().next()?.sample.frame_id;
        let last = series.clone().next_back()?.sample.frame_id;
        let max_ns = series.clone().map(|p| p.elapsed_ns).max()?;
        let points = series
            .map(|receipt| Point {
                receipt,
                x: scale(
                    u128::from(receipt.sample.frame_id - first),
                    u128::from(last - first),
                    FRAME_SPAN,
                ),
                y: TIMING_SPAN - scale(receipt.elapsed_ns, max_ns, TIMING_SPAN),
            })
            .collect();
        Some(Plot {
            first,
            last,
            max_ns,
            points,
        })
    }
}

/// Input durations are at most u64::MAX * 1e9; the small pixel span
/// cannot overflow u128. A true zero is always plotted on the baseline.
fn scale(value: u128, max: u128, span: u16) -> u16 {
    let scaled = (value * u128::from(span)).checked_div(max).unwrap_or(0);
    u16::try_from(scaled).expect("bounded plot coordinate")
}

pub(crate) struct Plot {
    pub first: u64,
    pub last: u64,
    pub max_ns: u128,
    pub points: Vec<Point>,
}
pub(crate) struct Point {
    pub receipt: Calibrated,
    pub x: u16,
    pub y: u16,
}
