//! Provisional native executor for explicitly owned D3D11 compute/fullscreen graphs.
//! It bridges the checked CPU all-port session to actual typed views and the
//! scoped P01.4 guard. No external process, game, runtime shader compilation,
//! implicit resolve, arbitrary subresource alias, or GPU-completion claim.
use crate::{
    pass_state::{Bindings, Compute, Graphics, PassError, PassOutcome, PassScope, Range, Shader},
    resources::{ArenaError, NativeView, OwnedResources, ResourceSet, Ticket},
};
use gge_core::{
    execution_plan::{
        BackingId, CheckedExecutionPlan, Content, ExecutionError, ExecutionSession, ExportReceipt,
        FrameBinding, FrameReceipt, GraphEpoch, HistoryLink, PlanId, PlannedPass, PlannedPort,
        PortRole, RunError,
    },
    frame_graph::{
        Domain, Format, MAX_PASSES, MAX_PORTS_PER_PASS, MAX_RESOURCES, PassId, ResourceId, Shape,
        Storage,
    },
};
use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::{
            Direct3D::{D3D_SRV_DIMENSION_BUFFER, D3D_SRV_DIMENSION_TEXTURE2D},
            Direct3D11::*,
            Dxgi::Common::*,
        },
    },
    core::{IUnknown, Interface},
};

mod cloud_reduced;
mod cloud_temporal;
pub use cloud_reduced::{CloudReducedConstants, CloudReducedControlError, CloudReducedRecipe};
mod depth_hierarchy;
mod diffuse_hierarchy;
mod ssr_fresnel;
mod ssr_hierarchy;
pub use depth_hierarchy::{
    DEPTH_HIERARCHY_CONSTANT_BYTES, DepthHierarchyConstants, DepthHierarchyControlError,
    DepthHierarchyRecipe,
};
pub use diffuse_hierarchy::{
    DiffuseHierarchyConstants, DiffuseHierarchyError, DiffuseHierarchyQuality,
    DiffuseHierarchyRecipe, DiffuseHierarchyWork,
};
pub use ssr_environment::{
    SsrEnvironmentConstants, SsrEnvironmentControlError, SsrEnvironmentNativeInput,
    SsrEnvironmentRecipe,
};
use ssr_fresnel::environment as ssr_environment;
pub use ssr_fresnel::{SsrFresnelConstants, SsrFresnelControlError, SsrFresnelRecipe};
pub use ssr_hierarchy::{
    SsrHierarchyConstants, SsrHierarchyError, SsrHierarchyQuality, SsrHierarchyRecipe,
    SsrHierarchyWork,
};
mod contact;
mod contact_disk;
mod contact_relief;
pub use contact_disk::{
    CONTACT_DISK_CONSTANT_BYTES, ContactDiskConstants, ContactDiskControlError, ContactDiskRecipe,
};
pub use contact_relief::{
    ContactReliefConstants, ContactReliefControlError, ContactReliefNativeInput,
    ContactReliefRecipe,
};
mod fog;
mod g01_display;
mod g01_linear_display;
mod hemisphere_ambient;
mod horizon_ao;
mod layered_color;
mod profiling;
mod reduced_ao;
mod shared_surface;
pub use cloud_temporal::{
    CLOUD_RESOLVE_BYTES, CLOUD_VOLUME_BYTES, CloudCamera, CloudControlError, CloudRecipe,
    CloudTemporalConstants,
};
pub use hemisphere_ambient::{
    HemisphereAmbientConstants, HemisphereAmbientControlError, HemisphereAmbientNativeInput,
    HemisphereAmbientRecipe,
};
pub use horizon_ao::{
    HorizonAoConstants, HorizonAoControlError, HorizonAoNativeInput, HorizonAoRecipe,
};
pub use profiling::{
    GraphProfiler, JointDiffusePoll, JointDiffuseProfiler, JointDiffuseReceipt, JointDiffuseStage,
    ProfileError, ProfileSubmission, ProfiledFrame, SelectedCoverage, SelectedEffect,
    SelectedGraphProfiler, SelectedProfiledFrame,
};
pub use reduced_ao::{
    REDUCED_AO_CONSTANT_BYTES, ReducedAoConstants, ReducedAoControlError, ReducedAoQuality,
    ReducedAoRecipe,
};
mod diffuse_spatial;
mod gi;
pub use diffuse_spatial::{
    DIFFUSE_SPATIAL_BYTES, DIFFUSE_SPATIAL_GATHER_BYTES, DIFFUSE_SPATIAL_RESOLVE_BYTES,
    DiffuseSpatialConstants, DiffuseSpatialControlError, DiffuseSpatialRecipe,
};
pub use fog::{FOG_CONSTANT_BYTES, FogConstants, FogControlError, FogRecipe, FogReducedRecipe};
mod fog_local;
pub use fog_local::{FogLocalConstants, FogLocalControlError, FogLocalNativeInput, FogLocalRecipe};
mod fog_density;
pub use fog_density::{
    FogDensityConstants, FogDensityControlError, FogDensityNativeInput, FogDensityRecipe,
};
mod weather;
use weather::sun_disk as weather_solar_disk;
pub use weather::{
    ATMOSPHERE_CONSTANT_BYTES, AtmosphereConstants, AtmosphereRecipe, WEATHER_CONSTANT_BYTES,
    WeatherConstants, WeatherControlError, WeatherRecipe,
};
pub use weather_solar_disk::{
    SolarDiskConstants, SolarDiskControlError, SolarDiskNativeInput, SolarDiskRecipe,
};
mod water;
pub use water::{
    WATER_CONSTANT_BYTES, WaterConstants, WaterControlError, WaterDetailFoamRecipe, WaterRecipe,
};
mod water_medium;
pub use water_medium::{
    WaterMediumConstants, WaterMediumControlError, WaterMediumNativeInput, WaterMediumRecipe,
};
mod color_lut;
pub use color_lut::{ColorLutAtlas, ColorLutError, ColorLutRecipe};
mod cloud_self_shadow;
pub use cloud_multiple_scatter::{CloudMultipleScatterConstants, CloudMultipleScatterRecipe};
use cloud_self_shadow::multiple_scatter as cloud_multiple_scatter;
pub use cloud_self_shadow::{
    CloudSelfShadowConstants, CloudSelfShadowControlError, CloudSelfShadowNativeInputs,
    CloudSelfShadowRecipe,
};
mod dof;
pub use dof::{DofConstants, DofControlError, DofNativeInputs, DofRecipe};
mod lens_optics;
pub use lens_optics::{
    LensOpticsConstants, LensOpticsControlError, LensOpticsNativeInput, LensOpticsRecipe,
};
mod spatial_aa;
pub use spatial_aa::{
    SPATIAL_AA_CONSTANT_BYTES, SpatialAaConstants, SpatialAaControlError, SpatialAaRecipe,
};
mod sharpen;
pub use sharpen::{SHARPEN_CONSTANT_BYTES, SharpenConstants, SharpenControlError, SharpenRecipe};
mod color_grade;
pub use color_grade::{
    COLOR_GRADE_CONSTANT_BYTES, ColorGradeConstants, ColorGradeControlError, ColorGradeRecipe,
};
mod bloom;
pub use bloom::{BLOOM_CONSTANT_BYTES, BloomConstants, BloomControlError, BloomRecipe, BloomStage};
mod material;
pub use material::{
    MATERIAL_CONSTANT_BYTES, MaterialClearCoatRecipe, MaterialConstants, MaterialControlError,
    MaterialRecipe,
};
mod skin_diffusion;
pub use skin_diffusion::{
    SkinDiffusionConstants, SkinDiffusionControlError, SkinDiffusionNativeInput,
    SkinDiffusionRecipe,
};
mod material_spotlight;
pub use material_spotlight::{
    MaterialSpotlightConstants, MaterialSpotlightControlError, MaterialSpotlightNativeInput,
    MaterialSpotlightRecipe,
};
mod cloud_shadow;
pub use cloud_shadow::{
    CLOUD_SHADOW_RECEIVER_BYTES, CLOUD_SHADOW_VOLUME_BYTES, CloudShadowConstants,
    CloudShadowControlError, CloudShadowRecipe,
};

// Qualified for both FL11.0 and FL11.1. More than eight simultaneous UAVs,
// additional UAV slots and MSAA need distinct reviewed native recipes.
const COMPUTE_OUTPUTS: usize = D3D11_PS_CS_UAV_REGISTER_COUNT as usize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GraphError {
    Logical(ExecutionError),
    Guard(PassError),
    Arena(ArenaError),
    Native(i32),
    InvalidRecipe(PlanId, PassId),
    InvalidWaterControls(PlanId, PassId),
    InvalidWaterMediumControls(PlanId, PassId),
    InvalidContactDiskControls(PlanId, PassId),
    InvalidContactReliefControls(PlanId, PassId),
    InvalidDepthHierarchyControls(PlanId, PassId),
    InvalidReducedAoControls(PlanId, PassId),
    InvalidDiffuseSpatialControls(PlanId, PassId),
    RecipeCount,
    BindingCount,
    BindingRole(ResourceId),
    ForeignEpoch(ResourceId),
    ForeignDevice(ResourceId),
    NativeView(ResourceId),
    UnsupportedShape(ResourceId),
    MissingArena,
    ForeignArena,
    DispatchOverflow,
    DrawOverflow,
    UnexpectedBypass,
    /// The exact owned G07 controls were not uploaded for this submission.
    InvalidFogControls(PlanId, PassId),
    InvalidFogLocalControls(PlanId, PassId),
    InvalidFogDensityControls(PlanId, PassId),
    /// Exact owned G11 controls were not uploaded for this submission.
    InvalidWeatherControls(PlanId, PassId),
    InvalidSolarDiskControls(PlanId, PassId),
    StaleMaterialControls(PlanId),
    InvalidSkinDiffusionControls(PlanId, PassId),
    InvalidHemisphereAmbientControls(PlanId, PassId),
    InvalidMaterialSpotlightControls(PlanId, PassId),
    InvalidHorizonAoControls(PlanId, PassId),
    InvalidColorGradeControls(PlanId, PassId),
    InvalidColorLutAtlas(PlanId, PassId),
    InvalidSpatialAaControls(PlanId, PassId),
    InvalidCloudSelfShadowControls(PlanId, PassId),
    InvalidDofControls(PlanId, PassId),
    InvalidLensOpticsControls(PlanId, PassId),
    InvalidSharpenControls(PlanId, PassId),
    InvalidBloomControls(PlanId, PassId),
    /// Exact owned G08 volume and receiver controls not uploaded for this submission.
    InvalidCloudShadowControls(PlanId, PassId),
    StaleCloudTemporalControls(PlanId),
    InvalidCloudReducedControls(PlanId, PassId),
    InvalidSsrFresnelControls(PlanId),
    InvalidSsrEnvironmentControls(PlanId, PassId),
    CombinedCloudMismatch(PlanId, PassId),
    ProfilingSchedule,
}
impl From<ExecutionError> for GraphError {
    fn from(e: ExecutionError) -> Self {
        Self::Logical(e)
    }
}
impl From<PassError> for GraphError {
    fn from(e: PassError) -> Self {
        Self::Guard(e)
    }
}
impl From<ArenaError> for GraphError {
    fn from(e: ArenaError) -> Self {
        Self::Arena(e)
    }
}
fn native<T>(result: windows::core::Result<T>) -> Result<T, GraphError> {
    result.map_err(|e| GraphError::Native(e.code().0))
}
fn identity<T: Interface>(value: &T) -> Result<IUnknown, GraphError> {
    native(value.cast())
}
fn same<A: Interface, B: Interface>(a: &A, b: &B) -> Result<bool, GraphError> {
    Ok(identity(a)?.as_raw() == identity(b)?.as_raw())
}

/// One pre-registered trusted SM5 compute recipe, with ordered graph reads in
/// t0.. and writes in u0... The supplied shader/linkage/CB/sampler data must
/// correspond exactly to that plan/pass and cover every declared output pixel.
/// The owned adapter attests this separately; a COM shader object is not proof
/// of trusted bytecode, group shape, complete writes or resource semantics.
#[derive(Clone, Copy)]
pub struct ComputeRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub classes: &'a [Option<ID3D11ClassInstance>],
    pub constants: &'a [Option<ID3D11Buffer>],
    pub samplers: &'a [Option<ID3D11SamplerState>],
    pub threads: [u32; 2],
}
/// Trusted fullscreen writer. The first `vertex_reads` declared graph read
/// ports bind to VS t0..; the rest bind to PS t0... Color writes bind ordered
/// RTVs, with an optional last D32 depth-family write. All outputs are full
/// overwrite (fixed no blend, full viewport/scissor, always-write D32 depth).
/// Composition must be in the shader using separate declared SRVs; no in-place
/// blend/load of a logically uninitialized graph target, discard, geometry or MSAA.
#[derive(Clone, Copy)]
pub struct GraphicsRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub vertex: &'a ID3D11VertexShader,
    pub vertex_classes: &'a [Option<ID3D11ClassInstance>],
    pub vertex_constants: &'a [Option<ID3D11Buffer>],
    pub vertex_samplers: &'a [Option<ID3D11SamplerState>],
    pub vertex_reads: usize,
    pub pixel: &'a ID3D11PixelShader,
    pub pixel_classes: &'a [Option<ID3D11ClassInstance>],
    pub pixel_constants: &'a [Option<ID3D11Buffer>],
    pub pixel_samplers: &'a [Option<ID3D11SamplerState>],
}
#[derive(Clone, Copy)]
pub enum PassRecipe<'a> {
    Compute(ComputeRecipe<'a>),
    /// Actual current forward D32 to the first half-size metric range.
    DepthHierarchySeed(DepthHierarchyRecipe<'a>),
    /// Exact predecessor range to the next half-size current level.
    DepthHierarchyReduce(DepthHierarchyRecipe<'a>),
    /// Existing verified histogram: t0 qualified HDR, u0 exact private typed
    /// bins. Guard clears the whole admitted buffer before the actual dispatch.
    LuminanceHistogram(ComputeRecipe<'a>),
    /// Existing reset/adapt meter: typed bins t0, optional prior meter t1,
    /// exact 1x1 new meter u0. One verified 1x1 dispatch.
    ExposureResolve(ComputeRecipe<'a>),
    /// Exact current pre-HUD preview from its actual qualified HDR and next meter.
    ExposurePreview(GraphicsRecipe<'a>),
    /// Explicit separately encoded HUD over that exact current pre-HUD preview.
    HudComposite(GraphicsRecipe<'a>),
    /// Split G01 current HDR -> display-linear F4, no transfer.
    ToneLinearNeutral(GraphicsRecipe<'a>),
    ToneLinearAuto(GraphicsRecipe<'a>),
    /// Split G01 exactly one final scene encode + paired current validity.
    LinearEncode(GraphicsRecipe<'a>),
    LinearHudEncode(GraphicsRecipe<'a>),
    /// Exact owned G02 metric reconstruction/gather, depth+normal -> factor+position.
    AmbientOcclusionGather(ComputeRecipe<'a>),
    /// Half gather from the actual current shared level-1 range + D32/normal.
    AmbientOcclusionReducedGather(ReducedAoRecipe<'a>),
    /// Edge-aware full resolution resolve, exact same current source and half sample.
    AmbientOcclusionUpsample(ReducedAoRecipe<'a>),
    /// Exact cold/warm G02 temporal resolve, including explicit null optional tail.
    AmbientOcclusionResolve(ComputeRecipe<'a>),
    /// Exact current resolved AO and its own metric positions/normals, presentation only.
    AmbientOcclusionSpatial(ComputeRecipe<'a>),
    /// Explicit owned HDR and diffuse ambient contribution, resolved or spatial AO.
    AmbientOcclusionComposite(ComputeRecipe<'a>),
    /// Existing AO composite bytecode over the owner's exact bounded original
    /// [0,64] HDR and explicit ambient subset, only to the closed internal layer.
    LayeredAmbientComposite(ComputeRecipe<'a>),
    /// Existing diffuse composite bytecode adds newly resolved, not already
    /// included, bounce/sky over the exact preceding ambient-adjusted layer.
    LayeredDiffuseComposite(ComputeRecipe<'a>),
    /// One actual current owned normal/motion/reflection-material/diffuse-albedo
    /// MRT tuple and final D32 for the existing AO, SSR and joint diffuse readers.
    /// No game/source discovery or conversion of previously exported textures.
    SharedSurfaceGeometry(GraphicsRecipe<'a>),
    /// Exact owned SSR geometry: normal/motion/material MRT and final D32.
    ReflectionGeometry(GraphicsRecipe<'a>),
    /// Explicit current geometry/material/base to fresh reflection + hit history.
    ReflectionTrace(ComputeRecipe<'a>),
    /// Exact current depth hierarchy-assisted cold SSR trace.
    ReflectionHierarchyTrace(SsrHierarchyRecipe<'a>),
    /// Existing SSR trace over the exact current AO→GI internal source and
    /// the very same actual SharedSurfaceGeometry depth/normal/material.
    LayeredReflectionTrace(ComputeRecipe<'a>),
    /// Cold/warm dual receiver+hit, paired history with fixed optional slots.
    ReflectionResolve(ComputeRecipe<'a>),
    /// Same current resolved SSR/hit/geometry/material, roughness presentation only.
    ReflectionSpatial(ComputeRecipe<'a>),
    /// Original trace/resolve native ABI with a shared explicit current optical holder.
    ReflectionFresnelTrace(SsrFresnelRecipe<'a>),
    ReflectionFresnelResolve(SsrFresnelRecipe<'a>),
    ReflectionFresnelComposite(SsrFresnelRecipe<'a>),
    ReflectionEnvironmentTrace(SsrEnvironmentRecipe<'a>),
    ReflectionEnvironmentResolve(SsrEnvironmentRecipe<'a>),
    ReflectionEnvironmentReference(SsrEnvironmentRecipe<'a>),
    ReflectionEnvironmentComposite(SsrEnvironmentRecipe<'a>),
    /// Same explicit original base/material and actual resolved reflection only.
    ReflectionComposite(ComputeRecipe<'a>),
    /// Existing SSR composite reading the exact same layered trace source,
    /// material and cold resolved reflection; distinct actual scene output.
    LayeredReflectionComposite(ComputeRecipe<'a>),
    /// Exact owned diffuse geometry: normal/motion/albedo MRT and final D32.
    DiffuseGeometry(GraphicsRecipe<'a>),
    /// Exact bounded direct-only bounce and separate visible sky gathering.
    DiffuseGather(ComputeRecipe<'a>),
    /// Exact current depth hierarchy-assisted cold joint diffuse gather.
    DiffuseHierarchyGather(DiffuseHierarchyRecipe<'a>),
    /// Independent cold/warm bounce and sky lane history with exact shared geometry.
    DiffuseResolve(ComputeRecipe<'a>),
    /// Explicit original base plus both resolved lanes from the same resolve.
    DiffuseComposite(ComputeRecipe<'a>),
    /// Original gather/resolve shader ABI on paired private current controls.
    DiffuseSpatialGather(DiffuseSpatialRecipe<'a>),
    DiffuseSpatialResolve(DiffuseSpatialRecipe<'a>),
    /// Current-only supported spatial reconstruction, never temporal history.
    DiffuseSpatialFilter(DiffuseSpatialRecipe<'a>),
    DiffuseSpatialComposite(ComputeRecipe<'a>),
    /// Exact owned G07 fog with privately uploaded submission-stamped controls.
    FogVolume(FogRecipe<'a>),
    /// Conservative two-stage current fog, no history or profile attribution.
    FogReducedSeed(FogReducedRecipe<'a>),
    FogReducedResolve(FogReducedRecipe<'a>),
    /// Actual unchanged native current baseline + separate explicit local medium.
    FogLocalBaseline(FogLocalRecipe<'a>),
    FogLocalEmission(FogLocalRecipe<'a>),
    FogDensityBaseline(FogDensityRecipe<'a>),
    FogDensityApply(FogDensityRecipe<'a>),
    /// Exact owned receiver/caster D32/normal/motion/mask MRT geometry.
    ContactGeometry(GraphicsRecipe<'a>),
    ContactReliefGeometry(GraphicsRecipe<'a>),
    ContactRelief(ContactReliefRecipe<'a>),
    /// Exact directional contact shadow trace using known direct component.
    ContactTrace(ComputeRecipe<'a>),
    /// Cold finite angular light disk with private current eighty-byte controls.
    ContactDiskTrace(ContactDiskRecipe<'a>),
    /// Exact dual receiver/blocker cold/warm temporal resolve.
    ContactResolve(ComputeRecipe<'a>),
    /// Direct-only attenuation, same original, direct/mask and resolved shadow.
    ContactComposite(ComputeRecipe<'a>),
    /// Exact owned G11 separated component light with private stamped controls.
    WeatherLight(WeatherRecipe<'a>),
    /// Explicit current owner sky boundary and ray, not old G11 marker.
    WeatherAtmosphere(AtmosphereRecipe<'a>),
    WeatherSolarDiskBaseline(SolarDiskRecipe<'a>),
    WeatherSolarDisk(SolarDiskRecipe<'a>),
    /// Exact owned water/wetness dual optical rays and known diffuse.
    WaterWetness(WaterRecipe<'a>),
    /// Distinct current native world detail/foam input, not the old water marker.
    WaterDetailFoam(WaterDetailFoamRecipe<'a>),
    WaterMediumBaseline(WaterMediumRecipe<'a>),
    WaterMedium(WaterMediumRecipe<'a>),
    /// Exact material lighting with private validated native b0 per submission.
    MaterialLighting(MaterialRecipe<'a>),
    /// Distinct current owner coat source, no old G10 marker retagging.
    MaterialClearCoat(MaterialClearCoatRecipe<'a>),
    SkinDiffusionBaseline(SkinDiffusionRecipe<'a>),
    SkinDiffusion(SkinDiffusionRecipe<'a>),
    HemisphereAmbient(HemisphereAmbientRecipe<'a>),
    MaterialSpotlightBaseline(MaterialSpotlightRecipe<'a>),
    MaterialSpotlight(MaterialSpotlightRecipe<'a>),
    HorizonAo(HorizonAoRecipe<'a>),
    /// Exact owned post-tone-map display-linear grade before any transfer.
    DisplayColorGrade(ColorGradeRecipe<'a>),
    /// Explicit immutable, owner-qualified display-linear 3D LUT atlas.
    DisplayColorLut(ColorLutRecipe<'a>),
    /// Conservative qualified owned display-linear spatial edge smoothing.
    DisplaySpatialAa(SpatialAaRecipe<'a>),
    /// Explicit current owned weather self-shadow proxy, no history.
    CloudSelfShadowBaseline(CloudSelfShadowRecipe<'a>),
    CloudSelfShadow(CloudSelfShadowRecipe<'a>),
    CloudMultipleScatterBaseline(CloudMultipleScatterRecipe<'a>),
    CloudMultipleScatterSingle(CloudMultipleScatterRecipe<'a>),
    CloudMultipleScatter(CloudMultipleScatterRecipe<'a>),
    /// Explicit current owned display-linear and D32 depth defocus proxy.
    DepthOfField(DofRecipe<'a>),
    DisplayLensOptics(LensOpticsRecipe<'a>),
    /// Conservative bounded owned display-linear local luma sharpening.
    DisplaySharpen(SharpenRecipe<'a>),
    /// Four closed current owned HDR bloom stages with exact shared lineage.
    Bloom(BloomRecipe<'a>),
    /// Exact G08 ground-to-sun cloud field; actual sparse t2..6/u2..4 only.
    CloudShadow(CloudShadowRecipe<'a>),
    /// Exact owned current cloud volume march (scatter and optical geometry).
    CloudTemporalMarch(CloudRecipe<'a>),
    /// Exact same current volume, qualified cold/warm ray-cloud history resolve.
    CloudTemporalResolve(CloudRecipe<'a>),
    /// Quarter-area current cloud optical scratch and exact full fallback.
    CloudReducedMarch(CloudReducedRecipe<'a>),
    CloudReducedCompose(CloudReducedRecipe<'a>),
    Fullscreen(GraphicsRecipe<'a>),
}
impl PassRecipe<'_> {
    fn is_split_g01(self) -> bool {
        matches!(
            self,
            Self::ToneLinearNeutral(_)
                | Self::ToneLinearAuto(_)
                | Self::LinearEncode(_)
                | Self::LinearHudEncode(_)
        )
    }
    fn key(self) -> (PlanId, PassId) {
        match self {
            Self::ReflectionHierarchyTrace(r) => (r.plan, r.pass),
            Self::ReflectionFresnelTrace(r)
            | Self::ReflectionFresnelResolve(r)
            | Self::ReflectionFresnelComposite(r) => (r.plan, r.pass),
            Self::ReflectionEnvironmentTrace(r)
            | Self::ReflectionEnvironmentResolve(r)
            | Self::ReflectionEnvironmentReference(r)
            | Self::ReflectionEnvironmentComposite(r) => (r.plan, r.pass),
            Self::DiffuseHierarchyGather(r) => (r.plan, r.pass),
            Self::DiffuseSpatialGather(r)
            | Self::DiffuseSpatialResolve(r)
            | Self::DiffuseSpatialFilter(r) => (r.plan, r.pass),
            Self::MaterialLighting(r) => (r.plan, r.pass),
            Self::MaterialClearCoat(r) => (r.plan, r.pass),
            Self::SkinDiffusionBaseline(r) | Self::SkinDiffusion(r) => (r.plan, r.pass),
            Self::HemisphereAmbient(r) => (r.plan, r.pass),
            Self::MaterialSpotlightBaseline(r) | Self::MaterialSpotlight(r) => (r.plan, r.pass),
            Self::HorizonAo(r) => (r.plan, r.pass),
            Self::DisplayColorGrade(r) => (r.plan, r.pass),
            Self::DisplayColorLut(r) => (r.plan, r.pass),
            Self::DepthHierarchySeed(r) | Self::DepthHierarchyReduce(r) => (r.plan, r.pass),
            Self::AmbientOcclusionReducedGather(r) | Self::AmbientOcclusionUpsample(r) => {
                (r.plan, r.pass)
            }
            Self::DisplaySpatialAa(r) => (r.plan, r.pass),
            Self::CloudSelfShadowBaseline(r) | Self::CloudSelfShadow(r) => (r.plan, r.pass),
            Self::CloudMultipleScatterBaseline(r)
            | Self::CloudMultipleScatterSingle(r)
            | Self::CloudMultipleScatter(r) => (r.plan, r.pass),
            Self::DepthOfField(r) => (r.plan, r.pass),
            Self::DisplayLensOptics(r) => (r.plan, r.pass),
            Self::DisplaySharpen(r) => (r.plan, r.pass),
            Self::Bloom(r) => (r.plan, r.pass),
            Self::CloudTemporalMarch(r) | Self::CloudTemporalResolve(r) => (r.plan, r.pass),
            Self::CloudReducedMarch(r) | Self::CloudReducedCompose(r) => (r.plan, r.pass),
            Self::Compute(r)
            | Self::LuminanceHistogram(r)
            | Self::ExposureResolve(r)
            | Self::AmbientOcclusionGather(r)
            | Self::AmbientOcclusionResolve(r)
            | Self::AmbientOcclusionSpatial(r)
            | Self::AmbientOcclusionComposite(r)
            | Self::LayeredAmbientComposite(r)
            | Self::LayeredDiffuseComposite(r)
            | Self::ReflectionTrace(r)
            | Self::LayeredReflectionTrace(r)
            | Self::ReflectionResolve(r)
            | Self::ReflectionSpatial(r)
            | Self::ReflectionComposite(r)
            | Self::LayeredReflectionComposite(r)
            | Self::DiffuseGather(r)
            | Self::DiffuseResolve(r)
            | Self::DiffuseComposite(r)
            | Self::DiffuseSpatialComposite(r)
            | Self::ContactTrace(r)
            | Self::ContactResolve(r)
            | Self::ContactComposite(r) => (r.plan, r.pass),
            Self::WaterWetness(r) => (r.plan, r.pass),
            Self::WaterDetailFoam(r) => (r.plan, r.pass),
            Self::WaterMediumBaseline(r) | Self::WaterMedium(r) => (r.plan, r.pass),
            Self::Fullscreen(r)
            | Self::ExposurePreview(r)
            | Self::HudComposite(r)
            | Self::ToneLinearNeutral(r)
            | Self::ToneLinearAuto(r)
            | Self::LinearEncode(r)
            | Self::LinearHudEncode(r)
            | Self::SharedSurfaceGeometry(r)
            | Self::ReflectionGeometry(r)
            | Self::DiffuseGeometry(r)
            | Self::ContactGeometry(r)
            | Self::ContactReliefGeometry(r) => (r.plan, r.pass),
            Self::ContactRelief(r) => (r.plan, r.pass),
            Self::FogVolume(r) => (r.plan, r.pass),
            Self::ContactDiskTrace(r) => (r.plan, r.pass),
            Self::FogReducedSeed(r) | Self::FogReducedResolve(r) => (r.plan, r.pass),
            Self::FogLocalBaseline(r) | Self::FogLocalEmission(r) => (r.plan, r.pass),
            Self::FogDensityBaseline(r) | Self::FogDensityApply(r) => (r.plan, r.pass),
            Self::WeatherLight(r) => (r.plan, r.pass),
            Self::WeatherAtmosphere(r) => (r.plan, r.pass),
            Self::WeatherSolarDiskBaseline(r) | Self::WeatherSolarDisk(r) => (r.plan, r.pass),
            Self::CloudShadow(r) => (r.plan, r.pass),
        }
    }
}
#[derive(Clone, Copy)]
enum Recipe<'a> {
    Compute {
        recipe: ComputeRecipe<'a>,
        groups: [u32; 3],
        clear_histogram: bool,
        null_read_tail: usize,
    },
    Fullscreen {
        recipe: GraphicsRecipe<'a>,
        extent: [u32; 2],
        color_writes: usize,
        depth_write: bool,
    },
}
impl Recipe<'_> {
    fn key(self) -> (PlanId, PassId) {
        match self {
            Self::Compute { recipe, .. } => (recipe.plan, recipe.pass),
            Self::Fullscreen { recipe, .. } => (recipe.plan, recipe.pass),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RequiredView {
    Read,
    Uav,
    Rtv,
    Dsv,
}
const COLOR_OUTPUTS: usize = D3D11_SIMULTANEOUS_RENDER_TARGET_COUNT as usize;
/// Ordinary, private same-device textures only. Input and ExternalOutput
/// are explicit producer/consumer loans, not shared-handle imports. Arena
/// resources use the actual generation-checked P01.4 ticket.
#[derive(Clone, Copy)]
pub enum Source<'a> {
    Input {
        texture: &'a ID3D11Texture2D,
        srv: &'a ID3D11ShaderResourceView,
        producer_epoch: GraphEpoch,
        producer_submission: u64,
    },
    Arena {
        ticket: Ticket,
    },
    ExternalOutput {
        texture: &'a ID3D11Texture2D,
        srv: &'a ID3D11ShaderResourceView,
        uav: &'a ID3D11UnorderedAccessView,
        epoch: GraphEpoch,
    },
    ExternalColor {
        texture: &'a ID3D11Texture2D,
        srv: &'a ID3D11ShaderResourceView,
        rtv: &'a ID3D11RenderTargetView,
        epoch: GraphEpoch,
    },
    ExternalDepth {
        texture: &'a ID3D11Texture2D,
        srv: &'a ID3D11ShaderResourceView,
        dsv: &'a ID3D11DepthStencilView,
        epoch: GraphEpoch,
    },
}
#[derive(Clone, Copy)]
pub struct NativeBinding<'a> {
    pub id: ResourceId,
    pub declared_backing: Option<u64>,
    pub source: Source<'a>,
}
#[derive(Clone, Copy)]
struct ResourceViews<'a> {
    texture: Option<&'a ID3D11Texture2D>,
    histogram: Option<&'a ID3D11Buffer>,
    srv: &'a ID3D11ShaderResourceView,
    uav: Option<&'a ID3D11UnorderedAccessView>,
    rtv: Option<&'a ID3D11RenderTargetView>,
    dsv: Option<&'a ID3D11DepthStencilView>,
}
#[derive(Clone, Copy)]
struct Actual<'a> {
    id: ResourceId,
    backing: BackingId,
    views: ResourceViews<'a>,
}
#[derive(Clone, Copy)]
pub struct NativeExport<'a> {
    receipt: ExportReceipt,
    texture: &'a ID3D11Texture2D,
    srv: &'a ID3D11ShaderResourceView,
}
impl<'a> NativeExport<'a> {
    pub fn receipt(self) -> ExportReceipt {
        self.receipt
    }
    pub fn texture(self) -> &'a ID3D11Texture2D {
        self.texture
    }
    pub fn srv(self) -> &'a ID3D11ShaderResourceView {
        self.srv
    }
}
/// Borrowed qualified export views and logical receipts, not completion fences.
/// The frame's borrow prevents another executor submission while the view is
/// in use; the owner still must not keep independent COM clones or assume a
/// receipt proves pixels/GPU completion or a native owner ACK. Scratch views
/// never escape. The qualified logical and native labels are immutable.
/// ```compile_fail
/// use gge_gfx_d3d11::graph_executor::NativeFrameReceipt;
/// use gge_core::execution_plan::FrameReceipt;
/// fn forge<'a>(r: &mut NativeFrameReceipt<'a>, other: FrameReceipt) { r.logical = other; }
/// ```
pub struct NativeFrameReceipt<'a> {
    logical: FrameReceipt,
    exports: [Option<NativeExport<'a>>; MAX_RESOURCES],
    count: usize,
}
impl NativeFrameReceipt<'_> {
    pub fn logical(&self) -> &FrameReceipt {
        &self.logical
    }
    pub fn exports(&self) -> impl ExactSizeIterator<Item = NativeExport<'_>> + '_ {
        self.exports[..self.count]
            .iter()
            .map(|e| e.expect("checked native export"))
    }
}
fn formats(shape: Shape, required: RequiredView) -> Option<(DXGI_FORMAT, DXGI_FORMAT)> {
    if shape.samples != 1 || shape.is_histogram() {
        return None;
    }
    let format = match shape.format {
        Format::Rgba8Unorm => DXGI_FORMAT_R8G8B8A8_UNORM,
        Format::Rgba16Float => DXGI_FORMAT_R16G16B16A16_FLOAT,
        Format::Rgba32Float => DXGI_FORMAT_R32G32B32A32_FLOAT,
        Format::R32Uint => DXGI_FORMAT_R32_UINT,
        Format::R32DepthFamily if matches!(required, RequiredView::Read | RequiredView::Dsv) => {
            return Some((DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_R32_FLOAT));
        }
        Format::R32DepthFamily => return None,
    };
    if required == RequiredView::Dsv {
        return None;
    }
    Some((format, format))
}
fn qualify<'a>(
    device: &ID3D11Device,
    id: ResourceId,
    shape: Shape,
    required: RequiredView,
    views: ResourceViews<'a>,
) -> Result<Actual<'a>, GraphError> {
    if shape.is_histogram() {
        return qualify_histogram(device, id, shape, required, views);
    }
    let texture = views.texture.ok_or(GraphError::BindingRole(id))?;
    if views.histogram.is_some() {
        return Err(GraphError::BindingRole(id));
    }
    let (texture_format, srv_format) =
        formats(shape, required).ok_or(GraphError::UnsupportedShape(id))?;
    // SAFETY: all supplied objects are live native COM views of the explicit
    // owner. Read-only device, resource identity and descriptor queries.
    unsafe {
        if !same(device, &native(texture.GetDevice())?)?
            || !same(device, &native(views.srv.GetDevice())?)?
        {
            return Err(GraphError::ForeignDevice(id));
        }
        let owner = identity(texture)?;
        let usage = if shape.is_display_lut_atlas() {
            if required != RequiredView::Read {
                return Err(GraphError::BindingRole(id));
            }
            D3D11_USAGE_IMMUTABLE
        } else {
            D3D11_USAGE_DEFAULT
        };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        if (
            desc.Width,
            desc.Height,
            desc.Format,
            desc.MipLevels,
            desc.ArraySize,
            desc.SampleDesc.Count,
            desc.SampleDesc.Quality,
            desc.Usage,
            desc.CPUAccessFlags,
            desc.MiscFlags,
        ) != (
            shape.width,
            shape.height,
            texture_format,
            1,
            1,
            1,
            0,
            usage,
            0,
            0,
        ) || desc.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 == 0
            || (shape.is_display_lut_atlas()
                && desc.BindFlags != D3D11_BIND_SHADER_RESOURCE.0 as u32)
        {
            return Err(GraphError::NativeView(id));
        }
        let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
        views.srv.GetDesc(&mut srv_desc);
        if !same(&native(views.srv.GetResource())?, texture)?
            || srv_desc.ViewDimension != D3D_SRV_DIMENSION_TEXTURE2D
            || srv_desc.Format != srv_format
        {
            return Err(GraphError::NativeView(id));
        }
        let base = srv_desc.Anonymous.Texture2D;
        if base.MostDetailedMip != 0 || base.MipLevels != 1 {
            return Err(GraphError::NativeView(id));
        }
        if match required {
            RequiredView::Read => false,
            RequiredView::Uav => views.uav.is_none(),
            RequiredView::Rtv => views.rtv.is_none(),
            RequiredView::Dsv => views.dsv.is_none(),
        } {
            return Err(GraphError::BindingRole(id));
        }
        if let Some(uav) = views.uav {
            if !same(device, &native(uav.GetDevice())?)? {
                return Err(GraphError::ForeignDevice(id));
            }
            let mut uav_desc = D3D11_UNORDERED_ACCESS_VIEW_DESC::default();
            uav.GetDesc(&mut uav_desc);
            if !same(&native(uav.GetResource())?, texture)?
                || uav_desc.ViewDimension != D3D11_UAV_DIMENSION_TEXTURE2D
                || uav_desc.Format != texture_format
                || desc.BindFlags & D3D11_BIND_UNORDERED_ACCESS.0 as u32 == 0
            {
                return Err(GraphError::NativeView(id));
            }
            if uav_desc.Anonymous.Texture2D.MipSlice != 0 {
                return Err(GraphError::NativeView(id));
            }
        }
        if let Some(rtv) = views.rtv {
            if !same(device, &native(rtv.GetDevice())?)? {
                return Err(GraphError::ForeignDevice(id));
            }
            let mut view = D3D11_RENDER_TARGET_VIEW_DESC::default();
            rtv.GetDesc(&mut view);
            if shape.format == Format::R32DepthFamily
                || !same(&native(rtv.GetResource())?, texture)?
                || view.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE2D
                || view.Format != texture_format
                || desc.BindFlags & D3D11_BIND_RENDER_TARGET.0 as u32 == 0
            {
                return Err(GraphError::NativeView(id));
            }
            if view.Anonymous.Texture2D.MipSlice != 0 {
                return Err(GraphError::NativeView(id));
            }
        }
        if let Some(dsv) = views.dsv {
            if !same(device, &native(dsv.GetDevice())?)? {
                return Err(GraphError::ForeignDevice(id));
            }
            let mut view = D3D11_DEPTH_STENCIL_VIEW_DESC::default();
            dsv.GetDesc(&mut view);
            if shape.format != Format::R32DepthFamily
                || !same(&native(dsv.GetResource())?, texture)?
                || view.ViewDimension != D3D11_DSV_DIMENSION_TEXTURE2D
                || view.Format != DXGI_FORMAT_D32_FLOAT
                || view.Flags != 0
                || desc.BindFlags & D3D11_BIND_DEPTH_STENCIL.0 as u32 == 0
            {
                return Err(GraphError::NativeView(id));
            }
            if view.Anonymous.Texture2D.MipSlice != 0 {
                return Err(GraphError::NativeView(id));
            }
        }
        let backing =
            BackingId::new(owner.as_raw() as usize as u64).ok_or(GraphError::NativeView(id))?;
        Ok(Actual { id, backing, views })
    }
}
fn qualify_histogram<'a>(
    device: &ID3D11Device,
    id: ResourceId,
    shape: Shape,
    required: RequiredView,
    views: ResourceViews<'a>,
) -> Result<Actual<'a>, GraphError> {
    if shape.width != 256
        || shape.height != 1
        || shape.samples != 1
        || shape.format != Format::R32Uint
        || !matches!(required, RequiredView::Read | RequiredView::Uav)
    {
        return Err(GraphError::UnsupportedShape(id));
    }
    if views.texture.is_some() || views.rtv.is_some() || views.dsv.is_some() {
        return Err(GraphError::BindingRole(id));
    }
    let buffer = views.histogram.ok_or(GraphError::BindingRole(id))?;
    let uav = views.uav.ok_or(GraphError::BindingRole(id))?;
    unsafe {
        if !same(device, &native(buffer.GetDevice())?)?
            || !same(device, &native(views.srv.GetDevice())?)?
            || !same(device, &native(uav.GetDevice())?)?
        {
            return Err(GraphError::ForeignDevice(id));
        }
        let owner = identity(buffer)?;
        let mut b = D3D11_BUFFER_DESC::default();
        let mut r = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
        let mut w = D3D11_UNORDERED_ACCESS_VIEW_DESC::default();
        buffer.GetDesc(&mut b);
        views.srv.GetDesc(&mut r);
        uav.GetDesc(&mut w);
        if b.ByteWidth != 1024
            || b.Usage != D3D11_USAGE_DEFAULT
            || b.BindFlags != (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32
            || b.CPUAccessFlags != 0
            || b.MiscFlags != 0
            || b.StructureByteStride != 0
            || !same(&native(views.srv.GetResource())?, buffer)?
            || !same(&native(uav.GetResource())?, buffer)?
            || r.Format != DXGI_FORMAT_R32_UINT
            || r.ViewDimension != D3D_SRV_DIMENSION_BUFFER
            || r.Anonymous.Buffer.Anonymous1.FirstElement != 0
            || r.Anonymous.Buffer.Anonymous2.NumElements != 256
            || w.Format != DXGI_FORMAT_R32_UINT
            || w.ViewDimension != D3D11_UAV_DIMENSION_BUFFER
            || w.Anonymous.Buffer.FirstElement != 0
            || w.Anonymous.Buffer.NumElements != 256
            || w.Anonymous.Buffer.Flags != 0
        {
            return Err(GraphError::NativeView(id));
        }
        let backing =
            BackingId::new(owner.as_raw() as usize as u64).ok_or(GraphError::NativeView(id))?;
        Ok(Actual { id, backing, views })
    }
}
fn borrowed_arena<'a>(
    arena: &'a OwnedResources,
    ticket: Ticket,
    id: ResourceId,
) -> Result<ResourceViews<'a>, GraphError> {
    Ok(match arena.view(ticket)?.native {
        NativeView::Texture {
            texture,
            srv,
            uav,
            rtv,
        } => ResourceViews {
            texture: Some(texture),
            histogram: None,
            srv,
            uav,
            rtv,
            dsv: None,
        },
        NativeView::Depth { texture, srv, dsv } => ResourceViews {
            texture: Some(texture),
            histogram: None,
            srv,
            uav: None,
            rtv: None,
            dsv: Some(dsv),
        },
        NativeView::LuminanceHistogram { buffer, srv, uav } => ResourceViews {
            texture: None,
            histogram: Some(buffer),
            srv,
            uav: Some(uav),
            rtv: None,
            dsv: None,
        },
        _ => return Err(GraphError::BindingRole(id)),
    })
}
struct FullscreenStates {
    rasterizer: ID3D11RasterizerState,
    depth_on: ID3D11DepthStencilState,
    depth_off: ID3D11DepthStencilState,
}
impl FullscreenStates {
    fn new(device: &ID3D11Device) -> Result<Self, GraphError> {
        let mut rasterizer = None;
        let raster = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: true.into(),
            ScissorEnable: true.into(),
            ..Default::default()
        };
        native(unsafe { device.CreateRasterizerState(&raster, Some(&mut rasterizer)) })?;
        let rasterizer = rasterizer.ok_or(GraphError::Guard(PassError::InvalidRaster))?;
        let depth = |enabled: bool| -> Result<ID3D11DepthStencilState, GraphError> {
            let mut state = None;
            let face = D3D11_DEPTH_STENCILOP_DESC {
                StencilFailOp: D3D11_STENCIL_OP_KEEP,
                StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
                StencilPassOp: D3D11_STENCIL_OP_KEEP,
                StencilFunc: D3D11_COMPARISON_ALWAYS,
            };
            let desc = D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: enabled.into(),
                DepthWriteMask: if enabled {
                    D3D11_DEPTH_WRITE_MASK_ALL
                } else {
                    D3D11_DEPTH_WRITE_MASK_ZERO
                },
                DepthFunc: D3D11_COMPARISON_ALWAYS,
                StencilEnable: false.into(),
                StencilReadMask: u8::MAX,
                StencilWriteMask: u8::MAX,
                FrontFace: face,
                BackFace: face,
            };
            native(unsafe { device.CreateDepthStencilState(&desc, Some(&mut state)) })?;
            state.ok_or(GraphError::Guard(PassError::InvalidOutputState))
        };
        Ok(Self {
            rasterizer,
            depth_on: depth(true)?,
            depth_off: depth(false)?,
        })
    }
}
/// One cooperating owner/context, one immutable registered plan family, one
/// current arena ResourceSet. The CPU admission buffer is preallocated; all
/// per-frame native view arrays are bounded stack values, no graph compilation,
/// resource allocation, Flush, Map, copy or wait in the execution path.
pub struct GraphExecutor<'a> {
    device: ID3D11Device,
    context: &'a ID3D11DeviceContext,
    epoch: GraphEpoch,
    session: ExecutionSession,
    recipes: Vec<Recipe<'a>>,
    profile_keys: Vec<(PlanId, PassId, profiling::Kind)>,
    // G07 exact current controls are checked before any active-frame admission.
    fog_controls: Vec<(PlanId, PassId, &'a FogConstants)>,
    fog_local_controls: Vec<fog_local::Registration<'a>>,
    fog_density_controls: Vec<fog_density::Registration<'a>>,
    contact_disk_controls: Vec<(PlanId, PassId, &'a ContactDiskConstants)>,
    contact_relief_controls: Vec<contact_relief::Registration<'a>>,
    depth_hierarchy_controls: Vec<depth_hierarchy::Registration<'a>>,
    reduced_ao_controls: Vec<reduced_ao::Registration<'a>>,
    ssr_hierarchy_controls: Vec<ssr_hierarchy::Registration<'a>>,
    ssr_fresnel_controls: Vec<ssr_fresnel::Registration<'a>>,
    ssr_environment_controls: Vec<ssr_environment::Registration<'a>>,
    diffuse_hierarchy_controls: Vec<diffuse_hierarchy::Registration<'a>>,
    diffuse_spatial_controls: Vec<diffuse_spatial::Registration<'a>>,
    // G11 exact current controls are checked before any active-frame admission.
    weather_controls: Vec<(PlanId, PassId, &'a WeatherConstants)>,
    atmosphere_controls: Vec<(PlanId, PassId, &'a AtmosphereConstants)>,
    solar_disk_controls: Vec<weather_solar_disk::Registration<'a>>,
    water_controls: Vec<(PlanId, PassId, &'a WaterConstants)>,
    material_controls: Vec<(PlanId, &'a MaterialConstants)>,
    color_grade_controls: Vec<(PlanId, PassId, &'a ColorGradeConstants)>,
    color_lut_atlases: Vec<color_lut::Registration<'a>>,
    spatial_aa_controls: Vec<(PlanId, PassId, &'a SpatialAaConstants)>,
    cloud_self_shadow_controls: Vec<cloud_self_shadow::Registration<'a>>,
    dof_controls: Vec<dof::Registration<'a>>,
    lens_optics_controls: Vec<lens_optics::Registration<'a>>,
    skin_diffusion_controls: Vec<skin_diffusion::Registration<'a>>,
    hemisphere_ambient_controls: Vec<hemisphere_ambient::Registration<'a>>,
    material_spotlight_controls: Vec<material_spotlight::Registration<'a>>,
    horizon_ao_controls: Vec<horizon_ao::Registration<'a>>,
    water_medium_controls: Vec<water_medium::Registration<'a>>,
    sharpen_controls: Vec<(PlanId, PassId, &'a SharpenConstants)>,
    bloom_controls: Vec<bloom::Registration<'a>>,
    // G08 closed sparse recipe and exact dual-CB upload proof.
    cloud_shadow_controls: Vec<(PlanId, PassId, &'a CloudShadowConstants)>,
    cloud_temporal_controls: Vec<cloud_temporal::Registration<'a>>,
    cloud_reduced_controls: Vec<cloud_reduced::Registration<'a>>,
    fullscreen: Option<FullscreenStates>,
    binding_buffer: Vec<FrameBinding>,
    arena_set: Option<ResourceSet>,
    issued_dispatches: u64,
    issued_draws: u64,
}
// Exact closed native G02 recipe shape/role/lineage check at setup. The owner
// still attests the actual verified shader source, complete qualified inputs,
// fixed ABI and b0 values; a COM shader object is not bytecode authentication.
struct AoLineage {
    links: [HistoryLink; 3],
    reduced: bool,
    warm: bool,
}
fn check_ao_recipe(
    device: &ID3D11Device,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    selected: PassRecipe<'_>,
    r: ComputeRecipe<'_>,
    registered: &[PassRecipe<'_>],
    ao_lineages: &mut Vec<AoLineage>,
) -> Result<([u32; 3], usize), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let p = pass.ports();
    let extent = [p[0].shape.width, p[0].shape.height];
    if !(1..=4096).contains(&extent[0])
        || !(1..=4096).contains(&extent[1])
        || extent[0].checked_mul(extent[1]).is_none_or(|n| n > 262144)
        || p.iter()
            .any(|port| [port.shape.width, port.shape.height] != extent || port.shape.samples != 1)
        || r.threads != [8, 8]
        || !r.classes.is_empty()
        || !r.samplers.is_empty()
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    let is = |port: &PlannedPort, role, domain| {
        port.role == role
            && port.shape.domain == domain
            && port.shape.format
                == if domain == Domain::DeviceDepthLess {
                    Format::R32DepthFamily
                } else {
                    Format::Rgba32Float
                }
    };
    let read = |port: &PlannedPort, domain| is(port, PortRole::Read, domain);
    let write = |port: &PlannedPort, domain| is(port, PortRole::Write, domain);
    let storage = |id| {
        plan.resources()
            .iter()
            .find(|x| x.resource.id == id)
            .map(|x| x.resource.storage)
    };
    let scratch = |id| matches!(storage(id), Some(Storage::Transient | Storage::Retained));
    let next = |id| storage(id) == Some(Storage::NextHistory);
    let prior = |id| matches!(storage(id), Some(Storage::PreviousHistory { .. }));
    let writer = |id| {
        plan.passes().iter().find(|x| {
            x.ports()
                .iter()
                .any(|p| p.role == PortRole::Write && p.id == id)
        })
    };
    let registered_for = |id| {
        registered
            .iter()
            .find(|recipe| recipe.key() == (plan.id(), id))
            .copied()
    };
    let linked = |previous, next_id| {
        plan.history()
            .iter()
            .any(|h| h.link.previous == previous && h.link.next == next_id)
    };
    let (constant_bytes, tail) = match selected {
        PassRecipe::AmbientOcclusionGather(_) => {
            let [depth, normal, fresh, pos] = p else {
                return Err(error);
            };
            if !read(depth, Domain::DeviceDepthLess)
                || !read(normal, Domain::WorldNormalAndValid)
                || !write(fresh, Domain::AmbientOcclusionFactor)
                || !write(pos, Domain::MetricViewPosition)
                || !next(depth.id)
                || !next(normal.id)
                || !scratch(fresh.id)
                || !scratch(pos.id)
            {
                return Err(error);
            }
            let producer = writer(depth.id).ok_or(error)?;
            if writer(normal.id).map(|p| p.id()) != Some(producer.id())
                || !matches!(
                    registered_for(producer.id()),
                    Some(PassRecipe::Fullscreen(_) | PassRecipe::SharedSurfaceGeometry(_))
                )
            {
                return Err(error);
            }
            (48, 0)
        }
        PassRecipe::AmbientOcclusionResolve(_) => {
            let (fresh, pos, normal, motion, previous, resolved, diag, tail) = match p {
                [f, v, n, o, d] => (f, v, n, None, None, o, d, 4),
                [f, v, n, m, old, old_depth, old_normal, o, d] => (
                    f,
                    v,
                    n,
                    Some(m),
                    Some((old, old_depth, old_normal)),
                    o,
                    d,
                    0,
                ),
                _ => return Err(error),
            };
            if !read(fresh, Domain::AmbientOcclusionFactor)
                || !read(pos, Domain::MetricViewPosition)
                || !read(normal, Domain::WorldNormalAndValid)
                || !write(resolved, Domain::AmbientOcclusionFactor)
                || !write(diag, Domain::AmbientOcclusionDiagnostic)
                || !scratch(fresh.id)
                || !scratch(pos.id)
                || !next(normal.id)
                || !next(resolved.id)
                || !scratch(diag.id)
            {
                return Err(error);
            };
            let gather = writer(fresh.id).ok_or(error)?;
            if writer(pos.id).map(|p| p.id()) != Some(gather.id()) {
                return Err(error);
            }
            let (depth, gather_normal, reduced) =
                match (registered_for(gather.id()), gather.ports()) {
                    (Some(PassRecipe::AmbientOcclusionGather(_)), [depth, normal, _, _]) => {
                        (depth, normal, false)
                    }
                    (
                        Some(PassRecipe::AmbientOcclusionUpsample(_)),
                        [depth, normal, _, _, _, _],
                    ) if previous.is_none() => (depth, normal, true),
                    _ => return Err(error),
                };
            if gather_normal.id != normal.id {
                return Err(error);
            }
            // The common history schema alone is insufficient: each factor's
            // producer must remain paired with the same exact geometry links
            // across every registered cold/warm variant. Otherwise a cold
            // A-derived factor and independently committed B geometry could
            // be read together by a warm B-derived factor. The tuple is
            // checked even when the previous ports are intentionally absent.
            let history_for = |id| {
                plan.history()
                    .iter()
                    .find(|h| h.link.next == id)
                    .map(|h| h.link)
                    .ok_or(error)
            };
            let lineage = [
                history_for(resolved.id)?,
                history_for(depth.id)?,
                history_for(normal.id)?,
            ];
            let warm = previous.is_some();
            if let Some(old) = ao_lineages
                .iter_mut()
                .find(|old| old.links[0].key == lineage[0].key)
            {
                // No reduced history may be read by a full-resolution warm
                // variant. All-cold routes can share the logical link safely.
                if old.links != lineage || ((old.reduced || reduced) && (old.warm || warm)) {
                    return Err(error);
                }
                old.reduced |= reduced;
                old.warm |= warm;
            } else {
                ao_lineages.push(AoLineage {
                    links: lineage,
                    reduced,
                    warm,
                });
            }
            if let (Some(motion), Some((old, old_depth, old_normal))) = (motion, previous)
                && (!read(motion, Domain::UvMotionStatus)
                    || !read(old, Domain::AmbientOcclusionFactor)
                    || !read(old_depth, Domain::DeviceDepthLess)
                    || !read(old_normal, Domain::WorldNormalAndValid)
                    || !prior(old.id)
                    || !prior(old_depth.id)
                    || !prior(old_normal.id)
                    || !linked(old.id, resolved.id)
                    || !linked(old_depth.id, depth.id)
                    || !linked(old_normal.id, normal.id)
                    || writer(motion.id).map(|p| p.id()) != writer(depth.id).map(|p| p.id()))
            {
                return Err(error);
            }
            (64, tail)
        }
        PassRecipe::AmbientOcclusionSpatial(_) => {
            let [resolved, pos, normal, out] = p else {
                return Err(error);
            };
            if !read(resolved, Domain::AmbientOcclusionFactor)
                || !read(pos, Domain::MetricViewPosition)
                || !read(normal, Domain::WorldNormalAndValid)
                || !write(out, Domain::AmbientOcclusionSpatialFactor)
                || !next(resolved.id)
                || !scratch(pos.id)
                || !next(normal.id)
                || !scratch(out.id)
            {
                return Err(error);
            }
            let resolve = writer(resolved.id).ok_or(error)?;
            if !matches!(
                registered_for(resolve.id()),
                Some(PassRecipe::AmbientOcclusionResolve(_))
            ) || resolve.ports().get(1).map(|p| p.id) != Some(pos.id)
                || resolve.ports().get(2).map(|p| p.id) != Some(normal.id)
            {
                return Err(error);
            }
            // The full-resolution spatial route cannot silently admit the
            // separately qualified reduced/upsampled cold AO producer.
            let gather = resolve
                .ports()
                .first()
                .and_then(|fresh| writer(fresh.id))
                .ok_or(error)?;
            if !matches!(
                registered_for(gather.id()),
                Some(PassRecipe::AmbientOcclusionGather(_))
            ) {
                return Err(error);
            }
            // The new presentation-only result must actually feed exactly
            // one closed ambient composite, never an orphan/unmeasured pass.
            let consumers = plan
                .passes()
                .iter()
                .filter(|consumer| {
                    matches!(
                        registered_for(consumer.id()),
                        Some(PassRecipe::AmbientOcclusionComposite(_))
                    ) && consumer
                        .ports()
                        .get(2)
                        .is_some_and(|p| p.role == PortRole::Read && p.id == out.id)
                })
                .count();
            if consumers != 1 {
                return Err(error);
            }
            (0, 0)
        }
        PassRecipe::AmbientOcclusionComposite(_) => {
            let [base, ambient, resolved, out] = p else {
                return Err(error);
            };
            if !read(base, Domain::SceneLinearRec709)
                || !read(ambient, Domain::DiffuseAmbient)
                || !write(out, Domain::SceneLinearRec709)
                || !matches!(storage(ambient.id), Some(Storage::Input { .. }))
            {
                return Err(error);
            }
            let producer = writer(resolved.id).ok_or(error)?;
            let valid = match registered_for(producer.id()) {
                Some(PassRecipe::AmbientOcclusionResolve(_)) => {
                    read(resolved, Domain::AmbientOcclusionFactor) && next(resolved.id)
                }
                Some(PassRecipe::AmbientOcclusionSpatial(_)) => {
                    read(resolved, Domain::AmbientOcclusionSpatialFactor) && scratch(resolved.id)
                }
                _ => false,
            };
            if !valid {
                return Err(error);
            }
            (0, 0)
        }
        _ => return Err(error),
    };
    if constant_bytes == 0 {
        if !r.constants.is_empty() {
            return Err(error);
        }
    } else {
        let [Some(cb)] = r.constants else {
            return Err(error);
        };
        let mut desc = D3D11_BUFFER_DESC::default();
        unsafe { cb.GetDesc(&mut desc) };
        if desc.ByteWidth != constant_bytes
            || desc.BindFlags != D3D11_BIND_CONSTANT_BUFFER.0 as u32
            || desc.Usage != D3D11_USAGE_DEFAULT
            || desc.CPUAccessFlags != 0
            || desc.MiscFlags != 0
            || desc.StructureByteStride != 0
            || !same(device, &native(unsafe { cb.GetDevice() })?)?
        {
            return Err(error);
        }
    }
    Ok(([extent[0].div_ceil(8), extent[1].div_ceil(8), 1], tail))
}
// Native SSR recipe qualification. Actual shader bytes, full-write geometry,
// base radiance and wire values remain a separate trusted owned contract.
fn check_reflection_recipe(
    device: &ID3D11Device,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    selected: PassRecipe<'_>,
    r: ComputeRecipe<'_>,
    registered: &[PassRecipe<'_>],
    lineages: &mut Vec<[HistoryLink; 5]>,
) -> Result<([u32; 3], usize), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let p = pass.ports();
    let extent = [p[0].shape.width, p[0].shape.height];
    if !(1..=4096).contains(&extent[0])
        || !(1..=4096).contains(&extent[1])
        || extent[0].checked_mul(extent[1]).is_none_or(|n| n > 262144)
        || p.iter()
            .any(|port| [port.shape.width, port.shape.height] != extent || port.shape.samples != 1)
        || r.threads != [8, 8]
        || !r.classes.is_empty()
        || !r.samplers.is_empty()
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    let is = |port: &PlannedPort, role, domain| {
        port.role == role
            && port.shape.domain == domain
            && port.shape.format
                == if domain == Domain::DeviceDepthLess {
                    Format::R32DepthFamily
                } else {
                    Format::Rgba32Float
                }
    };
    let read = |port: &PlannedPort, domain| is(port, PortRole::Read, domain);
    let write = |port: &PlannedPort, domain| is(port, PortRole::Write, domain);
    let storage = |id| {
        plan.resources()
            .iter()
            .find(|x| x.resource.id == id)
            .map(|x| x.resource.storage)
    };
    let scratch = |id| matches!(storage(id), Some(Storage::Transient | Storage::Retained));
    let next = |id| storage(id) == Some(Storage::NextHistory);
    let prior = |id| matches!(storage(id), Some(Storage::PreviousHistory { .. }));
    let input = |id| matches!(storage(id), Some(Storage::Input { .. }));
    let writer = |id| {
        plan.passes().iter().find(|x| {
            x.ports()
                .iter()
                .any(|p| p.role == PortRole::Write && p.id == id)
        })
    };
    let registered_for = |id| {
        registered
            .iter()
            .find(|recipe| recipe.key() == (plan.id(), id))
            .copied()
    };
    let link = |id| {
        plan.history()
            .iter()
            .find(|h| h.link.next == id)
            .map(|h| h.link)
            .ok_or(error)
    };
    let (constant_bytes, tail) = match selected {
        PassRecipe::ReflectionTrace(_)
        | PassRecipe::LayeredReflectionTrace(_)
        | PassRecipe::ReflectionFresnelTrace(_)
        | PassRecipe::ReflectionEnvironmentTrace(_) => {
            let layered = matches!(selected, PassRecipe::LayeredReflectionTrace(_));
            let [depth, normal, material, base, fresh, hit] = p else {
                return Err(error);
            };
            if !read(depth, Domain::DeviceDepthLess)
                || !read(normal, Domain::WorldNormalAndValid)
                || !read(material, Domain::ReflectionMaterial)
                || !read(
                    base,
                    if layered {
                        Domain::AoDiffuseLinear
                    } else {
                        Domain::SceneLinearRec709
                    },
                )
                || !write(fresh, Domain::ReflectionSignal)
                || !write(hit, Domain::ReflectionHit)
                || !next(depth.id)
                || !next(normal.id)
                || !next(material.id)
                || !(if layered {
                    scratch(base.id)
                } else {
                    input(base.id)
                })
                || !scratch(fresh.id)
                || !next(hit.id)
            {
                return Err(error);
            }
            let geo = writer(depth.id).ok_or(error)?;
            if writer(normal.id).map(|x| x.id()) != Some(geo.id())
                || writer(material.id).map(|x| x.id()) != Some(geo.id())
                || !matches!(
                    registered_for(geo.id()),
                    Some(PassRecipe::ReflectionGeometry(_) | PassRecipe::SharedSurfaceGeometry(_))
                )
            {
                return Err(error);
            }
            if layered {
                layered_color::check_reflection_source(plan, pass, registered)?;
            }
            (48, 0)
        }
        PassRecipe::ReflectionResolve(_)
        | PassRecipe::ReflectionFresnelResolve(_)
        | PassRecipe::ReflectionEnvironmentResolve(_) => {
            let fresnel = matches!(selected, PassRecipe::ReflectionFresnelResolve(_));
            let environment = matches!(selected, PassRecipe::ReflectionEnvironmentResolve(_));
            let (fresh, hit, depth, normal, material, motion, previous, resolved, diag, tail) =
                match p {
                    [f, h, d, n, m, o, g] => (f, h, d, n, m, None, None, o, g, 6),
                    [f, h, d, n, m, v, pr, ph, pd, pn, pm, o, g] => {
                        (f, h, d, n, m, Some(v), Some([pr, ph, pd, pn, pm]), o, g, 0)
                    }
                    _ => return Err(error),
                };
            if !read(fresh, Domain::ReflectionSignal)
                || !read(hit, Domain::ReflectionHit)
                || !read(depth, Domain::DeviceDepthLess)
                || !read(normal, Domain::WorldNormalAndValid)
                || !read(material, Domain::ReflectionMaterial)
                || !write(resolved, Domain::ReflectionSignal)
                || !write(diag, Domain::ReflectionDiagnostic)
                || !scratch(fresh.id)
                || !next(hit.id)
                || !next(depth.id)
                || !next(normal.id)
                || !next(material.id)
                || !next(resolved.id)
                || !scratch(diag.id)
            {
                return Err(error);
            }
            let trace = writer(fresh.id).ok_or(error)?;
            let trace_matches = if fresnel {
                matches!(
                    registered_for(trace.id()),
                    Some(PassRecipe::ReflectionFresnelTrace(_))
                )
            } else if environment {
                matches!(
                    registered_for(trace.id()),
                    Some(PassRecipe::ReflectionEnvironmentTrace(_))
                )
            } else {
                matches!(
                    registered_for(trace.id()),
                    Some(PassRecipe::ReflectionTrace(_) | PassRecipe::ReflectionHierarchyTrace(_))
                ) || (previous.is_none()
                    && matches!(
                        registered_for(trace.id()),
                        Some(PassRecipe::LayeredReflectionTrace(_))
                    ))
            };
            if writer(hit.id).map(|x| x.id()) != Some(trace.id()) || !trace_matches {
                return Err(error);
            }
            let (td, tn, tm) = match trace.ports() {
                [td, tn, tm, _, _, _] => (td, tn, tm),
                [td, tn, tm, _, _, _, _, _, _, _]
                    if previous.is_none()
                        && matches!(
                            registered_for(trace.id()),
                            Some(PassRecipe::ReflectionHierarchyTrace(_))
                        ) =>
                {
                    (td, tn, tm)
                }
                _ => return Err(error),
            };
            if [td.id, tn.id, tm.id] != [depth.id, normal.id, material.id] {
                return Err(error);
            }
            let lineage = [
                link(resolved.id)?,
                link(hit.id)?,
                link(depth.id)?,
                link(normal.id)?,
                link(material.id)?,
            ];
            if let Some(old) = lineages.iter().find(|old| old[0].key == lineage[0].key) {
                if *old != lineage {
                    return Err(error);
                }
            } else {
                lineages.push(lineage);
            }
            if let (Some(motion), Some(previous)) = (motion, previous) {
                if !read(motion, Domain::UvMotionStatus)
                    || writer(motion.id).map(|x| x.id()) != writer(depth.id).map(|x| x.id())
                {
                    return Err(error);
                }
                for ((port, domain), pair) in previous
                    .into_iter()
                    .zip([
                        Domain::ReflectionSignal,
                        Domain::ReflectionHit,
                        Domain::DeviceDepthLess,
                        Domain::WorldNormalAndValid,
                        Domain::ReflectionMaterial,
                    ])
                    .zip(lineage)
                {
                    if !read(port, domain) || !prior(port.id) || pair.previous != port.id {
                        return Err(error);
                    }
                }
            }
            (64, tail)
        }
        PassRecipe::ReflectionSpatial(_) => {
            let [resolved, hit, depth, normal, material, out] = p else {
                return Err(error);
            };
            if !read(resolved, Domain::ReflectionSignal)
                || !read(hit, Domain::ReflectionHit)
                || !read(depth, Domain::DeviceDepthLess)
                || !read(normal, Domain::WorldNormalAndValid)
                || !read(material, Domain::ReflectionMaterial)
                || !write(out, Domain::ReflectionSpatialSignal)
                || ![resolved, hit, depth, normal, material]
                    .iter()
                    .all(|p| next(p.id))
                || !scratch(out.id)
            {
                return Err(error);
            }
            let resolve = writer(resolved.id).ok_or(error)?;
            if !matches!(
                registered_for(resolve.id()),
                Some(PassRecipe::ReflectionResolve(_))
            ) || !resolve.ports().get(1..5).is_some_and(|ports| {
                ports
                    .iter()
                    .map(|p| p.id)
                    .eq([hit.id, depth.id, normal.id, material.id])
            }) {
                return Err(error);
            }
            let trace = resolve
                .ports()
                .first()
                .and_then(|fresh| writer(fresh.id))
                .ok_or(error)?;
            if !matches!(
                registered_for(trace.id()),
                Some(PassRecipe::ReflectionTrace(_))
            ) {
                return Err(error);
            }
            let consumers = plan
                .passes()
                .iter()
                .filter(|consumer| {
                    matches!(
                        registered_for(consumer.id()),
                        Some(PassRecipe::ReflectionComposite(_))
                    ) && consumer
                        .ports()
                        .get(2)
                        .is_some_and(|p| p.role == PortRole::Read && p.id == out.id)
                })
                .count();
            if consumers != 1 {
                return Err(error);
            }
            (0, 0)
        }
        PassRecipe::ReflectionComposite(_) | PassRecipe::LayeredReflectionComposite(_) => {
            let layered = matches!(selected, PassRecipe::LayeredReflectionComposite(_));
            let [base, material, resolved, out] = p else {
                return Err(error);
            };
            if !read(
                base,
                if layered {
                    Domain::AoDiffuseLinear
                } else {
                    Domain::SceneLinearRec709
                },
            ) || !read(material, Domain::ReflectionMaterial)
                || !write(out, Domain::SceneLinearRec709)
                || !(if layered {
                    scratch(base.id) && scratch(out.id) && plan.exports().eq([out.id])
                } else {
                    input(base.id)
                })
                || !next(material.id)
            {
                return Err(error);
            }
            let producer = writer(resolved.id).ok_or(error)?;
            let resolve = match registered_for(producer.id()) {
                Some(PassRecipe::ReflectionResolve(_))
                    if read(resolved, Domain::ReflectionSignal) && next(resolved.id) =>
                {
                    producer
                }
                Some(PassRecipe::ReflectionSpatial(_))
                    if !layered
                        && read(resolved, Domain::ReflectionSpatialSignal)
                        && scratch(resolved.id) =>
                {
                    let source = producer.ports().first().ok_or(error)?;
                    let resolve = writer(source.id).ok_or(error)?;
                    if !matches!(
                        registered_for(resolve.id()),
                        Some(PassRecipe::ReflectionResolve(_))
                    ) {
                        return Err(error);
                    }
                    resolve
                }
                _ => return Err(error),
            };
            let rp = resolve.ports();
            if rp.get(4).map(|x| x.id) != Some(material.id) {
                return Err(error);
            }
            let trace = writer(rp[0].id).ok_or(error)?;
            let trace_matches = if layered {
                rp.len() == 7
                    && matches!(
                        registered_for(trace.id()),
                        Some(PassRecipe::LayeredReflectionTrace(_))
                    )
            } else {
                matches!(
                    registered_for(trace.id()),
                    Some(PassRecipe::ReflectionTrace(_) | PassRecipe::ReflectionHierarchyTrace(_))
                )
            };
            if !trace_matches || trace.ports().get(3).map(|x| x.id) != Some(base.id) {
                return Err(error);
            }
            (0, 0)
        }
        _ => return Err(error),
    };
    if constant_bytes == 0 {
        if !r.constants.is_empty() {
            return Err(error);
        }
    } else {
        let [Some(cb)] = r.constants else {
            return Err(error);
        };
        let mut desc = D3D11_BUFFER_DESC::default();
        unsafe { cb.GetDesc(&mut desc) };
        if desc.ByteWidth != constant_bytes
            || desc.BindFlags != D3D11_BIND_CONSTANT_BUFFER.0 as u32
            || desc.Usage != D3D11_USAGE_DEFAULT
            || desc.CPUAccessFlags != 0
            || desc.MiscFlags != 0
            || desc.StructureByteStride != 0
            || !same(device, &native(unsafe { cb.GetDevice() })?)?
        {
            return Err(error);
        }
    }
    Ok(([extent[0].div_ceil(8), extent[1].div_ceil(8), 1], tail))
}
impl<'a> GraphExecutor<'a> {
    /// # Safety
    /// The caller legitimately owns this native immediate context/device on one
    /// render thread. Serialized producer/consumer work between execution calls
    /// is permitted; no independent raw alias/interleaved use during each call.
    /// Every recipe
    /// is trusted current original shader/linkage with only the exact ordered
    /// SRV/UAV and supplied CB/sampler slots, exact group dimensions and full
    /// writes of all outputs. No shared/tiled/wrapped/foreign native resources.
    /// This does not acquire a host/game context or inspect arbitrary shaders.
    pub unsafe fn attach(
        context: &'a ID3D11DeviceContext,
        epoch: GraphEpoch,
        plans: Vec<CheckedExecutionPlan>,
        recipes: &[ComputeRecipe<'a>],
    ) -> Result<Self, GraphError> {
        if recipes.len() > gge_core::execution_plan::MAX_EXECUTION_VARIANTS * MAX_PASSES {
            return Err(GraphError::RecipeCount);
        }
        let registered: Vec<_> = recipes.iter().copied().map(PassRecipe::Compute).collect();
        // SAFETY: identical trusted owner/recipe contract as attach_mixed.
        unsafe { Self::attach_mixed(context, epoch, plans, &registered) }
    }
    /// Register compute and trusted fullscreen overwrite recipes at setup.
    ///
    /// # Safety
    /// Same explicit serialized native-owner contract as `attach`. Fullscreen
    /// VS uses only SV_VertexID and declared SRVs; it actually covers the full
    /// extent, PS writes every declared RTV and optional D32 depth, no discard,
    /// uninitialized target reads, undisclosed slots or arbitrary geometry. The
    /// fixed states created here allow overwrite only, not host blending/stencil.
    /// For the layered AO→diffuse pair the legitimate owner additionally
    /// attests the actual current original finite raw nonnegative RGB <=64
    /// and straight alpha, explicit ambient subset <= original (W=0),
    /// separate direct/known-sky sources and that the new indirect terms are
    /// not already included in that original. Shapes/COM identity alone
    /// cannot authorize those semantics; unknown sources are not admitted.
    /// CloudSelfShadowBaseline/CloudSelfShadow require actual trusted native
    /// programs from the paired pack: the unchanged CSCloudTemporalMarch and
    /// distinct CSCloudSelfShadow. Native identity checks cannot attest DXBC.
    /// FogLocalBaseline/FogLocalEmission similarly require the actual verified
    /// unchanged CSFogVolume and distinct CSFogLocalEmission pair.
    /// FogDensityBaseline/FogDensityApply similarly require the actual verified
    /// unchanged CSFogVolume and distinct CSFogLocalDensity pair.
    pub unsafe fn attach_mixed(
        context: &'a ID3D11DeviceContext,
        epoch: GraphEpoch,
        plans: Vec<CheckedExecutionPlan>,
        recipes: &[PassRecipe<'a>],
    ) -> Result<Self, GraphError> {
        if plans.is_empty() || plans.len() > gge_core::execution_plan::MAX_EXECUTION_VARIANTS {
            return Err(ExecutionError::TooManyPlans.into());
        }
        if recipes.len() > gge_core::execution_plan::MAX_EXECUTION_VARIANTS * MAX_PASSES {
            return Err(GraphError::RecipeCount);
        }
        let device = native(unsafe { context.GetDevice() })?;
        // End read-only qualification before the owner can issue unrelated work.
        {
            let _qualification = unsafe { PassScope::attach(context) }?;
        }
        let mut checked = Vec::new();
        let mut g01_lineages = Vec::new();
        let mut ao_lineages = Vec::new();
        let mut reflection_lineages = Vec::new();
        let mut diffuse_lineages = Vec::new();
        let mut fog_controls = Vec::new();
        let mut fog_local_controls = Vec::new();
        let mut fog_density_controls = Vec::new();
        let mut contact_disk_controls = Vec::new();
        let mut contact_relief_controls = Vec::new();
        let mut fog_reduced_registrations = Vec::new();
        let mut depth_hierarchy_controls = Vec::new();
        let mut reduced_ao_controls = Vec::new();
        let mut ssr_hierarchy_controls = Vec::new();
        let mut ssr_fresnel_controls = Vec::new();
        let mut ssr_environment_controls = Vec::new();
        let mut diffuse_hierarchy_controls = Vec::new();
        let mut diffuse_spatial_controls = Vec::new();
        let mut contact_lineages = Vec::new();
        let mut weather_controls = Vec::new();
        let mut atmosphere_controls = Vec::new();
        let mut solar_disk_controls = Vec::new();
        let mut water_controls = Vec::new();
        let mut material_controls = Vec::new();
        let mut color_grade_controls = Vec::new();
        let mut color_lut_atlases = Vec::new();
        let mut spatial_aa_controls = Vec::new();
        let mut cloud_self_shadow_controls = Vec::new();
        let mut dof_controls = Vec::new();
        let mut lens_optics_controls = Vec::new();
        let mut skin_diffusion_controls = Vec::new();
        let mut hemisphere_ambient_controls = Vec::new();
        let mut material_spotlight_controls = Vec::new();
        let mut horizon_ao_controls = Vec::new();
        let mut water_medium_controls = Vec::new();
        let mut sharpen_controls = Vec::new();
        let mut bloom_controls = Vec::new();
        let mut cloud_shadow_controls = Vec::new();
        let mut cloud_temporal_controls = Vec::new();
        let mut cloud_reduced_controls = Vec::new();
        let mut cloud_lineages = Vec::new();
        for plan in &plans {
            for resource in plan.resources() {
                if !resource.resource.shape.is_histogram()
                    && formats(resource.resource.shape, RequiredView::Read).is_none()
                {
                    return Err(GraphError::UnsupportedShape(resource.resource.id));
                }
            }
            for pass in plan.passes() {
                let err = GraphError::InvalidRecipe(plan.id(), pass.id());
                let mut matching = recipes.iter().filter(|r| r.key() == (plan.id(), pass.id()));
                let recipe = *matching.next().ok_or(err)?;
                if matching.next().is_some() {
                    return Err(err);
                }
                let mut outputs = pass
                    .ports()
                    .iter()
                    .filter(|p| p.role == PortRole::Write)
                    .peekable();
                let first = outputs.peek().ok_or(err)?.shape;
                let extent = [first.width, first.height];
                let mut n = 0;
                let mut depth_write = false;
                let mut color_writes = 0;
                for port in outputs {
                    n += 1;
                    if [port.shape.width, port.shape.height] != extent {
                        return Err(err);
                    }
                    let required = match recipe {
                        PassRecipe::Compute(_)
                        | PassRecipe::DepthHierarchySeed(_)
                        | PassRecipe::DepthHierarchyReduce(_)
                        | PassRecipe::LuminanceHistogram(_)
                        | PassRecipe::ExposureResolve(_)
                        | PassRecipe::AmbientOcclusionGather(_)
                        | PassRecipe::AmbientOcclusionReducedGather(_)
                        | PassRecipe::AmbientOcclusionUpsample(_)
                        | PassRecipe::AmbientOcclusionResolve(_)
                        | PassRecipe::AmbientOcclusionSpatial(_)
                        | PassRecipe::AmbientOcclusionComposite(_)
                        | PassRecipe::LayeredAmbientComposite(_)
                        | PassRecipe::LayeredDiffuseComposite(_)
                        | PassRecipe::ReflectionTrace(_)
                        | PassRecipe::ReflectionHierarchyTrace(_)
                        | PassRecipe::LayeredReflectionTrace(_)
                        | PassRecipe::ReflectionResolve(_)
                        | PassRecipe::ReflectionSpatial(_)
                        | PassRecipe::ReflectionFresnelTrace(_)
                        | PassRecipe::ReflectionFresnelResolve(_)
                        | PassRecipe::ReflectionFresnelComposite(_)
                        | PassRecipe::ReflectionEnvironmentTrace(_)
                        | PassRecipe::ReflectionEnvironmentResolve(_)
                        | PassRecipe::ReflectionEnvironmentReference(_)
                        | PassRecipe::ReflectionEnvironmentComposite(_)
                        | PassRecipe::ReflectionComposite(_)
                        | PassRecipe::LayeredReflectionComposite(_)
                        | PassRecipe::DiffuseGather(_)
                        | PassRecipe::DiffuseHierarchyGather(_)
                        | PassRecipe::DiffuseResolve(_)
                        | PassRecipe::DiffuseComposite(_)
                        | PassRecipe::DiffuseSpatialGather(_)
                        | PassRecipe::DiffuseSpatialResolve(_)
                        | PassRecipe::DiffuseSpatialFilter(_)
                        | PassRecipe::DiffuseSpatialComposite(_)
                        | PassRecipe::ContactTrace(_)
                        | PassRecipe::ContactResolve(_)
                        | PassRecipe::ContactComposite(_)
                        | PassRecipe::FogVolume(_)
                        | PassRecipe::ContactDiskTrace(_)
                        | PassRecipe::ContactRelief(_)
                        | PassRecipe::FogReducedSeed(_)
                        | PassRecipe::FogReducedResolve(_)
                        | PassRecipe::FogLocalBaseline(_)
                        | PassRecipe::FogLocalEmission(_)
                        | PassRecipe::FogDensityBaseline(_)
                        | PassRecipe::FogDensityApply(_)
                        | PassRecipe::WeatherLight(_)
                        | PassRecipe::WeatherAtmosphere(_)
                        | PassRecipe::WeatherSolarDiskBaseline(_)
                        | PassRecipe::WeatherSolarDisk(_)
                        | PassRecipe::WaterWetness(_)
                        | PassRecipe::WaterDetailFoam(_)
                        | PassRecipe::WaterMediumBaseline(_)
                        | PassRecipe::WaterMedium(_)
                        | PassRecipe::MaterialLighting(_)
                        | PassRecipe::MaterialClearCoat(_)
                        | PassRecipe::SkinDiffusionBaseline(_)
                        | PassRecipe::SkinDiffusion(_)
                        | PassRecipe::HemisphereAmbient(_)
                        | PassRecipe::MaterialSpotlightBaseline(_)
                        | PassRecipe::MaterialSpotlight(_)
                        | PassRecipe::HorizonAo(_)
                        | PassRecipe::DisplayColorGrade(_)
                        | PassRecipe::DisplayColorLut(_)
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
                        | PassRecipe::CloudShadow(_)
                        | PassRecipe::CloudTemporalMarch(_)
                        | PassRecipe::CloudTemporalResolve(_)
                        | PassRecipe::CloudReducedMarch(_)
                        | PassRecipe::CloudReducedCompose(_) => RequiredView::Uav,
                        PassRecipe::Fullscreen(_)
                        | PassRecipe::ExposurePreview(_)
                        | PassRecipe::HudComposite(_)
                        | PassRecipe::ToneLinearNeutral(_)
                        | PassRecipe::ToneLinearAuto(_)
                        | PassRecipe::LinearEncode(_)
                        | PassRecipe::LinearHudEncode(_)
                        | PassRecipe::SharedSurfaceGeometry(_)
                        | PassRecipe::ReflectionGeometry(_)
                        | PassRecipe::DiffuseGeometry(_)
                        | PassRecipe::ContactGeometry(_)
                        | PassRecipe::ContactReliefGeometry(_)
                            if port.shape.format == Format::R32DepthFamily =>
                        {
                            if depth_write {
                                return Err(err);
                            }
                            depth_write = true;
                            RequiredView::Dsv
                        }
                        PassRecipe::Fullscreen(_)
                        | PassRecipe::ExposurePreview(_)
                        | PassRecipe::HudComposite(_)
                        | PassRecipe::ToneLinearNeutral(_)
                        | PassRecipe::ToneLinearAuto(_)
                        | PassRecipe::LinearEncode(_)
                        | PassRecipe::LinearHudEncode(_)
                        | PassRecipe::SharedSurfaceGeometry(_)
                        | PassRecipe::ReflectionGeometry(_)
                        | PassRecipe::DiffuseGeometry(_)
                        | PassRecipe::ContactGeometry(_)
                        | PassRecipe::ContactReliefGeometry(_) => {
                            if depth_write {
                                return Err(err);
                            } // optional D32 must be last
                            color_writes += 1;
                            RequiredView::Rtv
                        }
                    };
                    if !(port.shape.is_histogram()
                        && matches!(recipe, PassRecipe::LuminanceHistogram(_)))
                        && formats(port.shape, required).is_none()
                    {
                        return Err(GraphError::UnsupportedShape(port.id));
                    }
                }
                match recipe {
                    PassRecipe::Compute(r) => {
                        if !same(&device, &native(unsafe { r.shader.GetDevice() })?)? {
                            return Err(err);
                        }
                        let [tx, ty] = r.threads;
                        if tx == 0
                            || ty == 0
                            || tx.checked_mul(ty).is_none_or(|n| n > 1024)
                            || n > COMPUTE_OUTPUTS
                        {
                            return Err(err);
                        }
                        if pass.ports().iter().any(|p| {
                            p.shape.is_histogram()
                                || p.shape.is_exposure_meter()
                                || p.shape.is_g01_display_domain()
                                || p.shape.is_display_grade_domain()
                                || p.shape.is_display_lut_atlas()
                                || p.shape.is_depth_hierarchy()
                                || p.shape.is_bloom_domain()
                                || p.shape.is_g01_linear_validity()
                                || p.shape.is_layered_color()
                                || p.shape.is_ao_domain()
                                || p.shape.is_ssr_domain()
                                || p.shape.is_gi_domain()
                                || p.shape.is_hemisphere_ambient_domain()
                                || p.shape.is_horizon_ao_domain()
                                || p.shape.is_fog_domain()
                                || p.shape.is_contact_domain()
                                || p.shape.is_weather_domain()
                                || p.shape.is_water_domain()
                                || p.shape.is_material_domain()
                                || p.shape.is_cloud_shadow_domain()
                                || p.shape.is_cloud_temporal_domain()
                        }) {
                            return Err(err);
                        }
                        checked.push(Recipe::Compute {
                            recipe: r,
                            groups: [extent[0].div_ceil(tx), extent[1].div_ceil(ty), 1],
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::DepthHierarchySeed(r) | PassRecipe::DepthHierarchyReduce(r) => {
                        let (recipe, groups, registration) = depth_hierarchy::check_recipe(
                            context, &device, epoch, plan, pass, recipe, r, recipes,
                        )?;
                        if let Some(registration) = registration {
                            depth_hierarchy_controls.push(registration);
                        }
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::LuminanceHistogram(r) => {
                        let ports = pass.ports();
                        if ports.len() != 2
                            || ports[0].role != PortRole::Read
                            || ports[1].role != PortRole::Write
                            || ports[0].shape.domain != Domain::SceneLinearRec709
                            || ports[0].shape.format != Format::Rgba32Float
                            || ports[0].shape.samples != 1
                            || ports[0].shape.width > 4096
                            || ports[0].shape.height > 4096
                            || !ports[1].shape.is_histogram()
                            || r.threads != [16, 16]
                            || !r.classes.is_empty()
                            || !r.constants.is_empty()
                            || !r.samplers.is_empty()
                            || !same(&device, &native(unsafe { r.shader.GetDevice() })?)?
                        {
                            return Err(err);
                        }
                        let input = ports[0].shape;
                        checked.push(Recipe::Compute {
                            recipe: r,
                            groups: [input.width.div_ceil(16), input.height.div_ceil(16), 1],
                            clear_histogram: true,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::ExposureResolve(r) => {
                        let ports = pass.ports();
                        let storage = |id| {
                            plan.resources()
                                .iter()
                                .find(|p| p.resource.id == id)
                                .map(|p| p.resource.storage)
                        };
                        let valid = match ports {
                            [bins, out] => {
                                bins.role == PortRole::Read
                                    && bins.shape.is_histogram()
                                    && out.role == PortRole::Write
                                    && out.shape.is_exposure_meter()
                                    && storage(out.id) == Some(Storage::NextHistory)
                            }
                            [bins, previous, out] => {
                                bins.role == PortRole::Read
                                    && bins.shape.is_histogram()
                                    && previous.role == PortRole::Read
                                    && previous.shape.is_exposure_meter()
                                    && matches!(
                                        storage(previous.id),
                                        Some(Storage::PreviousHistory { .. })
                                    )
                                    && plan.history().iter().any(|h| {
                                        h.link.previous == previous.id && h.link.next == out.id
                                    })
                                    && out.role == PortRole::Write
                                    && out.shape.is_exposure_meter()
                                    && storage(out.id) == Some(Storage::NextHistory)
                            }
                            _ => false,
                        };
                        if !valid
                            || r.threads != [1, 1]
                            || !r.classes.is_empty()
                            || !r.samplers.is_empty()
                            || r.constants.len() != 1
                            || r.constants[0].is_none()
                            || !same(&device, &native(unsafe { r.shader.GetDevice() })?)?
                        {
                            return Err(err);
                        }
                        g01_display::check_meter_lineage(plan, pass, recipes, &mut g01_lineages)?;
                        let cb = r.constants[0].as_ref().expect("checked meter constants");
                        let mut desc = D3D11_BUFFER_DESC::default();
                        unsafe {
                            cb.GetDesc(&mut desc);
                        }
                        if desc.ByteWidth != 32
                            || desc.BindFlags != D3D11_BIND_CONSTANT_BUFFER.0 as u32
                            || !same(&device, &native(unsafe { cb.GetDevice() })?)?
                        {
                            return Err(err);
                        }
                        checked.push(Recipe::Compute {
                            recipe: r,
                            groups: [1, 1, 1],
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::AmbientOcclusionReducedGather(r)
                    | PassRecipe::AmbientOcclusionUpsample(r) => {
                        let (recipe, groups, registration) = reduced_ao::check_recipe(
                            context, &device, epoch, plan, pass, recipe, r, recipes,
                        )?;
                        if let Some(registration) = registration {
                            reduced_ao_controls.push(registration);
                        }
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::AmbientOcclusionGather(r)
                    | PassRecipe::AmbientOcclusionResolve(r)
                    | PassRecipe::AmbientOcclusionSpatial(r)
                    | PassRecipe::AmbientOcclusionComposite(r) => {
                        let (groups, null_read_tail) = check_ao_recipe(
                            &device,
                            plan,
                            pass,
                            recipe,
                            r,
                            recipes,
                            &mut ao_lineages,
                        )?;
                        checked.push(Recipe::Compute {
                            recipe: r,
                            groups,
                            clear_histogram: false,
                            null_read_tail,
                        });
                    }
                    PassRecipe::ReflectionHierarchyTrace(r) => {
                        let (recipe, groups, registration) =
                            ssr_hierarchy::check_recipe(&device, plan, pass, r, recipes)?;
                        if ssr_hierarchy_controls.iter().any(
                            |prior: &ssr_hierarchy::Registration<'_>| {
                                prior.plan == registration.plan
                            },
                        ) {
                            return Err(err);
                        }
                        ssr_hierarchy_controls.push(registration);
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::LayeredAmbientComposite(r)
                    | PassRecipe::LayeredDiffuseComposite(r) => {
                        let groups =
                            layered_color::check_recipe(&device, plan, pass, recipe, r, recipes)?;
                        checked.push(Recipe::Compute {
                            recipe: r,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::ReflectionFresnelTrace(r)
                    | PassRecipe::ReflectionFresnelResolve(r) => {
                        let resolve = matches!(recipe, PassRecipe::ReflectionFresnelResolve(_));
                        let compute = ssr_fresnel::compute_recipe(
                            context, &device, epoch, plan, pass, r, resolve,
                        )?;
                        let (groups, null_read_tail) = check_reflection_recipe(
                            &device,
                            plan,
                            pass,
                            recipe,
                            compute,
                            recipes,
                            &mut reflection_lineages,
                        )?;
                        checked.push(Recipe::Compute {
                            recipe: compute,
                            groups,
                            clear_histogram: false,
                            null_read_tail,
                        });
                    }
                    PassRecipe::ReflectionFresnelComposite(r) => {
                        let compute = ssr_fresnel::compute_recipe(
                            context, &device, epoch, plan, pass, r, false,
                        )?;
                        let (groups, registration) =
                            ssr_fresnel::check_composite(plan, pass, r, recipes)?;
                        ssr_fresnel_controls.push(registration);
                        checked.push(Recipe::Compute {
                            recipe: compute,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::ReflectionEnvironmentTrace(r)
                    | PassRecipe::ReflectionEnvironmentResolve(r) => {
                        let resolve = matches!(recipe, PassRecipe::ReflectionEnvironmentResolve(_));
                        let compute = ssr_environment::reference_recipe(
                            context, &device, epoch, plan, pass, r, resolve,
                        )?;
                        let (groups, null_read_tail) = check_reflection_recipe(
                            &device,
                            plan,
                            pass,
                            recipe,
                            compute,
                            recipes,
                            &mut reflection_lineages,
                        )?;
                        checked.push(Recipe::Compute {
                            recipe: compute,
                            groups,
                            clear_histogram: false,
                            null_read_tail,
                        });
                    }
                    PassRecipe::ReflectionEnvironmentReference(r) => {
                        let compute = ssr_environment::reference_recipe(
                            context, &device, epoch, plan, pass, r, false,
                        )?;
                        let (groups, registration) =
                            ssr_environment::check_reference(plan, pass, r, recipes)?;
                        ssr_fresnel_controls.push(registration);
                        checked.push(Recipe::Compute {
                            recipe: compute,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::ReflectionEnvironmentComposite(r) => {
                        let (compute, groups, registration) = ssr_environment::check_final(
                            context, &device, epoch, plan, pass, r, recipes,
                        )?;
                        ssr_environment_controls.push(registration);
                        checked.push(Recipe::Compute {
                            recipe: compute,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::ReflectionTrace(r)
                    | PassRecipe::LayeredReflectionTrace(r)
                    | PassRecipe::ReflectionResolve(r)
                    | PassRecipe::ReflectionSpatial(r)
                    | PassRecipe::ReflectionComposite(r)
                    | PassRecipe::LayeredReflectionComposite(r) => {
                        let (groups, null_read_tail) = check_reflection_recipe(
                            &device,
                            plan,
                            pass,
                            recipe,
                            r,
                            recipes,
                            &mut reflection_lineages,
                        )?;
                        checked.push(Recipe::Compute {
                            recipe: r,
                            groups,
                            clear_histogram: false,
                            null_read_tail,
                        });
                    }
                    PassRecipe::DiffuseHierarchyGather(r) => {
                        let (recipe, groups, registration) =
                            diffuse_hierarchy::check_recipe(&device, plan, pass, r, recipes)?;
                        if diffuse_hierarchy_controls.iter().any(
                            |prior: &diffuse_hierarchy::Registration<'_>| {
                                prior.plan == registration.plan
                            },
                        ) {
                            return Err(err);
                        }
                        diffuse_hierarchy_controls.push(registration);
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::DiffuseSpatialGather(r) | PassRecipe::DiffuseSpatialResolve(r) => {
                        let stage = if matches!(recipe, PassRecipe::DiffuseSpatialGather(_)) {
                            diffuse_spatial::Stage::Gather
                        } else {
                            diffuse_spatial::Stage::Resolve
                        };
                        let compute = diffuse_spatial::compute_recipe(
                            context, &device, epoch, plan, pass, r, stage,
                        )?;
                        let (groups, null_read_tail) = gi::check_recipe(
                            &device,
                            plan,
                            pass,
                            recipe,
                            compute,
                            recipes,
                            &mut diffuse_lineages,
                        )?;
                        checked.push(Recipe::Compute {
                            recipe: compute,
                            groups,
                            clear_histogram: false,
                            null_read_tail,
                        });
                    }
                    PassRecipe::DiffuseSpatialFilter(r) => {
                        let compute = diffuse_spatial::compute_recipe(
                            context,
                            &device,
                            epoch,
                            plan,
                            pass,
                            r,
                            diffuse_spatial::Stage::Filter,
                        )?;
                        let (groups, registration) =
                            diffuse_spatial::check_filter(plan, pass, r, recipes)?;
                        diffuse_spatial_controls.push(registration);
                        checked.push(Recipe::Compute {
                            recipe: compute,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::DiffuseSpatialComposite(r) => {
                        let groups =
                            diffuse_spatial::check_composite(&device, plan, pass, r, recipes)?;
                        checked.push(Recipe::Compute {
                            recipe: r,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::DiffuseGather(r)
                    | PassRecipe::DiffuseResolve(r)
                    | PassRecipe::DiffuseComposite(r) => {
                        let (groups, null_read_tail) = gi::check_recipe(
                            &device,
                            plan,
                            pass,
                            recipe,
                            r,
                            recipes,
                            &mut diffuse_lineages,
                        )?;
                        checked.push(Recipe::Compute {
                            recipe: r,
                            groups,
                            clear_histogram: false,
                            null_read_tail,
                        });
                    }
                    PassRecipe::FogReducedSeed(r) | PassRecipe::FogReducedResolve(r) => {
                        let stage = if matches!(recipe, PassRecipe::FogReducedSeed(_)) {
                            fog::ReducedStage::Seed
                        } else {
                            fog::ReducedStage::Resolve
                        };
                        let (recipe, groups, registration) = fog::check_reduced_recipe(
                            context, &device, epoch, plan, pass, stage, r,
                        )?;
                        fog_reduced_registrations.push(registration);
                        fog_controls.push((plan.id(), pass.id(), r.constants));
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::ContactRelief(r) => {
                        let (recipe, groups, registration) = contact_relief::check_recipe(
                            context, &device, epoch, plan, pass, r, recipes,
                        )?;
                        contact_relief_controls.push(registration);
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::ContactDiskTrace(r) => {
                        let (recipe, groups) = contact_disk::check_recipe(
                            context, &device, epoch, plan, pass, r, recipes,
                        )?;
                        contact_disk_controls.push((plan.id(), pass.id(), r.constants));
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::FogLocalBaseline(r) | PassRecipe::FogLocalEmission(r) => {
                        let (recipe, groups, registration) = fog_local::check_recipe(
                            context, &device, epoch, plan, pass, recipe, r, recipes,
                        )?;
                        if let Some(registration) = registration {
                            fog_local_controls.push(registration);
                        }
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::FogDensityBaseline(r) | PassRecipe::FogDensityApply(r) => {
                        let (recipe, groups, registration) = fog_density::check_recipe(
                            context, &device, epoch, plan, pass, recipe, r, recipes,
                        )?;
                        if let Some(registration) = registration {
                            fog_density_controls.push(registration);
                        }
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::FogVolume(r) => {
                        let (recipe, groups) =
                            fog::check_fog_recipe(context, &device, epoch, plan, pass, r)?;
                        fog_controls.push((plan.id(), pass.id(), r.constants));
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::ContactTrace(r)
                    | PassRecipe::ContactResolve(r)
                    | PassRecipe::ContactComposite(r) => {
                        let (groups, null_read_tail) = contact::check_recipe(
                            &device,
                            plan,
                            pass,
                            recipe,
                            r,
                            recipes,
                            &mut contact_lineages,
                        )?;
                        checked.push(Recipe::Compute {
                            recipe: r,
                            groups,
                            clear_histogram: false,
                            null_read_tail,
                        });
                    }
                    PassRecipe::WeatherSolarDiskBaseline(r) | PassRecipe::WeatherSolarDisk(r) => {
                        let (recipe, groups, registration) = weather_solar_disk::check_recipe(
                            context, &device, epoch, plan, pass, recipe, r, recipes,
                        )?;
                        if let Some(registration) = registration {
                            solar_disk_controls.push(registration);
                        }
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::WeatherLight(r) => {
                        let (recipe, groups) =
                            weather::check_weather_recipe(context, &device, epoch, plan, pass, r)?;
                        weather_controls.push((plan.id(), pass.id(), r.constants));
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::WeatherAtmosphere(r) => {
                        if recipes
                            .iter()
                            .filter(|other| {
                                other.key().0 == plan.id()
                                    && matches!(
                                        other,
                                        PassRecipe::WeatherLight(_)
                                            | PassRecipe::WeatherAtmosphere(_)
                                    )
                            })
                            .count()
                            != 1
                        {
                            return Err(err);
                        }
                        let (recipe, groups) = weather::check_atmosphere_recipe(
                            context, &device, epoch, plan, pass, r,
                        )?;
                        atmosphere_controls.push((plan.id(), pass.id(), r.constants));
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::WaterWetness(r) => {
                        let (recipe, groups) =
                            water::check_water_recipe(context, &device, epoch, plan, pass, r)?;
                        water_controls.push((plan.id(), pass.id(), r.constants));
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::DisplayColorLut(r) => {
                        let (recipe, groups, registration) =
                            color_lut::check_recipe(&device, epoch, plan, pass, r)?;
                        color_lut_atlases.push(registration);
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::HemisphereAmbient(r) => {
                        let (recipe, groups, registration) = hemisphere_ambient::check_recipe(
                            context, &device, epoch, plan, pass, r,
                        )?;
                        hemisphere_ambient_controls.push(registration);
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::HorizonAo(r) => {
                        let (recipe, groups, registration) =
                            horizon_ao::check_recipe(context, &device, epoch, plan, pass, r)?;
                        horizon_ao_controls.push(registration);
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::SkinDiffusionBaseline(r) | PassRecipe::SkinDiffusion(r) => {
                        let (recipe, groups, registration) = skin_diffusion::check_recipe(
                            context, &device, epoch, plan, pass, recipe, r, recipes,
                        )?;
                        if let Some(registration) = registration {
                            skin_diffusion_controls.push(registration);
                        }
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::MaterialSpotlightBaseline(r) | PassRecipe::MaterialSpotlight(r) => {
                        let (recipe, groups, registration) = material_spotlight::check_recipe(
                            context, &device, epoch, plan, pass, recipe, r, recipes,
                        )?;
                        if let Some(registration) = registration {
                            material_spotlight_controls.push(registration);
                        }
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::WaterMediumBaseline(r) | PassRecipe::WaterMedium(r) => {
                        let (recipe, groups, registration) = water_medium::check_recipe(
                            context, &device, epoch, plan, pass, recipe, r, recipes,
                        )?;
                        if let Some(registration) = registration {
                            water_medium_controls.push(registration);
                        }
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::CloudMultipleScatterBaseline(r)
                    | PassRecipe::CloudMultipleScatterSingle(r)
                    | PassRecipe::CloudMultipleScatter(r) => {
                        let (recipe, groups, registration) = cloud_multiple_scatter::check_recipe(
                            context, &device, epoch, plan, pass, recipe, r, recipes,
                        )?;
                        if let Some(registration) = registration {
                            cloud_self_shadow_controls.push(registration);
                        }
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::CloudSelfShadowBaseline(r) | PassRecipe::CloudSelfShadow(r) => {
                        let (recipe, groups, registration) = cloud_self_shadow::check_recipe(
                            context, &device, epoch, plan, pass, recipe, r, recipes,
                        )?;
                        if let Some(registration) = registration {
                            cloud_self_shadow_controls.push(registration);
                        }
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::DepthOfField(r) => {
                        let (recipe, groups, registration) =
                            dof::check_recipe(context, &device, epoch, plan, pass, r)?;
                        dof_controls.push(registration);
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::DisplayLensOptics(r) => {
                        let (recipe, groups, registration) =
                            lens_optics::check_recipe(context, &device, epoch, plan, pass, r)?;
                        lens_optics_controls.push(registration);
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::DisplaySpatialAa(r) => {
                        let (recipe, groups) =
                            spatial_aa::check_recipe(context, &device, epoch, plan, pass, r)?;
                        spatial_aa_controls.push((plan.id(), pass.id(), r.constants));
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::DisplaySharpen(r) => {
                        let (recipe, groups) =
                            sharpen::check_recipe(context, &device, epoch, plan, pass, r)?;
                        sharpen_controls.push((plan.id(), pass.id(), r.constants));
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::DisplayColorGrade(r) => {
                        let (recipe, groups) = color_grade::check_recipe(
                            context, &device, epoch, plan, pass, r, recipes,
                        )?;
                        color_grade_controls.push((plan.id(), pass.id(), r.constants));
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::Bloom(r) => {
                        let (recipe, groups, registration) =
                            bloom::check_recipe(context, &device, epoch, plan, pass, r)?;
                        bloom_controls.push(registration);
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::WaterDetailFoam(r) => {
                        // This replaces the original water stage. A current
                        // plan cannot submit both versions and double relight.
                        if recipes
                            .iter()
                            .filter(|other| {
                                other.key().0 == plan.id()
                                    && matches!(
                                        other,
                                        PassRecipe::WaterWetness(_)
                                            | PassRecipe::WaterDetailFoam(_)
                                    )
                            })
                            .count()
                            != 1
                        {
                            return Err(err);
                        }
                        let (recipe, groups) = water::check_detail_foam_recipe(
                            context, &device, epoch, plan, pass, r,
                        )?;
                        water_controls.push((plan.id(), pass.id(), r.constants));
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::MaterialLighting(r) => {
                        let (recipe, groups) = material::check_material_recipe(
                            context, &device, epoch, plan, pass, r,
                        )?;
                        material_controls.push((plan.id(), r.constants));
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::MaterialClearCoat(r) => {
                        // This replaces the original material stage, never
                        // runs it a second time on the same execution plan.
                        if recipes
                            .iter()
                            .filter(|other| {
                                other.key().0 == plan.id()
                                    && matches!(
                                        other,
                                        PassRecipe::MaterialLighting(_)
                                            | PassRecipe::MaterialClearCoat(_)
                                    )
                            })
                            .count()
                            != 1
                        {
                            return Err(err);
                        }
                        let (recipe, groups) = material::check_clear_coat_recipe(
                            context, &device, epoch, plan, pass, r,
                        )?;
                        material_controls.push((plan.id(), r.constants));
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::CloudShadow(r) => {
                        let (recipe, groups) = cloud_shadow::check_cloud_shadow_recipe(
                            context, &device, epoch, plan, pass, r,
                        )?;
                        cloud_shadow_controls.push((plan.id(), pass.id(), r.constants));
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::CloudReducedMarch(r) | PassRecipe::CloudReducedCompose(r) => {
                        let (recipe, groups, registration) = cloud_reduced::check_recipe(
                            context, &device, epoch, plan, pass, recipe, r, recipes,
                        )?;
                        if let Some(registration) = registration {
                            cloud_reduced_controls.push(registration);
                        }
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: 0,
                        });
                    }
                    PassRecipe::CloudTemporalMarch(r) | PassRecipe::CloudTemporalResolve(r) => {
                        let (recipe, groups, tail, registration) = cloud_temporal::check_recipe(
                            context,
                            &device,
                            epoch,
                            plan,
                            pass,
                            recipe,
                            r,
                            recipes,
                            &mut cloud_lineages,
                        )?;
                        if let Some(registration) = registration {
                            if cloud_temporal_controls
                                .iter()
                                .any(|old: &cloud_temporal::Registration<'_>| old.plan == plan.id())
                            {
                                return Err(err);
                            }
                            cloud_temporal_controls.push(registration);
                        }
                        checked.push(Recipe::Compute {
                            recipe,
                            groups,
                            clear_histogram: false,
                            null_read_tail: tail,
                        });
                    }
                    PassRecipe::Fullscreen(r)
                    | PassRecipe::ExposurePreview(r)
                    | PassRecipe::HudComposite(r)
                    | PassRecipe::ToneLinearNeutral(r)
                    | PassRecipe::ToneLinearAuto(r)
                    | PassRecipe::LinearEncode(r)
                    | PassRecipe::LinearHudEncode(r)
                    | PassRecipe::SharedSurfaceGeometry(r)
                    | PassRecipe::ReflectionGeometry(r)
                    | PassRecipe::DiffuseGeometry(r)
                    | PassRecipe::ContactGeometry(r)
                    | PassRecipe::ContactReliefGeometry(r) => {
                        let reflection_geometry =
                            matches!(recipe, PassRecipe::ReflectionGeometry(_));
                        if matches!(
                            recipe,
                            PassRecipe::ExposurePreview(_) | PassRecipe::HudComposite(_)
                        ) {
                            g01_display::check_exposure_display(
                                plan, pass, recipe, r, recipes, extent,
                            )?;
                        } else if recipe.is_split_g01() {
                            g01_linear_display::check_recipe(
                                plan, pass, recipe, r, recipes, extent,
                            )?;
                        } else if matches!(recipe, PassRecipe::SharedSurfaceGeometry(_)) {
                            shared_surface::check_geometry(plan, pass, r, extent)?;
                        } else if reflection_geometry {
                            let [normal, motion, material, depth] = pass.ports() else {
                                return Err(err);
                            };
                            let storage = |id| {
                                plan.resources()
                                    .iter()
                                    .find(|p| p.resource.id == id)
                                    .map(|p| p.resource.storage)
                            };
                            if [normal, motion, material, depth]
                                .into_iter()
                                .zip([
                                    Domain::WorldNormalAndValid,
                                    Domain::UvMotionStatus,
                                    Domain::ReflectionMaterial,
                                    Domain::DeviceDepthLess,
                                ])
                                .any(|(p, domain)| {
                                    p.role != PortRole::Write
                                        || p.shape.domain != domain
                                        || p.shape.samples != 1
                                        || p.shape.format
                                            != if domain == Domain::DeviceDepthLess {
                                                Format::R32DepthFamily
                                            } else {
                                                Format::Rgba32Float
                                            }
                                })
                                || [normal, material, depth]
                                    .iter()
                                    .any(|p| storage(p.id) != Some(Storage::NextHistory))
                                || !matches!(
                                    storage(motion.id),
                                    Some(Storage::Transient | Storage::Retained)
                                )
                                || r.vertex_reads != 0
                                || !r.vertex_classes.is_empty()
                                || !r.pixel_classes.is_empty()
                                || !r.vertex_samplers.is_empty()
                                || !r.pixel_samplers.is_empty()
                                || extent[0] > 4096
                                || extent[1] > 4096
                                || extent[0].checked_mul(extent[1]).is_none_or(|n| n > 262144)
                            {
                                return Err(err);
                            }
                        } else if matches!(recipe, PassRecipe::DiffuseGeometry(_)) {
                            gi::check_geometry(plan, pass, r, extent)?;
                        } else if matches!(recipe, PassRecipe::ContactReliefGeometry(_)) {
                            contact_relief::check_geometry(plan, pass, r, extent)?;
                        } else if matches!(recipe, PassRecipe::ContactGeometry(_)) {
                            contact::check_geometry(plan, pass, r, extent)?;
                        } else if pass.ports().iter().any(|p| {
                            p.shape.is_histogram()
                                || p.shape.is_exposure_meter()
                                || p.shape.is_g01_display_domain()
                                || p.shape.is_display_grade_domain()
                                || p.shape.is_display_lut_atlas()
                                || p.shape.is_depth_hierarchy()
                                || p.shape.is_bloom_domain()
                                || p.shape.is_g01_linear_validity()
                                || p.shape.is_layered_color()
                                || p.shape.is_ao_domain()
                                || p.shape.is_ssr_domain()
                                || p.shape.is_gi_domain()
                                || p.shape.is_hemisphere_ambient_domain()
                                || p.shape.is_horizon_ao_domain()
                                || p.shape.is_fog_domain()
                                || p.shape.is_contact_domain()
                                || p.shape.is_weather_domain()
                                || p.shape.is_water_domain()
                                || p.shape.is_material_domain()
                                || p.shape.is_cloud_shadow_domain()
                                || p.shape.is_cloud_temporal_domain()
                        }) {
                            return Err(err);
                        }
                        let reads = pass
                            .ports()
                            .iter()
                            .filter(|p| p.role == PortRole::Read)
                            .count();
                        if color_writes > COLOR_OUTPUTS
                            || r.vertex_reads > reads
                            || !same(&device, &native(unsafe { r.vertex.GetDevice() })?)?
                            || !same(&device, &native(unsafe { r.pixel.GetDevice() })?)?
                        {
                            return Err(err);
                        }
                        checked.push(Recipe::Fullscreen {
                            recipe: r,
                            extent,
                            color_writes,
                            depth_write,
                        });
                    }
                }
            }
            // No orphan/mixed bloom stages; exact same original and actual
            // current private controls for the closed four-stage chain.
            bloom::check_plan(plan.id(), &bloom_controls)?;
            fog::check_reduced_plan(plan, &fog_reduced_registrations)?;
            g01_linear_display::check_plan(plan, recipes)?;
            diffuse_spatial::check_plan(plan.id(), recipes)?;
            cloud_reduced::check_plan(plan.id(), recipes)?;
            ssr_fresnel::check_plan(plan.id(), recipes)?;
            ssr_environment::check_plan(plan.id(), recipes)?;
            // Exactly one actual march feeds exactly one resolve in a cloud
            // plan; never allow orphan March work without the paired stamp.
            let marches = recipes
                .iter()
                .filter(|r| matches!(r,PassRecipe::CloudTemporalMarch(v) if v.plan==plan.id()))
                .count();
            let resolves = cloud_temporal_controls
                .iter()
                .filter(|r| r.plan == plan.id())
                .count();
            if marches != resolves || marches > 1 {
                return Err(GraphError::RecipeCount);
            }
        }
        // The execution family has a shared history schema. A hierarchical
        // cold trace cannot feed an existing warm SSR history variant.
        if !ssr_hierarchy_controls.is_empty() {
            for plan in &plans {
                for pass in plan.passes() {
                    if pass.ports().len() == 13
                        && recipes.iter().any(|r| {
                            matches!(r, PassRecipe::ReflectionResolve(_))
                                && r.key() == (plan.id(), pass.id())
                        })
                    {
                        return Err(GraphError::InvalidRecipe(plan.id(), pass.id()));
                    }
                }
            }
        }
        // The execution family has a shared history schema. A hierarchical
        // cold gather cannot feed an existing warm diffuse history variant.
        if !diffuse_hierarchy_controls.is_empty() {
            for plan in &plans {
                for pass in plan.passes() {
                    if pass.ports().len() == 14
                        && recipes.iter().any(|r| {
                            matches!(r, PassRecipe::DiffuseResolve(_))
                                && r.key() == (plan.id(), pass.id())
                        })
                    {
                        return Err(GraphError::InvalidRecipe(plan.id(), pass.id()));
                    }
                }
            }
        }
        diffuse_spatial::check_family(recipes)?;
        cloud_reduced::check_family(recipes)?;
        cloud_self_shadow::check_family(recipes)?;
        cloud_multiple_scatter::check_family(recipes)?;
        weather_solar_disk::check_family(recipes)?;
        contact_relief::check_family(recipes)?;
        ssr_fresnel::check_family(recipes)?;
        ssr_environment::check_family(recipes)?;
        dof::check_family(recipes)?;
        lens_optics::check_family(recipes)?;
        fog_local::check_family(recipes)?;
        fog_density::check_family(recipes)?;
        skin_diffusion::check_family(recipes)?;
        hemisphere_ambient::check_family(recipes)?;
        material_spotlight::check_family(recipes)?;
        horizon_ao::check_family(recipes)?;
        water_medium::check_family(recipes)?;
        layered_color::check_family(&plans, recipes)?;
        if checked.len() != recipes.len() {
            return Err(GraphError::RecipeCount);
        }
        let session = ExecutionSession::new(epoch, plans)?;
        let fullscreen = checked
            .iter()
            .any(|r| matches!(r, Recipe::Fullscreen { .. }))
            .then(|| FullscreenStates::new(&device))
            .transpose()?;
        Ok(Self {
            device,
            context,
            epoch,
            session,
            recipes: checked,
            profile_keys: recipes
                .iter()
                // The old G01 marker schedule is not this new split route.
                // Any profiling registration of it fails UnsupportedRecipe
                // before queries rather than labelling only hist/meter.
                .filter(|r| !r.is_split_g01())
                // No old joint G03/G04 marker for this separate spatial family.
                .filter(|r| {
                    !matches!(
                        r,
                        PassRecipe::DiffuseSpatialGather(_)
                            | PassRecipe::DiffuseSpatialResolve(_)
                            | PassRecipe::DiffuseSpatialFilter(_)
                            | PassRecipe::DiffuseSpatialComposite(_)
                    )
                })
                // The separate current-only route must never receive the old G08 ordinals.
                .filter(|r| {
                    !matches!(
                        r,
                        PassRecipe::CloudReducedMarch(_) | PassRecipe::CloudReducedCompose(_)
                    )
                })
                // The separate self-shadow proxy has no old G08 marker.
                .filter(|r| {
                    !matches!(
                        r,
                        PassRecipe::CloudSelfShadowBaseline(_)
                            | PassRecipe::CloudSelfShadow(_)
                            | PassRecipe::CloudMultipleScatterBaseline(_)
                            | PassRecipe::CloudMultipleScatterSingle(_)
                            | PassRecipe::CloudMultipleScatter(_)
                    )
                })
                // The separate depth-aware optical proxy has no old G01 marker.
                .filter(|r| !matches!(r, PassRecipe::DepthOfField(_)))
                // The separate optional lens finish is not an old G01 marker.
                .filter(|r| !matches!(r, PassRecipe::DisplayLensOptics(_)))
                // The detail/foam route is not the old per-effect G09 marker.
                .filter(|r| {
                    !matches!(
                        r,
                        PassRecipe::WaterDetailFoam(_)
                            | PassRecipe::WaterMediumBaseline(_)
                            | PassRecipe::WaterMedium(_)
                    )
                })
                // Distinct analytical hemisphere route is not the old joint sky marker.
                .filter(|r| !matches!(r, PassRecipe::HemisphereAmbient(_)))
                .filter(|r| !matches!(r, PassRecipe::HorizonAo(_)))
                // The new coat route is not the old material profile marker.
                .filter(|r| {
                    !matches!(
                        r,
                        PassRecipe::MaterialClearCoat(_)
                            | PassRecipe::SkinDiffusionBaseline(_)
                            | PassRecipe::SkinDiffusion(_)
                            | PassRecipe::MaterialSpotlightBaseline(_)
                            | PassRecipe::MaterialSpotlight(_)
                    )
                })
                // The new atmosphere stage cannot be the original G11 marker.
                .filter(|r| {
                    !matches!(
                        r,
                        PassRecipe::WeatherAtmosphere(_)
                            | PassRecipe::WeatherSolarDiskBaseline(_)
                            | PassRecipe::WeatherSolarDisk(_)
                    )
                })
                // The old closed G02 marker schedule does not include the new filter.
                .filter(|r| !matches!(r, PassRecipe::AmbientOcclusionSpatial(_)))
                // The old closed SSR marker schedule does not include this filter.
                .filter(|r| !matches!(r, PassRecipe::ReflectionSpatial(_)))
                // The separate Fresnel presentation is not the old G05 marker schedule.
                .filter(|r| {
                    !matches!(
                        r,
                        PassRecipe::ReflectionFresnelTrace(_)
                            | PassRecipe::ReflectionFresnelResolve(_)
                            | PassRecipe::ReflectionFresnelComposite(_)
                            | PassRecipe::ReflectionEnvironmentTrace(_)
                            | PassRecipe::ReflectionEnvironmentResolve(_)
                            | PassRecipe::ReflectionEnvironmentReference(_)
                            | PassRecipe::ReflectionEnvironmentComposite(_)
                    )
                })
                // No existing one-stage G07 marker can describe this two-pass route.
                .filter(|r| {
                    !matches!(
                        r,
                        PassRecipe::FogReducedSeed(_)
                            | PassRecipe::FogReducedResolve(_)
                            | PassRecipe::FogLocalBaseline(_)
                            | PassRecipe::FogLocalEmission(_)
                            | PassRecipe::FogDensityBaseline(_)
                            | PassRecipe::FogDensityApply(_)
                    )
                })
                // The old closed directional G06 schedule cannot label the new disk route.
                .filter(|r| {
                    !matches!(
                        r,
                        PassRecipe::ContactDiskTrace(_)
                            | PassRecipe::ContactReliefGeometry(_)
                            | PassRecipe::ContactRelief(_)
                    )
                })
                .map(|r| {
                    let (plan, pass) = r.key();
                    (plan, pass, profiling::Kind::for_recipe(*r))
                })
                .collect(),
            fog_controls,
            fog_local_controls,
            fog_density_controls,
            contact_disk_controls,
            contact_relief_controls,
            depth_hierarchy_controls,
            reduced_ao_controls,
            ssr_hierarchy_controls,
            ssr_fresnel_controls,
            ssr_environment_controls,
            diffuse_hierarchy_controls,
            diffuse_spatial_controls,
            weather_controls,
            atmosphere_controls,
            solar_disk_controls,
            water_controls,
            material_controls,
            color_grade_controls,
            color_lut_atlases,
            spatial_aa_controls,
            cloud_self_shadow_controls,
            dof_controls,
            lens_optics_controls,
            skin_diffusion_controls,
            hemisphere_ambient_controls,
            material_spotlight_controls,
            horizon_ao_controls,
            water_medium_controls,
            sharpen_controls,
            bloom_controls,
            cloud_shadow_controls,
            cloud_temporal_controls,
            cloud_reduced_controls,
            fullscreen,
            binding_buffer: Vec::with_capacity(MAX_RESOURCES),
            arena_set: None,
            issued_dispatches: 0,
            issued_draws: 0,
        })
    }
    /// Prepare exactly this executor's current hierarchy plan/source. Call only
    /// for a planned active hierarchy frame, not master OFF. All levels share
    /// the preallocated private setup and actual seed projection; no texture or
    /// shader creation on the frame path. The stamp is consumed once after
    /// successful native and logical resource admission.
    /// # Safety
    /// Same legitimately owned serial native context as `execute_frame`.
    /// `projection` is the actual current qualified forward-perspective D32
    /// producer convention, not a guessed camera. No concurrent alias calls.
    pub unsafe fn prepare_depth_hierarchy(
        &self,
        plan: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        projection: gge_core::frame_graph::depth_hierarchy::DepthProjection,
    ) -> Result<(), DepthHierarchyControlError> {
        if self.reduced_ao_controls.iter().any(|r| r.plan == plan) {
            return Err(DepthHierarchyControlError::PairedPreparationRequired);
        }
        if self.ssr_hierarchy_controls.iter().any(|r| r.plan == plan) {
            return Err(DepthHierarchyControlError::PairedPreparationRequired);
        }
        if self
            .diffuse_hierarchy_controls
            .iter()
            .any(|r| r.plan == plan)
        {
            return Err(DepthHierarchyControlError::PairedPreparationRequired);
        }
        let registration = self
            .depth_hierarchy_controls
            .iter()
            .find(|r| r.plan == plan)
            .ok_or(DepthHierarchyControlError::UnknownPlan)?;
        if let Err(error) = self.session.preflight_submission(plan, epoch, submission) {
            registration.controls.clear_owner(self.session.ticket());
            return Err(DepthHierarchyControlError::Logical(error));
        }
        unsafe {
            registration.controls.prepare(
                self.context,
                self.session.ticket(),
                plan,
                registration.source,
                epoch,
                submission,
                projection,
            )
        }
    }
    /// Prepare one actual reduced cold frame. The validated original AO Work
    /// wire must match the immutable registered Performance/Balanced kernel
    /// and exact full extent. This one preparation updates the shared depth
    /// seed and the single private half-gather/upsample CB with the same actual
    /// near/far. No separate depth preparation, stale history, or OFF upload.
    /// # Safety
    /// Same actual legitimate serial native owner as `execute_frame`. Caller
    /// attests actual current qualified D32/normal producer, camera convention
    /// and validated owner Work; no concurrent raw context alias.
    pub unsafe fn prepare_reduced_ao(
        &self,
        plan: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        wire: &[u8; REDUCED_AO_CONSTANT_BYTES],
    ) -> Result<(), ReducedAoControlError> {
        let registration = self
            .reduced_ao_controls
            .iter()
            .find(|r| r.plan == plan)
            .copied()
            .ok_or(ReducedAoControlError::UnknownPlan)?;
        let depth = self
            .depth_hierarchy_controls
            .iter()
            .find(|r| r.plan == plan)
            .copied()
            .ok_or(ReducedAoControlError::InvalidWork)?;
        let owner = self.session.ticket();
        if let Err(error) = self.session.preflight_submission(plan, epoch, submission) {
            registration.clear(owner);
            depth.controls.clear_owner(owner);
            return Err(ReducedAoControlError::Logical(error));
        }
        unsafe { registration.prepare(depth, self.context, owner, epoch, submission, wire) }
    }
    fn required_view(&self, plan: &CheckedExecutionPlan, id: ResourceId) -> RequiredView {
        for pass in plan.passes() {
            if let Some(port) = pass
                .ports()
                .iter()
                .find(|p| p.id == id && p.role == PortRole::Write)
            {
                let recipe = self
                    .recipes
                    .iter()
                    .find(|r| r.key() == (plan.id(), pass.id()))
                    .expect("checked writer recipe");
                return match recipe {
                    Recipe::Compute { .. } => RequiredView::Uav,
                    Recipe::Fullscreen { .. } if port.shape.format == Format::R32DepthFamily => {
                        RequiredView::Dsv
                    }
                    Recipe::Fullscreen { .. } => RequiredView::Rtv,
                };
            }
        }
        RequiredView::Read
    }
    pub fn plan(&self, id: PlanId) -> Option<&CheckedExecutionPlan> {
        self.session.plan(id)
    }
    pub fn issued_dispatches(&self) -> u64 {
        self.issued_dispatches
    }
    pub fn issued_draws(&self) -> u64 {
        self.issued_draws
    }
    pub fn invalidate_history(&mut self) -> Result<(), GraphError> {
        self.session.invalidate_history()?;
        let owner = self.session.ticket();
        for registration in &self.cloud_temporal_controls {
            registration.controls.clear_history(owner);
        }
        for registration in &self.ssr_fresnel_controls {
            registration.controls.clear_owner(owner);
        }
        Ok(())
    }

    /// # Safety
    /// Producer input and external output loans must be current ordinary owned
    /// resources with exact producer epoch/submission and declared semantics;
    /// they must not alias imported/shared allocations or be mutated independently
    /// during this execution. The caller serializes all context access while this
    /// method owns the short active-frame PassScope. The scope ends before any
    /// returned export can be consumed; ordinary producer/readback calls between
    /// executions are not inside this lease. The caller acknowledges `issue Dispatch` is not GPU completion: any readback
    /// or display is a separately authorized owner operation. Resource errors or
    /// a failed scoped pass poison the CPU frame; no partial history/export receipt.
    /// For layered color, the exact bounded original/decomposition safety
    /// contract of attach_mixed applies to each active current submission.
    /// A final layered reflection export is a native result loan, not an
    /// independently proven consumer submission or applied-game state.
    pub unsafe fn execute_frame<'frame>(
        &'frame mut self,
        id: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        arena: Option<&'frame OwnedResources>,
        resources: &'frame [NativeBinding<'frame>],
    ) -> Result<NativeFrameReceipt<'frame>, GraphError> {
        unsafe { self.execute_frame_inner(id, epoch, submission, arena, resources, None) }
    }

    /// Qualify a bounded optional actual graph marker ring. The supported active
    /// variants must have identical ordered closed single-effect marker lanes;
    /// the joint G03/G04 native recipe is refused rather than misattributed.
    /// # Safety
    /// The caller exclusively serializes this native owner/context and must
    /// never overlap another disjoint query interval with the returned ring.
    pub unsafe fn create_profiler(
        &self,
        variants: &[PlanId],
        slots: usize,
    ) -> Result<GraphProfiler<'a>, ProfileError> {
        unsafe { GraphProfiler::new(self, variants, slots) }
    }

    /// Execute an actual graph with one native aggregate bracket and exact
    /// closed stage markers. Timing unavailability/full never changes graph
    /// execution. A successful graph receipt is not a consumer/Present ACK.
    /// # Safety
    /// All `execute_frame` requirements apply. The private profiling ring must
    /// belong to this exact executor and context, with no overlapping disjoint
    /// interval, concurrent/native alias calls, or producer/consumer work inside.
    pub unsafe fn execute_profiled_frame<'frame>(
        &'frame mut self,
        id: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        arena: Option<&'frame OwnedResources>,
        resources: &'frame [NativeBinding<'frame>],
        profiler: &mut GraphProfiler<'a>,
    ) -> Result<ProfiledFrame<'frame>, ProfileError> {
        let mut timing = None;
        let invocation =
            profiler.invocation(self.session.ticket(), epoch, id, submission, &mut timing)?;
        let native = unsafe {
            self.execute_frame_inner(id, epoch, submission, arena, resources, Some(invocation))
        };
        match native {
            Ok(receipt) => Ok(ProfiledFrame::new(
                receipt,
                timing.expect("admitted profiled frame"),
            )),
            Err(error) => Err(ProfileError::Graph { error, timing }),
        }
    }

    /// Qualify a separate native joint G03/G04 ring. The shader stages are
    /// measured together, never as individual effect timings; only joint
    /// active variants with the exact three-stage schedule are allowed.
    /// # Safety
    /// Same exclusive serial native owner and non-overlapping disjoint interval
    /// requirement as `create_profiler`.
    pub unsafe fn create_joint_diffuse_profiler(
        &self,
        variants: &[PlanId],
        slots: usize,
    ) -> Result<JointDiffuseProfiler<'a>, ProfileError> {
        unsafe { JointDiffuseProfiler::new(self, variants, slots) }
    }
    /// Execute the exact registered joint graph with three shared-stage native
    /// markers. No underlying per-effect marker receipt escapes this API.
    /// # Safety
    /// All `execute_profiled_frame` requirements apply.
    pub unsafe fn execute_joint_diffuse_frame<'frame>(
        &'frame mut self,
        id: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        arena: Option<&'frame OwnedResources>,
        resources: &'frame [NativeBinding<'frame>],
        profiler: &mut JointDiffuseProfiler<'a>,
    ) -> Result<ProfiledFrame<'frame>, ProfileError> {
        if profiler.correlation_lost {
            return Err(ProfileError::CorrelationLost);
        }
        unsafe {
            self.execute_profiled_frame(
                id,
                epoch,
                submission,
                arena,
                resources,
                &mut profiler.inner,
            )
        }
    }

    /// Select an explicit nonempty subset of actual independent effect stage
    /// families while the native aggregate still brackets the complete graph.
    /// Per-variant actual coverage is immutable; neither omitted stages nor
    /// shared G03/G04 receive individual numeric receipts. Existing 16-lane
    /// bound and equal ordered active variant roster are unchanged.
    /// # Safety
    /// Same exclusive serial native owner and non-overlapping disjoint interval
    /// requirement as `create_profiler`.
    pub unsafe fn create_selected_profiler(
        &self,
        variants: &[PlanId],
        slots: usize,
        effects: &[SelectedEffect],
    ) -> Result<SelectedGraphProfiler<'a>, ProfileError> {
        unsafe { SelectedGraphProfiler::new(self, variants, slots, effects) }
    }
    /// Execute the exact selected plan and return its actual owner-bound
    /// coverage with the successful native graph loan, before consumer ACK.
    /// # Safety
    /// All `execute_profiled_frame` requirements apply.
    pub unsafe fn execute_selected_profiled_frame<'frame>(
        &'frame mut self,
        id: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        arena: Option<&'frame OwnedResources>,
        resources: &'frame [NativeBinding<'frame>],
        profiler: &mut SelectedGraphProfiler<'a>,
    ) -> Result<SelectedProfiledFrame<'frame>, ProfileError> {
        let coverage = profiler.qualify_coverage(self.session.ticket(), epoch, id)?;
        let frame = unsafe {
            self.execute_profiled_frame(
                id,
                epoch,
                submission,
                arena,
                resources,
                &mut profiler.inner,
            )
        }?;
        Ok(SelectedProfiledFrame::new(frame, coverage))
    }

    unsafe fn execute_frame_inner<'frame>(
        &'frame mut self,
        id: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        arena: Option<&'frame OwnedResources>,
        resources: &'frame [NativeBinding<'frame>],
        profiling: Option<profiling::Invocation<'_, 'a>>,
    ) -> Result<NativeFrameReceipt<'frame>, GraphError> {
        if epoch != self.epoch {
            return Err(ExecutionError::ForeignEpoch.into());
        }
        let plan = self
            .session
            .plan(id)
            .ok_or(ExecutionError::UnknownPlan(id))?;
        // The shared depth hierarchy has an exact owner/plan/source/current
        // projection proof. No active registration or upload on OFF.
        let depth_owner = self.session.ticket();
        let active_depth = self
            .depth_hierarchy_controls
            .iter()
            .find(|r| r.plan == id)
            .copied();
        if let Some(active) = active_depth
            && !active.current(depth_owner, epoch, submission)
        {
            return Err(GraphError::InvalidDepthHierarchyControls(
                active.plan,
                active.pass,
            ));
        }
        let active_reduced = self
            .reduced_ao_controls
            .iter()
            .find(|r| r.plan == id)
            .copied();
        if let Some(reduced) = active_reduced
            && !active_depth
                .is_some_and(|depth| reduced.current(depth, depth_owner, epoch, submission))
        {
            return Err(GraphError::InvalidReducedAoControls(
                reduced.plan,
                reduced.pass,
            ));
        }
        for registration in &self.diffuse_spatial_controls {
            registration.check_current(id, epoch, submission)?;
        }
        for registration in &self.cloud_reduced_controls {
            registration.check_current(id, epoch, submission)?;
        }
        // G07's shader can return before writing if a native CB declares a
        // different extent. The private control upload proof is exact to the
        // admitted current submission, and is checked before any bindings or
        // graph frame are admitted. OFF has no registered fog recipe.
        // A current exact disk control upload is mandatory before any binding or frame admission.
        for registration in &self.contact_relief_controls {
            registration.check_current(id, epoch, submission, resources)?;
        }
        for &(plan_id, pass_id, controls) in &self.contact_disk_controls {
            if plan_id == id && !controls.is_current(epoch, submission) {
                return Err(GraphError::InvalidContactDiskControls(plan_id, pass_id));
            }
        }
        for registration in &self.fog_local_controls {
            registration.check_current(id, epoch, submission, resources)?;
        }
        for registration in &self.fog_density_controls {
            registration.check_current(id, epoch, submission, resources)?;
        }
        for &(plan_id, pass_id, controls) in &self.fog_controls {
            if plan_id == id && !controls.is_current(epoch, submission) {
                return Err(GraphError::InvalidFogControls(plan_id, pass_id));
            }
        }
        // G11 exact native CB extent and coefficient proof, before bindings.
        for &(plan_id, pass_id, controls) in &self.weather_controls {
            if plan_id == id && !controls.is_current(epoch, submission) {
                return Err(GraphError::InvalidWeatherControls(plan_id, pass_id));
            }
        }
        // Separate current exact 112B owner wire before admitting any binding.
        for &(plan_id, pass_id, controls) in &self.atmosphere_controls {
            if plan_id == id && !controls.is_current(epoch, submission) {
                return Err(GraphError::InvalidWeatherControls(plan_id, pass_id));
            }
        }
        for registration in &self.solar_disk_controls {
            registration.check_current(id, epoch, submission, resources)?;
        }
        // A mismatched native water constant block can return before writing
        // every declared UAV. Check exact current epoch/submission upload
        // proof before graph resource/dispatch admission; OFF has no recipe.
        for &(plan_id, pass_id, controls) in &self.water_controls {
            if plan_id == id && !controls.is_current(epoch, submission) {
                return Err(GraphError::InvalidWaterControls(plan_id, pass_id));
            }
        }
        if self
            .material_controls
            .iter()
            .any(|(plan, controls)| *plan == id && !controls.is_current(epoch, submission))
        {
            return Err(GraphError::StaleMaterialControls(id));
        }
        for &(plan_id, pass_id, controls) in &self.color_grade_controls {
            if plan_id == id && !controls.is_current(epoch, submission) {
                return Err(GraphError::InvalidColorGradeControls(plan_id, pass_id));
            }
        }
        for registration in &self.cloud_self_shadow_controls {
            registration.check_current(id, epoch, submission, resources)?;
        }
        for registration in &self.dof_controls {
            registration.check_current(id, epoch, submission, resources)?;
        }
        for registration in &self.lens_optics_controls {
            registration.check_current(id, epoch, submission, resources)?;
        }
        for registration in &self.skin_diffusion_controls {
            registration.check_current(id, epoch, submission, resources)?;
        }
        for registration in &self.hemisphere_ambient_controls {
            registration.check_current(id, epoch, submission, resources)?;
        }
        for registration in &self.material_spotlight_controls {
            registration.check_current(id, epoch, submission, resources)?;
        }
        for registration in &self.horizon_ao_controls {
            registration.check_current(id, epoch, submission, resources)?;
        }
        for registration in &self.water_medium_controls {
            registration.check_current(id, epoch, submission, resources)?;
        }
        for &(plan_id, pass_id, controls) in &self.spatial_aa_controls {
            if plan_id == id && !controls.is_current(epoch, submission) {
                return Err(GraphError::InvalidSpatialAaControls(plan_id, pass_id));
            }
        }
        for &(plan_id, pass_id, controls) in &self.sharpen_controls {
            if plan_id == id && !controls.is_current(epoch, submission) {
                return Err(GraphError::InvalidSharpenControls(plan_id, pass_id));
            }
        }
        for registration in &self.bloom_controls {
            registration.check_current(id, epoch, submission)?;
        }
        // G08 exact dual-CB current proof, before bindings or frame mutation.
        for &(plan_id, pass_id, controls) in &self.cloud_shadow_controls {
            if plan_id == id && !controls.is_current(epoch, submission) {
                return Err(GraphError::InvalidCloudShadowControls(plan_id, pass_id));
            }
        }
        for registration in &self.ssr_environment_controls {
            registration.check_current(id, epoch, submission, resources)?;
        }
        let fresnel_owner = self.session.ticket();
        let active_fresnel = self
            .ssr_fresnel_controls
            .iter()
            .find(|r| r.plan == id)
            .copied();
        if active_fresnel.is_some_and(|r| {
            !r.controls
                .is_current(fresnel_owner, epoch, submission, r.warm)
        }) {
            return Err(GraphError::InvalidSsrFresnelControls(id));
        }
        let cloud_owner = self.session.ticket();
        let active_cloud = self
            .cloud_temporal_controls
            .iter()
            .find(|r| r.plan == id)
            .copied();
        if active_cloud.is_some_and(|r| {
            !r.controls
                .is_current(cloud_owner, epoch, submission, r.history)
        }) {
            return Err(GraphError::StaleCloudTemporalControls(id));
        }
        // If both independent owned branches are selected, require exact
        // current density/clock/origin/extent plus receiver projection BEFORE
        // any native loan admission or one-use cloud proof consumption.
        if let Some(active) = active_cloud {
            for &(plan_id, pass_id, shadow) in &self.cloud_shadow_controls {
                if plan_id == id && !active.controls.matches_shadow(shadow, epoch, submission) {
                    return Err(GraphError::CombinedCloudMismatch(plan_id, pass_id));
                }
            }
        }
        if resources.len() != plan.resources().len() {
            return Err(GraphError::BindingCount);
        }
        // A correctly shaped arbitrary atlas is not the selected immutable
        // LUT. Match the exact registered native texture+SRV and current loan
        // before any frame admission, bindings or optional work.
        for registration in &self.color_lut_atlases {
            registration.check_binding(id, epoch, submission, resources)?;
        }
        let mut actual = [None; MAX_RESOURCES];
        self.binding_buffer.clear();
        let mut frame_set = None;
        // Observe every bound native backing/view/device/epoch before any pass.
        for (index, (planned, binding)) in plan.resources().iter().zip(resources).enumerate() {
            let resource = planned.resource;
            if binding.id != resource.id {
                return Err(GraphError::BindingRole(resource.id));
            }
            let required = self.required_view(plan, resource.id);
            let (views, content) = match (resource.storage, binding.source) {
                (
                    Storage::Input { .. },
                    Source::Input {
                        texture,
                        srv,
                        producer_epoch,
                        producer_submission,
                    },
                ) => {
                    if producer_epoch != epoch || producer_submission != submission {
                        return Err(GraphError::ForeignEpoch(resource.id));
                    }
                    (
                        ResourceViews {
                            texture: Some(texture),
                            histogram: None,
                            srv,
                            uav: None,
                            rtv: None,
                            dsv: None,
                        },
                        Content::Input { submission },
                    )
                }
                (
                    Storage::ExternalOutput { .. },
                    Source::ExternalOutput {
                        texture,
                        srv,
                        uav,
                        epoch: output_epoch,
                    },
                ) if required == RequiredView::Uav => {
                    if output_epoch != epoch {
                        return Err(GraphError::ForeignEpoch(resource.id));
                    }
                    (
                        ResourceViews {
                            texture: Some(texture),
                            histogram: None,
                            srv,
                            uav: Some(uav),
                            rtv: None,
                            dsv: None,
                        },
                        Content::Uninitialized,
                    )
                }
                (
                    Storage::ExternalOutput { .. },
                    Source::ExternalColor {
                        texture,
                        srv,
                        rtv,
                        epoch: output_epoch,
                    },
                ) if required == RequiredView::Rtv => {
                    if output_epoch != epoch {
                        return Err(GraphError::ForeignEpoch(resource.id));
                    }
                    (
                        ResourceViews {
                            texture: Some(texture),
                            histogram: None,
                            srv,
                            uav: None,
                            rtv: Some(rtv),
                            dsv: None,
                        },
                        Content::Uninitialized,
                    )
                }
                (
                    Storage::ExternalOutput { .. },
                    Source::ExternalDepth {
                        texture,
                        srv,
                        dsv,
                        epoch: output_epoch,
                    },
                ) if required == RequiredView::Dsv => {
                    if output_epoch != epoch {
                        return Err(GraphError::ForeignEpoch(resource.id));
                    }
                    (
                        ResourceViews {
                            texture: Some(texture),
                            histogram: None,
                            srv,
                            uav: None,
                            rtv: None,
                            dsv: Some(dsv),
                        },
                        Content::Uninitialized,
                    )
                }
                (
                    Storage::Transient
                    | Storage::Retained
                    | Storage::NextHistory
                    | Storage::PreviousHistory { .. },
                    Source::Arena { ticket },
                ) => {
                    let arena = arena.ok_or(GraphError::MissingArena)?;
                    let set = arena.current().ok_or(GraphError::MissingArena)?;
                    if set.generation() != epoch.resource_generation
                        || ticket.generation() != set.generation()
                        || self.arena_set.is_some_and(|prior| prior != set)
                        || frame_set.is_some_and(|prior| prior != set)
                    {
                        return Err(GraphError::ForeignArena);
                    }
                    frame_set = Some(set);
                    let content = if matches!(resource.storage, Storage::PreviousHistory { .. }) {
                        let key = plan
                            .history()
                            .iter()
                            .find(|h| h.link.previous == resource.id)
                            .expect("checked history schema")
                            .link
                            .key;
                        let prior = self
                            .session
                            .history(key)
                            .ok_or(ExecutionError::HistoryUnavailable(key))?;
                        Content::PreviousHistory {
                            submission: prior.submission(),
                        }
                    } else {
                        Content::Uninitialized
                    };
                    (borrowed_arena(arena, ticket, resource.id)?, content)
                }
                _ => return Err(GraphError::BindingRole(resource.id)),
            };
            let checked = qualify(&self.device, resource.id, resource.shape, required, views)?;
            actual[index] = Some(checked);
            self.binding_buffer.push(FrameBinding {
                session: self.session.ticket(),
                id: resource.id,
                shape: resource.shape,
                epoch,
                declared_backing: binding.declared_backing,
                backing: checked.backing,
                content,
            });
        }
        // No driver resource creation, binding or dispatch has occurred. The CPU
        // contract checks exact full-port bindings, distinct COM-derived backing
        // tokens and committed history before first native guard invocation.
        native(unsafe { self.device.GetDeviceRemovedReason() })?;
        let mut frame = self
            .session
            .begin_frame(id, epoch, submission, &self.binding_buffer)?;
        // Native loans and this exact CPU frame are admitted. Consume only
        // here; invalid native inputs permit rightful same-stamp retry. A
        // subsequent failure/unwind cannot resurrect the old upload.
        if let Some(reduced) = active_reduced {
            let depth = active_depth.ok_or(GraphError::InvalidReducedAoControls(
                reduced.plan,
                reduced.pass,
            ))?;
            // Validate/consume reduced proof while the matching depth proof is
            // still current, then consume the latter. No partial native work.
            reduced.consume(depth, depth_owner, epoch, submission)?;
        }
        for registration in &self.reduced_ao_controls {
            if active_reduced.is_none_or(|active| !active.same_controls(*registration)) {
                registration.clear(depth_owner);
            }
        }
        if let Some(active) = active_depth {
            active.consume(depth_owner, epoch, submission)?;
        }
        for registration in &self.depth_hierarchy_controls {
            if active_depth
                .is_none_or(|active| !std::ptr::eq(active.controls, registration.controls))
            {
                registration.controls.clear_owner(depth_owner);
            }
        }
        // A qualified cloud upload is a one-attempt proof. Only this real
        // logical admission consumes it; invalid bindings retain retry ability.
        // Preflight (including future paired G08 volume checks) remains above.
        let admitted_cloud = active_cloud
            .map(|r| {
                r.controls
                    .admit_current(cloud_owner, epoch, submission, r.history)
            })
            .transpose()?;
        // The separate current-only cloud proof is also single-attempt, after
        // actual binding/graph admission and before any native pass.
        for registration in &self.cloud_reduced_controls {
            registration.admit(id, epoch, submission)?;
        }
        for registration in &self.cloud_self_shadow_controls {
            registration.admit(id, submission);
        }
        for registration in &self.ssr_environment_controls {
            registration.admit(id, submission);
        }
        let admitted_fresnel = active_fresnel
            .map(|r| {
                r.controls
                    .admit(fresnel_owner, epoch, submission, r.warm, id)
            })
            .transpose()?;
        for registration in &self.dof_controls {
            registration.admit(id, submission);
        }
        for registration in &self.lens_optics_controls {
            registration.admit(id, submission);
        }
        for registration in &self.fog_local_controls {
            registration.admit(id, submission);
        }
        for registration in &self.fog_density_controls {
            registration.admit(id, submission);
        }
        for registration in &self.skin_diffusion_controls {
            registration.admit(id, submission);
        }
        for registration in &self.hemisphere_ambient_controls {
            registration.admit(id, submission);
        }
        for registration in &self.material_spotlight_controls {
            registration.admit(id, submission);
        }
        for registration in &self.horizon_ao_controls {
            registration.admit(id, submission);
        }
        for registration in &self.water_medium_controls {
            registration.admit(id, submission);
        }
        for registration in &self.solar_disk_controls {
            registration.admit(id, submission);
        }
        for registration in &self.contact_relief_controls {
            registration.admit(id, submission);
        }
        if self.arena_set.is_none() {
            self.arena_set = frame_set;
        }
        // The unprofiled path keeps its original short active-frame lease.
        // The profiled path has a separate lease *inside* each actual pass
        // callback: native query End/Begin never interleaves a PassScope lease.
        let render = |mut markers: Option<(
            &mut gge_profiler::frame_query::d3d11::FrameScope<'_>,
            &[(PassId, profiling::Kind)],
        )>|
         -> Result<FrameReceipt, GraphError> {
            let mut scope = if markers.is_none() && frame.next_pass().is_some() {
                Some(unsafe { PassScope::attach(self.context) }?)
            } else {
                None
            };
            while let Some(pass) = frame.next_pass() {
                let recipe = *self
                    .recipes
                    .iter()
                    .find(|r| r.key() == (id, pass))
                    .expect("checked recipe");
                // Only the closed verified G08 registration uses the native sparse
                // t2..6/u2..4 layout. No arbitrary caller slot offset; every other
                // existing recipe remains dense from 0. Untouched prefix participates
                // in the actual whole-context hazard guard without being rebound.
                let compute_start = if self
                    .cloud_shadow_controls
                    .iter()
                    .any(|&(p, q, _)| p == id && q == pass)
                {
                    2
                } else {
                    0
                };
                let result = frame.run_pass(pass, |ports| -> Result<(), GraphError> {
                    let mut perform = |scope: &mut PassScope<'_>| -> Result<(), GraphError> {
                        let find = |binding: FrameBinding| {
                            actual
                                .iter()
                                .flatten()
                                .find(|r| r.id == binding.id && r.backing == binding.backing)
                                .ok_or(GraphError::NativeView(binding.id))
                        };
                        let mut reads: [Option<ID3D11ShaderResourceView>; MAX_PORTS_PER_PASS] =
                            std::array::from_fn(|_| None);
                        let mut nr = 0;
                        match recipe {
                            Recipe::Compute {
                                recipe: r,
                                groups,
                                clear_histogram,
                                null_read_tail,
                            } => {
                                let mut writes: [Option<ID3D11UnorderedAccessView>;
                                    COMPUTE_OUTPUTS] = std::array::from_fn(|_| None);
                                let mut nw = 0;
                                for port in ports.ports() {
                                    let view = find(port.binding)?;
                                    match port.role {
                                        PortRole::Read => {
                                            reads[nr] = Some(view.views.srv.clone());
                                            nr += 1;
                                        }
                                        PortRole::Write => {
                                            writes[nw] = Some(
                                                view.views
                                                    .uav
                                                    .ok_or(GraphError::BindingRole(view.id))?
                                                    .clone(),
                                            );
                                            nw += 1;
                                        }
                                    }
                                }
                                let pass = Compute {
                                    shader: Shader {
                                        shader: r.shader,
                                        classes: r.classes,
                                    },
                                    bindings: Bindings {
                                        constants: Range {
                                            start: 0,
                                            values: r.constants,
                                        },
                                        reads: Range {
                                            start: compute_start,
                                            values: &reads[..nr + null_read_tail],
                                        },
                                        samplers: Range {
                                            start: 0,
                                            values: r.samplers,
                                        },
                                    },
                                    outputs: Range {
                                        start: compute_start,
                                        values: &writes[..nw],
                                    },
                                    groups,
                                };
                                let issued = self
                                    .issued_dispatches
                                    .checked_add(1)
                                    .ok_or(GraphError::DispatchOverflow)?;
                                // SAFETY: active owned short lease, actual preverified views and trusted recipe.
                                let outcome = unsafe {
                                    let submit = |dispatch: crate::pass_state::Dispatch<'_>| {
                                        dispatch.dispatch();
                                        self.issued_dispatches = issued;
                                    };
                                    if clear_histogram {
                                        scope.with_histogram_compute(&pass, submit)
                                    } else {
                                        scope.with_compute(true, &pass, submit)
                                    }
                                }?;
                                if outcome != PassOutcome::Executed(()) {
                                    return Err(GraphError::UnexpectedBypass);
                                }
                            }
                            Recipe::Fullscreen {
                                recipe: r,
                                extent,
                                color_writes,
                                depth_write,
                            } => {
                                let mut targets: [Option<ID3D11RenderTargetView>; COLOR_OUTPUTS] =
                                    std::array::from_fn(|_| None);
                                let mut nc = 0;
                                let mut depth = None;
                                for port in ports.ports() {
                                    let view = find(port.binding)?;
                                    match port.role {
                                        PortRole::Read => {
                                            reads[nr] = Some(view.views.srv.clone());
                                            nr += 1;
                                        }
                                        PortRole::Write
                                            if port.binding.shape.format
                                                == Format::R32DepthFamily =>
                                        {
                                            depth = Some(
                                                view.views
                                                    .dsv
                                                    .ok_or(GraphError::BindingRole(view.id))?,
                                            );
                                        }
                                        PortRole::Write => {
                                            targets[nc] = Some(
                                                view.views
                                                    .rtv
                                                    .ok_or(GraphError::BindingRole(view.id))?
                                                    .clone(),
                                            );
                                            nc += 1;
                                        }
                                    }
                                }
                                if nc != color_writes
                                    || depth.is_some() != depth_write
                                    || r.vertex_reads > nr
                                {
                                    return Err(GraphError::InvalidRecipe(r.plan, r.pass));
                                }
                                let states = self
                                    .fullscreen
                                    .as_ref()
                                    .expect("registered fullscreen states");
                                let viewports = [D3D11_VIEWPORT {
                                    Width: extent[0] as f32,
                                    Height: extent[1] as f32,
                                    MinDepth: 0.,
                                    MaxDepth: 1.,
                                    ..Default::default()
                                }];
                                let scissors = [RECT {
                                    left: 0,
                                    top: 0,
                                    right: extent[0] as i32,
                                    bottom: extent[1] as i32,
                                }];
                                let pass = Graphics {
                                    vertex: Shader {
                                        shader: r.vertex,
                                        classes: r.vertex_classes,
                                    },
                                    pixel: Shader {
                                        shader: r.pixel,
                                        classes: r.pixel_classes,
                                    },
                                    vertex_bindings: Bindings {
                                        constants: Range {
                                            start: 0,
                                            values: r.vertex_constants,
                                        },
                                        reads: Range {
                                            start: 0,
                                            values: &reads[..r.vertex_reads],
                                        },
                                        samplers: Range {
                                            start: 0,
                                            values: r.vertex_samplers,
                                        },
                                    },
                                    pixel_bindings: Bindings {
                                        constants: Range {
                                            start: 0,
                                            values: r.pixel_constants,
                                        },
                                        reads: Range {
                                            start: 0,
                                            values: &reads[r.vertex_reads..nr],
                                        },
                                        samplers: Range {
                                            start: 0,
                                            values: r.pixel_samplers,
                                        },
                                    },
                                    targets: &targets[..nc],
                                    depth,
                                    blend: None,
                                    blend_factor: [0.; 4],
                                    sample_mask: u32::MAX,
                                    depth_stencil: Some(if depth_write {
                                        &states.depth_on
                                    } else {
                                        &states.depth_off
                                    }),
                                    stencil_ref: 0,
                                    rasterizer: Some(&states.rasterizer),
                                    viewports: &viewports,
                                    scissors: &scissors,
                                };
                                let issued = self
                                    .issued_draws
                                    .checked_add(1)
                                    .ok_or(GraphError::DrawOverflow)?;
                                // SAFETY: exact checked output identities/roles/extent, full overwrite
                                // states and trusted fullscreen recipe. The guard verifies native
                                // compatibility/hazards and owns all touched bindings until restored.
                                let outcome = unsafe {
                                    scope.with_graphics(true, &pass, |draw| {
                                        draw.draw();
                                        self.issued_draws = issued;
                                    })
                                }?;
                                if outcome != PassOutcome::Executed(()) {
                                    return Err(GraphError::UnexpectedBypass);
                                }
                            }
                        }
                        Ok(())
                    };
                    if let Some((marker, passes)) = markers.as_mut() {
                        let kind = passes
                            .iter()
                            .find(|(id, _)| *id == pass)
                            .map(|(_, kind)| *kind)
                            .ok_or(GraphError::ProfilingSchedule)?;
                        match kind {
                            profiling::Kind::Measured(key) => marker
                                .pass(key, |ctx| {
                                    let mut lease = unsafe { PassScope::attach(ctx) }?;
                                    perform(&mut lease)
                                })
                                .map_err(|_| GraphError::ProfilingSchedule)?,
                            profiling::Kind::Unattributed => {
                                let mut lease = unsafe { PassScope::attach(self.context) }?;
                                perform(&mut lease)
                            }
                            profiling::Kind::HierarchyTrace
                            | profiling::Kind::HierarchyGather
                            | profiling::Kind::LayeredColor
                            | profiling::Kind::SingleGeometry
                            | profiling::Kind::JointGeometry
                            | profiling::Kind::JointStage(_) => Err(GraphError::ProfilingSchedule),
                        }
                    } else {
                        perform(scope.as_mut().expect("active graph scope"))
                    }
                });
                match result {
                    Ok(()) => {}
                    Err(RunError::Admission(e)) => return Err(e.into()),
                    Err(RunError::Work(e)) => return Err(e),
                }
            }
            // End the native lease before publishing any borrowed output. A graph
            // receipt does not authorize interleaving calls during a pass.
            drop(scope);
            // Even a device error discovered after the last void dispatch prevents
            // the CPU finish/historical adoption. No Map/Flush/fence is performed.
            native(unsafe { self.device.GetDeviceRemovedReason() })?;
            Ok(frame.finish()?)
        };
        let logical = if let Some(invocation) = profiling {
            let owner = invocation.ring.owner();
            let recorded = unsafe {
                invocation
                    .ring
                    .record(invocation.frame, invocation.schedule, |markers| {
                        render(Some((markers, invocation.passes)))
                    })
            }
            .map_err(|_| GraphError::ProfilingSchedule)?;
            *invocation.out = Some(ProfileSubmission::new(
                owner,
                invocation.frame,
                recorded.admission,
                recorded.status,
            ));
            let logical = recorded.render?;
            match recorded.status {
                gge_profiler::frame_query::FrameStatus::Complete
                | gge_profiler::frame_query::FrameStatus::NoDispatch => logical,
                status => {
                    // A final actual device-health failure after the marker
                    // closure cannot publish the already-finished logical history.
                    self.invalidate_history()?;
                    return Err(match status {
                        gge_profiler::frame_query::FrameStatus::DeviceLost(code) => {
                            GraphError::Native(code)
                        }
                        _ => GraphError::ProfilingSchedule,
                    });
                }
            }
        } else {
            render(None)?
        };
        // Both actual checked native passes and final device health preceded
        // the logical finish. Keep current volume/camera only for this exact
        // execution-session's active cloud pair; no independent Present/ACK.
        for registration in &self.cloud_temporal_controls {
            if active_cloud
                .is_none_or(|active| !std::ptr::eq(active.controls, registration.controls))
            {
                registration.controls.clear_history(cloud_owner);
            }
        }
        if let Some(admitted) = admitted_cloud {
            admitted.commit();
        }
        for registration in &self.ssr_fresnel_controls {
            if active_fresnel
                .is_none_or(|active| !std::ptr::eq(active.controls, registration.controls))
            {
                registration
                    .controls
                    .clear_unselected(fresnel_owner, submission);
            }
        }
        if let Some(admitted) = admitted_fresnel {
            admitted.commit();
        }
        let mut exports = [None; MAX_RESOURCES];
        let mut count = 0;
        for (out, receipt) in exports.iter_mut().zip(logical.exports()) {
            let views = actual
                .iter()
                .flatten()
                .find(|r| r.id == receipt.binding().id && r.backing == receipt.binding().backing)
                .expect("qualified export binding")
                .views;
            *out = Some(NativeExport {
                receipt,
                texture: views.texture.expect("checked texture-only export"),
                srv: views.srv,
            });
            count += 1;
        }
        Ok(NativeFrameReceipt {
            logical,
            exports,
            count,
        })
    }
}
