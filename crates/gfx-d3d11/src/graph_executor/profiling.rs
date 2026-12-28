//! Optional actual checked-graph profiling. Closed single-effect attribution;
//! joint G03/G04 work uses a separate opaque joint-stage receipt, never
//! per-effect intervals. Generic and explicit owned geometry prerequisites
//! remain unlabelled inside the aggregate. Native owner ACK is separate.
use super::*;
use gge_core::execution_plan::{MAX_EXECUTION_VARIANTS, Mode, SessionTicket};
use gge_profiler::frame_query::{
    Aggregate, FrameOwner, FrameStatus, Lane, PassKey, PassTiming, Plan, PlanError, Schedule, Skip,
    d3d11::{Admission, FramePoll, FrameRing, InitError},
};
use std::num::NonZeroU64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    Measured(PassKey),
    Unattributed,
    HierarchyTrace,
    HierarchyGather,
    LayeredColor,
    SingleGeometry,
    JointGeometry,
    JointStage(JointDiffuseStage),
}
impl Kind {
    pub(super) fn for_recipe(recipe: PassRecipe<'_>) -> Self {
        let key = |effect, ordinal| {
            Self::Measured(PassKey::new(effect, ordinal).expect("closed qualified graph pass"))
        };
        match recipe {
            PassRecipe::LuminanceHistogram(_) => key(1, 0),
            PassRecipe::ExposureResolve(_) => key(1, 1),
            PassRecipe::ExposurePreview(_) => key(1, 2),
            PassRecipe::HudComposite(_) => key(1, 3),
            PassRecipe::AmbientOcclusionGather(_) => key(2, 0),
            PassRecipe::AmbientOcclusionResolve(_) => key(2, 1),
            // New spatial route is excluded from old profile registration.
            PassRecipe::AmbientOcclusionSpatial(_) => Self::Unattributed,
            PassRecipe::AmbientOcclusionComposite(_) => key(2, 2),
            PassRecipe::LayeredAmbientComposite(_)
            | PassRecipe::LayeredDiffuseComposite(_)
            | PassRecipe::LayeredReflectionTrace(_)
            | PassRecipe::LayeredReflectionComposite(_) => Self::LayeredColor,
            PassRecipe::ReflectionTrace(_) => key(5, 0),
            PassRecipe::ReflectionHierarchyTrace(_) => Self::HierarchyTrace,
            PassRecipe::ReflectionResolve(_) => key(5, 1),
            // New spatial route is excluded from the old profile registration.
            PassRecipe::ReflectionSpatial(_) => Self::Unattributed,
            PassRecipe::ReflectionFresnelTrace(_)|PassRecipe::ReflectionFresnelResolve(_)|PassRecipe::ReflectionFresnelComposite(_)=>Self::Unattributed,
            PassRecipe::ReflectionEnvironmentTrace(_)|PassRecipe::ReflectionEnvironmentResolve(_)|PassRecipe::ReflectionEnvironmentReference(_)|PassRecipe::ReflectionEnvironmentComposite(_)=>Self::Unattributed,
            PassRecipe::ReflectionComposite(_) => key(5, 2),
            PassRecipe::ContactTrace(_) => key(6, 0),
            // New finite disk route is excluded from old directional profile registration.
            PassRecipe::ContactDiskTrace(_) => Self::Unattributed,
            PassRecipe::ContactRelief(_)|PassRecipe::ContactReliefGeometry(_)=>Self::Unattributed,
            PassRecipe::ContactResolve(_) => key(6, 1),
            PassRecipe::ContactComposite(_) => key(6, 2),
            PassRecipe::FogVolume(_) => key(7, 0),
            PassRecipe::FogReducedSeed(_) | PassRecipe::FogReducedResolve(_)
            | PassRecipe::FogLocalBaseline(_)
            | PassRecipe::FogLocalEmission(_)
            | PassRecipe::FogDensityBaseline(_)
            | PassRecipe::FogDensityApply(_) => Self::Unattributed,
            PassRecipe::CloudTemporalMarch(_) => key(8, 0),
            PassRecipe::CloudTemporalResolve(_) => key(8, 1),
            PassRecipe::CloudReducedMarch(_)|PassRecipe::CloudReducedCompose(_)=>Self::Unattributed,
            PassRecipe::CloudShadow(_) => key(8, 2),
            PassRecipe::WaterWetness(_) => key(9, 0),
            PassRecipe::WaterDetailFoam(_) | PassRecipe::WaterMediumBaseline(_) | PassRecipe::WaterMedium(_) => Self::Unattributed,
            PassRecipe::MaterialLighting(_) => key(10, 0),
            PassRecipe::MaterialClearCoat(_) | PassRecipe::SkinDiffusionBaseline(_) | PassRecipe::SkinDiffusion(_)
            | PassRecipe::MaterialSpotlightBaseline(_)
            | PassRecipe::MaterialSpotlight(_) => Self::Unattributed,
            PassRecipe::HemisphereAmbient(_) => Self::Unattributed,
            PassRecipe::HorizonAo(_) => Self::Unattributed,
            PassRecipe::WeatherLight(_) => key(11, 0),
            PassRecipe::WeatherAtmosphere(_) => Self::Unattributed,
            PassRecipe::WeatherSolarDiskBaseline(_)|PassRecipe::WeatherSolarDisk(_)=>Self::Unattributed,
            // The new explicit owned display-linear grade has no existing G01
            // marker identity. Selected per-effect profiling must not attribute it
            // to the old exposure/preview/HUD four-stage schedule.
            // Bloom is new independent owned work, not one of the old G01
            // exposure/preview/HUD marker ordinals.
            // The one shared producer is aggregate work, never charged to a
            // single AO/SSR or joint diffuse lane by assumption.
            PassRecipe::SharedSurfaceGeometry(_)
            | PassRecipe::Fullscreen(_)
            | PassRecipe::Compute(_)
            | PassRecipe::DisplayColorGrade(_)
            | PassRecipe::DisplayColorLut(_)
            | PassRecipe::DepthHierarchySeed(_)
            | PassRecipe::DepthHierarchyReduce(_)
            | PassRecipe::AmbientOcclusionReducedGather(_)
            | PassRecipe::AmbientOcclusionUpsample(_)
            | PassRecipe::DisplaySpatialAa(_)
            | PassRecipe::CloudSelfShadowBaseline(_)
            | PassRecipe::CloudSelfShadow(_)
            | PassRecipe::CloudMultipleScatterBaseline(_)
            | PassRecipe::CloudMultipleScatterSingle(_)
            | PassRecipe::CloudMultipleScatter(_)
            | PassRecipe::DepthOfField(_)
            | PassRecipe::DisplayLensOptics(_)
            | PassRecipe::DisplaySharpen(_)
            | PassRecipe::Bloom(_)
            // Excluded from profile_keys during graph attachment, so
            // schedule registration refuses these before any queries.
            | PassRecipe::ToneLinearNeutral(_)
            | PassRecipe::ToneLinearAuto(_)
            | PassRecipe::LinearEncode(_)
            | PassRecipe::LinearHudEncode(_) => Self::Unattributed,
            PassRecipe::ReflectionGeometry(_) | PassRecipe::ContactGeometry(_) => {
                Self::SingleGeometry
            }
            // Joint gather, resolve and composition genuinely perform G03+G04
            // in the same shader. Refuse rather than double count or arbitrarily
            // label both as one effect. No splitting by host toggles or timing.
            PassRecipe::DiffuseGeometry(_) => Self::JointGeometry,
            PassRecipe::DiffuseSpatialGather(_)|PassRecipe::DiffuseSpatialResolve(_)|PassRecipe::DiffuseSpatialFilter(_)|PassRecipe::DiffuseSpatialComposite(_)=>Self::Unattributed,
            PassRecipe::DiffuseGather(_) => Self::JointStage(JointDiffuseStage::Gather),
            PassRecipe::DiffuseHierarchyGather(_) => Self::HierarchyGather,
            PassRecipe::DiffuseResolve(_) => Self::JointStage(JointDiffuseStage::Resolve),
            PassRecipe::DiffuseComposite(_) => Self::JointStage(JointDiffuseStage::Composite),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileError {
    InvalidVariants,
    UnknownPlan(PlanId),
    UnsupportedRecipe(PlanId, PassId),
    NoMeasuredPasses(PlanId),
    IncompatiblePlan(PlanId),
    RingPlan(PlanError),
    RingInit(InitError),
    ForeignGraph,
    UnregisteredPlan(PlanId),
    ZeroSubmission,
    InvalidJointDiffuseSchedule(PlanId),
    InvalidSelection,
    SelectionUnavailable(PlanId),
    CorrelationLost,
    Graph {
        error: GraphError,
        timing: Option<ProfileSubmission>,
    },
}
/// Exact per-attempt native timing admission/status, not graph owner/Present
/// acknowledgement. A raw completed receipt can only be correlated using this
/// exact owner and frame, and the caller must separately verify its real
/// successful output-consumer submission. Fields are not mutable/forgeable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProfileSubmission {
    owner: FrameOwner,
    frame: NonZeroU64,
    admission: Admission,
    status: FrameStatus,
}
impl ProfileSubmission {
    pub(super) fn new(
        owner: FrameOwner,
        frame: NonZeroU64,
        admission: Admission,
        status: FrameStatus,
    ) -> Self {
        Self {
            owner,
            frame,
            admission,
            status,
        }
    }
    pub fn owner(self) -> FrameOwner {
        self.owner
    }
    pub fn frame(self) -> NonZeroU64 {
        self.frame
    }
    pub fn admission(self) -> Admission {
        self.admission
    }
    pub fn status(self) -> FrameStatus {
        self.status
    }
}
pub struct ProfiledFrame<'frame> {
    native: NativeFrameReceipt<'frame>,
    timing: ProfileSubmission,
}
impl<'frame> ProfiledFrame<'frame> {
    pub(super) fn new(native: NativeFrameReceipt<'frame>, timing: ProfileSubmission) -> Self {
        Self { native, timing }
    }
    pub fn native(&self) -> &NativeFrameReceipt<'_> {
        &self.native
    }
    pub fn timing(&self) -> ProfileSubmission {
        self.timing
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scope {
    AllSingle,
    JointDiffuse,
    Selected(u16),
}
struct Variant {
    id: PlanId,
    schedule: Schedule,
    passes: Vec<(PassId, Kind)>,
    coverage: Option<SelectedCoverage>,
}
/// A private native ring sealed to the actual executor's process-local session
/// and epoch, not any graph with the same logical plan IDs. Setup-only bounded
/// allocation. No public raw context, marker or lane mutation.
pub struct GraphProfiler<'ctx> {
    owner: SessionTicket,
    epoch: GraphEpoch,
    variants: Vec<Variant>,
    ring: FrameRing<'ctx>,
}
impl<'ctx> GraphProfiler<'ctx> {
    pub(super) unsafe fn new(
        graph: &GraphExecutor<'ctx>,
        ids: &[PlanId],
        slots: usize,
    ) -> Result<Self, ProfileError> {
        unsafe { Self::new_scoped(graph, ids, slots, Scope::AllSingle) }
    }
    unsafe fn new_scoped(
        graph: &GraphExecutor<'ctx>,
        ids: &[PlanId],
        slots: usize,
        scope: Scope,
    ) -> Result<Self, ProfileError> {
        if ids.is_empty()
            || ids.len() > MAX_EXECUTION_VARIANTS
            || ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id))
        {
            return Err(ProfileError::InvalidVariants);
        }
        let mut prepared = Vec::with_capacity(ids.len());
        let mut common = None;
        for &id in ids {
            let plan = graph
                .session
                .plan(id)
                .ok_or(ProfileError::UnknownPlan(id))?;
            // The new reduced gather/upsample stages have no qualified
            // per-effect diagnostic schedule yet. Do not publish a partial G02
            // total using only old resolve/composite markers.
            if let Some(reduced) = graph.reduced_ao_controls.iter().find(|r| r.plan == id) {
                return Err(ProfileError::UnsupportedRecipe(id, reduced.pass));
            }
            let bypass = matches!(plan.mode(), Mode::Bypass { .. });
            let mut passes = Vec::with_capacity(plan.passes().len());
            let mut keys = Vec::new();
            let mut coverage = if let Scope::Selected(requested) = scope {
                Some(SelectedCoverage::new(id, requested, bypass))
            } else {
                None
            };
            for p in plan.passes() {
                let kind = graph
                    .profile_keys
                    .iter()
                    .find(|r| r.0 == id && r.1 == p.id())
                    .map(|r| r.2)
                    .ok_or(ProfileError::UnsupportedRecipe(id, p.id()))?;
                if kind == Kind::HierarchyTrace {
                    return Err(ProfileError::UnsupportedRecipe(id, p.id()));
                }
                if kind == Kind::HierarchyGather {
                    return Err(ProfileError::UnsupportedRecipe(id, p.id()));
                }
                if kind == Kind::LayeredColor {
                    return Err(ProfileError::UnsupportedRecipe(id, p.id()));
                }
                let kind = if let Some(coverage) = coverage.as_mut() {
                    coverage.classify(kind)
                } else {
                    match (scope, kind) {
                        (Scope::AllSingle, Kind::Measured(key)) => Kind::Measured(key),
                        (_, Kind::Unattributed) => Kind::Unattributed,
                        (Scope::AllSingle, Kind::SingleGeometry) => Kind::Unattributed,
                        (Scope::JointDiffuse, Kind::JointGeometry) => Kind::Unattributed,
                        (Scope::JointDiffuse, Kind::JointStage(stage)) => {
                            Kind::Measured(stage.private_key())
                        }
                        _ => return Err(ProfileError::UnsupportedRecipe(id, p.id())),
                    }
                };
                if let Kind::Measured(key) = kind {
                    keys.push(key);
                }
                passes.push((p.id(), kind));
            }
            if let Some(c) = coverage
                && !c.bypass
                && c.selected != c.requested
            {
                return Err(ProfileError::SelectionUnavailable(id));
            }
            if !bypass {
                if keys.is_empty() {
                    return Err(ProfileError::NoMeasuredPasses(id));
                }
                if scope == Scope::JointDiffuse
                    && !keys
                        .iter()
                        .copied()
                        .eq(JointDiffuseStage::ALL.map(JointDiffuseStage::private_key))
                {
                    return Err(ProfileError::InvalidJointDiffuseSchedule(id));
                }
                let measured = Plan::new(&keys).map_err(ProfileError::RingPlan)?;
                if common.is_some_and(|p| p != measured) {
                    return Err(ProfileError::IncompatiblePlan(id));
                }
                common = Some(measured);
            }
            prepared.push((id, bypass, passes, coverage));
        }
        let plan = common.ok_or(ProfileError::InvalidVariants)?;
        let mut variants = Vec::with_capacity(prepared.len());
        for (id, bypass, passes, coverage) in prepared {
            let lanes = [if bypass {
                Lane::Skipped(Skip::Disabled)
            } else {
                Lane::Active
            }; gge_profiler::frame_query::MAX_PASSES];
            let schedule = plan
                .schedule(&lanes[..plan.len()])
                .map_err(ProfileError::RingPlan)?;
            variants.push(Variant {
                id,
                schedule,
                passes,
                coverage,
            });
        }
        // SAFETY: this exact qualified private context is the executor's
        // serialized native owner; caller maintains no overlapping disjoint.
        let ring = unsafe { FrameRing::new(graph.context, plan, slots) }
            .map_err(ProfileError::RingInit)?;
        Ok(Self {
            owner: graph.session.ticket(),
            epoch: graph.epoch,
            variants,
            ring,
        })
    }
    pub fn owner(&self) -> FrameOwner {
        self.ring.owner()
    }
    pub fn pending_count(&self) -> usize {
        self.ring.pending_count()
    }
    pub fn plan(&self) -> Plan {
        self.ring.plan()
    }
    /// One actual oldest bounded DONOTFLUSH poll, never a wait/Map/Flush.
    pub fn poll_oldest(&mut self) -> FramePoll {
        self.ring.poll_oldest()
    }
    pub(super) fn invocation<'p>(
        &'p mut self,
        graph: SessionTicket,
        epoch: GraphEpoch,
        id: PlanId,
        submission: u64,
        out: &'p mut Option<ProfileSubmission>,
    ) -> Result<Invocation<'p, 'ctx>, ProfileError> {
        if graph != self.owner || epoch != self.epoch {
            return Err(ProfileError::ForeignGraph);
        }
        let frame = NonZeroU64::new(submission).ok_or(ProfileError::ZeroSubmission)?;
        let variant = self
            .variants
            .iter()
            .find(|v| v.id == id)
            .ok_or(ProfileError::UnregisteredPlan(id))?;
        Ok(Invocation {
            ring: &mut self.ring,
            frame,
            schedule: variant.schedule,
            passes: &variant.passes,
            out,
        })
    }
}
pub(super) struct Invocation<'p, 'ctx> {
    pub(super) ring: &'p mut FrameRing<'ctx>,
    pub(super) frame: NonZeroU64,
    pub(super) schedule: Schedule,
    pub(super) passes: &'p [(PassId, Kind)],
    pub(super) out: &'p mut Option<ProfileSubmission>,
}

/// A joint G03/G04 shader stage is intentionally not an EffectId or PassKey.
/// Its native calibrated interval covers both lanes together. No public raw
/// marker label can turn it into a per-effect interval.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum JointDiffuseStage {
    Gather,
    Resolve,
    Composite,
}
impl JointDiffuseStage {
    pub const ALL: [Self; 3] = [Self::Gather, Self::Resolve, Self::Composite];
    fn private_key(self) -> PassKey {
        // Private transport key for the existing native ring implementation.
        // It is never returned, exposed or projected as G03/G04 diagnostics.
        PassKey::new(3, self as u8).expect("closed joint native marker")
    }
}
/// Immutable single calibrated joint-scope receipt. Aggregate is the entire
/// registered owned graph interval; it is not a consumer acknowledgement.
/// ```compile_fail
/// use gge_gfx_d3d11::graph_executor::JointDiffuseReceipt;
/// fn forge(r: &mut JointDiffuseReceipt) { r.frame = std::num::NonZeroU64::MIN; }
/// ```
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JointDiffuseReceipt {
    owner: FrameOwner,
    frame: NonZeroU64,
    aggregate: Aggregate,
    stages: [PassTiming; 3],
}
impl JointDiffuseReceipt {
    fn from_ring(r: gge_profiler::frame_query::FrameReceipt, owner: FrameOwner) -> Option<Self> {
        if r.owner() != owner
            || r.passes().len() != 3
            || !r
                .passes()
                .map(|p| p.key)
                .eq(JointDiffuseStage::ALL.map(JointDiffuseStage::private_key))
        {
            return None;
        }
        let mut rows = r.passes();
        let stages = std::array::from_fn(|_| rows.next().expect("qualified joint stage").timing);
        Some(Self {
            owner,
            frame: r.frame(),
            aggregate: r.aggregate(),
            stages,
        })
    }
    pub fn owner(self) -> FrameOwner {
        self.owner
    }
    pub fn frame(self) -> NonZeroU64 {
        self.frame
    }
    pub fn aggregate(self) -> Aggregate {
        self.aggregate
    }
    pub fn stage(self, stage: JointDiffuseStage) -> PassTiming {
        self.stages[stage as usize]
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JointDiffusePoll {
    Empty,
    Pending { frame: NonZeroU64 },
    Completed(JointDiffuseReceipt),
    Unavailable { hresult: i32, abandoned: usize },
    CorrelationLost { abandoned: usize },
    Quarantined,
}
/// Sealed separate joint-only ring. No public `GraphProfiler`, `Plan`,
/// `PassKey`, or raw per-effect FrameReceipt escape this boundary.
/// ```compile_fail
/// use gge_gfx_d3d11::graph_executor::JointDiffuseProfiler;
/// fn escape<'a>(p: &mut JointDiffuseProfiler<'a>) { let _ = &mut p.inner; }
/// ```
pub struct JointDiffuseProfiler<'ctx> {
    pub(super) inner: GraphProfiler<'ctx>,
    pub(super) correlation_lost: bool,
}
impl<'ctx> JointDiffuseProfiler<'ctx> {
    pub(super) unsafe fn new(
        graph: &GraphExecutor<'ctx>,
        ids: &[PlanId],
        slots: usize,
    ) -> Result<Self, ProfileError> {
        Ok(Self {
            inner: unsafe { GraphProfiler::new_scoped(graph, ids, slots, Scope::JointDiffuse) }?,
            correlation_lost: false,
        })
    }
    pub fn owner(&self) -> FrameOwner {
        self.inner.owner()
    }
    pub fn pending_count(&self) -> usize {
        if self.correlation_lost {
            0
        } else {
            self.inner.pending_count()
        }
    }
    pub fn poll_oldest(&mut self) -> JointDiffusePoll {
        if self.correlation_lost {
            return JointDiffusePoll::Quarantined;
        }
        match self.inner.poll_oldest() {
            FramePoll::Empty => JointDiffusePoll::Empty,
            FramePoll::Pending { frame } => JointDiffusePoll::Pending { frame },
            FramePoll::Unavailable { hresult, abandoned } => {
                JointDiffusePoll::Unavailable { hresult, abandoned }
            }
            FramePoll::CorrelationLost { abandoned } => {
                self.correlation_lost = true;
                JointDiffusePoll::CorrelationLost { abandoned }
            }
            FramePoll::Quarantined => JointDiffusePoll::Quarantined,
            FramePoll::Completed(receipt) => {
                match JointDiffuseReceipt::from_ring(receipt, self.owner()) {
                    Some(receipt) => JointDiffusePoll::Completed(receipt),
                    None => {
                        self.correlation_lost = true;
                        JointDiffusePoll::CorrelationLost {
                            abandoned: 1 + self.inner.pending_count(),
                        }
                    }
                }
            }
        }
    }
}

/// Explicit subset of independently attributable native effect families. A
/// selected family includes every actual registered stage of that family in
/// the chosen active variants; shared diffuse is never an individual family.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum SelectedEffect {
    G01 = 1,
    G02 = 2,
    G05 = 5,
    G06 = 6,
    G07 = 7,
    G08 = 8,
    G09 = 9,
    G10 = 10,
    G11 = 11,
}
impl SelectedEffect {
    pub const ALL: [Self; 9] = [
        Self::G01,
        Self::G02,
        Self::G05,
        Self::G06,
        Self::G07,
        Self::G08,
        Self::G09,
        Self::G10,
        Self::G11,
    ];
    fn bit(self) -> u16 {
        1u16 << (self as u8)
    }
}
/// Exact immutable attribution coverage for a registered plan. The native
/// aggregate includes **all** actual graph passes, regardless of selected
/// stages. Unselected stages and joint work have no per-effect interval.
/// Setup `coverage(plan)` is only a declaration of the actual checked plan;
/// the successful native loan's sealed coverage and independent actual owner
/// consumer ACK bind a measurement to a submitted frame. No numeric omitted
/// stage cost can be inferred from this count.
/// ```compile_fail
/// use gge_gfx_d3d11::graph_executor::SelectedCoverage;
/// fn forge(c: &mut SelectedCoverage) { c.measured = 16; }
/// ```
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SelectedCoverage {
    plan: PlanId,
    bypass: bool,
    requested: u16,
    selected: u16,
    omitted: u16,
    measured: usize,
    omitted_stages: usize,
    joint_stages: usize,
    geometry: usize,
    generic: usize,
}
impl SelectedCoverage {
    fn new(plan: PlanId, requested: u16, bypass: bool) -> Self {
        Self {
            plan,
            bypass,
            requested,
            selected: 0,
            omitted: 0,
            measured: 0,
            omitted_stages: 0,
            joint_stages: 0,
            geometry: 0,
            generic: 0,
        }
    }
    fn classify(&mut self, kind: Kind) -> Kind {
        match kind {
            Kind::Measured(k) => {
                let effect = 1u16 << k.effect();
                if self.requested & effect != 0 {
                    self.selected |= effect;
                    self.measured += 1;
                    Kind::Measured(k)
                } else {
                    self.omitted |= effect;
                    self.omitted_stages += 1;
                    Kind::Unattributed
                }
            }
            Kind::JointStage(_) => {
                self.joint_stages += 1;
                Kind::Unattributed
            }
            Kind::JointGeometry | Kind::SingleGeometry => {
                self.geometry += 1;
                Kind::Unattributed
            }
            Kind::HierarchyTrace => Kind::HierarchyTrace, // rejected before classification
            Kind::HierarchyGather => Kind::HierarchyGather, // rejected before classification
            Kind::LayeredColor => Kind::LayeredColor,     // rejected before classification
            Kind::Unattributed => {
                self.generic += 1;
                Kind::Unattributed
            }
        }
    }
    pub fn plan(self) -> PlanId {
        self.plan
    }
    pub fn bypass(self) -> bool {
        self.bypass
    }
    pub fn requested(self, effect: SelectedEffect) -> bool {
        self.requested & effect.bit() != 0
    }
    pub fn measured(self, effect: SelectedEffect) -> bool {
        self.selected & effect.bit() != 0
    }
    pub fn omitted(self, effect: SelectedEffect) -> bool {
        self.omitted & effect.bit() != 0
    }
    pub fn measured_stages(self) -> usize {
        self.measured
    }
    pub fn omitted_stages(self) -> usize {
        self.omitted_stages
    }
    pub fn joint_stages(self) -> usize {
        self.joint_stages
    }
    pub fn geometry_passes(self) -> usize {
        self.geometry
    }
    pub fn generic_passes(self) -> usize {
        self.generic
    }
    pub fn total_passes(self) -> usize {
        self.measured + self.omitted_stages + self.joint_stages + self.geometry + self.generic
    }
}
/// Sealed graph-only interval with an explicit bounded subset of actual native
/// single-effect stage markers. No automatic truncation, no inferred omitted
/// cost and no sum of marker intervals substituted for the native aggregate.
pub struct SelectedGraphProfiler<'ctx> {
    pub(super) inner: GraphProfiler<'ctx>,
}
impl<'ctx> SelectedGraphProfiler<'ctx> {
    pub(super) unsafe fn new(
        graph: &GraphExecutor<'ctx>,
        ids: &[PlanId],
        slots: usize,
        effects: &[SelectedEffect],
    ) -> Result<Self, ProfileError> {
        if effects.is_empty() || effects.len() > SelectedEffect::ALL.len() {
            return Err(ProfileError::InvalidSelection);
        }
        let mut mask = 0;
        for &effect in effects {
            let bit = effect.bit();
            if mask & bit != 0 {
                return Err(ProfileError::InvalidSelection);
            }
            mask |= bit;
        }
        Ok(Self {
            inner: unsafe { GraphProfiler::new_scoped(graph, ids, slots, Scope::Selected(mask)) }?,
        })
    }
    pub fn owner(&self) -> FrameOwner {
        self.inner.owner()
    }
    pub fn pending_count(&self) -> usize {
        self.inner.pending_count()
    }
    pub fn plan(&self) -> Plan {
        self.inner.plan()
    }
    pub fn coverage(&self, id: PlanId) -> Option<SelectedCoverage> {
        self.inner.variants.iter().find(|v| v.id == id)?.coverage
    }
    pub(super) fn qualify_coverage(
        &self,
        owner: SessionTicket,
        epoch: GraphEpoch,
        id: PlanId,
    ) -> Result<SelectedCoverage, ProfileError> {
        if self.inner.owner != owner || self.inner.epoch != epoch {
            return Err(ProfileError::ForeignGraph);
        }
        self.coverage(id).ok_or(ProfileError::UnregisteredPlan(id))
    }
    pub fn poll_oldest(&mut self) -> FramePoll {
        self.inner.poll_oldest()
    }
}
/// Exact selected coverage is bound to the returned successful native graph
/// loan, not reconstructed from a later selected plan or caller metadata.
pub struct SelectedProfiledFrame<'frame> {
    frame: ProfiledFrame<'frame>,
    coverage: SelectedCoverage,
}
impl<'frame> SelectedProfiledFrame<'frame> {
    pub(super) fn new(frame: ProfiledFrame<'frame>, coverage: SelectedCoverage) -> Self {
        Self { frame, coverage }
    }
    pub fn native(&self) -> &NativeFrameReceipt<'_> {
        self.frame.native()
    }
    pub fn timing(&self) -> ProfileSubmission {
        self.frame.timing()
    }
    pub fn coverage(&self) -> SelectedCoverage {
        self.coverage
    }
}
