//! Gate for GGE's own SDR preview. No game adapter, graphics API call, or frame-graph trust is
//! implied here. Provenance is supplied by the owning producer, never inferred from pixel values
//! or format, and never obtained from a preset. The caller must describe the actual views.
use std::num::NonZeroU64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameKey {
    pub device_generation: NonZeroU64,
    pub frame_id: NonZeroU64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewFormat {
    Rgba32Float,
    Rgba8Unorm,
    Rgba8Srgb,
    Other,
}
/// Within a device generation each resource has a stable, nonzero logical identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct View {
    pub resource: NonZeroU64,
    pub format: ViewFormat,
    pub extent: [u32; 2],
    pub samples: u32,
    pub mip_level: u32,
    pub array_slice: u32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProducerStage {
    OwnedPreUiSceneLinearRec709,
    OwnedAlreadyEncodedSrgb,
    PostUiOrUnknown,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Evidence {
    pub frame: FrameKey,
    pub proven_view: View,
    pub stage: ProducerStage,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    MasterOffOriginal,
    AlreadyEncodedOriginal,
    DrawNeutralSdr,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    NoEvidence,
    StaleFrame,
    WrongResource,
    WrongView,
    UnknownOrPostUi,
    UnsupportedSource,
    UnsupportedTarget,
    SameResource,
}

/// The two Original paths are not draws or conversions. Return the actual upstream resource.
/// When refused, do not draw, do not claim a display image, do not fall back to another shader.
pub fn select(
    enabled: bool,
    frame: FrameKey,
    proof: Option<Evidence>,
    source: View,
    target: View,
) -> Result<Action, Refusal> {
    if !enabled {
        return Ok(Action::MasterOffOriginal);
    }
    if verified_stage(frame, proof, source)? == ProducerStage::OwnedAlreadyEncodedSrgb {
        return Ok(Action::AlreadyEncodedOriginal);
    }
    if target.resource == source.resource {
        return Err(Refusal::SameResource);
    }
    if target.format != ViewFormat::Rgba8Unorm
        || target.extent != source.extent
        || target.samples != 1
        || target.mip_level != 0
        || target.array_slice != 0
    {
        return Err(Refusal::UnsupportedTarget);
    }
    Ok(Action::DrawNeutralSdr)
}

pub(crate) fn verified_stage(
    frame: FrameKey,
    proof: Option<Evidence>,
    source: View,
) -> Result<ProducerStage, Refusal> {
    let proof = proof.ok_or(Refusal::NoEvidence)?;
    if proof.frame != frame {
        return Err(Refusal::StaleFrame);
    }
    if proof.proven_view.resource != source.resource {
        return Err(Refusal::WrongResource);
    }
    if proof.proven_view != source {
        return Err(Refusal::WrongView);
    }
    if proof.stage == ProducerStage::PostUiOrUnknown {
        return Err(Refusal::UnknownOrPostUi);
    }
    if source.extent.contains(&0)
        || source.samples != 1
        || source.mip_level != 0
        || source.array_slice != 0
    {
        return Err(Refusal::UnsupportedSource);
    }
    match (proof.stage, source.format) {
        (ProducerStage::OwnedAlreadyEncodedSrgb, ViewFormat::Rgba8Unorm)
        | (ProducerStage::OwnedPreUiSceneLinearRec709, ViewFormat::Rgba32Float) => Ok(proof.stage),
        _ => Err(Refusal::UnsupportedSource),
    }
}
