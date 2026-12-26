//! Closed actual pre-HUD G01 preview and separately display-referred HUD
//! recipe provenance. Graph checks actual ordered ports and registered writer
//! lineage. Exact original shader bytecode/full finite inputs remain the
//! explicitly qualified owned adapter's responsibility.
use super::*;

fn ordinary_extent(shape: Shape, extent: [u32; 2], format: Format, domain: Domain) -> bool {
    shape.format == format
        && shape.domain == domain
        && shape.samples == 1
        && [shape.width, shape.height] == extent
}
fn storage(plan: &CheckedExecutionPlan, id: ResourceId) -> Option<Storage> {
    plan.resources()
        .iter()
        .find(|r| r.resource.id == id)
        .map(|p| p.resource.storage)
}
fn writer(plan: &CheckedExecutionPlan, id: ResourceId) -> Option<&PlannedPass> {
    plan.passes().iter().find(|p| {
        p.ports()
            .iter()
            .any(|v| v.id == id && v.role == PortRole::Write)
    })
}
fn registered_for<'a>(
    plan: &CheckedExecutionPlan,
    id: PassId,
    recipes: &[PassRecipe<'a>],
) -> Option<PassRecipe<'a>> {
    recipes.iter().find(|r| r.key() == (plan.id(), id)).copied()
}
fn qualified_fullscreen(r: GraphicsRecipe<'_>) -> bool {
    r.vertex_reads == 0
        && r.vertex_classes.is_empty()
        && r.pixel_classes.is_empty()
        && r.vertex_constants.is_empty()
        && r.pixel_constants.is_empty()
        && r.vertex_samplers.is_empty()
        && r.pixel_samplers.is_empty()
}
// Check the actual current next-meter writer and its actual histogram writer.
// A previous meter, separate valid histogram/resolve from another HDR source,
// or a generic compatible float texture never becomes this preview authority.
pub(super) fn meter_source(
    plan: &CheckedExecutionPlan,
    meter: ResourceId,
    recipes: &[PassRecipe<'_>],
) -> Option<(ResourceId, Shape)> {
    if storage(plan, meter) != Some(Storage::NextHistory) {
        return None;
    }
    let resolve = writer(plan, meter)?;
    if !matches!(
        registered_for(plan, resolve.id(), recipes),
        Some(PassRecipe::ExposureResolve(_))
    ) {
        return None;
    }
    let bins = match resolve.ports() {
        [bins, out] | [bins, _, out]
            if out.id == meter
                && out.role == PortRole::Write
                && out.shape.is_exposure_meter()
                && bins.role == PortRole::Read
                && bins.shape.is_histogram() =>
        {
            bins
        }
        _ => return None,
    };
    let histogram = writer(plan, bins.id)?;
    if !matches!(
        registered_for(plan, histogram.id(), recipes),
        Some(PassRecipe::LuminanceHistogram(_))
    ) {
        return None;
    }
    match histogram.ports() {
        [source, out]
            if source.role == PortRole::Read
                && source.shape.domain == Domain::SceneLinearRec709
                && out.id == bins.id
                && out.role == PortRole::Write
                && out.shape.is_histogram() =>
        {
            Some((source.id, source.shape))
        }
        _ => None,
    }
}
/// A history key denotes one original logical HDR stream across all selected
/// variants. Same meter shape and key alone cannot rebind old meter authority to an
/// independent stream; actual frame resources can still evolve on that stream.
pub(super) type Lineage = (HistoryLink, ResourceId, Shape);
pub(super) fn check_meter_lineage(
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    recipes: &[PassRecipe<'_>],
    lineages: &mut Vec<Lineage>,
) -> Result<(), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let out = pass.ports().last().ok_or(error)?;
    let (hdr, shape) = meter_source(plan, out.id, recipes).ok_or(error)?;
    let link = plan
        .history()
        .iter()
        .find(|h| h.link.next == out.id)
        .map(|h| h.link)
        .ok_or(error)?;
    if let Some(old) = lineages.iter().find(|(old, _, _)| old.key == link.key) {
        if *old != (link, hdr, shape) {
            return Err(error);
        }
    } else {
        lineages.push((link, hdr, shape));
    }
    Ok(())
}
pub(super) fn check_exposure_display(
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    selected: PassRecipe<'_>,
    r: GraphicsRecipe<'_>,
    recipes: &[PassRecipe<'_>],
    extent: [u32; 2],
) -> Result<(), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    if !qualified_fullscreen(r) || extent.into_iter().any(|v| !(1..=4096).contains(&v)) {
        return Err(error);
    }
    let read = |port: &PlannedPort, format, domain| {
        port.role == PortRole::Read && ordinary_extent(port.shape, extent, format, domain)
    };
    let write = |port: &PlannedPort, domain| {
        port.role == PortRole::Write
            && ordinary_extent(port.shape, extent, Format::Rgba8Unorm, domain)
            && matches!(
                storage(plan, port.id),
                Some(Storage::Retained | Storage::Transient)
            )
    };
    let meter_read = |port: &PlannedPort| {
        port.role == PortRole::Read
            && port.shape.is_exposure_meter()
            && storage(plan, port.id) == Some(Storage::NextHistory)
    };
    match selected {
        PassRecipe::ExposurePreview(_) => {
            let [hdr, meter, display] = pass.ports() else {
                return Err(error);
            };
            if !read(hdr, Format::Rgba32Float, Domain::SceneLinearRec709)
                || !meter_read(meter)
                || (!write(display, Domain::DisplayEncodedSrgb)
                    && !write(display, Domain::G01SceneDisplay))
                || meter_source(plan, meter.id, recipes) != Some((hdr.id, hdr.shape))
            {
                return Err(error);
            }
        }
        PassRecipe::HudComposite(_) => {
            let [scene, hud, meter, hdr, display] = pass.ports() else {
                return Err(error);
            };
            if !read(scene, Format::Rgba8Unorm, Domain::G01SceneDisplay)
                || !read(hud, Format::Rgba8Unorm, Domain::G01HudDisplay)
                || !matches!(storage(plan, hud.id), Some(Storage::Input { .. }))
                || !meter_read(meter)
                || !read(hdr, Format::Rgba32Float, Domain::SceneLinearRec709)
                || !write(display, Domain::DisplayEncodedSrgb)
                || meter_source(plan, meter.id, recipes) != Some((hdr.id, hdr.shape))
            {
                return Err(error);
            }
            let Some(preview) = writer(plan, scene.id) else {
                return Err(error);
            };
            if !matches!(
                registered_for(plan, preview.id(), recipes),
                Some(PassRecipe::ExposurePreview(_))
            ) || !matches!(preview.ports(),[pb,pm,po] if pb.id==hdr.id&&pm.id==meter.id&&po.id==scene.id)
            {
                return Err(error);
            }
        }
        _ => return Err(error),
    }
    Ok(())
}
