//! Finite, pure P04.2 adaptive-budget policy for a future explicitly owned native
//! recorder/owner. No GPU queries, DXGI reads, allocation, settings persistence,
//! rendering, game integration or measurement authority originates here.
use std::{
    num::NonZeroU64,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_CONTROLLER: AtomicU64 = AtomicU64::new(1);

/// These are engineering policy choices, not measured performance targets.
pub const DOWN_PERCENT: u128 = 110;
pub const UP_PERCENT: u128 = 75;
pub const OVER_FRAMES: u8 = 3;
pub const UNDER_FRAMES: u8 = 30;
pub const COOLDOWN_FRAMES: u64 = 120;
pub const MAX_TARGET_NS: u64 = 1_000_000_000;
pub const MAX_OWNED_LOGICAL_BYTES: u64 = (u32::MAX as u64) << 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Tier {
    Performance,
    Balanced,
    Quality,
    Ultra,
}
impl Tier {
    fn lower(self) -> Option<Self> {
        Some(match self {
            Self::Performance => return None,
            Self::Balanced => Self::Performance,
            Self::Quality => Self::Balanced,
            Self::Ultra => Self::Quality,
        })
    }
    fn higher(self) -> Option<Self> {
        Some(match self {
            Self::Performance => Self::Balanced,
            Self::Balanced => Self::Quality,
            Self::Quality => Self::Ultra,
            Self::Ultra => return None,
        })
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Manual,
    Adaptive,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Adapter {
    Hardware,
    Warp,
}

/// The requested tier is exact in manual mode and an upper bound in adaptive
/// mode. GPU budget is the aggregate **scope interval**, in integer ns, not a
/// sum of potentially overlapping effect queries. Logical resource bytes and
/// process-local video-memory budget observations are distinct quantities.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub mode: Mode,
    pub requested_tier: Tier,
    pub target_gpu_ns: NonZeroU64,
    pub max_owned_logical_bytes: NonZeroU64,
}
/// Exact owner identity/configuration for the active plan. Device epochs must
/// be monotonically increasing for a given controller. Within an epoch the
/// independent config, quality and graph generation counters never rewind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StateKey {
    pub device_epoch: NonZeroU64,
    pub graph_generation: NonZeroU64,
    pub config_revision: u64,
    pub quality_revision: u64,
    pub adapter: Adapter,
    pub active_tier: Tier,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unavailable {
    NotMeasured,
    Pending,
    ClockDisjoint,
    NativeQueryFailure,
    RingFull,
    Abandoned,
    PassFailed,
    PassUnwound,
    IncompleteScope,
    NoDispatch,
}
/// Only a native recorder that has validated a complete timed scope may supply
/// Interval. The pure policy cannot establish that the submitted ticks came
/// from hardware. Individual per-effect intervals are deliberately not accepted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuEvidence {
    Interval {
        start_tick: u64,
        end_tick: u64,
        frequency_hz: u64,
    },
    Unavailable(Unavailable),
    /// A native terminal discard can supply the exact validation reason
    /// without inventing timestamps/frequency that were not observed.
    Invalid(InvalidTiming),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidTiming {
    ZeroFrequency,
    ReversedTicks,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Timing {
    ReportedNs(u128),
    Unavailable(Unavailable),
    Invalid(InvalidTiming),
}
impl GpuEvidence {
    pub fn classify(self) -> Timing {
        match self {
            Self::Unavailable(reason) => Timing::Unavailable(reason),
            Self::Invalid(reason) => Timing::Invalid(reason),
            Self::Interval {
                start_tick,
                end_tick,
                frequency_hz,
            } => {
                if frequency_hz == 0 {
                    return Timing::Invalid(InvalidTiming::ZeroFrequency);
                }
                let Some(ticks) = end_tick.checked_sub(start_tick) else {
                    return Timing::Invalid(InvalidTiming::ReversedTicks);
                };
                // u64 max * 1e9 < u128 max. Integer floor, not floating point.
                Timing::ReportedNs(u128::from(ticks) * 1_000_000_000 / u128::from(frequency_hz))
            }
        }
    }
}
/// Process total video-memory usage/budget (e.g. actual DXGI observation),
/// not bytes owned by GGE or a per-effect VRAM measurement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProcessVideoMemory {
    pub usage_bytes: u64,
    pub budget_bytes: NonZeroU64,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MemoryEvidence {
    /// Sum of explicitly admitted owned allocation descriptions, not measured VRAM.
    pub owned_logical_bytes: Option<u64>,
    /// Separate actual reported process budget/usage; no inference of GGE memory.
    pub process: Option<ProcessVideoMemory>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemoryStatus {
    pub owned_over_limit: Option<bool>,
    pub process_over_budget: Option<bool>,
    pub qualified_headroom: bool,
}
impl MemoryEvidence {
    pub fn classify(self, limit: NonZeroU64) -> MemoryStatus {
        let owned_over_limit = self.owned_logical_bytes.map(|v| v > limit.get());
        let process_over_budget = self.process.map(|v| v.usage_bytes > v.budget_bytes.get());
        let qualified_headroom = self
            .owned_logical_bytes
            .is_some_and(|v| u128::from(v) * 100 < u128::from(limit.get()) * UP_PERCENT)
            && self.process.is_some_and(|v| {
                u128::from(v.usage_bytes) * 100 < u128::from(v.budget_bytes.get()) * UP_PERCENT
            });
        MemoryStatus {
            owned_over_limit,
            process_over_budget,
            qualified_headroom,
        }
    }
}
/// One reported (possibly unavailable or still pending) receipt for one submitted frame
/// and exact plan. Frame IDs are not Present IDs. Replay/out-of-order inputs
/// must not change counters or consume new policy proposals.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Observation {
    pub state: StateKey,
    pub frame: NonZeroU64,
    pub gpu: GpuEvidence,
    pub memory: MemoryEvidence,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cause {
    GpuOverBudget,
    SustainedHeadroom,
    OwnedLogicalLimit,
    ProcessBudgetPressure,
    BothMemoryLimits,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Proposal {
    controller: NonZeroU64,
    serial: NonZeroU64,
    prior: StateKey,
    evidence_frame: NonZeroU64,
    target: Tier,
    cause: Cause,
}
impl Proposal {
    pub fn serial(self) -> NonZeroU64 {
        self.serial
    }
    pub fn prior(self) -> StateKey {
        self.prior
    }
    pub fn evidence_frame(self) -> NonZeroU64 {
        self.evidence_frame
    }
    pub fn target(self) -> Tier {
        self.target
    }
    pub fn cause(self) -> Cause {
        self.cause
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hold {
    Disabled,
    Manual,
    SoftwareAdapter,
    AwaitingOwner,
    ReconcileRequired,
    WaitingForTiming,
    UnavailableTiming,
    UnderMemoryPressureAtFloor,
    AtFloor,
    AtCeiling,
    MemoryHeadroomUnknownOrInsufficient,
    Cooldown,
    Counting,
    InBand,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Hold(Hold),
    Propose(Proposal),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ObservedDecision {
    pub frame: NonZeroU64,
    pub timing: Timing,
    pub memory: MemoryStatus,
    pub over_frames: u8,
    pub under_frames: u8,
    pub decision: Decision,
}
/// An exact future owner observation at a successful submitted frame boundary.
/// No claim of actual native execution is implied by this pure DTO.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Settlement {
    Applied { actual: StateKey, frame: NonZeroU64 },
    RefusedUnchanged { actual: StateKey, frame: NonZeroU64 },
    Uncertain,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Settled {
    Adopted,
    Unchanged,
    ReconcileRequired,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidSettings,
    InvalidActiveTier,
    ForeignState,
    ReplayOrOlder,
    Exhausted,
    StaleProposal,
    InvalidSettlement,
    RebindNotFresh,
    PendingProposal,
}
/// Constant-memory controller. The owner must serialize observations and actual
/// quality commits and reconcile uncertain outcomes, not retry mutations blindly.
pub struct Controller {
    identity: NonZeroU64,
    settings: Settings,
    active: StateKey,
    last_frame: Option<NonZeroU64>,
    over: u8,
    under: u8,
    cooldown_until: Option<u64>,
    last_serial: u64,
    pending: Option<Proposal>,
    reconcile_required: bool,
}
impl Controller {
    fn validate(settings: Settings, active: StateKey) -> Result<(), Error> {
        if settings.target_gpu_ns.get() > MAX_TARGET_NS
            || settings.max_owned_logical_bytes.get() > MAX_OWNED_LOGICAL_BYTES
        {
            return Err(Error::InvalidSettings);
        }
        if active.active_tier > settings.requested_tier
            || settings.mode == Mode::Manual && active.active_tier != settings.requested_tier
        {
            return Err(Error::InvalidActiveTier);
        }
        Ok(())
    }
    pub fn new(
        settings: Settings,
        active: StateKey,
        owner_frame: Option<NonZeroU64>,
    ) -> Result<Self, Error> {
        Self::validate(settings, active)?;
        let identity = NEXT_CONTROLLER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |last| {
                last.checked_add(1)
            })
            .ok()
            .and_then(NonZeroU64::new)
            .ok_or(Error::Exhausted)?;
        Ok(Self {
            identity,
            settings,
            active,
            last_frame: owner_frame,
            over: 0,
            under: 0,
            cooldown_until: None,
            last_serial: 0,
            pending: None,
            reconcile_required: false,
        })
    }
    pub fn settings(&self) -> Settings {
        self.settings
    }
    pub fn active(&self) -> StateKey {
        self.active
    }
    pub fn pending(&self) -> Option<Proposal> {
        self.pending
    }
    pub fn needs_reconcile(&self) -> bool {
        self.reconcile_required
    }
    pub fn last_frame(&self) -> Option<NonZeroU64> {
        self.last_frame
    }
    /// An owner observed an interrupted/unsubmitted scope or quarantined query.
    /// Break the timing streak without inventing a submitted frame, dropping an
    /// unsettled owner proposal or rewinding its evidence watermark.
    pub fn invalidate_evidence(&mut self) {
        self.clear_streak();
    }
    fn clear_streak(&mut self) {
        self.over = 0;
        self.under = 0;
    }
    fn set_cooldown(&mut self, frame: NonZeroU64) {
        self.cooldown_until = Some(frame.get().saturating_add(COOLDOWN_FRAMES));
    }
    fn proposal(
        &mut self,
        frame: NonZeroU64,
        target: Tier,
        cause: Cause,
    ) -> Result<Decision, Error> {
        if self.active.quality_revision == u64::MAX || frame.get() == u64::MAX {
            self.clear_streak();
            self.reconcile_required = true;
            return Err(Error::Exhausted);
        }
        let Some(serial) = self.last_serial.checked_add(1).and_then(NonZeroU64::new) else {
            self.clear_streak();
            self.reconcile_required = true;
            return Err(Error::Exhausted);
        };
        let p = Proposal {
            controller: self.identity,
            serial,
            prior: self.active,
            evidence_frame: frame,
            target,
            cause,
        };
        self.last_serial = serial.get();
        self.pending = Some(p);
        self.clear_streak();
        Ok(Decision::Propose(p))
    }
    fn decide(
        &mut self,
        frame: NonZeroU64,
        timing: Timing,
        memory: MemoryStatus,
    ) -> Result<Decision, Error> {
        let terminal = if self.reconcile_required {
            Some(Hold::ReconcileRequired)
        } else if self.pending.is_some() {
            Some(Hold::AwaitingOwner)
        } else if !self.settings.enabled {
            Some(Hold::Disabled)
        } else if self.settings.mode == Mode::Manual {
            Some(Hold::Manual)
        } else if self.active.adapter != Adapter::Hardware {
            Some(Hold::SoftwareAdapter)
        } else {
            None
        };
        if let Some(reason) = terminal {
            self.clear_streak();
            return Ok(Decision::Hold(reason));
        }
        // Independent, explicit memory pressure can suggest one conservative
        // down-step even if timing is unavailable. It never silently rewrites
        // requested config, promises memory savings, or bypasses manual mode.
        let over_memory = match (memory.owned_over_limit, memory.process_over_budget) {
            (Some(true), Some(true)) => Some(Cause::BothMemoryLimits),
            (Some(true), _) => Some(Cause::OwnedLogicalLimit),
            (_, Some(true)) => Some(Cause::ProcessBudgetPressure),
            _ => None,
        };
        if let Some(cause) = over_memory {
            self.clear_streak();
            return match self.active.active_tier.lower() {
                Some(tier) => self.proposal(frame, tier, cause),
                None => Ok(Decision::Hold(Hold::UnderMemoryPressureAtFloor)),
            };
        }
        let Timing::ReportedNs(gpu) = timing else {
            self.clear_streak();
            return Ok(Decision::Hold(Hold::UnavailableTiming));
        };
        let target = u128::from(self.settings.target_gpu_ns.get());
        let candidate = if gpu * 100 > target * DOWN_PERCENT {
            self.under = 0;
            if self.active.active_tier == Tier::Performance {
                self.over = 0;
                return Ok(Decision::Hold(Hold::AtFloor));
            }
            self.over = self.over.saturating_add(1).min(OVER_FRAMES);
            if self.over < OVER_FRAMES {
                return Ok(Decision::Hold(Hold::Counting));
            }
            (self.active.active_tier.lower(), Cause::GpuOverBudget)
        } else if gpu * 100 < target * UP_PERCENT {
            self.over = 0;
            if self.active.active_tier >= self.settings.requested_tier {
                self.under = 0;
                return Ok(Decision::Hold(Hold::AtCeiling));
            }
            if !memory.qualified_headroom {
                self.under = 0;
                return Ok(Decision::Hold(Hold::MemoryHeadroomUnknownOrInsufficient));
            }
            self.under = self.under.saturating_add(1).min(UNDER_FRAMES);
            if self.under < UNDER_FRAMES {
                return Ok(Decision::Hold(Hold::Counting));
            }
            (self.active.active_tier.higher(), Cause::SustainedHeadroom)
        } else {
            self.clear_streak();
            return Ok(Decision::Hold(Hold::InBand));
        };
        if self.cooldown_until.is_some_and(|end| frame.get() <= end) {
            return Ok(Decision::Hold(Hold::Cooldown));
        }
        let Some(tier) = candidate.0 else {
            self.clear_streak();
            return Err(Error::InvalidActiveTier);
        };
        self.proposal(frame, tier, candidate.1)
    }
    pub fn observe(&mut self, observation: Observation) -> Result<ObservedDecision, Error> {
        if observation.state != self.active {
            return Err(Error::ForeignState);
        }
        if self
            .last_frame
            .is_some_and(|last| observation.frame <= last)
        {
            return Err(Error::ReplayOrOlder);
        }
        // Pending is not terminal. It never advances the watermark or influences
        // a decision, so the exact eventual completion can still be observed.
        if observation.gpu == GpuEvidence::Unavailable(Unavailable::Pending) {
            return Ok(ObservedDecision {
                frame: observation.frame,
                timing: Timing::Unavailable(Unavailable::Pending),
                memory: observation
                    .memory
                    .classify(self.settings.max_owned_logical_bytes),
                over_frames: self.over,
                under_frames: self.under,
                decision: Decision::Hold(Hold::WaitingForTiming),
            });
        }
        // A missing frame is missing evidence, not a consecutive valid receipt.
        if self
            .last_frame
            .is_some_and(|last| last.get().checked_add(1) != Some(observation.frame.get()))
        {
            self.clear_streak();
        }
        self.last_frame = Some(observation.frame);
        let timing = observation.gpu.classify();
        let memory = observation
            .memory
            .classify(self.settings.max_owned_logical_bytes);
        let decision = self.decide(observation.frame, timing, memory)?;
        Ok(ObservedDecision {
            frame: observation.frame,
            timing,
            memory,
            over_frames: self.over,
            under_frames: self.under,
            decision,
        })
    }
    /// A proposal never changes active quality before exact confirmation from
    /// the owner. Any ambiguous/invalid settlement requires explicit rebind;
    /// delayed/foreign proposal settlement cannot clear the current ticket.
    pub fn settle(&mut self, proposal: Proposal, settlement: Settlement) -> Result<Settled, Error> {
        if self.pending != Some(proposal) {
            return Err(Error::StaleProposal);
        }
        self.pending = None;
        self.clear_streak();
        match settlement {
            Settlement::Uncertain => {
                self.reconcile_required = true;
                Ok(Settled::ReconcileRequired)
            }
            Settlement::Applied { actual, frame } => {
                let valid = self.active == proposal.prior
                    && actual.device_epoch == self.active.device_epoch
                    && actual.adapter == self.active.adapter
                    && actual.config_revision == self.active.config_revision
                    && actual.graph_generation >= self.active.graph_generation
                    && self.active.quality_revision.checked_add(1) == Some(actual.quality_revision)
                    && actual.active_tier == proposal.target
                    && frame > proposal.evidence_frame
                    && self.last_frame.is_none_or(|last| frame > last);
                if !valid {
                    self.reconcile_required = true;
                    return Err(Error::InvalidSettlement);
                }
                self.active = actual;
                self.last_frame = Some(frame);
                self.set_cooldown(frame);
                Ok(Settled::Adopted)
            }
            Settlement::RefusedUnchanged { actual, frame } => {
                if actual != self.active
                    || frame <= proposal.evidence_frame
                    || self.last_frame.is_some_and(|last| frame < last)
                {
                    self.reconcile_required = true;
                    return Err(Error::InvalidSettlement);
                }
                self.last_frame = Some(frame);
                self.set_cooldown(frame);
                Ok(Settled::Unchanged)
            }
        }
    }
    /// Explicit authoritative owner reset/reconciliation (not auto-retry).
    /// Same-epoch rebinding needs an actual fresh frame, nonrewinding counters,
    /// identical settings unless config revision advances, and no active tier
    /// change without a new quality or config revision. New device epoch may
    /// start without a submitted frame. An outstanding request must actually
    /// settle (including explicit uncertainty) before rebinding; timeout alone
    /// is not settlement. All old tickets are permanently retired.
    pub fn rebind(
        &mut self,
        settings: Settings,
        actual: StateKey,
        owner_frame: Option<NonZeroU64>,
    ) -> Result<(), Error> {
        if self.pending.is_some() {
            return Err(Error::PendingProposal);
        }
        Self::validate(settings, actual)?;
        if actual.device_epoch < self.active.device_epoch {
            return Err(Error::RebindNotFresh);
        }
        if actual.device_epoch == self.active.device_epoch
            && (actual.adapter != self.active.adapter
                || actual.graph_generation < self.active.graph_generation
                || actual.config_revision < self.active.config_revision
                || actual.quality_revision < self.active.quality_revision
                || actual.config_revision == self.active.config_revision
                    && settings != self.settings
                || actual.config_revision == self.active.config_revision
                    && actual.quality_revision == self.active.quality_revision
                    && actual.active_tier != self.active.active_tier
                || actual == self.active && !self.reconcile_required
                || owner_frame
                    .is_none_or(|frame| self.last_frame.is_some_and(|last| frame <= last)))
        {
            return Err(Error::RebindNotFresh);
        }
        self.settings = settings;
        self.active = actual;
        self.last_frame = owner_frame;
        self.pending = None;
        self.reconcile_required = false;
        self.clear_streak();
        self.cooldown_until = owner_frame.map(|frame| frame.get().saturating_add(COOLDOWN_FRAMES));
        Ok(())
    }
}

#[cfg(test)]
mod tests;
