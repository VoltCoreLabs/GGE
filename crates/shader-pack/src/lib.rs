//! Offline bundle integrity checks for GGE's original D3D11 reference pass.
//! This is not code signing, driver validation, or a parser for arbitrary HLSL.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

pub mod ao;
pub mod bloom;
pub mod cloud;
pub mod cloud_shadow;
pub mod color_grade;
pub mod color_lut;
pub mod contact;
pub mod contact_disk;
pub mod contact_relief;
mod contract;
pub mod diffuse;
pub mod dof;
mod dxbc;
pub mod exposure;
pub mod fog;
pub mod hemisphere_ambient;
pub mod lens_optics;
pub mod material;
pub mod preview;
pub mod sharpen;
pub mod spatial_aa;
pub mod ssr;
pub mod water;
pub mod weather_light;

pub const MAX_SHADER_BYTES: usize = 1024 * 1024;
const MAX_MANIFEST_BYTES: usize = 16 * 1024;
const MANIFEST_SCHEMA: u32 = 2;
const ABI: &str = "gge.d3d11.copy.v1";

#[derive(Clone, Copy)]
pub struct ShaderSpec {
    pub id: &'static str,
    pub source: &'static str,
    pub entry: &'static str,
    pub profile: &'static str,
    pub file: &'static str,
    version: u32,
}

/// Separate current supported joint diffuse spatial development program.
pub fn verify_diffuse_spatial_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [spatial] = read_fixed(dir, Layout::DiffuseSpatialOwnedLab)?;
    Ok(spatial)
}

/// Distinct current analytical hemisphere ambient replacement development program.
pub fn verify_hemisphere_ambient_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [ambient] = read_fixed(dir, Layout::HemisphereAmbientOwnedLab)?;
    Ok(ambient)
}

pub const SHADERS: [ShaderSpec; 2] = [
    ShaderSpec {
        id: "fullscreen_vs",
        source: "fullscreen_vs.hlsl",
        entry: "VSMain",
        profile: "vs_5_0",
        file: "fullscreen_vs.dxbc",
        version: 0x0001_0050,
    },
    ShaderSpec {
        id: "copy_ps",
        source: "copy_ps.hlsl",
        entry: "PSMain",
        profile: "ps_5_0",
        file: "copy_ps.dxbc",
        version: 0x0000_0050,
    },
];

const AO_SHADERS: [ShaderSpec; 3] = [
    ShaderSpec {
        id: "ao_reconstruct_cs",
        source: "ao_reconstruct_cs.hlsl",
        entry: "CSAoReconstruct",
        profile: "cs_5_0",
        file: "ao_reconstruct_cs.dxbc",
        version: 0x0005_0050,
    },
    ShaderSpec {
        id: "ao_temporal_cs",
        source: "ao_temporal_cs.hlsl",
        entry: "CSAoTemporal",
        profile: "cs_5_0",
        file: "ao_temporal_cs.dxbc",
        version: 0x0005_0050,
    },
    ShaderSpec {
        id: "ao_ambient_composite_cs",
        source: "ao_ambient_composite_cs.hlsl",
        entry: "CSAoAmbientComposite",
        profile: "cs_5_0",
        file: "ao_ambient_composite_cs.dxbc",
        version: 0x0005_0050,
    },
];
const AO_RUNTIME_SHADERS: [ShaderSpec; 4] = [
    AO_SHADERS[0],
    AO_SHADERS[1],
    AO_SHADERS[2],
    ShaderSpec {
        id: "owned_geometry_ps",
        source: "owned_geometry_ps.hlsl",
        entry: "PSOwnedGeometry",
        profile: "ps_5_0",
        file: "owned_geometry_ps.dxbc",
        version: 0x0000_0050,
    },
];

/// Closed set of first-party program sets. No schema or filename is supplied by presets.
#[derive(Clone, Copy)]
pub enum Layout {
    Copy,
    SceneDepth,
    SurfaceMotion,
    LitWater,
    PreviewSdr,
    AutoExposure,
    CloudReference,
    CloudWeatherReference,
    CloudTemporalLab,
    CloudReducedOwnedLab,
    AoOwnedLab,
    AoSpatialOwnedLab,
    AoRuntimeLab,
    DepthHierarchyOwnedLab,
    AoReducedOwnedLab,
    SsrOwnedLab,
    SsrSpatialOwnedLab,
    SsrFresnelOwnedLab,
    SsrEnvironmentOwnedLab,
    SsrHierarchyOwnedLab,
    DiffuseOwnedLab,
    DiffuseHierarchyOwnedLab,
    DiffuseSpatialOwnedLab,
    HemisphereAmbientOwnedLab,
    ContactOwnedLab,
    ContactDiskOwnedLab,
    ContactReliefOwnedLab,
    WeatherLightLab,
    WeatherAtmosphereOwnedLab,
    WeatherSolarDiskOwnedLab,
    FogOwnedLab,
    FogReducedOwnedLab,
    FogLocalOwnedLab,
    WaterOwnedLab,
    WaterDetailFoamOwnedLab,
    WaterMediumOwnedLab,
    WaterPuddleOwnedLab,
    MaterialOwnedLab,
    MaterialClearCoatOwnedLab,
    SkinDiffusionOwnedLab,
    MaterialSpotlightOwnedLab,
    CloudShadowLab,
    CloudSelfShadowOwnedLab,
    CloudMultipleScatterOwnedLab,
    ColorGradeOwnedLab,
    ColorLutOwnedLab,
    SpatialAaOwnedLab,
    SharpenOwnedLab,
    DofOwnedLab,
    LensOpticsOwnedLab,
    BloomOwnedLab,
    LinearG01OwnedLab,
    LdrGainOwnedLab,
}

impl Layout {
    pub fn abi(self) -> &'static str {
        match self {
            Self::Copy => ABI,
            Self::SceneDepth => "gge.d3d11.scene-depth.v1",
            Self::SurfaceMotion => "gge.d3d11.surface-motion.v1",
            Self::LitWater => "gge.d3d11.lit-water.v1",
            Self::PreviewSdr => "gge.d3d11.preview-sdr.v1",
            Self::AutoExposure => "gge.d3d11.auto-exposure.v1",
            Self::CloudReference => "gge.d3d11.cloud-reference.v1",
            Self::CloudWeatherReference => "gge.d3d11.cloud-weather-reference.v1",
            Self::CloudTemporalLab => "gge.d3d11.cloud-temporal-lab.v1",
            Self::CloudReducedOwnedLab => "gge.d3d11.cloud-reduced-owned-lab.v1",
            Self::AoOwnedLab => "gge.d3d11.ao-owned-lab.v1",
            Self::AoSpatialOwnedLab => "gge.d3d11.ao-spatial-owned-lab.v1",
            Self::AoRuntimeLab => "gge.d3d11.ao-runtime-lab.v1",
            Self::DepthHierarchyOwnedLab => "gge.d3d11.depth-hierarchy-owned-lab.v1",
            Self::AoReducedOwnedLab => "gge.d3d11.ao-reduced-owned-lab.v1",
            Self::SsrOwnedLab => "gge.d3d11.ssr-owned-lab.v1",
            Self::SsrSpatialOwnedLab => "gge.d3d11.ssr-spatial-owned-lab.v1",
            Self::SsrFresnelOwnedLab => "gge.d3d11.ssr-fresnel-owned-lab.v1",
            Self::SsrEnvironmentOwnedLab => "gge.d3d11.ssr-environment-owned-lab.v1",
            Self::SsrHierarchyOwnedLab => "gge.d3d11.ssr-hierarchy-owned-lab.v1",
            Self::DiffuseOwnedLab => "gge.d3d11.diffuse-owned-lab.v1",
            Self::DiffuseHierarchyOwnedLab => "gge.d3d11.diffuse-hierarchy-owned-lab.v1",
            Self::DiffuseSpatialOwnedLab => "gge.d3d11.diffuse-spatial-owned-lab.v1",
            Self::HemisphereAmbientOwnedLab => "gge.d3d11.hemisphere-ambient-owned-lab.v1",
            Self::ContactOwnedLab => "gge.d3d11.contact-owned-lab.v1",
            Self::ContactDiskOwnedLab => "gge.d3d11.contact-disk-owned-lab.v1",
            Self::ContactReliefOwnedLab => "gge.d3d11.contact-relief-owned-lab.v1",
            Self::WeatherLightLab => "gge.d3d11.weather-light-lab.v1",
            Self::WeatherAtmosphereOwnedLab => "gge.d3d11.weather-atmosphere-owned-lab.v2",
            Self::WeatherSolarDiskOwnedLab => "gge.d3d11.weather-solar-disk-owned-lab.v1",
            Self::FogOwnedLab => "gge.d3d11.fog-owned-lab.v1",
            Self::FogReducedOwnedLab => "gge.d3d11.fog-reduced-owned-lab.v1",
            Self::FogLocalOwnedLab => "gge.d3d11.fog-local-owned-lab.v1",
            Self::WaterOwnedLab => "gge.d3d11.water-owned-lab.v1",
            Self::WaterDetailFoamOwnedLab => "gge.d3d11.water-detail-foam-owned-lab.v2",
            Self::WaterMediumOwnedLab => "gge.d3d11.water-medium-owned-lab.v3",
            Self::WaterPuddleOwnedLab => "gge.d3d11.water-puddle-owned-lab.v1",
            Self::MaterialOwnedLab => "gge.d3d11.material-owned-lab.v1",
            Self::MaterialClearCoatOwnedLab => "gge.d3d11.material-clear-coat-owned-lab.v2",
            Self::SkinDiffusionOwnedLab => "gge.d3d11.skin-diffusion-owned-lab.v1",
            Self::MaterialSpotlightOwnedLab => "gge.d3d11.material-spotlight-owned-lab.v1",
            Self::CloudShadowLab => "gge.d3d11.cloud-shadow-lab.v1",
            Self::CloudSelfShadowOwnedLab => "gge.d3d11.cloud-self-shadow-owned-lab.v1",
            Self::CloudMultipleScatterOwnedLab => "gge.d3d11.cloud-multiple-scatter-owned-lab.v1",
            Self::ColorGradeOwnedLab => "gge.d3d11.color-grade-owned-lab.v1",
            Self::ColorLutOwnedLab => "gge.d3d11.color-lut-owned-lab.v1",
            Self::SpatialAaOwnedLab => "gge.d3d11.spatial-aa-owned-lab.v1",
            Self::SharpenOwnedLab => "gge.d3d11.sharpen-owned-lab.v1",
            Self::DofOwnedLab => "gge.d3d11.dof-owned-lab.v1",
            Self::LensOpticsOwnedLab => "gge.d3d11.lens-optics-owned-lab.v1",
            Self::BloomOwnedLab => "gge.d3d11.bloom-owned-lab.v1",
            Self::LinearG01OwnedLab => "gge.d3d11.linear-g01-owned-lab.v1",
            Self::LdrGainOwnedLab => "gge.d3d11.ldr-gain-owned-lab.v1",
        }
    }
    pub fn specs(self) -> &'static [ShaderSpec] {
        match self {
            Self::Copy => &SHADERS,
            Self::SceneDepth => &[
                ShaderSpec {
                    id: "scene_vs",
                    source: "scene_vs.hlsl",
                    entry: "VSMain",
                    profile: "vs_5_0",
                    file: "scene_vs.dxbc",
                    version: 0x0001_0050,
                },
                ShaderSpec {
                    id: "scene_color_ps",
                    source: "scene_color_ps.hlsl",
                    entry: "PSMain",
                    profile: "ps_5_0",
                    file: "scene_color_ps.dxbc",
                    version: 0x0000_0050,
                },
            ],
            Self::CloudReference => &[ShaderSpec {
                id: "cloud_volume_cs",
                source: "cloud_volume_cs.hlsl",
                entry: "CSCloudReference",
                profile: "cs_5_0",
                file: "cloud_volume_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::CloudWeatherReference => &[ShaderSpec {
                id: "cloud_weather_cs",
                source: "cloud_weather_cs.hlsl",
                entry: "CSCloudWeatherReference",
                profile: "cs_5_0",
                file: "cloud_weather_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::CloudSelfShadowOwnedLab => &[
                ShaderSpec {
                    id: "cloud_temporal_march_cs",
                    source: "cloud_temporal_march_cs.hlsl",
                    entry: "CSCloudTemporalMarch",
                    profile: "cs_5_0",
                    file: "cloud_temporal_march_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "cloud_self_shadow_cs",
                    source: "cloud_self_shadow_cs.hlsl",
                    entry: "CSCloudSelfShadow",
                    profile: "cs_5_0",
                    file: "cloud_self_shadow_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::CloudMultipleScatterOwnedLab => &[ShaderSpec {
                id: "cloud_multiple_scatter_cs",
                source: "cloud_multiple_scatter_cs.hlsl",
                entry: "CSCloudMultipleScatter",
                profile: "cs_5_0",
                file: "cloud_multiple_scatter_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::CloudShadowLab => &[ShaderSpec {
                id: "cloud_shadow_cs",
                source: "cloud_shadow_cs.hlsl",
                entry: "CSCloudShadow",
                profile: "cs_5_0",
                file: "cloud_shadow_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::LdrGainOwnedLab => &[ShaderSpec {
                id: "owned_ldr_gain_ps",
                source: "owned_ldr_gain_ps.hlsl",
                entry: "PSOwnedLdrGain",
                profile: "ps_5_0",
                file: "owned_ldr_gain_ps.dxbc",
                version: 0x0000_0050,
            }],
            Self::ColorLutOwnedLab => &[ShaderSpec {
                id: "owned_color_lut_cs",
                source: "owned_color_lut_cs.hlsl",
                entry: "CSOwnedColorLut",
                profile: "cs_5_0",
                file: "owned_color_lut_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::SpatialAaOwnedLab => &[ShaderSpec {
                id: "owned_spatial_aa_cs",
                source: "owned_spatial_aa_cs.hlsl",
                entry: "CSOwnedSpatialAa",
                profile: "cs_5_0",
                file: "owned_spatial_aa_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::DofOwnedLab => &[ShaderSpec {
                id: "owned_dof_cs",
                source: "owned_dof_cs.hlsl",
                entry: "CSDepthOfField",
                profile: "cs_5_0",
                file: "owned_dof_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::LensOpticsOwnedLab => &[ShaderSpec {
                id: "owned_lens_optics_cs",
                source: "owned_lens_optics_cs.hlsl",
                entry: "CSOwnedLensOptics",
                profile: "cs_5_0",
                file: "owned_lens_optics_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::SharpenOwnedLab => &[ShaderSpec {
                id: "owned_sharpen_cs",
                source: "owned_sharpen_cs.hlsl",
                entry: "CSOwnedSharpen",
                profile: "cs_5_0",
                file: "owned_sharpen_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::LinearG01OwnedLab => &[
                ShaderSpec {
                    id: "tone_linear_neutral_ps",
                    source: "owned_tone_linear_ps.hlsl",
                    entry: "PSToneLinearNeutral",
                    profile: "ps_5_0",
                    file: "tone_linear_neutral_ps.dxbc",
                    version: 0x0000_0050,
                },
                ShaderSpec {
                    id: "tone_linear_auto_ps",
                    source: "owned_tone_linear_ps.hlsl",
                    entry: "PSToneLinearAuto",
                    profile: "ps_5_0",
                    file: "tone_linear_auto_ps.dxbc",
                    version: 0x0000_0050,
                },
                ShaderSpec {
                    id: "linear_encode_ps",
                    source: "owned_linear_encode_ps.hlsl",
                    entry: "PSLinearEncode",
                    profile: "ps_5_0",
                    file: "linear_encode_ps.dxbc",
                    version: 0x0000_0050,
                },
                ShaderSpec {
                    id: "linear_hud_encode_ps",
                    source: "owned_linear_encode_ps.hlsl",
                    entry: "PSLinearHudEncode",
                    profile: "ps_5_0",
                    file: "linear_hud_encode_ps.dxbc",
                    version: 0x0000_0050,
                },
            ],
            Self::ColorGradeOwnedLab => &[ShaderSpec {
                id: "owned_color_grade_cs",
                source: "owned_color_grade_cs.hlsl",
                entry: "CSOwnedColorGrade",
                profile: "cs_5_0",
                file: "owned_color_grade_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::BloomOwnedLab => &[
                ShaderSpec {
                    id: "bloom_extract_cs",
                    source: "owned_bloom_cs.hlsl",
                    entry: "CSBloomExtract",
                    profile: "cs_5_0",
                    file: "bloom_extract_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "bloom_horizontal_cs",
                    source: "owned_bloom_cs.hlsl",
                    entry: "CSBloomHorizontal",
                    profile: "cs_5_0",
                    file: "bloom_horizontal_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "bloom_vertical_cs",
                    source: "owned_bloom_cs.hlsl",
                    entry: "CSBloomVertical",
                    profile: "cs_5_0",
                    file: "bloom_vertical_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "bloom_compose_cs",
                    source: "owned_bloom_cs.hlsl",
                    entry: "CSBloomCompose",
                    profile: "cs_5_0",
                    file: "bloom_compose_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::MaterialOwnedLab => &[ShaderSpec {
                id: "material_lighting_cs",
                source: "material_lighting_cs.hlsl",
                entry: "CSMaterialLighting",
                profile: "cs_5_0",
                file: "material_lighting_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::MaterialClearCoatOwnedLab => &[ShaderSpec {
                id: "material_clear_coat_cs",
                source: "material_clear_coat_cs.hlsl",
                entry: "CSMaterialClearCoat",
                profile: "cs_5_0",
                file: "material_clear_coat_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::SkinDiffusionOwnedLab => &[
                ShaderSpec {
                    id: "material_lighting_cs",
                    source: "material_lighting_cs.hlsl",
                    entry: "CSMaterialLighting",
                    profile: "cs_5_0",
                    file: "material_lighting_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "skin_diffusion_cs",
                    source: "skin_diffusion_cs.hlsl",
                    entry: "CSSkinDiffusion",
                    profile: "cs_5_0",
                    file: "skin_diffusion_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::MaterialSpotlightOwnedLab => &[
                ShaderSpec {
                    id: "material_lighting_cs",
                    source: "material_lighting_cs.hlsl",
                    entry: "CSMaterialLighting",
                    profile: "cs_5_0",
                    file: "material_lighting_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "material_spotlight_cs",
                    source: "material_spotlight_cs.hlsl",
                    entry: "CSMaterialSpotlight",
                    profile: "cs_5_0",
                    file: "material_spotlight_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::WaterOwnedLab => &[ShaderSpec {
                id: "water_wetness_cs",
                source: "water_wetness_cs.hlsl",
                entry: "CSWaterWetness",
                profile: "cs_5_0",
                file: "water_wetness_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::WaterDetailFoamOwnedLab => &[ShaderSpec {
                id: "water_detail_foam_cs",
                source: "water_detail_foam_cs.hlsl",
                entry: "CSWaterDetailFoam",
                profile: "cs_5_0",
                file: "water_detail_foam_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::WaterMediumOwnedLab => &[
                ShaderSpec {
                    id: "water_detail_foam_cs",
                    source: "water_detail_foam_cs.hlsl",
                    entry: "CSWaterDetailFoam",
                    profile: "cs_5_0",
                    file: "water_detail_foam_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "water_medium_cs",
                    source: "water_medium_cs.hlsl",
                    entry: "CSWaterMedium",
                    profile: "cs_5_0",
                    file: "water_medium_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::WaterPuddleOwnedLab => &[
                ShaderSpec {
                    id: "water_detail_foam_cs",
                    source: "water/water_detail_foam_cs.hlsl",
                    entry: "CSWaterDetailFoam",
                    profile: "cs_5_0",
                    file: "water_detail_foam_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "ssr_trace_cs",
                    source: "ssr/ssr_trace_cs.hlsl",
                    entry: "CSSsrTrace",
                    profile: "cs_5_0",
                    file: "ssr_trace_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "water_puddle_cs",
                    source: "water/water_puddle_cs.hlsl",
                    entry: "CSWaterPuddle",
                    profile: "cs_5_0",
                    file: "water_puddle_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::FogReducedOwnedLab => &[
                ShaderSpec {
                    id: "fog_reduced_seed_cs",
                    source: "fog_reduced_cs.hlsl",
                    entry: "CSFogReducedSeed",
                    profile: "cs_5_0",
                    file: "fog_reduced_seed_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "fog_reduced_resolve_cs",
                    source: "fog_reduced_cs.hlsl",
                    entry: "CSFogReducedResolve",
                    profile: "cs_5_0",
                    file: "fog_reduced_resolve_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::FogLocalOwnedLab => &[
                ShaderSpec {
                    id: "fog_volume_cs",
                    source: "fog_volume_cs.hlsl",
                    entry: "CSFogVolume",
                    profile: "cs_5_0",
                    file: "fog_volume_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "fog_local_emission_cs",
                    source: "fog_local_emission_cs.hlsl",
                    entry: "CSFogLocalEmission",
                    profile: "cs_5_0",
                    file: "fog_local_emission_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::FogOwnedLab => &[ShaderSpec {
                id: "fog_volume_cs",
                source: "fog_volume_cs.hlsl",
                entry: "CSFogVolume",
                profile: "cs_5_0",
                file: "fog_volume_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::WeatherLightLab => &[ShaderSpec {
                id: "weather_light_cs",
                source: "weather_light_cs.hlsl",
                entry: "CSWeatherLight",
                profile: "cs_5_0",
                file: "weather_light_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::ContactDiskOwnedLab => &[ShaderSpec {
                id: "contact_disk_cs",
                source: "contact_disk_cs.hlsl",
                entry: "CSContactDisk",
                profile: "cs_5_0",
                file: "contact_disk_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::ContactReliefOwnedLab => &[ShaderSpec {
                id: "contact_relief_cs",
                source: "contact_relief_cs.hlsl",
                entry: "CSContactRelief",
                profile: "cs_5_0",
                file: "contact_relief_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::WeatherAtmosphereOwnedLab => &[ShaderSpec {
                id: "weather_atmosphere_cs",
                source: "weather_atmosphere_cs.hlsl",
                entry: "CSWeatherAtmosphere",
                profile: "cs_5_0",
                file: "weather_atmosphere_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::WeatherSolarDiskOwnedLab => &[ShaderSpec {
                id: "weather_solar_disk_cs",
                source: "weather_solar_disk_cs.hlsl",
                entry: "CSWeatherSolarDisk",
                profile: "cs_5_0",
                file: "weather_solar_disk_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::ContactOwnedLab => &[
                ShaderSpec {
                    id: "contact_trace_cs",
                    source: "contact_trace_cs.hlsl",
                    entry: "CSContactTrace",
                    profile: "cs_5_0",
                    file: "contact_trace_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "contact_temporal_cs",
                    source: "contact_temporal_cs.hlsl",
                    entry: "CSContactTemporal",
                    profile: "cs_5_0",
                    file: "contact_temporal_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "contact_composite_cs",
                    source: "contact_composite_cs.hlsl",
                    entry: "CSContactComposite",
                    profile: "cs_5_0",
                    file: "contact_composite_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::DiffuseHierarchyOwnedLab => &[ShaderSpec {
                id: "diffuse_hierarchy_gather_cs",
                source: "diffuse_hierarchy_gather_cs.hlsl",
                entry: "CSDiffuseHierarchyGather",
                profile: "cs_5_0",
                file: "diffuse_hierarchy_gather_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::DiffuseSpatialOwnedLab => &[ShaderSpec {
                id: "diffuse_spatial_cs",
                source: "diffuse_spatial_cs.hlsl",
                entry: "CSDiffuseSpatial",
                profile: "cs_5_0",
                file: "diffuse_spatial_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::HemisphereAmbientOwnedLab => &[ShaderSpec {
                id: "hemisphere_ambient_cs",
                source: "hemisphere_ambient_cs.hlsl",
                entry: "CSHemisphereAmbient",
                profile: "cs_5_0",
                file: "hemisphere_ambient_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::DiffuseOwnedLab => &[
                ShaderSpec {
                    id: "diffuse_gather_cs",
                    source: "diffuse_gather_cs.hlsl",
                    entry: "CSDiffuseGather",
                    profile: "cs_5_0",
                    file: "diffuse_gather_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "diffuse_temporal_cs",
                    source: "diffuse_temporal_cs.hlsl",
                    entry: "CSDiffuseTemporal",
                    profile: "cs_5_0",
                    file: "diffuse_temporal_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "diffuse_composite_cs",
                    source: "diffuse_composite_cs.hlsl",
                    entry: "CSDiffuseComposite",
                    profile: "cs_5_0",
                    file: "diffuse_composite_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::SsrFresnelOwnedLab => &[ShaderSpec {
                id: "ssr_fresnel_composite_cs",
                source: "ssr_fresnel_composite_cs.hlsl",
                entry: "CSSsrFresnelComposite",
                profile: "cs_5_0",
                file: "ssr_fresnel_composite_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::SsrEnvironmentOwnedLab => &[ShaderSpec {
                id: "ssr_environment_composite_cs",
                source: "ssr_environment_composite_cs.hlsl",
                entry: "CSSsrEnvironmentComposite",
                profile: "cs_5_0",
                file: "ssr_environment_composite_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::SsrHierarchyOwnedLab => &[ShaderSpec {
                id: "ssr_hierarchy_trace_cs",
                source: "ssr_hierarchy_trace_cs.hlsl",
                entry: "CSSsrHierarchyTrace",
                profile: "cs_5_0",
                file: "ssr_hierarchy_trace_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::SsrSpatialOwnedLab => &[ShaderSpec {
                id: "ssr_spatial_cs",
                source: "ssr_spatial_cs.hlsl",
                entry: "CSSsrSpatial",
                profile: "cs_5_0",
                file: "ssr_spatial_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::SsrOwnedLab => &[
                ShaderSpec {
                    id: "ssr_trace_cs",
                    source: "ssr_trace_cs.hlsl",
                    entry: "CSSsrTrace",
                    profile: "cs_5_0",
                    file: "ssr_trace_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "ssr_temporal_cs",
                    source: "ssr_temporal_cs.hlsl",
                    entry: "CSSsrTemporal",
                    profile: "cs_5_0",
                    file: "ssr_temporal_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "ssr_composite_cs",
                    source: "ssr_composite_cs.hlsl",
                    entry: "CSSsrComposite",
                    profile: "cs_5_0",
                    file: "ssr_composite_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::AoSpatialOwnedLab => &[ShaderSpec {
                id: "ao_spatial_cs",
                source: "ao_spatial_cs.hlsl",
                entry: "CSAoSpatial",
                profile: "cs_5_0",
                file: "ao_spatial_cs.dxbc",
                version: 0x0005_0050,
            }],
            Self::AoOwnedLab => &AO_SHADERS,
            Self::AoRuntimeLab => &AO_RUNTIME_SHADERS,
            Self::AoReducedOwnedLab => &[
                ShaderSpec {
                    id: "ao_reduced_gather_cs",
                    source: "ao_reduced_gather_cs.hlsl",
                    entry: "CSAoReducedGather",
                    profile: "cs_5_0",
                    file: "ao_reduced_gather_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "ao_edge_upsample_cs",
                    source: "ao_edge_upsample_cs.hlsl",
                    entry: "CSAoEdgeUpsample",
                    profile: "cs_5_0",
                    file: "ao_edge_upsample_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::DepthHierarchyOwnedLab => &[
                ShaderSpec {
                    id: "depth_hierarchy_seed_cs",
                    source: "depth_hierarchy_seed_cs.hlsl",
                    entry: "CSDepthHierarchySeed",
                    profile: "cs_5_0",
                    file: "depth_hierarchy_seed_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "depth_hierarchy_reduce_cs",
                    source: "depth_hierarchy_reduce_cs.hlsl",
                    entry: "CSDepthHierarchyReduce",
                    profile: "cs_5_0",
                    file: "depth_hierarchy_reduce_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::CloudTemporalLab => &[
                ShaderSpec {
                    id: "cloud_temporal_march_cs",
                    source: "cloud_temporal_march_cs.hlsl",
                    entry: "CSCloudTemporalMarch",
                    profile: "cs_5_0",
                    file: "cloud_temporal_march_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "cloud_temporal_resolve_cs",
                    source: "cloud_temporal_resolve_cs.hlsl",
                    entry: "CSCloudTemporalResolve",
                    profile: "cs_5_0",
                    file: "cloud_temporal_resolve_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::CloudReducedOwnedLab => &[
                ShaderSpec {
                    id: "cloud_reduced_march_cs",
                    source: "cloud_reduced_march_cs.hlsl",
                    entry: "CSCloudReducedMarch",
                    profile: "cs_5_0",
                    file: "cloud_reduced_march_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "cloud_reduced_compose_cs",
                    source: "cloud_reduced_compose_cs.hlsl",
                    entry: "CSCloudReducedCompose",
                    profile: "cs_5_0",
                    file: "cloud_reduced_compose_cs.dxbc",
                    version: 0x0005_0050,
                },
            ],
            Self::AutoExposure => &[
                ShaderSpec {
                    id: "exposure_histogram_cs",
                    source: "exposure_histogram_cs.hlsl",
                    entry: "CSHistogram",
                    profile: "cs_5_0",
                    file: "exposure_histogram_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "exposure_reset_cs",
                    source: "exposure_resolve_cs.hlsl",
                    entry: "CSReset",
                    profile: "cs_5_0",
                    file: "exposure_reset_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "exposure_adapt_cs",
                    source: "exposure_resolve_cs.hlsl",
                    entry: "CSAdapt",
                    profile: "cs_5_0",
                    file: "exposure_adapt_cs.dxbc",
                    version: 0x0005_0050,
                },
                ShaderSpec {
                    id: "exposure_preview_ps",
                    source: "exposure_preview_ps.hlsl",
                    entry: "PSExposedSDR",
                    profile: "ps_5_0",
                    file: "exposure_preview_ps.dxbc",
                    version: 0x50,
                },
            ],
            Self::PreviewSdr => &[ShaderSpec {
                id: "preview_sdr_ps",
                source: "preview_sdr_ps.hlsl",
                entry: "PSPreviewSDR",
                profile: "ps_5_0",
                file: "preview_sdr_ps.dxbc",
                version: 0x50,
            }],
            Self::LitWater => &[
                ShaderSpec {
                    id: "lit_no_history_ps",
                    source: "lit_water_ps.hlsl",
                    entry: "PSLitNoHistory",
                    profile: "ps_5_0",
                    file: "lit_no_history_ps.dxbc",
                    version: 0x0000_0050,
                },
                ShaderSpec {
                    id: "lit_history_ps",
                    source: "lit_water_ps.hlsl",
                    entry: "PSLitHistory",
                    profile: "ps_5_0",
                    file: "lit_history_ps.dxbc",
                    version: 0x0000_0050,
                },
            ],
            Self::SurfaceMotion => &[
                ShaderSpec {
                    id: "surface_vs",
                    source: "surface_vs.hlsl",
                    entry: "VSMain",
                    profile: "vs_5_0",
                    file: "surface_vs.dxbc",
                    version: 0x0001_0050,
                },
                ShaderSpec {
                    id: "surface_no_history_ps",
                    source: "surface_ps.hlsl",
                    entry: "PSNoHistory",
                    profile: "ps_5_0",
                    file: "surface_no_history_ps.dxbc",
                    version: 0x0000_0050,
                },
                ShaderSpec {
                    id: "surface_history_ps",
                    source: "surface_ps.hlsl",
                    entry: "PSHistory",
                    profile: "ps_5_0",
                    file: "surface_history_ps.dxbc",
                    version: 0x0000_0050,
                },
            ],
        }
    }
}

/// The same scene stage pair can be owned (disk) or borrowed (embedded read-only bytes).
#[derive(Debug)]
pub struct SceneDepthPack<T = Box<[u8]>> {
    pub scene_vs: T,
    pub scene_color_ps: T,
}

/// The first/cut path must use the no-history PS, not a dummy previous image.
#[derive(Debug)]
pub struct SurfaceMotionPack<T = Box<[u8]>> {
    pub surface_vs: T,
    pub surface_no_history_ps: T,
    pub surface_history_ps: T,
}

/// Holds only the two pixel programs. The renderer must bind the verified surface-motion VS separately.
#[derive(Debug)]
pub struct LitWaterPack<T = Box<[u8]>> {
    pub lit_no_history_ps: T,
    pub lit_history_ps: T,
}

#[derive(Debug)]
pub struct PackError(String);

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for PackError {}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    id: String,
    entry: String,
    profile: String,
    file: String,
    bytes: usize,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    abi: String,
    effect: contract::Effect,
    shaders: Vec<Artifact>,
}

/// Verified in-memory bytecode; pass these same bytes to Create*Shader, never reopen the file.
#[derive(Debug)]
pub struct VerifiedPack {
    pub fullscreen_vs: Box<[u8]>,
    pub copy_ps: Box<[u8]>,
}

fn read_bounded(path: &Path, max: usize) -> Result<Vec<u8>, PackError> {
    let io = |error| PackError(format!("{}: {error}", path.display()));
    if !fs::symlink_metadata(path)
        .map_err(io)?
        .file_type()
        .is_file()
    {
        return Err(PackError(format!("not a regular file: {}", path.display())));
    }
    let file = File::open(path).map_err(io)?;
    let len = file.metadata().map_err(io)?.len();
    if len > max as u64 {
        return Err(PackError(format!("file exceeds limit: {}", path.display())));
    }
    let mut buffer = Vec::with_capacity(len as usize);
    file.take(max as u64 + 1)
        .read_to_end(&mut buffer)
        .map_err(io)?;
    if buffer.len() > max {
        return Err(PackError(format!("file exceeds limit: {}", path.display())));
    }
    Ok(buffer)
}

fn digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        result.push(HEX[(b >> 4) as usize] as char);
        result.push(HEX[(b & 15) as usize] as char);
    }
    result
}

/// Digest exact captured bytes for lab provenance. A checksum is not publisher authentication.
pub fn sha256_hex(bytes: &[u8]) -> String {
    digest(bytes)
}

fn artifact(dir: &Path, spec: ShaderSpec) -> Result<Artifact, PackError> {
    let bytes = read_bounded(&dir.join(spec.file), MAX_SHADER_BYTES)?;
    dxbc::check(&bytes, spec.version).map_err(|why| PackError(format!("{}: {why}", spec.file)))?;
    Ok(Artifact {
        id: spec.id.into(),
        entry: spec.entry.into(),
        profile: spec.profile.into(),
        file: spec.file.into(),
        bytes: bytes.len(),
        sha256: digest(&bytes),
    })
}

/// Offline builder step. Only accepts the two fixed names and actual expected DXBC stage tokens.
pub fn reference_manifest(dir: &Path) -> Result<Vec<u8>, PackError> {
    offline_manifest(dir, Layout::Copy)
}

/// Emit canonical manifest bytes for a fixed, first-party bundle.
pub fn offline_manifest(dir: &Path, layout: Layout) -> Result<Vec<u8>, PackError> {
    let manifest = Manifest {
        schema: MANIFEST_SCHEMA,
        abi: layout.abi().into(),
        effect: contract::expected(layout),
        shaders: layout
            .specs()
            .iter()
            .map(|&spec| artifact(dir, spec))
            .collect::<Result<_, _>>()?,
    };
    // The full three-program puddle contract fits the same fixed bound
    // without indentation. Preserve the canonical bytes of every old layout.
    let mut bytes = if matches!(layout, Layout::WaterPuddleOwnedLab) {
        serde_json::to_vec(&manifest)
    } else {
        serde_json::to_vec_pretty(&manifest)
    }
    .map_err(|e| PackError(e.to_string()))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn validate_bytes(spec: ShaderSpec, a: &Artifact, bytes: &[u8]) -> Result<(), PackError> {
    if (
        a.id.as_str(),
        a.entry.as_str(),
        a.profile.as_str(),
        a.file.as_str(),
    ) != (spec.id, spec.entry, spec.profile, spec.file)
    {
        return Err(PackError(format!(
            "unexpected shader identity at {}",
            spec.id
        )));
    }
    if bytes.len() > MAX_SHADER_BYTES || a.bytes != bytes.len() || a.sha256 != digest(bytes) {
        return Err(PackError(format!(
            "size or SHA-256 mismatch: {}",
            spec.file
        )));
    }
    dxbc::check(bytes, spec.version).map_err(|why| PackError(format!("{}: {why}", spec.file)))
}

fn parse_manifest(bytes: &[u8], layout: Layout) -> Result<Manifest, PackError> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(PackError("manifest exceeds limit".into()));
    }
    // Inspect the version first; a pre-v2 installation must get the actual version error.
    let invalid = |e: serde_json::Error| PackError(format!("invalid manifest: {e}"));
    let wire: serde_json::Value = serde_json::from_slice(bytes).map_err(invalid)?;
    let v = wire
        .as_object()
        .and_then(|o| o.get("schema"))
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            PackError("manifest must be a named object with an integer schema".into())
        })?;
    if v != u64::from(MANIFEST_SCHEMA) {
        return Err(PackError(format!(
            "unsupported shader manifest schema {v}; expected {MANIFEST_SCHEMA}"
        )));
    }
    // Parse the original input, not Value, so duplicate fields are still rejected. Serde's
    // derived named structs also accept positional sequences; our wire contract is narrower.
    // The full bounded shape comparison rejects such arrays at every nesting level.
    let m: Manifest = serde_json::from_slice(bytes).map_err(invalid)?;
    if wire != serde_json::to_value(&m).map_err(invalid)? {
        return Err(PackError(
            "manifest record shapes must use named JSON objects".into(),
        ));
    }
    if m.abi != layout.abi() {
        return Err(PackError("unsupported bundle ABI".into()));
    }
    if m.shaders.len() != layout.specs().len() {
        return Err(PackError("unexpected program count".into()));
    }
    if m.effect != contract::expected(layout) {
        return Err(PackError(format!(
            "effect contract mismatch for {}",
            layout.abi()
        )));
    }
    Ok(m)
}

fn load_artifact(dir: &Path, spec: ShaderSpec, a: &Artifact) -> Result<Box<[u8]>, PackError> {
    // Always use a name from the selected layout, never a path from the manifest.
    let bytes = read_bounded(&dir.join(spec.file), MAX_SHADER_BYTES)?;
    validate_bytes(spec, a, &bytes)?;
    Ok(bytes.into_boxed_slice())
}

/// Return the exact verified original program bytes for each entry of the closed Layout.
/// For binding from the renderer, prefer the layout-specific named types below.
pub fn checked_programs(dir: &Path, layout: Layout) -> Result<Vec<Box<[u8]>>, PackError> {
    let bytes = read_bounded(&dir.join("manifest.json"), MAX_MANIFEST_BYTES)?;
    let m = parse_manifest(&bytes, layout)?;
    layout
        .specs()
        .iter()
        .zip(&m.shaders)
        .map(|(&s, a)| load_artifact(dir, s, a))
        .collect()
}

/// Exact checked development bundle and its actual manifest bytes for capture provenance.
/// Hash integrity and declared ABI are not bytecode reflection or publisher authentication.
#[derive(Debug)]
pub struct CloudTemporalPack {
    pub march: Box<[u8]>,
    pub resolve: Box<[u8]>,
    pub manifest: Box<[u8]>,
}
pub fn verify_cloud_temporal_bundle(dir: &Path) -> Result<CloudTemporalPack, PackError> {
    let layout = Layout::CloudTemporalLab;
    let manifest = read_bounded(&dir.join("manifest.json"), MAX_MANIFEST_BYTES)?;
    let m = parse_manifest(&manifest, layout)?;
    let [march, resolve] = layout
        .specs()
        .iter()
        .zip(&m.shaders)
        .map(|(&s, a)| load_artifact(dir, s, a))
        .collect::<Result<Vec<_>, _>>()?
        .try_into()
        .map_err(|_| PackError("unexpected temporal program count".into()))?;
    Ok(CloudTemporalPack {
        march,
        resolve,
        manifest: manifest.into_boxed_slice(),
    })
}

/// Separate current-only quarter-area cloud scratch and full fallback programs.
#[derive(Debug)]
pub struct CloudReducedPack {
    pub march: Box<[u8]>,
    pub compose: Box<[u8]>,
}
pub fn verify_cloud_reduced_owned_bundle(dir: &Path) -> Result<CloudReducedPack, PackError> {
    let [march, compose] = read_fixed(dir, Layout::CloudReducedOwnedLab)?;
    Ok(CloudReducedPack { march, compose })
}

/// Exact optional current-frame AO filter, distinct from the original three-program bundle.
pub fn verify_ao_spatial_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [spatial] = read_fixed(dir, Layout::AoSpatialOwnedLab)?;
    Ok(spatial)
}

/// Exact checked development programs for the additive, owned metric AO lab ABI.
#[derive(Debug)]
pub struct AoOwnedPack {
    pub reconstruct: Box<[u8]>,
    pub temporal: Box<[u8]>,
    pub composite: Box<[u8]>,
}
pub fn verify_ao_owned_bundle(dir: &Path) -> Result<AoOwnedPack, PackError> {
    let [reconstruct, temporal, composite] = read_fixed(dir, Layout::AoOwnedLab)?;
    Ok(AoOwnedPack {
        reconstruct,
        temporal,
        composite,
    })
}

/// Trusted development-only AO runtime bundle. Includes the original analytic
/// geometry producer, unlike the independent three-program AoOwnedLab.
#[derive(Debug)]
pub struct AoRuntimePack {
    pub reconstruct: Box<[u8]>,
    pub temporal: Box<[u8]>,
    pub composite: Box<[u8]>,
    pub geometry: Box<[u8]>,
    /// Exact manifest bytes used to validate these four in-memory blobs.
    pub manifest: Box<[u8]>,
}
/// Integrity and closed ABI checks, not publisher authentication or reflection.
pub fn verify_ao_runtime_bundle(dir: &Path) -> Result<AoRuntimePack, PackError> {
    let layout = Layout::AoRuntimeLab;
    let manifest = read_bounded(&dir.join("manifest.json"), MAX_MANIFEST_BYTES)?;
    let checked = parse_manifest(&manifest, layout)?;
    let [reconstruct, temporal, composite, geometry] = layout
        .specs()
        .iter()
        .zip(&checked.shaders)
        .map(|(&s, a)| load_artifact(dir, s, a))
        .collect::<Result<Vec<_>, _>>()?
        .try_into()
        .map_err(|_| PackError("unexpected AO runtime program count".into()))?;
    Ok(AoRuntimePack {
        reconstruct,
        temporal,
        composite,
        geometry,
        manifest: manifest.into_boxed_slice(),
    })
}

/// Exact current optical Fresnel presentation; original SSR pack unchanged.
pub fn verify_ssr_fresnel_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [composite] = read_fixed(dir, Layout::SsrFresnelOwnedLab)?;
    Ok(composite)
}

/// Exact authored environment presentation; original trace/resolve/Fresnel packs required separately.
pub fn verify_ssr_environment_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [composite] = read_fixed(dir, Layout::SsrEnvironmentOwnedLab)?;
    Ok(composite)
}

/// Exact optional roughness spatial presentation filter; original SSR pack unchanged.
pub fn verify_ssr_spatial_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [spatial] = read_fixed(dir, Layout::SsrSpatialOwnedLab)?;
    Ok(spatial)
}

/// Exact checked development programs for the additive owned SSR lab.
#[derive(Debug)]
pub struct SsrOwnedPack {
    pub trace: Box<[u8]>,
    pub temporal: Box<[u8]>,
    pub composite: Box<[u8]>,
}
pub fn verify_ssr_owned_bundle(dir: &Path) -> Result<SsrOwnedPack, PackError> {
    let [trace, temporal, composite] = read_fixed(dir, Layout::SsrOwnedLab)?;
    Ok(SsrOwnedPack {
        trace,
        temporal,
        composite,
    })
}

/// Exact checked development programs for the additive owned diffuse/sky lab.
#[derive(Debug)]
pub struct DiffuseOwnedPack {
    pub gather: Box<[u8]>,
    pub temporal: Box<[u8]>,
    pub composite: Box<[u8]>,
}
pub fn verify_diffuse_owned_bundle(dir: &Path) -> Result<DiffuseOwnedPack, PackError> {
    let [gather, temporal, composite] = read_fixed(dir, Layout::DiffuseOwnedLab)?;
    Ok(DiffuseOwnedPack {
        gather,
        temporal,
        composite,
    })
}

/// Exact checked development programs for the additive owned contact-shadow lab.
#[derive(Debug)]
pub struct ContactOwnedPack {
    pub trace: Box<[u8]>,
    pub temporal: Box<[u8]>,
    pub composite: Box<[u8]>,
}
pub fn verify_contact_owned_bundle(dir: &Path) -> Result<ContactOwnedPack, PackError> {
    let [trace, temporal, composite] = read_fixed(dir, Layout::ContactOwnedLab)?;
    Ok(ContactOwnedPack {
        trace,
        temporal,
        composite,
    })
}

/// Exact optional finite angular owned contact disk program, separate from the hard route.
pub fn verify_contact_disk_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [disk] = read_fixed(dir, Layout::ContactDiskOwnedLab)?;
    Ok(disk)
}

/// Separate current authored material heightfield micro-shadow program.
pub fn verify_contact_relief_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [relief] = read_fixed(dir, Layout::ContactReliefOwnedLab)?;
    Ok(relief)
}

/// Exact checked development program for explicit owned weather lighting.
#[derive(Debug)]
pub struct WeatherLightPack {
    pub color: Box<[u8]>,
}
pub fn verify_weather_light_bundle(dir: &Path) -> Result<WeatherLightPack, PackError> {
    let [color] = read_fixed(dir, Layout::WeatherLightLab)?;
    Ok(WeatherLightPack { color })
}

/// Separate checked owned atmosphere development program.
#[derive(Debug)]
pub struct WeatherAtmosphereOwnedPack {
    pub color: Box<[u8]>,
}
pub fn verify_weather_atmosphere_owned_bundle(
    dir: &Path,
) -> Result<WeatherAtmosphereOwnedPack, PackError> {
    let [color] = read_fixed(dir, Layout::WeatherAtmosphereOwnedLab)?;
    Ok(WeatherAtmosphereOwnedPack { color })
}

/// Distinct current-only authored sun disk. The literal old atmosphere program must be independently verified.
pub fn verify_weather_solar_disk_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [color] = read_fixed(dir, Layout::WeatherSolarDiskOwnedLab)?;
    Ok(color)
}

/// Exact checked owned participating-medium development program.
#[derive(Debug)]
pub struct FogOwnedPack {
    pub volume: Box<[u8]>,
}
pub fn verify_fog_owned_bundle(dir: &Path) -> Result<FogOwnedPack, PackError> {
    let [volume] = read_fixed(dir, Layout::FogOwnedLab)?;
    Ok(FogOwnedPack { volume })
}

/// Separate exact old global fog + explicit local medium native pair.
#[derive(Debug)]
pub struct FogLocalOwnedPack {
    pub baseline: Box<[u8]>,
    pub local: Box<[u8]>,
}
pub fn verify_fog_local_owned_bundle(dir: &Path) -> Result<FogLocalOwnedPack, PackError> {
    let [baseline, local] = read_fixed(dir, Layout::FogLocalOwnedLab)?;
    Ok(FogLocalOwnedPack { baseline, local })
}

#[derive(Debug)]
pub struct FogReducedOwnedPack {
    pub seed: Box<[u8]>,
    pub resolve: Box<[u8]>,
}

/// Verifies exact pack layout and byte integrity, not the native shader's
/// issuing owner or permissions to get frame/depth data.
pub fn verify_fog_reduced_owned_bundle(dir: &Path) -> Result<FogReducedOwnedPack, PackError> {
    let [seed, resolve] = read_fixed(dir, Layout::FogReducedOwnedLab)?;
    Ok(FogReducedOwnedPack { seed, resolve })
}

/// Exact checked owned water/wetness development program.
#[derive(Debug)]
pub struct WaterOwnedPack {
    pub water: Box<[u8]>,
}
pub fn verify_water_owned_bundle(dir: &Path) -> Result<WaterOwnedPack, PackError> {
    let [water] = read_fixed(dir, Layout::WaterOwnedLab)?;
    Ok(WaterOwnedPack { water })
}

/// Distinct checked owned water detail/foam development program.
#[derive(Debug)]
pub struct WaterDetailFoamOwnedPack {
    pub water: Box<[u8]>,
}
pub fn verify_water_detail_foam_owned_bundle(
    dir: &Path,
) -> Result<WaterDetailFoamOwnedPack, PackError> {
    let [water] = read_fixed(dir, Layout::WaterDetailFoamOwnedLab)?;
    Ok(WaterDetailFoamOwnedPack { water })
}

/// Exact distinct trusted-development G09 baseline and medium programs.
#[derive(Debug)]
pub struct WaterMediumOwnedPack {
    pub baseline: Box<[u8]>,
    pub medium: Box<[u8]>,
}
pub fn verify_water_medium_owned_bundle(dir: &Path) -> Result<WaterMediumOwnedPack, PackError> {
    let [baseline, medium] = read_fixed(dir, Layout::WaterMediumOwnedLab)?;
    Ok(WaterMediumOwnedPack { baseline, medium })
}

/// Exact unchanged G09 baseline, current native G05 trace and distinct
/// owned puddle composition development programs.
#[derive(Debug)]
pub struct WaterPuddleOwnedPack {
    pub baseline: Box<[u8]>,
    pub trace: Box<[u8]>,
    pub compose: Box<[u8]>,
}
pub fn verify_water_puddle_owned_bundle(dir: &Path) -> Result<WaterPuddleOwnedPack, PackError> {
    let [baseline, trace, compose] = read_fixed(dir, Layout::WaterPuddleOwnedLab)?;
    Ok(WaterPuddleOwnedPack {
        baseline,
        trace,
        compose,
    })
}

/// Integrity-verified fixed owned final-LDR development layout. This is not
/// publisher or source-code authentication: use only explicitly trusted
/// first-party offline compiler output, and qualify the actual native ABI.
pub struct VerifiedLdrGainProgram {
    pixel: Box<[u8]>,
}
impl VerifiedLdrGainProgram {
    pub fn pixel(&self) -> &[u8] {
        &self.pixel
    }
}
pub fn verify_ldr_gain_owned_bundle(dir: &Path) -> Result<VerifiedLdrGainProgram, PackError> {
    let [pixel] = read_fixed(dir, Layout::LdrGainOwnedLab)?;
    Ok(VerifiedLdrGainProgram { pixel })
}

/// Exact first-party owned display-linear LUT program, not publisher authentication.
pub fn verify_color_lut_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [lut] = read_fixed(dir, Layout::ColorLutOwnedLab)?;
    Ok(lut)
}

/// Exact additive tone-linear / single-final-encode and HUD developer pack.
/// Byte identity is not authentication or native validation by itself.
#[derive(Debug)]
pub struct LinearG01OwnedPack {
    pub tone_neutral: Box<[u8]>,
    pub tone_auto: Box<[u8]>,
    pub encode: Box<[u8]>,
    pub hud_encode: Box<[u8]>,
}
pub fn verify_linear_g01_owned_bundle(dir: &Path) -> Result<LinearG01OwnedPack, PackError> {
    let [tone_neutral, tone_auto, encode, hud_encode] = read_fixed(dir, Layout::LinearG01OwnedLab)?;
    Ok(LinearG01OwnedPack {
        tone_neutral,
        tone_auto,
        encode,
        hud_encode,
    })
}

/// Exact first-party owned display-linear spatial AA program, not publisher authentication.
pub fn verify_spatial_aa_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [aa] = read_fixed(dir, Layout::SpatialAaOwnedLab)?;
    Ok(aa)
}

/// Separate current owned pre-HUD defocus proxy; no old G01 bundle alias.
pub fn verify_dof_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [dof] = read_fixed(dir, Layout::DofOwnedLab)?;
    Ok(dof)
}

pub fn verify_lens_optics_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [lens] = read_fixed(dir, Layout::LensOpticsOwnedLab)?;
    Ok(lens)
}

/// Exact first-party owned display-linear sharpen program, not publisher authentication.
pub fn verify_sharpen_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [sharpen] = read_fixed(dir, Layout::SharpenOwnedLab)?;
    Ok(sharpen)
}

/// Exact first-party owned display-linear grade bundle. Integrity is not publisher
/// authentication or native reflection of arbitrary bytecode.
pub fn verify_color_grade_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [grade] = read_fixed(dir, Layout::ColorGradeOwnedLab)?;
    Ok(grade)
}

/// Exact first-party owned HDR bloom program set; integrity is not publisher
/// authentication or native reflection of arbitrary bytecode.
#[derive(Debug)]
pub struct BloomOwnedPack {
    pub extract: Box<[u8]>,
    pub horizontal: Box<[u8]>,
    pub vertical: Box<[u8]>,
    pub compose: Box<[u8]>,
}
pub fn verify_bloom_owned_bundle(dir: &Path) -> Result<BloomOwnedPack, PackError> {
    let [extract, horizontal, vertical, compose] = read_fixed(dir, Layout::BloomOwnedLab)?;
    Ok(BloomOwnedPack {
        extract,
        horizontal,
        vertical,
        compose,
    })
}

/// Exact checked owned material lighting development program.
#[derive(Debug)]
pub struct MaterialOwnedPack {
    pub material: Box<[u8]>,
}
pub fn verify_material_owned_bundle(dir: &Path) -> Result<MaterialOwnedPack, PackError> {
    let [material] = read_fixed(dir, Layout::MaterialOwnedLab)?;
    Ok(MaterialOwnedPack { material })
}

/// Distinct checked owned clear-coat development program (t8 never inferred).
#[derive(Debug)]
pub struct MaterialClearCoatOwnedPack {
    pub material: Box<[u8]>,
}
pub fn verify_material_clear_coat_owned_bundle(
    dir: &Path,
) -> Result<MaterialClearCoatOwnedPack, PackError> {
    let [material] = read_fixed(dir, Layout::MaterialClearCoatOwnedLab)?;
    Ok(MaterialClearCoatOwnedPack { material })
}

/// Exact distinct trusted-development G10 baseline and skin diffusion programs.
#[derive(Debug)]
pub struct SkinDiffusionOwnedPack {
    pub baseline: Box<[u8]>,
    pub diffusion: Box<[u8]>,
}
pub fn verify_skin_diffusion_owned_bundle(dir: &Path) -> Result<SkinDiffusionOwnedPack, PackError> {
    let [baseline, diffusion] = read_fixed(dir, Layout::SkinDiffusionOwnedLab)?;
    Ok(SkinDiffusionOwnedPack {
        baseline,
        diffusion,
    })
}

/// Exact distinct trusted-development G10 baseline and spotlight programs.
#[derive(Debug)]
pub struct MaterialSpotlightOwnedPack {
    pub baseline: Box<[u8]>,
    pub spotlight: Box<[u8]>,
}
pub fn verify_material_spotlight_owned_bundle(
    dir: &Path,
) -> Result<MaterialSpotlightOwnedPack, PackError> {
    let [baseline, spotlight] = read_fixed(dir, Layout::MaterialSpotlightOwnedLab)?;
    Ok(MaterialSpotlightOwnedPack {
        baseline,
        spotlight,
    })
}

/// Exact checked owned direct-light cloud shadow development program.
#[derive(Debug)]
pub struct CloudShadowPack {
    pub shadow: Box<[u8]>,
}
/// Separate current-only pair: exact unchanged old native march and new
/// self-shadow composition. No old temporal marker or history alias.
#[derive(Debug)]
pub struct CloudSelfShadowPack {
    pub baseline: Box<[u8]>,
    pub shadow: Box<[u8]>,
}
pub fn verify_cloud_self_shadow_owned_bundle(dir: &Path) -> Result<CloudSelfShadowPack, PackError> {
    let [baseline, shadow] = read_fixed(dir, Layout::CloudSelfShadowOwnedLab)?;
    Ok(CloudSelfShadowPack { baseline, shadow })
}
/// Distinct current-only arithmetic redistribution program; independently verified old self-shadow pair required.
pub fn verify_cloud_multiple_scatter_owned_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [composite] = read_fixed(dir, Layout::CloudMultipleScatterOwnedLab)?;
    Ok(composite)
}
pub fn verify_cloud_shadow_bundle(dir: &Path) -> Result<CloudShadowPack, PackError> {
    let [shadow] = read_fixed(dir, Layout::CloudShadowLab)?;
    Ok(CloudShadowPack { shadow })
}

/// Fixed trusted-development shared depth hierarchy. The verified bytes are
/// handed to the explicit owned adapter; integrity metadata is not publisher
/// identity or proof of arbitrary bytecode semantics.
pub struct DepthHierarchyPack {
    pub seed: Box<[u8]>,
    pub reduce: Box<[u8]>,
}
pub fn verify_depth_hierarchy_bundle(dir: &Path) -> Result<DepthHierarchyPack, PackError> {
    let [seed, reduce] = read_fixed(dir, Layout::DepthHierarchyOwnedLab)?;
    Ok(DepthHierarchyPack { seed, reduce })
}

/// The additional trusted-development half gather/full upsample only. Original full AO and shared depth bundles are independently fixed and unchanged.
pub struct AoReducedPack {
    pub gather: Box<[u8]>,
    pub upsample: Box<[u8]>,
}
pub fn verify_ao_reduced_bundle(dir: &Path) -> Result<AoReducedPack, PackError> {
    let [gather, upsample] = read_fixed(dir, Layout::AoReducedOwnedLab)?;
    Ok(AoReducedPack { gather, upsample })
}

/// Exact separate development hierarchical trace program, paired with the
/// existing checked depth and SSR resolve/composite bundles.
pub fn verify_ssr_hierarchy_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [trace] = read_fixed(dir, Layout::SsrHierarchyOwnedLab)?;
    Ok(trace)
}

/// Exact separate development hierarchical joint diffuse gather program, paired
/// with the existing checked depth and diffuse resolve/composite bundles.
pub fn verify_diffuse_hierarchy_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [gather] = read_fixed(dir, Layout::DiffuseHierarchyOwnedLab)?;
    Ok(gather)
}

fn read_fixed<const N: usize>(dir: &Path, layout: Layout) -> Result<[Box<[u8]>; N], PackError> {
    checked_programs(dir, layout)?
        .try_into()
        .map_err(|_| PackError("unexpected program count for layout".into()))
}

fn check_embedded(layout: Layout, manifest: &[u8], blobs: &[&[u8]]) -> Result<(), PackError> {
    let m = parse_manifest(manifest, layout)?;
    if blobs.len() != m.shaders.len() {
        return Err(PackError("unexpected embedded program count".into()));
    }
    for ((&spec, entry), &bytes) in layout.specs().iter().zip(&m.shaders).zip(blobs) {
        validate_bytes(spec, entry, bytes)?;
    }
    Ok(())
}

/// Verify an explicitly selected trusted copy directory. Hashes do not authenticate a publisher.
pub fn verify_bundle(dir: &Path) -> Result<VerifiedPack, PackError> {
    let [fullscreen_vs, copy_ps] = read_fixed(dir, Layout::Copy)?;
    Ok(VerifiedPack {
        fullscreen_vs,
        copy_ps,
    })
}

/// Return the actual verified borrowed fullscreen vertex program for other owned passes.
/// Both shipped programs and the complete copy contract must match one embedded bundle.
pub fn verify_fullscreen_slices<'a>(
    manifest: &[u8],
    fullscreen_vs: &'a [u8],
    copy_ps: &[u8],
) -> Result<&'a [u8], PackError> {
    check_embedded(Layout::Copy, manifest, &[fullscreen_vs, copy_ps])?;
    Ok(fullscreen_vs)
}

/// Verify the scene bundle; the separate copy ABI is rejected.
pub fn verify_scene_depth_bundle(dir: &Path) -> Result<SceneDepthPack, PackError> {
    let [scene_vs, scene_color_ps] = read_fixed(dir, Layout::SceneDepth)?;
    Ok(SceneDepthPack {
        scene_vs,
        scene_color_ps,
    })
}

/// Verify a shipped, embedded scene bundle in memory: no path lookup, FXC, or binary copy.
pub fn verify_scene_depth_slices<'a>(
    manifest: &[u8],
    scene_vs: &'a [u8],
    scene_color_ps: &'a [u8],
) -> Result<SceneDepthPack<&'a [u8]>, PackError> {
    check_embedded(Layout::SceneDepth, manifest, &[scene_vs, scene_color_ps])?;
    Ok(SceneDepthPack {
        scene_vs,
        scene_color_ps,
    })
}

/// Verify the independent scene MRT programs in a trusted directory.
pub fn verify_surface_motion_bundle(dir: &Path) -> Result<SurfaceMotionPack, PackError> {
    let [surface_vs, surface_no_history_ps, surface_history_ps] =
        read_fixed(dir, Layout::SurfaceMotion)?;
    Ok(SurfaceMotionPack {
        surface_vs,
        surface_no_history_ps,
        surface_history_ps,
    })
}

/// Verify the manifest and the three shipped, embedded programs in their fixed roles.
pub fn verify_surface_motion_slices<'a>(
    manifest: &[u8],
    surface_vs: &'a [u8],
    surface_no_history_ps: &'a [u8],
    surface_history_ps: &'a [u8],
) -> Result<SurfaceMotionPack<&'a [u8]>, PackError> {
    check_embedded(
        Layout::SurfaceMotion,
        manifest,
        &[surface_vs, surface_no_history_ps, surface_history_ps],
    )?;
    Ok(SurfaceMotionPack {
        surface_vs,
        surface_no_history_ps,
        surface_history_ps,
    })
}

/// Verify the two PS from the lit-water bundle. Does not resolve filesystem dependencies.
pub fn verify_lit_water_bundle(dir: &Path) -> Result<LitWaterPack, PackError> {
    let [lit_no_history_ps, lit_history_ps] = read_fixed(dir, Layout::LitWater)?;
    Ok(LitWaterPack {
        lit_no_history_ps,
        lit_history_ps,
    })
}
/// Verify the two original embedded PS in their named roles. Use the already verified
/// surface-motion vertex shader from the same checkout; this pack does not ship a copy.
pub fn verify_lit_water_slices<'a>(
    manifest: &[u8],
    lit_no_history_ps: &'a [u8],
    lit_history_ps: &'a [u8],
) -> Result<LitWaterPack<&'a [u8]>, PackError> {
    check_embedded(
        Layout::LitWater,
        manifest,
        &[lit_no_history_ps, lit_history_ps],
    )?;
    Ok(LitWaterPack {
        lit_no_history_ps,
        lit_history_ps,
    })
}

/// One original neutral preview pixel program. The fullscreen VS is a declared, separate dependency.
pub fn verify_preview_sdr_bundle(dir: &Path) -> Result<Box<[u8]>, PackError> {
    let [ps] = read_fixed(dir, Layout::PreviewSdr)?;
    Ok(ps)
}
pub fn verify_preview_sdr_slices<'a>(
    manifest: &[u8],
    preview_sdr_ps: &'a [u8],
) -> Result<&'a [u8], PackError> {
    check_embedded(Layout::PreviewSdr, manifest, &[preview_sdr_ps])?;
    Ok(preview_sdr_ps)
}

#[derive(Debug)]
pub struct ExposurePack<T = Box<[u8]>> {
    pub histogram_cs: T,
    pub reset_cs: T,
    pub adapt_cs: T,
    pub preview_ps: T,
}
/// Verified GPU programs in phase order. Reset never needs a dummy previous image.
pub fn verify_exposure_bundle(dir: &Path) -> Result<ExposurePack, PackError> {
    let [histogram_cs, reset_cs, adapt_cs, preview_ps] = read_fixed(dir, Layout::AutoExposure)?;
    Ok(ExposurePack {
        histogram_cs,
        reset_cs,
        adapt_cs,
        preview_ps,
    })
}
pub fn verify_exposure_slices<'a>(
    manifest: &[u8],
    histogram_cs: &'a [u8],
    reset_cs: &'a [u8],
    adapt_cs: &'a [u8],
    preview_ps: &'a [u8],
) -> Result<ExposurePack<&'a [u8]>, PackError> {
    check_embedded(
        Layout::AutoExposure,
        manifest,
        &[histogram_cs, reset_cs, adapt_cs, preview_ps],
    )?;
    Ok(ExposurePack {
        histogram_cs,
        reset_cs,
        adapt_cs,
        preview_ps,
    })
}
