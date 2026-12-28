//! Compile a bounded logical render plan outside the immediate-context hot path.
//! Imported resource identity/content is an assertion the native adapter must verify.
//! No COM access, resource allocation on a GPU, shader execution or implicit resolve.
use std::collections::{BTreeMap, BTreeSet};

pub mod depth_hierarchy;

pub const MAX_RESOURCES: usize = 128;
pub const MAX_PASSES: usize = 64;
pub const MAX_PORTS_PER_PASS: usize = 32;
pub const MAX_AFTER: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct ResourceId(pub u16);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct PassId(pub u16);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Rgba8Unorm,
    Rgba16Float,
    Rgba32Float,
    R32Uint,
    /// Resource family R32_TYPELESS, with D32_FLOAT DSV / R32_FLOAT SRV as appropriate.
    R32DepthFamily,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Domain {
    SceneLinearRec709,
    DisplayEncodedSrgb,
    /// Explicit post-tone-map, pre-transfer/Pre-HUD display-linear Rec709.
    /// This is not encoded sRGB and must never be inferred from texture format.
    DisplayLinearRec709,
    /// Explicit immutable unit RGB 3D LUT atlas, x=r+g*N, y=b, N=2..33.
    /// Input only; this is never display color or a graph export.
    DisplayLutAtlas,
    /// Internal ceil-half HDR bloom extraction (RGB, reserved zero).
    BloomBrightHalf,
    /// Internal normalized horizontal half-resolution bloom (RGB, reserved zero).
    BloomHorizontalHalf,
    /// Internal normalized vertical half-resolution bloom (RGB, reserved zero).
    BloomVerticalHalf,
    /// Dedicated paired 0/1 R32_UINT current split-G01 validity diagnostic.
    /// Never a color input or history; native plan requires its encoded pair.
    G01LinearValidity,
    WorldNormalAndValid,
    /// xy = previousUV-currentUV, Y down; z/w validity/rejection.
    UvMotionStatus,
    DeviceDepthLess,
    DeviceDepthReversed,
    VisibleWaterMask,
    /// Exact internal typed R32_UINT Buffer[256], not a texture/array.
    LuminanceHistogram,
    /// Exact 1x1 float4 [adapted EV, target EV, mean log luminance, population].
    ExposureMeter,
    /// Current G01 pre-HUD display result from its exact checked HDR/meter.
    G01SceneDisplay,
    /// Independent explicitly qualified current display-referred HUD source.
    G01HudDisplay,
    /// Exact internal result of the owned ambient-only AO composition.
    AmbientAdjustedLinear,
    /// Exact internal result of the following owned joint diffuse addition.
    /// Neither intermediate is an externally supplied or exported scene color.
    AoDiffuseLinear,
    /// Explicit nonnegative diffuse ambient component RGB, reserved W zero.
    DiffuseAmbient,
    /// Visibility, accepted support, validity, reserved; never scene color.
    AmbientOcclusionFactor,
    /// Presentation-only spatially filtered current AO; never temporal history.
    AmbientOcclusionSpatialFactor,
    /// Internal half-resolution visibility/support and actual representative full pixel XY.
    AoReducedSample,
    /// Reconstructed metric view-space XYZ and validity for owned forward depth.
    MetricViewPosition,
    /// Half-first metric min/max Z and exact valid/inbounds source-pixel counts.
    /// Shared current-frame internal data, never a scene color, sky, or depth import.
    MetricDepthRange,
    /// AO history weight, prior pixel X/Y and closed rejection reason.
    AmbientOcclusionDiagnostic,
    /// Explicit owned roughness, reflectivity, validity and reserved zero.
    ReflectionMaterial,
    /// Explicit current optical RGB F0 and raw validity, never history.
    ReflectionOpticalF0,
    /// Actual current native Fresnel reference for authored environment fallback; scratch only.
    ReflectionEnvironmentReference,
    /// Internal HDR reflected radiance and current confidence, never scene color.
    ReflectionSignal,
    /// Presentation-only spatially filtered current reflection; never temporal history.
    ReflectionSpatialSignal,
    /// Discrete reflected hit texel XY, metric depth and validity.
    ReflectionHit,
    /// SSR history weight, prior receiver pixel XY and rejection reason.
    ReflectionDiagnostic,
    /// Actual hierarchical SSR omitted/probed/loaded counts; internal only.
    ReflectionTraceCounts,
    /// Explicit nonnegative direct-only HDR source, W=1 validity.
    DirectDiffuseRadiance,
    /// Owned diffuse albedo RGB and W=1 validity, paired with geometry.
    DiffuseAlbedo,
    /// Explicit known visible-sky radiance, W=1 validity.
    VisibleSkyRadiance,
    /// Separate internal bounced RGB and integer support count.
    DiffuseBounceSignal,
    /// Separate internal visible skylight RGB and integer support count.
    DiffuseSkySignal,
    /// Independent bounce/sky support and blocked-candidate counts.
    DiffuseGatherDiagnostic,
    /// Actual omitted/probed/loaded joint diffuse visibility operations; internal only.
    DiffuseVisibilityCounts,
    /// Previous receiver pixel XY and independent lane rejection reasons.
    DiffuseTemporalDiagnostic,
    /// Current-only filtered bounced and sky lanes, never temporal history.
    DiffuseSpatialBounce,
    DiffuseSpatialSky,
    /// Actual current accepted neighbor taps and changed lanes.
    DiffuseSpatialDiagnostic,
    /// Explicit current known-component hemisphere ambient replacement.
    HemisphereAmbientDepth,
    HemisphereAmbientNormal,
    HemisphereAmbientAlbedo,
    HemisphereAmbientPrior,
    HemisphereAmbientVisibility,
    HemisphereAmbientTarget,
    HemisphereAmbientDiagnostic,
    /// Explicit owned current-only horizon-inspired ambient visibility.
    HorizonAoDepth,
    HorizonAoNormal,
    HorizonAoAmbient,
    HorizonAoFactor,
    /// Explicit same-frame background radiance for the owned fog producer.
    FogBackground,
    /// Distinct ordinary opaque/known-sky D32 source (forward depth).
    FogBackDepth,
    /// Authored straight RGB/coverage layer, not inferred transparency.
    FogFrontLayer,
    /// Separate authored front-layer D32 source.
    FogFrontDepth,
    /// Explicit geometry/known-sky, front-present, validity and reserved bits.
    FogSurfaceMask,
    /// Fog metric distance/transmission diagnostics, never exported scene color.
    FogOpticalDiagnostic,
    /// Fog sample count, front coverage and validity diagnostics.
    FogSampleDiagnostic,
    /// Private current half-resolution scatter RGB and transmission.
    FogReducedHalfOptical,
    /// Private exact raw depth key, source class and actual interval count.
    FogReducedHalfKey,
    /// Current-ray distance and reconstructed transmission (or full fallback).
    FogReducedOpticalDiagnostic,
    /// Actual full fallback intervals and explicit reduced-reuse bit.
    FogReducedSampleDiagnostic,
    /// Actual current original fog output, optics and validity for local emission only.
    FogLocalBaselineColor,
    FogLocalBaselineOptical,
    FogLocalBaselineSamples,
    /// Actual clipped local emission interval, segment count and front coverage.
    FogLocalDiagnostic,
    FogDensityBaselineColor,
    FogDensityBaselineOptical,
    FogDensityBaselineSamples,
    FogDensityDiagnostic,
    /// Explicit nonnegative direct component of the same original, W=0.
    ContactDirectComponent,
    /// Owned receiver/caster bits, validity and reserved zero.
    ContactMask,
    /// Internal directional visibility, metric path, validity and reserved zero.
    ContactShadowSignal,
    /// Cold finite angular disk contact visibility, private presentation only.
    ContactDiskSignal,
    /// Actual bounded disk-ray coarse/refined/accepted/attempted counts.
    ContactDiskDiagnostic,
    /// Actual current native material-chart geometry outputs for local relief.
    ContactReliefDepth,
    ContactReliefNormal,
    ContactReliefReceiver,
    ContactReliefTangent,
    ContactReliefCoordinate,
    /// Explicit unshadowed direct component and separate opaque heightfield chart.
    ContactReliefDirect,
    ContactReliefAtlas,
    /// Actual bounded chart cells, confirmed hit and local visibility.
    ContactReliefDiagnostic,
    /// Discrete blocker texel XY, metric depth and validity.
    ContactBlocker,
    /// Actual coarse/refinement counts and blocker witness.
    ContactTraceDiagnostic,
    /// History weight, prior receiver pixel XY and rejection reason.
    ContactTemporalDiagnostic,
    /// Explicit separately authored direct-light contribution for G11.
    WeatherDirect,
    /// Explicit separately authored ambient-light contribution for G11.
    WeatherAmbient,
    /// Explicit separately authored sky-light contribution for G11.
    WeatherSky,
    /// Explicit unscattered current sky boundary radiance, not old sky retagging.
    WeatherBoundarySky,
    /// Explicit unscattered boundary whose current owned sky original and residual are separately attested sunless.
    WeatherSunlessBoundary,
    /// Actual current native old atmosphere reference, never imported/exported/history.
    WeatherSolarDiskReferenceColor,
    WeatherSolarDiskReferenceDiagnostic,
    /// Current upper hemisphere world ray and atmosphere coverage.
    WeatherSkyRay,
    /// Exactly one authorized geometry/sky lane, validity and reserved bits.
    WeatherSurfaceMask,
    /// Explicit same-frame forward D32 depth, not a clear-depth sky guess.
    WeatherDeviceDepth,
    /// Component qualification/change diagnostic, never exported scene color.
    WeatherDiagnostic,
    /// Explicit separately owned native water surface depth and normal.
    WaterSurfaceDepth,
    WaterSurfaceNormal,
    /// Exact owned dry/wettable/water mask and known diffuse component.
    WaterMaterial,
    WaterDiffuseComponent,
    /// Separate qualified opaque background native inputs, not inferred sky.
    WaterBackgroundDepth,
    WaterBackgroundNormal,
    WaterBackgroundColor,
    /// Explicit same-frame world optical detail normal and foam coverage.
    WaterDetailFoam,
    /// Internal actual discrete reflected/transmitted hit and lane diagnostics.
    WaterReflectionHit,
    WaterTransmissionHit,
    WaterDiagnostic,
    /// Current-only internal actual old detail/foam output writer; never history.
    WaterMediumBaselineColor,
    WaterMediumBaselineReflection,
    WaterMediumBaselineTransmission,
    WaterMediumBaselineDiagnostic,
    /// Explicit owned material receiver forward depth, never inferred.
    MaterialDeviceDepth,
    /// Explicit qualified native normal of the same material receiver.
    MaterialWorldNormal,
    /// Explicit class/roughness/metallic/validity, no image-derived class.
    MaterialClassMask,
    MaterialAlbedo,
    MaterialOldDirect,
    MaterialOldAmbient,
    MaterialSkinProfile,
    /// Explicit owned lacquer weight/roughness/reserved/validity, never inferred.
    MaterialClearCoat,
    /// Explicit current integer-region authority for isolated skin diffusion.
    MaterialSkinRegion,
    /// Separate internal target direct/ambient contributions and diagnostic.
    MaterialDirectTarget,
    MaterialAmbientTarget,
    MaterialDiagnostic,
    /// Internal actual unchanged material writer of the current diffusion pair.
    SkinDiffusionBaselineColor,
    SkinDiffusionBaselineDirect,
    SkinDiffusionBaselineAmbient,
    SkinDiffusionBaselineDiagnostic,
    /// Explicit entire base and separated components exclude the keyed local light.
    MaterialSpotlightFreeOriginal,
    MaterialSpotlightFreeDirect,
    MaterialSpotlightFreeAmbient,
    MaterialSpotlightVisibility,
    MaterialSpotlightBaselineColor,
    MaterialSpotlightBaselineDirect,
    MaterialSpotlightBaselineAmbient,
    MaterialSpotlightBaselineDiagnostic,
    /// Explicit separately authored direct sun contribution at current receiver.
    CloudShadowDirect,
    /// Exact actual same-frame forward D32 ground receiver depth.
    CloudShadowDepth,
    /// Exact actual same-frame unit world normal and validity for ground receiver.
    CloudShadowNormal,
    /// Explicit authorized ground mask; never inferred from clear depth.
    CloudShadowReceiverMask,
    /// Actual cloud entry/exit/transmittance/step diagnostic, internal only.
    CloudShadowOptical,
    /// Receiver-qualified/ray-hit/changed/reserved diagnostic, internal only.
    CloudShadowDiagnostic,
    /// Explicit owned unit world ray XYZ and first opaque distance in metres.
    CloudRayDepth,
    /// Internal premultiplied cloud radiance RGB + transmittance.
    CloudScatterT,
    /// Optical centroid, entry, exit and opaque distance in metres.
    CloudGeometry,
    /// Internal fresh march color, never generic scene or export authority.
    CloudMarchColor,
    /// Temporal weight, prior pixel XY and rejection reason.
    CloudTemporalDiagnostic,
    /// Quarter-area current cloud optical depth, segment and actual samples.
    CloudReducedTau,
    /// Full current tau/transmittance/route/actual fallback sample diagnostic.
    CloudReducedDiagnostic,
    /// Actual current literal old-march outputs, internal to the self-shadow pair.
    CloudSelfShadowBaselineColor,
    CloudSelfShadowBaselineScatterT,
    CloudSelfShadowBaselineGeometry,
    /// Distinct current-only self-shadow premultiplied scatter/transmittance, never history.
    CloudSelfShadowScatterT,
    /// Actual current primary/secondary samples and bounded direct optical loss.
    CloudSelfShadowDiagnostic,
    /// Actual current native single-shadow outputs for the separate redistribution pass.
    CloudMultipleScatterSingleColor,
    CloudMultipleScatterSingleScatterT,
    CloudMultipleScatterSingleDiagnostic,
    /// Final current-only scatter/transmittance, never history.
    CloudMultipleScatterScatterT,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shape {
    pub width: u32,
    pub height: u32,
    pub samples: u8,
    pub format: Format,
    pub domain: Domain,
}

impl Shape {
    pub const fn is_histogram(self) -> bool {
        matches!(self.domain, Domain::LuminanceHistogram)
    }
    pub const fn is_exposure_meter(self) -> bool {
        matches!(self.domain, Domain::ExposureMeter)
    }
    pub const fn is_display_lut_atlas(self) -> bool {
        matches!(self.domain, Domain::DisplayLutAtlas)
    }
    pub const fn is_g01_linear_validity(self) -> bool {
        matches!(self.domain, Domain::G01LinearValidity)
    }
    pub const fn is_display_grade_domain(self) -> bool {
        matches!(self.domain, Domain::DisplayLinearRec709)
    }
    pub const fn is_bloom_domain(self) -> bool {
        matches!(
            self.domain,
            Domain::BloomBrightHalf | Domain::BloomHorizontalHalf | Domain::BloomVerticalHalf
        )
    }
    pub const fn is_g01_display_domain(self) -> bool {
        matches!(self.domain, Domain::G01SceneDisplay | Domain::G01HudDisplay)
    }
    pub const fn is_layered_color(self) -> bool {
        matches!(
            self.domain,
            Domain::AmbientAdjustedLinear | Domain::AoDiffuseLinear
        )
    }
    pub const fn is_ao_domain(self) -> bool {
        matches!(
            self.domain,
            Domain::DiffuseAmbient
                | Domain::AmbientOcclusionFactor
                | Domain::AmbientOcclusionSpatialFactor
                | Domain::AoReducedSample
                | Domain::MetricViewPosition
                | Domain::AmbientOcclusionDiagnostic
        )
    }
    pub const fn is_ssr_domain(self) -> bool {
        matches!(
            self.domain,
            Domain::ReflectionMaterial
                | Domain::ReflectionOpticalF0
                | Domain::ReflectionEnvironmentReference
                | Domain::ReflectionSignal
                | Domain::ReflectionSpatialSignal
                | Domain::ReflectionHit
                | Domain::ReflectionDiagnostic
                | Domain::ReflectionTraceCounts
        )
    }
    pub const fn is_gi_domain(self) -> bool {
        matches!(
            self.domain,
            Domain::DirectDiffuseRadiance
                | Domain::DiffuseAlbedo
                | Domain::VisibleSkyRadiance
                | Domain::DiffuseBounceSignal
                | Domain::DiffuseSkySignal
                | Domain::DiffuseGatherDiagnostic
                | Domain::DiffuseVisibilityCounts
                | Domain::DiffuseTemporalDiagnostic
                | Domain::DiffuseSpatialBounce
                | Domain::DiffuseSpatialSky
                | Domain::DiffuseSpatialDiagnostic
        )
    }
    pub const fn is_hemisphere_ambient_domain(self) -> bool {
        matches!(
            self.domain,
            Domain::HemisphereAmbientDepth
                | Domain::HemisphereAmbientNormal
                | Domain::HemisphereAmbientAlbedo
                | Domain::HemisphereAmbientPrior
                | Domain::HemisphereAmbientVisibility
                | Domain::HemisphereAmbientTarget
                | Domain::HemisphereAmbientDiagnostic
        )
    }

    pub const fn is_horizon_ao_domain(self) -> bool {
        matches!(
            self.domain,
            Domain::HorizonAoDepth
                | Domain::HorizonAoNormal
                | Domain::HorizonAoAmbient
                | Domain::HorizonAoFactor
        )
    }
    pub const fn is_fog_domain(self) -> bool {
        matches!(
            self.domain,
            Domain::FogBackground
                | Domain::FogBackDepth
                | Domain::FogFrontLayer
                | Domain::FogFrontDepth
                | Domain::FogSurfaceMask
                | Domain::FogOpticalDiagnostic
                | Domain::FogSampleDiagnostic
                | Domain::FogReducedHalfOptical
                | Domain::FogReducedHalfKey
                | Domain::FogReducedOpticalDiagnostic
                | Domain::FogReducedSampleDiagnostic
                | Domain::FogLocalBaselineColor
                | Domain::FogLocalBaselineOptical
                | Domain::FogLocalBaselineSamples
                | Domain::FogLocalDiagnostic
                | Domain::FogDensityBaselineColor
                | Domain::FogDensityBaselineOptical
                | Domain::FogDensityBaselineSamples
                | Domain::FogDensityDiagnostic
        )
    }
    pub const fn is_contact_domain(self) -> bool {
        matches!(
            self.domain,
            Domain::ContactDirectComponent
                | Domain::ContactMask
                | Domain::ContactShadowSignal
                | Domain::ContactDiskSignal
                | Domain::ContactDiskDiagnostic
                | Domain::ContactReliefDepth
                | Domain::ContactReliefNormal
                | Domain::ContactReliefReceiver
                | Domain::ContactReliefTangent
                | Domain::ContactReliefCoordinate
                | Domain::ContactReliefDirect
                | Domain::ContactReliefAtlas
                | Domain::ContactReliefDiagnostic
                | Domain::ContactBlocker
                | Domain::ContactTraceDiagnostic
                | Domain::ContactTemporalDiagnostic
        )
    }
    pub const fn is_weather_domain(self) -> bool {
        matches!(
            self.domain,
            Domain::WeatherDirect
                | Domain::WeatherAmbient
                | Domain::WeatherSky
                | Domain::WeatherBoundarySky
                | Domain::WeatherSunlessBoundary
                | Domain::WeatherSolarDiskReferenceColor
                | Domain::WeatherSolarDiskReferenceDiagnostic
                | Domain::WeatherSkyRay
                | Domain::WeatherSurfaceMask
                | Domain::WeatherDeviceDepth
                | Domain::WeatherDiagnostic
        )
    }
    pub const fn is_water_domain(self) -> bool {
        matches!(
            self.domain,
            Domain::WaterSurfaceDepth
                | Domain::WaterSurfaceNormal
                | Domain::WaterMaterial
                | Domain::WaterDiffuseComponent
                | Domain::WaterBackgroundDepth
                | Domain::WaterBackgroundNormal
                | Domain::WaterBackgroundColor
                | Domain::WaterDetailFoam
                | Domain::WaterReflectionHit
                | Domain::WaterTransmissionHit
                | Domain::WaterDiagnostic
                | Domain::WaterMediumBaselineColor
                | Domain::WaterMediumBaselineReflection
                | Domain::WaterMediumBaselineTransmission
                | Domain::WaterMediumBaselineDiagnostic
        )
    }
    pub const fn is_material_domain(self) -> bool {
        matches!(
            self.domain,
            Domain::MaterialDeviceDepth
                | Domain::MaterialWorldNormal
                | Domain::MaterialClassMask
                | Domain::MaterialAlbedo
                | Domain::MaterialOldDirect
                | Domain::MaterialOldAmbient
                | Domain::MaterialSkinProfile
                | Domain::MaterialClearCoat
                | Domain::MaterialSkinRegion
                | Domain::MaterialDirectTarget
                | Domain::MaterialAmbientTarget
                | Domain::MaterialDiagnostic
                | Domain::SkinDiffusionBaselineColor
                | Domain::SkinDiffusionBaselineDirect
                | Domain::SkinDiffusionBaselineAmbient
                | Domain::SkinDiffusionBaselineDiagnostic
                | Domain::MaterialSpotlightFreeOriginal
                | Domain::MaterialSpotlightFreeDirect
                | Domain::MaterialSpotlightFreeAmbient
                | Domain::MaterialSpotlightVisibility
                | Domain::MaterialSpotlightBaselineColor
                | Domain::MaterialSpotlightBaselineDirect
                | Domain::MaterialSpotlightBaselineAmbient
                | Domain::MaterialSpotlightBaselineDiagnostic
        )
    }
    pub const fn is_cloud_shadow_domain(self) -> bool {
        matches!(
            self.domain,
            Domain::CloudShadowDirect
                | Domain::CloudShadowDepth
                | Domain::CloudShadowNormal
                | Domain::CloudShadowReceiverMask
                | Domain::CloudShadowOptical
                | Domain::CloudShadowDiagnostic
        )
    }
    pub const fn is_cloud_temporal_domain(self) -> bool {
        matches!(
            self.domain,
            Domain::CloudRayDepth
                | Domain::CloudScatterT
                | Domain::CloudGeometry
                | Domain::CloudMarchColor
                | Domain::CloudTemporalDiagnostic
                | Domain::CloudReducedTau
                | Domain::CloudReducedDiagnostic
                | Domain::CloudSelfShadowBaselineColor
                | Domain::CloudSelfShadowBaselineScatterT
                | Domain::CloudSelfShadowBaselineGeometry
                | Domain::CloudSelfShadowScatterT
                | Domain::CloudSelfShadowDiagnostic
                | Domain::CloudMultipleScatterSingleColor
                | Domain::CloudMultipleScatterSingleScatterT
                | Domain::CloudMultipleScatterSingleDiagnostic
                | Domain::CloudMultipleScatterScatterT
        )
    }
    pub const fn is_depth_hierarchy(self) -> bool {
        matches!(self.domain, Domain::MetricDepthRange)
    }
    fn valid(self) -> bool {
        if self.is_display_lut_atlas() {
            return self.samples == 1
                && self.format == Format::Rgba32Float
                && (2..=33).contains(&self.height)
                && self.width == self.height * self.height;
        }
        if self.is_g01_linear_validity() {
            return self.samples == 1
                && self.format == Format::R32Uint
                && (1..=4096).contains(&self.width)
                && (1..=4096).contains(&self.height)
                && self
                    .width
                    .checked_mul(self.height)
                    .is_some_and(|n| n <= 262144);
        }
        if self.is_display_grade_domain() {
            return self.samples == 1
                && self.format == Format::Rgba32Float
                && (1..=4096).contains(&self.width)
                && (1..=4096).contains(&self.height)
                && self
                    .width
                    .checked_mul(self.height)
                    .is_some_and(|n| n <= 262144);
        }
        if self.is_depth_hierarchy() {
            return self.samples == 1
                && self.format == Format::Rgba32Float
                && (1..=depth_hierarchy::MAX_DEPTH_AXIS / 2).contains(&self.width)
                && (1..=depth_hierarchy::MAX_DEPTH_AXIS / 2).contains(&self.height);
        }
        if self.is_bloom_domain() {
            return self.samples == 1
                && self.format == Format::Rgba32Float
                && (1..=2048).contains(&self.width)
                && (1..=2048).contains(&self.height)
                && self
                    .width
                    .checked_mul(self.height)
                    .is_some_and(|n| n <= 67585);
        }
        if self.is_g01_display_domain() {
            return self.samples == 1
                && self.format == Format::Rgba8Unorm
                && (1..=4096).contains(&self.width)
                && (1..=4096).contains(&self.height);
        }
        // Closed native G08 ground-to-sun component authority.
        if self.is_cloud_shadow_domain() {
            let expected = if self.domain == Domain::CloudShadowDepth {
                Format::R32DepthFamily
            } else {
                Format::Rgba32Float
            };
            return self.samples == 1
                && self.format == expected
                && (1..=4096).contains(&self.width)
                && (1..=4096).contains(&self.height)
                && self
                    .width
                    .checked_mul(self.height)
                    .is_some_and(|n| n <= 262144);
        }
        // Closed native G11 component authority and separate real depth.
        if self.is_weather_domain() {
            let expected = if self.domain == Domain::WeatherDeviceDepth {
                Format::R32DepthFamily
            } else {
                Format::Rgba32Float
            };
            return self.samples == 1
                && self.format == expected
                && (1..=4096).contains(&self.width)
                && (1..=4096).contains(&self.height)
                && self
                    .width
                    .checked_mul(self.height)
                    .is_some_and(|n| n <= 262144);
        }
        // Closed native G07 source/diagnostic vocabulary, distinct back/front depth.
        if self.is_fog_domain() {
            let expected = if matches!(self.domain, Domain::FogBackDepth | Domain::FogFrontDepth) {
                Format::R32DepthFamily
            } else {
                Format::Rgba32Float
            };
            return self.samples == 1
                && self.format == expected
                && (1..=4096).contains(&self.width)
                && (1..=4096).contains(&self.height)
                && self
                    .width
                    .checked_mul(self.height)
                    .is_some_and(|n| n <= 262144);
        }
        if self.is_water_domain() {
            let format = if matches!(
                self.domain,
                Domain::WaterSurfaceDepth | Domain::WaterBackgroundDepth
            ) {
                Format::R32DepthFamily
            } else {
                Format::Rgba32Float
            };
            return self.samples == 1
                && self.format == format
                && (1..=4096).contains(&self.width)
                && (1..=4096).contains(&self.height)
                && self
                    .width
                    .checked_mul(self.height)
                    .is_some_and(|p| p <= 262144);
        }
        if self.is_material_domain() {
            return self.samples == 1
                && self.format
                    == if self.domain == Domain::MaterialDeviceDepth {
                        Format::R32DepthFamily
                    } else {
                        Format::Rgba32Float
                    }
                && (1..=4096).contains(&self.width)
                && (1..=4096).contains(&self.height)
                && self
                    .width
                    .checked_mul(self.height)
                    .is_some_and(|n| n <= 262144);
        }
        if self.is_hemisphere_ambient_domain() {
            let format = if self.domain == Domain::HemisphereAmbientDepth {
                Format::R32DepthFamily
            } else {
                Format::Rgba32Float
            };
            return self.samples == 1
                && self.format == format
                && (1..=4096).contains(&self.width)
                && (1..=4096).contains(&self.height)
                && self
                    .width
                    .checked_mul(self.height)
                    .is_some_and(|n| n <= 262144);
        }
        if self.domain == Domain::ContactReliefDepth {
            return self.samples == 1
                && self.format == Format::R32DepthFamily
                && (1..=4096).contains(&self.width)
                && (1..=4096).contains(&self.height)
                && self
                    .width
                    .checked_mul(self.height)
                    .is_some_and(|n| n <= 262144);
        }
        if self.domain == Domain::ContactReliefAtlas {
            return self.samples == 1
                && self.format == Format::Rgba32Float
                && (2..=256).contains(&self.width)
                && (2..=256).contains(&self.height);
        }
        if self.is_horizon_ao_domain() {
            let format = if self.domain == Domain::HorizonAoDepth {
                Format::R32DepthFamily
            } else {
                Format::Rgba32Float
            };
            return self.samples == 1
                && self.format == format
                && (1..=4096).contains(&self.width)
                && (1..=4096).contains(&self.height)
                && self
                    .width
                    .checked_mul(self.height)
                    .is_some_and(|n| n <= 262144);
        }
        if self.is_layered_color()
            || self.is_ao_domain()
            || self.is_ssr_domain()
            || self.is_gi_domain()
            || self.is_contact_domain()
            || self.is_cloud_temporal_domain()
        {
            return self.samples == 1
                && self.format == Format::Rgba32Float
                && (1..=4096).contains(&self.width)
                && (1..=4096).contains(&self.height)
                && self
                    .width
                    .checked_mul(self.height)
                    .is_some_and(|n| n <= 262144);
        }
        if self.is_histogram() {
            return self.width == 256
                && self.height == 1
                && self.samples == 1
                && matches!(self.format, Format::R32Uint);
        }
        if self.is_exposure_meter() {
            return self.width == 1
                && self.height == 1
                && self.samples == 1
                && matches!(self.format, Format::Rgba32Float);
        }
        (1..=16384).contains(&self.width)
            && (1..=16384).contains(&self.height)
            && matches!(self.samples, 1 | 2 | 4 | 8)
            && matches!(
                (self.format, self.domain),
                (
                    Format::Rgba16Float | Format::Rgba32Float,
                    Domain::SceneLinearRec709
                        | Domain::WorldNormalAndValid
                        | Domain::UvMotionStatus
                ) | (Format::Rgba8Unorm, Domain::DisplayEncodedSrgb)
                    | (
                        Format::R32DepthFamily,
                        Domain::DeviceDepthLess | Domain::DeviceDepthReversed
                    )
                    | (Format::R32Uint, Domain::VisibleWaterMask)
            )
    }
}

/// External aliases refer to the whole resource, conservatively including all view
/// subresources. Use one logical id for shared reads. Previous frame history is a
/// distinct read-only import, never an in-place read/write of the same texture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Storage {
    Input { backing: u64 },
    PreviousHistory { backing: u64 },
    ExternalOutput { backing: u64 },
    Transient,
    Retained,
    NextHistory,
}
impl Storage {
    fn backing(self) -> Option<u64> {
        match self {
            Self::Input { backing }
            | Self::PreviousHistory { backing }
            | Self::ExternalOutput { backing } => Some(backing),
            _ => None,
        }
    }
    fn initially_readable(self) -> bool {
        matches!(self, Self::Input { .. } | Self::PreviousHistory { .. })
    }
    fn keep_after(self) -> bool {
        matches!(
            self,
            Self::ExternalOutput { .. } | Self::Retained | Self::NextHistory
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Resource {
    pub id: ResourceId,
    pub shape: Shape,
    pub storage: Storage,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Port {
    pub id: ResourceId,
    pub expected: Shape,
}

/// Opaque host-supplied quality variant index, unrelated to performance claims.
/// A graph can include alternate producers whose masks do not overlap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Variant(u8);
impl Variant {
    pub const fn new(n: u8) -> Option<Self> {
        if n < 32 { Some(Self(n)) } else { None }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Variants(u32);
impl Variants {
    pub const ALL: Self = Self(u32::MAX);
    pub const fn only(v: Variant) -> Self {
        Self(1 << v.0)
    }
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    fn includes(self, v: Variant) -> bool {
        self.0 & (1 << v.0) != 0
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Pass<'a> {
    pub id: PassId,
    pub name: &'a str,
    pub reads: &'a [Port],
    pub writes: &'a [Port],
    pub after: &'a [PassId],
    pub variants: Variants,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Lifetime {
    pub resource: ResourceId,
    /// Inclusive pass indices. order.len() is the post-graph export boundary.
    pub first: usize,
    pub last: usize,
    /// Logical reuse hint only. None for imports, external or retained/history targets.
    pub transient_slot: Option<u16>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Compiled {
    pub order: Vec<PassId>,
    pub lifetimes: Vec<Lifetime>,
    pub transient_slot_count: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PlanError {
    Limit,
    DuplicateResource(ResourceId),
    InvalidShape(ResourceId),
    InternalOnly(ResourceId),
    InvalidBacking(ResourceId),
    AmbiguousBacking(ResourceId, ResourceId),
    DuplicatePass(PassId),
    InvalidPass(PassId),
    UnknownResource {
        pass: Option<PassId>,
        resource: ResourceId,
    },
    ShapeMismatch(PassId, ResourceId),
    DuplicatePort(PassId, ResourceId),
    ReadWriteAlias(PassId, ResourceId),
    ReadOnlyImport(PassId, ResourceId),
    MultipleWriters(ResourceId, PassId, PassId),
    Uninitialized {
        pass: Option<PassId>,
        resource: ResourceId,
    },
    UnknownDependency(PassId, PassId),
    InactiveDependency(PassId, PassId),
    DuplicateDependency(PassId, PassId),
    DuplicateExport(ResourceId),
    Cycle,
}

/// Deterministic topological order (ascending id breaks ties). Each selected local
/// resource has at most one writer. Subresource aliasing, implicit conversions,
/// auto-resolve and native alias identification are expressly outside this compiler.
pub fn compile(
    resources: &[Resource],
    passes: &[Pass<'_>],
    exports: &[ResourceId],
    variant: Variant,
) -> Result<Compiled, PlanError> {
    if resources.len() > MAX_RESOURCES || passes.len() > MAX_PASSES || exports.len() > MAX_RESOURCES
    {
        return Err(PlanError::Limit);
    }
    let mut res = BTreeMap::new();
    let mut backings = BTreeMap::new();
    for r in resources {
        if res.insert(r.id, r).is_some() {
            return Err(PlanError::DuplicateResource(r.id));
        }
        if !r.shape.valid() {
            return Err(PlanError::InvalidShape(r.id));
        }
        // Histogram is a dedicated per-frame overwritten arena resource, not
        // a transient texture slot, external loan, or previous/next history.
        if r.shape.is_depth_hierarchy()
            && !matches!(r.storage, Storage::Retained | Storage::Transient)
        {
            return Err(PlanError::InternalOnly(r.id));
        }
        if r.shape.is_histogram() && r.storage != Storage::Retained {
            return Err(PlanError::InternalOnly(r.id));
        }
        // Exposure meter authority is a paired explicit history role only;
        // neither an arbitrary external float4 nor a scratch texture may be
        // relabeled as the previous resolved native meter.
        if r.shape.is_exposure_meter()
            && !matches!(
                r.storage,
                Storage::PreviousHistory { .. } | Storage::NextHistory
            )
        {
            return Err(PlanError::InternalOnly(r.id));
        }
        if r.shape.is_display_lut_atlas() && !matches!(r.storage, Storage::Input { .. }) {
            return Err(PlanError::InternalOnly(r.id));
        }
        if r.shape.is_g01_linear_validity()
            && !matches!(r.storage, Storage::Transient | Storage::Retained)
        {
            return Err(PlanError::InternalOnly(r.id));
        }
        // A declared display-linear source is explicit current input; a grade
        // result is private current storage/export, never fabricated history.
        if r.shape.is_display_grade_domain()
            && !matches!(
                r.storage,
                Storage::Input { .. } | Storage::Transient | Storage::Retained
            )
        {
            return Err(PlanError::InternalOnly(r.id));
        }
        if r.shape.is_bloom_domain() && !matches!(r.storage, Storage::Transient | Storage::Retained)
        {
            return Err(PlanError::InternalOnly(r.id));
        }
        if r.shape.is_g01_display_domain() {
            let allowed = match r.shape.domain {
                Domain::G01SceneDisplay => {
                    matches!(r.storage, Storage::Transient | Storage::Retained)
                }
                Domain::G01HudDisplay => matches!(r.storage, Storage::Input { .. }),
                _ => false,
            };
            if !allowed {
                return Err(PlanError::InternalOnly(r.id));
            }
        }
        if r.shape.is_layered_color()
            && !matches!(r.storage, Storage::Transient | Storage::Retained)
        {
            return Err(PlanError::InternalOnly(r.id));
        }
        if r.shape.is_ao_domain() {
            let allowed = match r.shape.domain {
                Domain::DiffuseAmbient => matches!(r.storage, Storage::Input { .. }),
                Domain::AmbientOcclusionFactor => matches!(
                    r.storage,
                    Storage::Transient
                        | Storage::Retained
                        | Storage::PreviousHistory { .. }
                        | Storage::NextHistory
                ),
                Domain::MetricViewPosition
                | Domain::AmbientOcclusionDiagnostic
                | Domain::AmbientOcclusionSpatialFactor
                | Domain::AoReducedSample => {
                    matches!(r.storage, Storage::Transient | Storage::Retained)
                }
                _ => false,
            };
            if !allowed {
                return Err(PlanError::InternalOnly(r.id));
            }
        }
        if r.shape.is_ssr_domain() {
            let allowed = match r.shape.domain {
                Domain::ReflectionOpticalF0 => matches!(r.storage, Storage::Input { .. }),
                Domain::ReflectionMaterial | Domain::ReflectionHit => matches!(
                    r.storage,
                    Storage::PreviousHistory { .. } | Storage::NextHistory
                ),
                Domain::ReflectionSignal => matches!(
                    r.storage,
                    Storage::Transient
                        | Storage::Retained
                        | Storage::PreviousHistory { .. }
                        | Storage::NextHistory
                ),
                Domain::ReflectionDiagnostic
                | Domain::ReflectionSpatialSignal
                | Domain::ReflectionEnvironmentReference
                | Domain::ReflectionTraceCounts => {
                    matches!(r.storage, Storage::Transient | Storage::Retained)
                }
                _ => false,
            };
            if !allowed {
                return Err(PlanError::InternalOnly(r.id));
            }
        }
        if r.shape.is_gi_domain() {
            let allowed = match r.shape.domain {
                Domain::DirectDiffuseRadiance | Domain::VisibleSkyRadiance => {
                    matches!(r.storage, Storage::Input { .. })
                }
                Domain::DiffuseAlbedo => matches!(
                    r.storage,
                    Storage::PreviousHistory { .. } | Storage::NextHistory
                ),
                Domain::DiffuseBounceSignal | Domain::DiffuseSkySignal => matches!(
                    r.storage,
                    Storage::Transient
                        | Storage::Retained
                        | Storage::PreviousHistory { .. }
                        | Storage::NextHistory
                ),
                Domain::DiffuseGatherDiagnostic
                | Domain::DiffuseTemporalDiagnostic
                | Domain::DiffuseVisibilityCounts
                | Domain::DiffuseSpatialBounce
                | Domain::DiffuseSpatialSky
                | Domain::DiffuseSpatialDiagnostic => {
                    matches!(r.storage, Storage::Transient | Storage::Retained)
                }
                _ => false,
            };
            if !allowed {
                return Err(PlanError::InternalOnly(r.id));
            }
        }
        if r.shape.is_hemisphere_ambient_domain() {
            let allowed = match r.shape.domain {
                Domain::HemisphereAmbientDepth
                | Domain::HemisphereAmbientNormal
                | Domain::HemisphereAmbientAlbedo
                | Domain::HemisphereAmbientPrior
                | Domain::HemisphereAmbientVisibility => matches!(r.storage, Storage::Input { .. }),
                Domain::HemisphereAmbientTarget | Domain::HemisphereAmbientDiagnostic => {
                    matches!(r.storage, Storage::Transient | Storage::Retained)
                }
                _ => false,
            };
            if !allowed {
                return Err(PlanError::InternalOnly(r.id));
            }
        }

        if r.shape.is_horizon_ao_domain() {
            let allowed = match r.shape.domain {
                Domain::HorizonAoDepth | Domain::HorizonAoNormal | Domain::HorizonAoAmbient => {
                    matches!(r.storage, Storage::Input { .. })
                }
                Domain::HorizonAoFactor => {
                    matches!(r.storage, Storage::Transient | Storage::Retained)
                }
                _ => false,
            };
            if !allowed {
                return Err(PlanError::InternalOnly(r.id));
            }
        }
        // G07 semantic inputs must be explicit current owned producer loans;
        // diagnostic outputs are internal scratch/retained only, not history/imports.
        if r.shape.is_fog_domain() {
            let allowed = match r.shape.domain {
                Domain::FogBackground
                | Domain::FogBackDepth
                | Domain::FogFrontLayer
                | Domain::FogFrontDepth
                | Domain::FogSurfaceMask => matches!(r.storage, Storage::Input { .. }),
                Domain::FogOpticalDiagnostic
                | Domain::FogSampleDiagnostic
                | Domain::FogReducedHalfOptical
                | Domain::FogReducedHalfKey
                | Domain::FogReducedOpticalDiagnostic
                | Domain::FogReducedSampleDiagnostic
                | Domain::FogLocalBaselineColor
                | Domain::FogLocalBaselineOptical
                | Domain::FogLocalBaselineSamples
                | Domain::FogLocalDiagnostic
                | Domain::FogDensityBaselineColor
                | Domain::FogDensityBaselineOptical
                | Domain::FogDensityBaselineSamples
                | Domain::FogDensityDiagnostic => {
                    matches!(r.storage, Storage::Transient | Storage::Retained)
                }
                _ => false,
            };
            if !allowed {
                return Err(PlanError::InternalOnly(r.id));
            }
        }
        if r.shape.is_contact_domain() {
            let allowed = match r.shape.domain {
                Domain::ContactDirectComponent
                | Domain::ContactReliefDirect
                | Domain::ContactReliefAtlas => matches!(r.storage, Storage::Input { .. }),
                Domain::ContactMask | Domain::ContactBlocker => matches!(
                    r.storage,
                    Storage::PreviousHistory { .. } | Storage::NextHistory
                ),
                Domain::ContactShadowSignal => matches!(
                    r.storage,
                    Storage::Transient
                        | Storage::Retained
                        | Storage::PreviousHistory { .. }
                        | Storage::NextHistory
                ),
                Domain::ContactTraceDiagnostic
                | Domain::ContactTemporalDiagnostic
                | Domain::ContactDiskSignal
                | Domain::ContactDiskDiagnostic
                | Domain::ContactReliefDepth
                | Domain::ContactReliefNormal
                | Domain::ContactReliefReceiver
                | Domain::ContactReliefTangent
                | Domain::ContactReliefCoordinate
                | Domain::ContactReliefDiagnostic => {
                    matches!(r.storage, Storage::Transient | Storage::Retained)
                }
                _ => false,
            };
            if !allowed {
                return Err(PlanError::InternalOnly(r.id));
            }
        }
        // G11 explicit current source only, internal diagnostics only.
        if r.shape.is_weather_domain() {
            let allowed = match r.shape.domain {
                Domain::WeatherDirect
                | Domain::WeatherAmbient
                | Domain::WeatherSky
                | Domain::WeatherBoundarySky
                | Domain::WeatherSunlessBoundary
                | Domain::WeatherSkyRay
                | Domain::WeatherSurfaceMask
                | Domain::WeatherDeviceDepth => matches!(r.storage, Storage::Input { .. }),
                Domain::WeatherDiagnostic
                | Domain::WeatherSolarDiskReferenceColor
                | Domain::WeatherSolarDiskReferenceDiagnostic => {
                    matches!(r.storage, Storage::Transient | Storage::Retained)
                }
                _ => false,
            };
            if !allowed {
                return Err(PlanError::InternalOnly(r.id));
            }
        }
        if r.shape.is_water_domain() {
            let allowed = match r.shape.domain {
                Domain::WaterSurfaceDepth
                | Domain::WaterSurfaceNormal
                | Domain::WaterMaterial
                | Domain::WaterDiffuseComponent
                | Domain::WaterBackgroundDepth
                | Domain::WaterBackgroundNormal
                | Domain::WaterBackgroundColor
                | Domain::WaterDetailFoam => matches!(r.storage, Storage::Input { .. }),
                Domain::WaterReflectionHit
                | Domain::WaterTransmissionHit
                | Domain::WaterDiagnostic => {
                    matches!(r.storage, Storage::Transient | Storage::Retained)
                }
                Domain::WaterMediumBaselineColor
                | Domain::WaterMediumBaselineReflection
                | Domain::WaterMediumBaselineTransmission
                | Domain::WaterMediumBaselineDiagnostic => matches!(r.storage, Storage::Transient),
                _ => false,
            };
            if !allowed {
                return Err(PlanError::InternalOnly(r.id));
            }
        }
        if r.shape.is_material_domain() {
            let allowed = match r.shape.domain {
                Domain::MaterialDeviceDepth
                | Domain::MaterialWorldNormal
                | Domain::MaterialClassMask
                | Domain::MaterialAlbedo
                | Domain::MaterialOldDirect
                | Domain::MaterialOldAmbient
                | Domain::MaterialSkinProfile
                | Domain::MaterialClearCoat
                | Domain::MaterialSkinRegion
                | Domain::MaterialSpotlightFreeOriginal
                | Domain::MaterialSpotlightFreeDirect
                | Domain::MaterialSpotlightFreeAmbient
                | Domain::MaterialSpotlightVisibility => matches!(r.storage, Storage::Input { .. }),
                Domain::MaterialDirectTarget
                | Domain::MaterialAmbientTarget
                | Domain::MaterialDiagnostic => {
                    matches!(r.storage, Storage::Transient | Storage::Retained)
                }
                Domain::SkinDiffusionBaselineColor
                | Domain::SkinDiffusionBaselineDirect
                | Domain::SkinDiffusionBaselineAmbient
                | Domain::SkinDiffusionBaselineDiagnostic
                | Domain::MaterialSpotlightBaselineColor
                | Domain::MaterialSpotlightBaselineDirect
                | Domain::MaterialSpotlightBaselineAmbient
                | Domain::MaterialSpotlightBaselineDiagnostic => {
                    matches!(r.storage, Storage::Transient)
                }
                _ => false,
            };
            if !allowed {
                return Err(PlanError::InternalOnly(r.id));
            }
        }
        // G08 source authority is current explicit input, no history/export.
        if r.shape.is_cloud_shadow_domain() {
            let allowed = match r.shape.domain {
                Domain::CloudShadowDirect
                | Domain::CloudShadowDepth
                | Domain::CloudShadowNormal
                | Domain::CloudShadowReceiverMask => matches!(r.storage, Storage::Input { .. }),
                Domain::CloudShadowOptical | Domain::CloudShadowDiagnostic => {
                    matches!(r.storage, Storage::Transient | Storage::Retained)
                }
                _ => false,
            };
            if !allowed {
                return Err(PlanError::InternalOnly(r.id));
            }
        }
        if r.shape.is_cloud_temporal_domain() {
            let allowed = match r.shape.domain {
                Domain::CloudRayDepth => matches!(r.storage, Storage::Input { .. }),
                Domain::CloudScatterT => matches!(
                    r.storage,
                    Storage::Transient
                        | Storage::Retained
                        | Storage::PreviousHistory { .. }
                        | Storage::NextHistory
                ),
                Domain::CloudGeometry => matches!(
                    r.storage,
                    Storage::PreviousHistory { .. } | Storage::NextHistory
                ),
                Domain::CloudMarchColor
                | Domain::CloudTemporalDiagnostic
                | Domain::CloudReducedTau
                | Domain::CloudReducedDiagnostic
                | Domain::CloudSelfShadowBaselineColor
                | Domain::CloudSelfShadowBaselineScatterT
                | Domain::CloudSelfShadowBaselineGeometry
                | Domain::CloudSelfShadowScatterT
                | Domain::CloudSelfShadowDiagnostic
                | Domain::CloudMultipleScatterSingleColor
                | Domain::CloudMultipleScatterSingleScatterT
                | Domain::CloudMultipleScatterSingleDiagnostic
                | Domain::CloudMultipleScatterScatterT => {
                    matches!(r.storage, Storage::Transient | Storage::Retained)
                }
                _ => false,
            };
            if !allowed {
                return Err(PlanError::InternalOnly(r.id));
            }
        }
        if let Some(b) = r.storage.backing() {
            if b == 0 {
                return Err(PlanError::InvalidBacking(r.id));
            }
            if let Some(old) = backings.insert(b, r.id) {
                return Err(PlanError::AmbiguousBacking(old, r.id));
            }
        }
    }
    let mut all = BTreeMap::new();
    for p in passes {
        if all.insert(p.id, p).is_some() {
            return Err(PlanError::DuplicatePass(p.id));
        }
        if p.name.len() > 64
            || p.name.trim().is_empty()
            || p.name.chars().any(char::is_control)
            || (p.reads.is_empty() && p.writes.is_empty())
        {
            return Err(PlanError::InvalidPass(p.id));
        }
        if p.reads.len() > MAX_PORTS_PER_PASS
            || p.writes.len() > MAX_PORTS_PER_PASS
            || p.reads.len() + p.writes.len() > MAX_PORTS_PER_PASS
            || p.after.len() > MAX_AFTER
        {
            return Err(PlanError::Limit);
        }
    }
    let mut output_set = BTreeSet::new();
    for &id in exports {
        if !res.contains_key(&id) {
            return Err(PlanError::UnknownResource {
                pass: None,
                resource: id,
            });
        }
        if res[&id].shape.is_histogram()
            || res[&id].shape.is_display_lut_atlas()
            || res[&id].shape.is_bloom_domain()
            || res[&id].shape.domain == Domain::G01HudDisplay
            || res[&id].shape.is_depth_hierarchy()
            || res[&id].shape.is_layered_color()
            || res[&id].shape.is_ao_domain()
            || res[&id].shape.is_ssr_domain()
            || res[&id].shape.is_gi_domain()
            || res[&id].shape.is_hemisphere_ambient_domain()
            || res[&id].shape.is_horizon_ao_domain()
            || res[&id].shape.is_fog_domain()
            || res[&id].shape.is_contact_domain()
            || res[&id].shape.is_weather_domain()
            || res[&id].shape.is_water_domain()
            || res[&id].shape.is_material_domain()
            || res[&id].shape.is_cloud_shadow_domain()
            || res[&id].shape.is_cloud_temporal_domain()
        {
            return Err(PlanError::InternalOnly(id));
        }
        if !output_set.insert(id) {
            return Err(PlanError::DuplicateExport(id));
        }
    }
    let mut selected = BTreeMap::new();
    let mut producer = BTreeMap::new();
    for (&id, p) in &all {
        let active = p.variants.includes(variant);
        if active {
            selected.insert(id, *p);
        }
        let mut read = BTreeSet::new();
        let mut written = BTreeSet::new();
        for (port, is_write) in p
            .reads
            .iter()
            .map(|u| (u, false))
            .chain(p.writes.iter().map(|u| (u, true)))
        {
            let r = res.get(&port.id).ok_or(PlanError::UnknownResource {
                pass: Some(id),
                resource: port.id,
            })?;
            if r.shape != port.expected {
                return Err(PlanError::ShapeMismatch(id, port.id));
            }
            if is_write {
                if read.contains(&port.id) {
                    return Err(PlanError::ReadWriteAlias(id, port.id));
                }
                if !written.insert(port.id) {
                    return Err(PlanError::DuplicatePort(id, port.id));
                }
                if r.storage.initially_readable() {
                    return Err(PlanError::ReadOnlyImport(id, port.id));
                }
                if active && let Some(old) = producer.insert(port.id, id) {
                    return Err(PlanError::MultipleWriters(port.id, old, id));
                }
            } else if !read.insert(port.id) {
                return Err(PlanError::DuplicatePort(id, port.id));
            }
        }
        let mut seen = BTreeSet::new();
        for &prior in p.after {
            let dep = all
                .get(&prior)
                .ok_or(PlanError::UnknownDependency(id, prior))?;
            if !seen.insert(prior) {
                return Err(PlanError::DuplicateDependency(id, prior));
            }
            if active && !dep.variants.includes(variant) {
                return Err(PlanError::InactiveDependency(id, prior));
            }
        }
    }
    for &id in exports {
        if !res[&id].storage.initially_readable() && !producer.contains_key(&id) {
            return Err(PlanError::Uninitialized {
                pass: None,
                resource: id,
            });
        }
    }

    let mut next: BTreeMap<PassId, BTreeSet<PassId>> = selected
        .keys()
        .copied()
        .map(|k| (k, BTreeSet::new()))
        .collect();
    let mut indegree: BTreeMap<PassId, usize> = selected.keys().copied().map(|k| (k, 0)).collect();
    for (&id, p) in &selected {
        let mut add_edge = |before| {
            if next.get_mut(&before).expect("validated pass").insert(id) {
                *indegree.get_mut(&id).expect("selected pass") += 1;
            }
        };
        for &dep in p.after {
            add_edge(dep);
        }
        for u in p.reads {
            if !res[&u.id].storage.initially_readable() {
                let from = producer.get(&u.id).ok_or(PlanError::Uninitialized {
                    pass: Some(id),
                    resource: u.id,
                })?;
                add_edge(*from);
            }
        }
    }
    let mut ready: BTreeSet<_> = indegree
        .iter()
        .filter(|(_, n)| **n == 0)
        .map(|(&id, _)| id)
        .collect();
    let mut order = Vec::with_capacity(selected.len());
    while let Some(id) = ready.pop_first() {
        order.push(id);
        for dep in &next[&id] {
            let n = indegree.get_mut(dep).expect("known pass");
            *n -= 1;
            if *n == 0 {
                ready.insert(*dep);
            }
        }
    }
    if order.len() != selected.len() {
        return Err(PlanError::Cycle);
    }

    // Inclusive intervals: a new output cannot reuse an input's slot in the same pass.
    let mut spans: BTreeMap<ResourceId, (usize, usize)> = BTreeMap::new();
    for (i, p) in order.iter().enumerate() {
        let pass = selected[p];
        for port in pass.reads.iter().chain(pass.writes) {
            spans
                .entry(port.id)
                .and_modify(|r| r.1 = i)
                .or_insert((i, i));
        }
    }
    let end = order.len();
    for &id in exports {
        spans
            .entry(id)
            .and_modify(|r| r.1 = end)
            .or_insert((0, end));
    }
    let mut sorted: Vec<_> = spans
        .into_iter()
        .map(|(id, (first, last))| {
            (
                first,
                id,
                if res[&id].storage.keep_after() {
                    end
                } else {
                    last
                },
            )
        })
        .collect();
    sorted.sort_unstable();
    let mut slots: Vec<(Shape, usize)> = Vec::new();
    let mut lifetimes = Vec::with_capacity(sorted.len());
    for (first, id, last) in sorted {
        let r = res[&id];
        let transient_slot = if r.storage == Storage::Transient {
            let at = slots
                .iter()
                .position(|(shape, previous_last)| *shape == r.shape && *previous_last < first);
            let slot = if let Some(i) = at {
                slots[i].1 = last;
                i
            } else {
                slots.push((r.shape, last));
                slots.len() - 1
            };
            Some(slot as u16)
        } else {
            None
        };
        lifetimes.push(Lifetime {
            resource: id,
            first,
            last,
            transient_slot,
        });
    }
    Ok(Compiled {
        order,
        lifetimes,
        transient_slot_count: slots.len(),
    })
}
