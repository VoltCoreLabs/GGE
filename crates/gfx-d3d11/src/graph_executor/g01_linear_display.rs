//! Additive owned split G01. Exact current tone-linear producer, optional
//! current grade on its actual output, and a single final encode/HUD MRT.
//! Source semantics are explicit owned adapter authority. Paired validity is
//! not optional, and no display or GPU completion follows from submission.
use super::*;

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
fn registered<'a>(
    plan: &CheckedExecutionPlan,
    pass: PassId,
    recipes: &[PassRecipe<'a>],
) -> Option<PassRecipe<'a>> {
    recipes
        .iter()
        .find(|r| r.key() == (plan.id(), pass))
        .copied()
}
pub(super) fn tone_writer(
    plan: &CheckedExecutionPlan,
    id: ResourceId,
    recipes: &[PassRecipe<'_>],
) -> Option<PassId> {
    let p = writer(plan, id)?;
    let selected = registered(plan, p.id(), recipes)?;
    let output = match (selected, p.ports()) {
        (PassRecipe::ToneLinearNeutral(_), [_, out])
        | (PassRecipe::ToneLinearAuto(_), [_, _, out]) => out,
        _ => return None,
    };
    (output.id == id
        && output.role == PortRole::Write
        && output.shape.domain == Domain::DisplayLinearRec709)
        .then_some(p.id())
}
fn linear_lineage(
    plan: &CheckedExecutionPlan,
    id: ResourceId,
    recipes: &[PassRecipe<'_>],
) -> Option<(PassId, Option<PassId>)> {
    if let Some(tone) = tone_writer(plan, id, recipes) {
        return Some((tone, None));
    }
    let grade = writer(plan, id)?;
    let Some(PassRecipe::DisplayColorGrade(_)) = registered(plan, grade.id(), recipes) else {
        return None;
    };
    let [input, out] = grade.ports() else {
        return None;
    };
    if input.role != PortRole::Read
        || out.role != PortRole::Write
        || out.id != id
        || input.shape.domain != Domain::DisplayLinearRec709
        || out.shape != input.shape
    {
        return None;
    }
    Some((tone_writer(plan, input.id, recipes)?, Some(grade.id())))
}
pub(super) fn check_recipe(
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    selected: PassRecipe<'_>,
    r: GraphicsRecipe<'_>,
    recipes: &[PassRecipe<'_>],
    extent: [u32; 2],
) -> Result<(), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    if r.vertex_reads != 0
        || !r.vertex_classes.is_empty()
        || !r.pixel_classes.is_empty()
        || !r.vertex_constants.is_empty()
        || !r.pixel_constants.is_empty()
        || !r.vertex_samplers.is_empty()
        || !r.pixel_samplers.is_empty()
        || extent.into_iter().any(|v| !(1..=4096).contains(&v))
        || extent[0].checked_mul(extent[1]).is_none_or(|n| n > 262144)
    {
        return Err(error);
    }
    let exact = |p: &PlannedPort, role: PortRole, format: Format, domain: Domain| {
        p.role == role
            && p.shape.format == format
            && p.shape.domain == domain
            && p.shape.samples == 1
            && [p.shape.width, p.shape.height] == extent
    };
    let private = |id| {
        matches!(
            storage(plan, id),
            Some(Storage::Retained | Storage::Transient)
        )
    };
    let hdr = |p: &PlannedPort| {
        exact(
            p,
            PortRole::Read,
            Format::Rgba32Float,
            Domain::SceneLinearRec709,
        ) && matches!(
            storage(plan, p.id),
            // Split G01 admits only the current explicitly qualified owner input.
            // Ordinary internal HDR is not an implicit Bloom/AO/GI/SSR route.
            Some(Storage::Input { .. })
        )
    };
    let linear_out = |p: &PlannedPort| {
        exact(
            p,
            PortRole::Write,
            Format::Rgba32Float,
            Domain::DisplayLinearRec709,
        ) && private(p.id)
    };
    let linear_read = |p: &PlannedPort| {
        exact(
            p,
            PortRole::Read,
            Format::Rgba32Float,
            Domain::DisplayLinearRec709,
        ) && private(p.id)
            && linear_lineage(plan, p.id, recipes).is_some()
    };
    let pair = |display: &PlannedPort, marker: &PlannedPort| {
        exact(display,PortRole::Write,Format::Rgba8Unorm,Domain::DisplayEncodedSrgb)
            && exact(marker,PortRole::Write,Format::R32Uint,Domain::G01LinearValidity)
            && private(display.id)&&private(marker.id)
            // No encoded-only export/another branch without its validity.
            && plan.exports().eq([display.id,marker.id])
    };
    let valid = match (selected, pass.ports()) {
        (PassRecipe::ToneLinearNeutral(_), [base, out]) => hdr(base) && linear_out(out),
        (PassRecipe::ToneLinearAuto(_), [base, meter, out]) => {
            hdr(base)
                && linear_out(out)
                && meter.role == PortRole::Read
                && meter.shape.is_exposure_meter()
                && storage(plan, meter.id) == Some(Storage::NextHistory)
                && super::g01_display::meter_source(plan, meter.id, recipes)
                    == Some((base.id, base.shape))
        }
        (PassRecipe::LinearEncode(_), [linear, display, marker]) => {
            linear_read(linear) && pair(display, marker)
        }
        (PassRecipe::LinearHudEncode(_), [linear, hud, display, marker]) => {
            linear_read(linear)
                && exact(
                    hud,
                    PortRole::Read,
                    Format::Rgba8Unorm,
                    Domain::G01HudDisplay,
                )
                && matches!(storage(plan, hud.id), Some(Storage::Input { .. }))
                && pair(display, marker)
        }
        _ => false,
    };
    if valid { Ok(()) } else { Err(error) }
}
/// Within one split plan exactly one tone-linear and one final encoder, with
/// optional single current grade on this producer. No orphan grade/tone,
/// unrelated meter, old fused encode/HUD or encoded-only "valid" receipt.
pub(super) fn check_plan(
    plan: &CheckedExecutionPlan,
    recipes: &[PassRecipe<'_>],
) -> Result<(), GraphError> {
    let mut tone = None;
    let mut final_encode = None;
    let mut grade = None;
    let mut grade_count = 0;
    let mut hist = 0;
    let mut resolve = 0;
    let mut old_fused = false;
    for r in recipes.iter().filter(|r| r.key().0 == plan.id()) {
        let pass = r.key().1;
        match r {
            PassRecipe::ToneLinearNeutral(_) | PassRecipe::ToneLinearAuto(_) => {
                if tone
                    .replace((pass, matches!(r, PassRecipe::ToneLinearAuto(_))))
                    .is_some()
                {
                    return Err(GraphError::InvalidRecipe(plan.id(), pass));
                }
            }
            PassRecipe::LinearEncode(_) | PassRecipe::LinearHudEncode(_) => {
                if final_encode.replace(pass).is_some() {
                    return Err(GraphError::InvalidRecipe(plan.id(), pass));
                }
            }
            PassRecipe::DisplayColorGrade(_) => {
                grade_count += 1;
                grade = Some(pass);
            }
            PassRecipe::LuminanceHistogram(_) => hist += 1,
            PassRecipe::ExposureResolve(_) => resolve += 1,
            PassRecipe::ExposurePreview(_) | PassRecipe::HudComposite(_) => old_fused = true,
            _ => {}
        }
    }
    if tone.is_none() && final_encode.is_none() {
        return Ok(());
    }
    let error = GraphError::InvalidRecipe(
        plan.id(),
        tone.map(|v| v.0).or(final_encode).expect("split passes"),
    );
    let (Some((tone, auto)), Some(final_pass)) = (tone, final_encode) else {
        return Err(error);
    };
    if old_fused || grade_count > 1 || (hist, resolve) != if auto { (1, 1) } else { (0, 0) } {
        return Err(error);
    }
    let final_pass = plan
        .passes()
        .iter()
        .find(|p| p.id() == final_pass)
        .ok_or(error)?;
    let source = final_pass.ports().first().ok_or(error)?.id;
    if linear_lineage(plan, source, recipes) != Some((tone, grade)) {
        return Err(error);
    }
    Ok(())
}
