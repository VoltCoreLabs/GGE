//! One exact current owned surface producer for existing AO, diffuse and
//! reflection readers. Structural native recipe only: the legitimate owner
//! still attests the actual trusted full-write shader and geometry convention.
use super::*;

pub(super) fn check_geometry(
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    recipe: GraphicsRecipe<'_>,
    extent: [u32; 2],
) -> Result<(), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    // Four actual ordered MRTs followed by actual forward D32; no reads,
    // implicit source inference, alternate role tags or arbitrary geometry.
    let [normal, motion, material, albedo, depth] = pass.ports() else {
        return Err(error);
    };
    let storage = |id| {
        plan.resources()
            .iter()
            .find(|r| r.resource.id == id)
            .map(|r| r.resource.storage)
    };
    if [normal, motion, material, albedo, depth]
        .into_iter()
        .zip([
            Domain::WorldNormalAndValid,
            Domain::UvMotionStatus,
            Domain::ReflectionMaterial,
            Domain::DiffuseAlbedo,
            Domain::DeviceDepthLess,
        ])
        .any(|(port, domain)| {
            port.role != PortRole::Write
                || port.shape.domain != domain
                || port.shape.samples != 1
                || [port.shape.width, port.shape.height] != extent
                || port.shape.format
                    != if domain == Domain::DeviceDepthLess {
                        Format::R32DepthFamily
                    } else {
                        Format::Rgba32Float
                    }
        })
        || [normal, material, albedo, depth]
            .iter()
            .any(|port| storage(port.id) != Some(Storage::NextHistory))
        || !matches!(
            storage(motion.id),
            Some(Storage::Transient | Storage::Retained)
        )
        || recipe.vertex_reads != 0
        || !recipe.vertex_classes.is_empty()
        || !recipe.pixel_classes.is_empty()
        || !recipe.vertex_samplers.is_empty()
        || !recipe.pixel_samplers.is_empty()
        || !recipe.vertex_constants.is_empty()
        || extent.iter().any(|v| !(1..=4096).contains(v))
        || extent[0].checked_mul(extent[1]).is_none_or(|n| n > 262144)
    {
        return Err(error);
    }
    // Distinct exact D32/normal/material/albedo history pairs are checked by
    // CheckedExecutionPlan and the existing per-reader lineage rules. Native
    // actual backing/device/descriptor/alias and state admission still happen
    // on every frame via the original GraphExecutor and PassScope.
    Ok(())
}
