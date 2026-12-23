//! Bounded dispatch/reset plan for owned, stage-proven, scene-linear HDR. The caller owns GPU
//! resources, synchronization and their generation. No CPU readback or unqualified game time.
use super::preview::{self, Evidence, FrameKey, ProducerStage, View};
use std::num::NonZeroU64;
pub const BINS: u32 = 256;
pub const MAX_AXIS: u32 = 4096;
const MAX_DELTA_NS: u64 = 500_000_000;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub middle_gray: f32,
    pub min_ev: f32,
    pub max_ev: f32,
    pub brighten_half_life_s: f32,
    pub darken_half_life_s: f32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            middle_gray: 0.18,
            min_ev: -6.,
            max_ev: 6.,
            brighten_half_life_s: 1.,
            darken_half_life_s: 0.25,
        }
    }
}
impl Settings {
    fn valid(self) -> bool {
        (0.01..=1.).contains(&self.middle_gray)
            && (-12.0..=0.).contains(&self.min_ev)
            && (0.0..=12.0).contains(&self.max_ev)
            && [self.brighten_half_life_s, self.darken_half_life_s]
                .iter()
                .all(|v| (0.01..=16.).contains(v))
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Tick {
    pub frame: FrameKey,
    pub camera_epoch: NonZeroU64,
    pub submission: NonZeroU64,
    pub clock_ns: u64,
    pub camera_cut: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct HistoryStamp {
    tick: Tick,
    source: View,
    settings: Settings,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Reset,
    Adapt { delta_seconds: f32 },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Source(preview::Refusal),
    NotSceneLinear,
    ExtentLimit,
    InvalidSettings,
    StaleSubmission,
    StaleTime,
    InconsistentFrameClock,
}
#[derive(Clone, Copy, Debug)]
pub struct Work {
    pub mode: Mode,
    pub groups: [u32; 2],
    next: HistoryStamp,
}
impl Work {
    /// Immutable CS b0: middle gray, bounds, reserved zero, dt, two half-lives, reserved zero.
    pub fn constants(self) -> [f32; 8] {
        let s = self.next.settings;
        let dt = match self.mode {
            Mode::Reset => 0.,
            Mode::Adapt { delta_seconds } => delta_seconds,
        };
        [
            s.middle_gray,
            s.min_ev,
            s.max_ev,
            0.,
            dt,
            s.brighten_half_life_s,
            s.darken_half_life_s,
            0.,
        ]
    }
    /// Save this alongside the corresponding output GPU state only after successfully submitting.
    pub fn submitted(self) -> HistoryStamp {
        self.next
    }
}
/// Disabled means skip all dispatches, including metering. Do not retain disabled history:
/// the owning host must clear its stamp/state pairing when the feature is switched off.
pub fn plan(
    enabled: bool,
    tick: Tick,
    source: View,
    evidence: Option<Evidence>,
    settings: Settings,
    previous: Option<HistoryStamp>,
) -> Result<Option<Work>, Refusal> {
    if !enabled {
        return Ok(None);
    }
    if preview::verified_stage(tick.frame, evidence, source).map_err(Refusal::Source)?
        != ProducerStage::OwnedPreUiSceneLinearRec709
    {
        return Err(Refusal::NotSceneLinear);
    }
    if source.extent.iter().any(|&v| v > MAX_AXIS) {
        return Err(Refusal::ExtentLimit);
    }
    if !settings.valid() {
        return Err(Refusal::InvalidSettings);
    }
    let next = HistoryStamp {
        tick,
        source,
        settings,
    };
    let mut mode = Mode::Reset;
    // A delayed submission of a retired device must not start a "new" history in reverse.
    if previous.is_some_and(|p| tick.frame.device_generation < p.tick.frame.device_generation) {
        return Err(Refusal::StaleSubmission);
    }
    if let Some(p) = previous
        && tick.frame.device_generation == p.tick.frame.device_generation
    {
        if tick.submission <= p.tick.submission
            || tick.frame.frame_id < p.tick.frame.frame_id
            || tick.camera_epoch < p.tick.camera_epoch
        {
            return Err(Refusal::StaleSubmission);
        }
        // A cut invalidates image history, not time ordering in this camera epoch.
        if tick.camera_epoch == p.tick.camera_epoch {
            let dt = tick
                .clock_ns
                .checked_sub(p.tick.clock_ns)
                .ok_or(Refusal::StaleTime)?;
            if tick.frame.frame_id == p.tick.frame.frame_id && dt != 0 {
                return Err(Refusal::InconsistentFrameClock);
            }
            if !tick.camera_cut
                && dt <= MAX_DELTA_NS
                && source == p.source
                && settings == p.settings
            {
                mode = Mode::Adapt {
                    delta_seconds: dt as f32 * 1.0e-9,
                };
            }
        }
    }
    Ok(Some(Work {
        mode,
        groups: source.extent.map(|v| v.div_ceil(16)),
        next,
    }))
}
