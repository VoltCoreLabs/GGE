//! Narrow requested-v2 preparation for the existing owned reference paths.
//!
//! This codec-level policy only selects intent. In particular it never grants
//! game/runtime capability, supplies a camera, chooses a hardware budget,
//! supplies a fog medium, or acknowledges a submitted frame. Native owners
//! must separately qualify their source and actual consumer boundary.
use crate::{Effects, Preset, SCHEMA_VERSION, ToneMapping};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SchemaRefusal;
fn effects(preset: &Preset) -> Result<&Effects, SchemaRefusal> {
    if preset.schema_version() != SCHEMA_VERSION {
        return Err(SchemaRefusal);
    }
    preset.effects().ok_or(SchemaRefusal)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AoRoute {
    Original,
    Active { strength: f32 },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AoRefusal {
    Schema,
    InvalidIntensity,
    UnrepresentableStrength,
}
/// A positive requested AO intensity has to produce a positive normal SM5
/// binary32 control. The caller supplies the actual geometry and separate
/// radius/bias/kernel. A positive underflow is a refusal, not original intent.
pub fn ao(preset: &Preset) -> Result<AoRoute, AoRefusal> {
    let ao = &effects(preset).map_err(|_| AoRefusal::Schema)?.ao;
    if !preset.master_requested() || !ao.enabled {
        return Ok(AoRoute::Original);
    }
    let intensity = ao.intensity;
    let bits = intensity.to_bits();
    let magnitude = bits & 0x7fff_ffff_ffff_ffff;
    if (bits >> 63 != 0 && magnitude != 0) || !intensity.is_finite() || intensity > 1. {
        return Err(AoRefusal::InvalidIntensity);
    }
    if magnitude == 0 {
        return Ok(AoRoute::Original);
    }
    let strength = intensity as f32;
    if !strength.is_normal() || !(0. ..=1.).contains(&strength) {
        return Err(AoRefusal::UnrepresentableStrength);
    }
    Ok(AoRoute::Active { strength })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExposureRoute {
    Original,
    Auto,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExposureRefusal {
    Schema,
    UnsupportedToneMapping,
}
/// The already-qualified owned G01 reference recipe supports Auto only.
/// Active Neutral must refuse; master/post off selects original irrespective
/// of the stored tone mode. History cold/warm is the native owner's decision.
pub fn auto_exposure(preset: &Preset) -> Result<ExposureRoute, ExposureRefusal> {
    let post = &effects(preset).map_err(|_| ExposureRefusal::Schema)?.post;
    if !preset.master_requested() || !post.enabled {
        return Ok(ExposureRoute::Original);
    }
    match post.tone_mapping {
        ToneMapping::Auto => Ok(ExposureRoute::Auto),
        ToneMapping::Neutral => Err(ExposureRefusal::UnsupportedToneMapping),
    }
}

/// Explicit owned post peer intent; this does not change the Auto-only
/// reference and combined paths or grant a native source/capability.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PostRoute {
    Original,
    Auto,
    Neutral,
}
pub fn post(preset: &Preset) -> Result<PostRoute, SchemaRefusal> {
    let post = &effects(preset)?.post;
    Ok(if !preset.master_requested() || !post.enabled {
        PostRoute::Original
    } else {
        match post.tone_mapping {
            ToneMapping::Auto => PostRoute::Auto,
            ToneMapping::Neutral => PostRoute::Neutral,
        }
    })
}

/// The v2 fog toggle only permits consideration of the owner's independently
/// supplied participating medium. No density or steps are provided by v2.
pub fn fog_requested(preset: &Preset) -> Result<bool, SchemaRefusal> {
    let fog = &effects(preset)?.fog;
    Ok(preset.master_requested() && fog.enabled)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CloudsRoute {
    Original,
    /// Explicit normalized coverage multiplier; not a measured sky percentage,
    /// inferred weather type, quality tier, or actual game capability.
    Active {
        coverage: f64,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloudsRefusal {
    Schema,
    InvalidCoverage,
}
/// Only request known owner weather coverage. The consumer must separately
/// resolve binary32 effective coverage and qualify its actual native inputs.
pub fn clouds(preset: &Preset) -> Result<CloudsRoute, CloudsRefusal> {
    let clouds = &effects(preset).map_err(|_| CloudsRefusal::Schema)?.clouds;
    if !preset.master_requested() || !clouds.enabled {
        return Ok(CloudsRoute::Original);
    }
    let coverage = clouds.coverage;
    if !(0. ..=1.).contains(&coverage) {
        return Err(CloudsRefusal::InvalidCoverage);
    }
    Ok(if coverage == 0. {
        CloudsRoute::Original
    } else {
        CloudsRoute::Active { coverage }
    })
}

/// Only the v2 G09 toggle. The owner separately supplies actual weather,
/// surface/background geometry, light and both optical strength controls.
pub fn water_wetness_requested(preset: &Preset) -> Result<bool, SchemaRefusal> {
    let water = &effects(preset)?.water_wetness;
    Ok(preset.master_requested() && water.enabled)
}

/// Only the v2 G10 toggle. Material/skin classification, lighting and
/// strength are independent owner evidence, never inferred from the preset.
pub fn materials_requested(preset: &Preset) -> Result<bool, SchemaRefusal> {
    let material = &effects(preset)?.materials;
    Ok(preset.master_requested() && material.enabled)
}

/// Only the v2 G06 toggle; the native owner supplies the actual directional
/// light, caster/receiver masks, distance, thickness, strength and ray budget.
pub fn contact_shadows_requested(preset: &Preset) -> Result<bool, SchemaRefusal> {
    let contact = &effects(preset)?.contact_shadows;
    Ok(preset.master_requested() && contact.enabled)
}
