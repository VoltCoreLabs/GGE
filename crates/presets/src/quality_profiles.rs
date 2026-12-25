//! Pure qualification of *reported* matched profile evidence against the
//! documented reference targets. Neither this module nor a caller-provided
//! receipt authenticates a game build, GPU, measurement or effect application.
//! No I/O, loader, preset migration, default selection, or performance claim.
use crate::{BudgetMode, EffectId, Look, Preset, QualityTier, SCHEMA_VERSION};
use sha2::{Digest as _, Sha256};
use std::cmp::Ordering;

pub const MAX_ROUNDS: usize = 16;
pub const REQUIRED_COMPLETE_ROUNDS: usize = 5;
pub const MIN_WARMUP_NS: u64 = 30_000_000_000;
pub const MAX_WARMUP_NS: u64 = 60_000_000_000;
pub const MIN_WINDOW_NS: u64 = 120_000_000_000;
pub const MAX_WINDOW_NS: u64 = 600_000_000_000;
pub const MAX_PRESENT_INTERVALS: u64 = 10_000_000;
const EFFECT_MASK: u16 = (1 << EffectId::ALL.len()) - 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Digest([u8; 32]);
impl Digest {
    pub fn new(bytes: [u8; 32]) -> Result<Self, Error> {
        (bytes != [0; 32])
            .then_some(Self(bytes))
            .ok_or(Error::Identity)
    }
    pub fn bytes(self) -> [u8; 32] {
        self.0
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CodeId([u8; 20]);
impl CodeId {
    pub fn new(bytes: [u8; 20]) -> Result<Self, Error> {
        (bytes != [0; 20])
            .then_some(Self(bytes))
            .ok_or(Error::Identity)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Identity,
    InvalidPreset,
    WrongMode,
    InvalidEffects,
    MismatchedContext,
    ReusedReceipt,
    InvalidRound,
    InvalidWindow,
    InvalidMetrics,
    Capacity,
    Arithmetic,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Vanilla,
    GgeOff,
    Performance,
    Balanced,
    Quality,
}
impl Mode {
    pub const ALL: [Self; 5] = [
        Self::Vanilla,
        Self::GgeOff,
        Self::Performance,
        Self::Balanced,
        Self::Quality,
    ];
    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|v| *v == self)
            .expect("closed mode")
    }
    fn tier(self) -> Option<QualityTier> {
        match self {
            Self::Performance => Some(QualityTier::Performance),
            Self::Balanced => Some(QualityTier::Balanced),
            Self::Quality => Some(QualityTier::Quality),
            _ => None,
        }
    }
}
/// Immutable canonical v2 intent. A name/appearance preference is not a GPU tier
/// or a capability receipt. The existing immutable built-in catalog is unchanged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Intent {
    hash: Digest,
    look: Look,
    tier: QualityTier,
    mode: BudgetMode,
    master: bool,
    requested: u16,
    budget_ms_bits: u64,
    max_vram_mib: u32,
}
impl Intent {
    pub fn from_preset(preset: &Preset) -> Result<Self, Error> {
        if preset.schema_version() != SCHEMA_VERSION {
            return Err(Error::InvalidPreset);
        }
        let bytes = preset.to_json().map_err(|_| Error::InvalidPreset)?;
        let mut requested = 0;
        for (i, effect) in EffectId::ALL.into_iter().enumerate() {
            if preset.effect_intent(effect) {
                requested |= 1 << i;
            }
        }
        Ok(Self {
            hash: Digest::new(Sha256::digest(bytes).into())?,
            look: preset.look(),
            tier: preset.tier(),
            mode: preset.budget_mode(),
            master: preset.master_requested(),
            requested,
            budget_ms_bits: preset.target_extra_gpu_ms().to_bits(),
            max_vram_mib: preset.max_vram_mib(),
        })
    }
    pub fn digest(self) -> Digest {
        self.hash
    }
    pub fn look(self) -> Look {
        self.look
    }
    pub fn tier(self) -> QualityTier {
        self.tier
    }
    pub fn budget_mode(self) -> BudgetMode {
        self.mode
    }
    pub fn requested_mask(self) -> u16 {
        self.requested
    }
    pub fn master_requested(self) -> bool {
        self.master
    }
    pub fn target_extra_gpu_ms(self) -> f64 {
        f64::from_bits(self.budget_ms_bits)
    }
    pub fn max_vram_mib(self) -> u32 {
        self.max_vram_mib
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    ReportedLegacyStory,
    OwnedHardwareLab,
    OwnedWarp,
    Unknown,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Gpu {
    Rtx3060TwelveGb,
    Rx6600EightGb,
    Other,
    Unknown,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Backend {
    D3d11,
    Other,
    Unknown,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FeatureLevel {
    Fl11_0,
    Fl11_1,
    Fl12_0,
    Fl12_1,
    Other,
    Unknown,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Storefront {
    Steam,
    Rockstar,
    Epic,
    Unknown,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ComparisonKind {
    FullProfile,
    MatchedEffectsAndQuality,
}
/// Every attempt must carry this exact common context. Hashes refer to external
/// raw evidence manifests, not private file paths, serials or arbitrary strings.
/// A hash establishes identity only; it is not proof of authenticity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Context {
    pub scope: Scope,
    pub gpu: Gpu,
    pub backend: Backend,
    pub feature_level: FeatureLevel,
    pub game_build: [u16; 4],
    pub storefront: Storefront,
    pub code: CodeId,
    pub artifact: Digest,
    /// CPU/GPU/VRAM/RAM, OS, driver and tool version.
    pub system_and_driver: Digest,
    /// Fixed camera, scene/route/seed, recorded weather/time.
    pub scene: Digest,
    /// Game/display/AA/HDR/render scale/VSync/FPS cap and frame generator settings.
    pub settings: Digest,
    /// Thermal/environment and repeatability contract.
    pub conditions: Digest,
    pub output: [u16; 2],
    pub render: [u16; 2],
    pub gpu_bound: bool,
    pub release: bool,
    pub debug_layer: bool,
    pub repeatable: bool,
    pub frame_generation: bool,
    pub look: Look,
    pub comparison: ComparisonKind,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    WrongLoader,
    UiOpen,
    Interrupted,
    BoundaryGap,
    ThermalDrift,
    Instrumentation,
    Unavailable,
    Refused,
}
/// Effective and applied are separate reported masks. Missing inputs remain
/// explicit even when the profile was requested. Actual quality is a separate
/// recorded trace identity (manual or adaptive), not the requested tier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Realization {
    pub effective_mask: u16,
    pub applied_mask: u16,
    pub unavailable_mask: u16,
    pub actual_quality: Option<Digest>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuExtra {
    /// Reported median extra GPU time from a single qualified aggregate query
    /// receipt; never the sum of overlapping per-effect intervals.
    pub median_ns: u64,
    pub aggregate_query_trace: Digest,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CpuOverhead {
    pub median_ns: u64,
    pub p95_ns: u64,
    pub trace: Digest,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemoryScope {
    GgeOwnedPeak,
    ProcessPeak,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemoryPeak {
    pub bytes: u64,
    pub scope: MemoryScope,
    pub trace: Digest,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Measurement {
    pub warmup_ns: u64,
    pub window_ns: u64,
    pub present_intervals: u64,
    /// Full consecutive Present intervals in one clock domain. Missing
    /// boundaries belong in Failure, not a numerically successful attempt.
    pub continuous: bool,
    pub frames_trace: Digest,
    pub gpu_extra: Option<GpuExtra>,
    pub cpu: Option<CpuOverhead>,
    pub memory: Option<MemoryPeak>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    Measured(Box<Measurement>),
    Failed(Failure),
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Attempt {
    pub context: Context,
    /// Monotonic round and position in the actual order (zero-based).
    pub round: u8,
    pub position: u8,
    pub mode: Mode,
    /// Unique source receipt or failed-attempt record.
    pub receipt: Digest,
    /// Exactly zero loaders for Vanilla; exactly one GGE loader otherwise.
    pub loader_count: Option<u8>,
    pub gge_loaded: Option<bool>,
    pub ui_closed: Option<bool>,
    /// Planned exact intent even when a failed attempt never obtained runtime evidence.
    pub intent: Option<Intent>,
    pub realization: Option<Realization>,
    pub outcome: Outcome,
}
/// FPS as exact rational from observed interval count and complete duration,
/// not rounded display values. Construction is bounded by the measurement gate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rate {
    numerator: u128,
    denominator: u128,
}
fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
impl Rate {
    fn new(n: u128, d: u128) -> Self {
        let g = gcd(n, d);
        Self {
            numerator: n / g,
            denominator: d / g,
        }
    }
    pub fn numerator(self) -> u128 {
        self.numerator
    }
    pub fn denominator(self) -> u128 {
        self.denominator
    }
    fn cmp_exact(self, other: Self) -> Ordering {
        // Continued-fraction comparison avoids cross-product overflow.
        let (mut a, mut b, mut c, mut d) = (
            self.numerator,
            self.denominator,
            other.numerator,
            other.denominator,
        );
        let mut reversed = false;
        loop {
            let ord = (a / b).cmp(&(c / d));
            let ord = if ord == Ordering::Equal {
                match (a % b, c % d) {
                    (0, 0) => Ordering::Equal,
                    (0, _) => Ordering::Less,
                    (_, 0) => Ordering::Greater,
                    _ => {
                        (a, b, c, d) = (b, a % b, d, c % d);
                        reversed = !reversed;
                        continue;
                    }
                }
            } else {
                ord
            };
            return if reversed { ord.reverse() } else { ord };
        }
    }
    fn average(a: Self, b: Self) -> Result<Self, Error> {
        let n = a
            .numerator
            .checked_mul(b.denominator)
            .and_then(|v| {
                b.numerator
                    .checked_mul(a.denominator)
                    .and_then(|w| v.checked_add(w))
            })
            .ok_or(Error::Arithmetic)?;
        let d = a
            .denominator
            .checked_mul(b.denominator)
            .and_then(|v| v.checked_mul(2))
            .ok_or(Error::Arithmetic)?;
        Ok(Self::new(n, d))
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Criterion {
    WithinTarget,
    ExceedsTarget,
    Unavailable,
    NotSpecified,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Qualification {
    /// Caller-reported comparable reference inputs only, NOT verified acceptance.
    ReportedReferenceComparison,
    NonReference,
    IncompleteOrUnbalanced,
    UnavailableEffects,
    UnmatchedEffectsOrQuality,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModeSummary {
    pub mode: Mode,
    pub measured_attempts: usize,
    pub failed_attempts: usize,
    pub fps_min: Option<Rate>,
    pub fps_median: Option<Rate>,
    pub fps_max: Option<Rate>,
    /// Twice the exact median avoids rounding half-nanoseconds at thresholds.
    pub extra_gpu_median_x2_ns: Option<u128>,
    pub cpu_median_x2_ns: Option<u128>,
    pub cpu_p95_median_x2_ns: Option<u128>,
    /// Worst reported GGE-owned peak over the independent valid runs.
    pub peak_gge_bytes: Option<u64>,
    pub gpu_target: Criterion,
    pub fps_target: Criterion,
    pub cpu_target: Criterion,
    /// Documented VRAM orientation, not a separate release authority.
    pub memory_orientation: Criterion,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FailureRecord {
    pub round: u8,
    pub position: u8,
    pub mode: Mode,
    pub receipt: Digest,
    pub reason: Failure,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Report {
    pub context: Context,
    pub attempted_rounds: usize,
    pub qualification: Qualification,
    pub complete_rounds: usize,
    pub failures: Vec<FailureRecord>,
    pub summaries: [ModeSummary; 5],
}
fn reference(c: Context) -> bool {
    c.scope == Scope::ReportedLegacyStory
        && matches!(c.gpu, Gpu::Rtx3060TwelveGb | Gpu::Rx6600EightGb)
        && c.backend == Backend::D3d11
        && matches!(
            c.feature_level,
            FeatureLevel::Fl11_0
                | FeatureLevel::Fl11_1
                | FeatureLevel::Fl12_0
                | FeatureLevel::Fl12_1
        )
        && c.game_build != [0; 4]
        && c.storefront != Storefront::Unknown
        && c.output == [1920, 1080]
        && c.render == [1920, 1080]
        && c.gpu_bound
        && c.release
        && !c.debug_layer
        && c.repeatable
        && !c.frame_generation
}
fn validate_attempt(a: &Attempt) -> Result<(), Error> {
    let vanilla = a.mode == Mode::Vanilla;
    let measured = matches!(a.outcome, Outcome::Measured(_));
    if measured
        && (a.loader_count != Some(u8::from(!vanilla))
            || a.gge_loaded != Some(!vanilla)
            || a.ui_closed != Some(true))
    {
        return Err(Error::WrongMode);
    }
    if vanilla {
        if a.intent.is_some() || a.realization.is_some() {
            return Err(Error::WrongMode);
        }
    } else {
        let intent = a.intent.ok_or(Error::WrongMode)?;
        let expected = if intent.master { intent.requested } else { 0 };
        if intent.look != a.context.look
            || a.mode.tier().is_some_and(|tier| tier != intent.tier)
            || a.mode == Mode::GgeOff && intent.master
            || a.mode != Mode::GgeOff && (!intent.master || expected == 0)
        {
            return Err(Error::WrongMode);
        }
        if let Some(r) = a.realization {
            if (r.effective_mask | r.applied_mask | r.unavailable_mask) & !EFFECT_MASK != 0
                || r.effective_mask != expected
                || r.applied_mask & r.unavailable_mask != 0
                || r.applied_mask | r.unavailable_mask != expected
                || (r.actual_quality.is_some() != (a.mode != Mode::GgeOff))
            {
                return Err(Error::InvalidEffects);
            }
        } else if measured {
            return Err(Error::InvalidEffects);
        }
    }
    if let Outcome::Measured(m) = &a.outcome {
        if !m.continuous
            || !(MIN_WARMUP_NS..=MAX_WARMUP_NS).contains(&m.warmup_ns)
            || !(MIN_WINDOW_NS..=MAX_WINDOW_NS).contains(&m.window_ns)
            || !(1..=MAX_PRESENT_INTERVALS).contains(&m.present_intervals)
        {
            return Err(Error::InvalidWindow);
        }
        if m.cpu.is_some_and(|v| v.p95_ns < v.median_ns)
            || vanilla && (m.gpu_extra.is_some() || m.cpu.is_some() || m.memory.is_some())
        {
            return Err(Error::InvalidMetrics);
        }
    }
    Ok(())
}
fn median2(mut v: Vec<u64>) -> u128 {
    v.sort_unstable();
    let mid = v.len() / 2;
    if v.len().is_multiple_of(2) {
        u128::from(v[mid - 1]) + u128::from(v[mid])
    } else {
        u128::from(v[mid]) * 2
    }
}
fn collect_complete<T>(
    runs: &[Measurement],
    f: impl Fn(&Measurement) -> Option<T>,
) -> Option<Vec<T>> {
    if runs.is_empty() {
        None
    } else {
        runs.iter().map(f).collect()
    }
}
fn criterion(value: Option<u128>, limit: u128) -> Criterion {
    match value {
        Some(v) if v <= limit => Criterion::WithinTarget,
        Some(_) => Criterion::ExceedsTarget,
        None => Criterion::Unavailable,
    }
}
fn balanced(counts: &[[usize; 5]; 5]) -> bool {
    counts
        .iter()
        .all(|row| row.iter().max().unwrap() - row.iter().min().unwrap() <= 1)
}
pub fn evaluate(context: Context, attempts: &[Attempt]) -> Result<Report, Error> {
    if attempts.len() > MAX_ROUNDS * Mode::ALL.len() {
        return Err(Error::Capacity);
    }
    if attempts.is_empty() || !attempts.len().is_multiple_of(Mode::ALL.len()) {
        return Err(Error::InvalidRound);
    }
    let mut sources = std::collections::HashSet::new();
    let mut positions = [[0; 5]; 5];
    let mut complete_positions = [[0; 5]; 5];
    let mut completed: [Vec<Measurement>; 5] = std::array::from_fn(|_| Vec::new());
    let mut measured = [0usize; 5];
    let mut failed = [0usize; 5];
    let mut complete_rounds = 0;
    let mut failures = Vec::new();
    let mut effects_complete = true;
    let mut matched = true;
    let mut intents: [Option<Intent>; 5] = [None; 5];
    for (round, group) in attempts.as_chunks::<5>().0.iter().enumerate() {
        let mut seen = [false; 5];
        let complete = group
            .iter()
            .all(|a| matches!(a.outcome, Outcome::Measured(_)));
        let mut matching: Option<(u16, Option<Digest>)> = None;
        for (position, a) in group.iter().enumerate() {
            if a.context != context {
                return Err(Error::MismatchedContext);
            }
            let index = a.mode.index();
            if a.round as usize != round || a.position as usize != position || seen[index] {
                return Err(Error::InvalidRound);
            }
            seen[index] = true;
            validate_attempt(a)?;
            positions[index][position] += 1;
            if complete {
                complete_positions[index][position] += 1;
            }
            if let Some(intent) = a.intent {
                match intents[index] {
                    Some(i) if i != intent => return Err(Error::MismatchedContext),
                    _ => intents[index] = Some(intent),
                }
            }
            if let Some(r) = a.realization
                && a.mode.tier().is_some()
                && complete
            {
                effects_complete &= r.unavailable_mask == 0;
                let actual = (r.applied_mask, r.actual_quality);
                if let Some(before) = matching {
                    matched &= before == actual;
                } else {
                    matching = Some(actual);
                }
            }
            match &a.outcome {
                Outcome::Failed(reason) => {
                    if !sources.insert(a.receipt) {
                        return Err(Error::ReusedReceipt);
                    }
                    failed[index] += 1;
                    failures.push(FailureRecord {
                        round: a.round,
                        position: a.position,
                        mode: a.mode,
                        receipt: a.receipt,
                        reason: *reason,
                    });
                }
                Outcome::Measured(m) => {
                    // Same raw file may support different metrics in one attempt,
                    // but no raw source can be reused as an independent run.
                    let current: std::collections::HashSet<_> = [
                        Some(a.receipt),
                        Some(m.frames_trace),
                        m.gpu_extra.map(|v| v.aggregate_query_trace),
                        m.cpu.map(|v| v.trace),
                        m.memory.map(|v| v.trace),
                    ]
                    .into_iter()
                    .flatten()
                    .collect();
                    if current.into_iter().any(|digest| !sources.insert(digest)) {
                        return Err(Error::ReusedReceipt);
                    }
                    measured[index] += 1;
                    if complete {
                        completed[index].push(**m);
                    }
                }
            }
        }
        if complete {
            complete_rounds += 1;
        }
    }
    let qualification = if !reference(context) {
        Qualification::NonReference
    } else if complete_rounds < REQUIRED_COMPLETE_ROUNDS
        || !balanced(&positions)
        || !balanced(&complete_positions)
    {
        Qualification::IncompleteOrUnbalanced
    } else if !effects_complete {
        Qualification::UnavailableEffects
    } else if context.comparison == ComparisonKind::MatchedEffectsAndQuality && !matched {
        Qualification::UnmatchedEffectsOrQuality
    } else {
        Qualification::ReportedReferenceComparison
    };
    let eligible = qualification == Qualification::ReportedReferenceComparison;
    let mut summaries = Vec::new();
    for mode in Mode::ALL {
        let i = mode.index();
        let runs = &completed[i];
        // A lab's API Present-call/timing receipt is not a displayed game
        // frame counter. Only a reported Legacy story window may carry FPS.
        let mut rates: Vec<_> = if context.scope == Scope::ReportedLegacyStory {
            runs.iter()
                .map(|m| {
                    Rate::new(
                        u128::from(m.present_intervals) * 1_000_000_000,
                        u128::from(m.window_ns),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        rates.sort_by(|a, b| a.cmp_exact(*b));
        let median = if rates.is_empty() {
            None
        } else {
            let mid = rates.len() / 2;
            Some(if rates.len().is_multiple_of(2) {
                Rate::average(rates[mid - 1], rates[mid])?
            } else {
                rates[mid]
            })
        };
        let gpu = collect_complete(runs, |m| m.gpu_extra.map(|v| v.median_ns)).map(median2);
        let cpu = collect_complete(runs, |m| m.cpu.map(|v| v.median_ns)).map(median2);
        let p95 = collect_complete(runs, |m| m.cpu.map(|v| v.p95_ns)).map(median2);
        let peak = collect_complete(runs, |m| {
            m.memory
                .filter(|v| v.scope == MemoryScope::GgeOwnedPeak)
                .map(|v| v.bytes)
        })
        .and_then(|v| v.into_iter().max());
        let target = match mode {
            Mode::Vanilla => None,
            Mode::GgeOff => Some(150_000),
            Mode::Performance => Some(750_000),
            Mode::Balanced => Some(1_500_000),
            Mode::Quality => Some(3_000_000),
        };
        let ratio = match mode {
            Mode::Performance => Some(90),
            Mode::Balanced => Some(80),
            Mode::Quality => Some(70),
            _ => None,
        };
        let memory = match mode {
            Mode::Performance => Some(200),
            Mode::Balanced => Some(400),
            _ => None,
        };
        let guarded = |v: Option<u128>, limit| {
            if eligible {
                criterion(v, limit)
            } else {
                Criterion::Unavailable
            }
        };
        let fps_target = if let Some(percent) = ratio {
            if eligible {
                let base: &ModeSummary = &summaries[0];
                match (median, base.fps_median) {
                    (Some(actual), Some(vanilla)) => {
                        let limit = Rate::new(
                            vanilla
                                .numerator
                                .checked_mul(percent)
                                .ok_or(Error::Arithmetic)?,
                            vanilla
                                .denominator
                                .checked_mul(100)
                                .ok_or(Error::Arithmetic)?,
                        );
                        if actual.cmp_exact(limit) == Ordering::Less {
                            Criterion::ExceedsTarget
                        } else {
                            Criterion::WithinTarget
                        }
                    }
                    _ => Criterion::Unavailable,
                }
            } else {
                Criterion::Unavailable
            }
        } else {
            Criterion::NotSpecified
        };
        let cpu_target = if mode == Mode::Vanilla {
            Criterion::NotSpecified
        } else if eligible {
            match (guarded(cpu, 400_000), guarded(p95, 1_000_000)) {
                (Criterion::ExceedsTarget, _) | (_, Criterion::ExceedsTarget) => {
                    Criterion::ExceedsTarget
                }
                (Criterion::WithinTarget, Criterion::WithinTarget) => Criterion::WithinTarget,
                _ => Criterion::Unavailable,
            }
        } else {
            Criterion::Unavailable
        };
        summaries.push(ModeSummary {
            mode,
            measured_attempts: measured[i],
            failed_attempts: failed[i],
            fps_min: rates.first().copied(),
            fps_median: median,
            fps_max: rates.last().copied(),
            extra_gpu_median_x2_ns: gpu,
            cpu_median_x2_ns: cpu,
            cpu_p95_median_x2_ns: p95,
            peak_gge_bytes: peak,
            gpu_target: target.map_or(Criterion::NotSpecified, |v| guarded(gpu, v * 2)),
            fps_target,
            cpu_target,
            memory_orientation: memory.map_or(Criterion::NotSpecified, |v| {
                guarded(peak.map(u128::from), v * 1024 * 1024)
            }),
        });
    }
    Ok(Report {
        context,
        attempted_rounds: attempts.len() / Mode::ALL.len(),
        qualification,
        complete_rounds,
        failures,
        summaries: summaries.try_into().map_err(|_| Error::Arithmetic)?,
    })
}
