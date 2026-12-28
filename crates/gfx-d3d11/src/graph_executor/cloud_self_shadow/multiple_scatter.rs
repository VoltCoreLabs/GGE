//! Closed same-owner three-pass current cloud redistribution route. The
//! old native 144/160-byte pair, input pins and one-use proof are unchanged.
use super::*;
use gge_shader_pack::cloud::multiple_scatter::{
    CONSTANT_BYTES as MULTIPLE_BYTES, Work as MultipleWork,
};

pub struct CloudMultipleScatterConstants {
    single: CloudSelfShadowConstants,
    buffer: [Option<ID3D11Buffer>; 1],
}
impl CloudMultipleScatterConstants {
    /// # Safety
    /// Actual legitimate owner-thread serialized immediate context.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, CloudSelfShadowControlError> {
        let single = unsafe { CloudSelfShadowConstants::new(context, epoch, extent) }?;
        let d = n(unsafe { context.GetDevice() })?;
        let mut cb = None;
        n(unsafe {
            d.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: MULTIPLE_BYTES as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut cb),
            )
        })?;
        n(unsafe { d.GetDeviceRemovedReason() })?;
        Ok(Self {
            single,
            buffer: [Some(cb.ok_or(CloudSelfShadowControlError::MissingBuffer)?)],
        })
    }
    /// # Safety
    /// Same exact serialized current owned source/rays, camera and weather as
    /// the actual old single-shadow pair. No independent retag or native writes.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        work: MultipleWork,
        inputs: CloudSelfShadowNativeInputs<'_>,
    ) -> Result<(), CloudSelfShadowControlError> {
        drop(self.single.current.replace(None));
        let result = (|| {
            let bytes = work
                .constants()
                .map_err(|_| CloudSelfShadowControlError::InvalidControls)?;
            // This exact private old holder authorizes only the same actual
            // original two shaders, work, source/rays and epoch/submission.
            unsafe {
                self.single
                    .update(context, epoch, submission, work.single(), inputs)
            }?;
            let d = n(unsafe { context.GetDevice() })?;
            n(unsafe { d.GetDeviceRemovedReason() })?;
            unsafe {
                context.UpdateSubresource(
                    self.buffer[0]
                        .as_ref()
                        .expect("private exact 176-byte cloud redistribution CB"),
                    0,
                    None,
                    bytes.as_ptr().cast(),
                    0,
                    0,
                )
            };
            n(unsafe { d.GetDeviceRemovedReason() })?;
            Ok(())
        })();
        // No independently usable old proof on failed extra native upload.
        if result.is_err() {
            drop(self.single.current.replace(None));
        }
        result
    }
}
/// Legitimate owner selects the actual verified old march/single shadow and
/// distinct redistribution programs. COM identity does not authenticate DXBC.
#[derive(Clone, Copy)]
pub struct CloudMultipleScatterRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a CloudMultipleScatterConstants,
}
#[allow(
    clippy::too_many_arguments,
    reason = "exact current native three-writer chain and same private owner"
)]
pub(in crate::graph_executor) fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    selected: PassRecipe<'a>,
    r: CloudMultipleScatterRecipe<'a>,
    registered: &[PassRecipe<'a>],
) -> Result<(ComputeRecipe<'a>, [u32; 3], Option<super::Registration<'a>>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let owner = &r.constants.single;
    let e = owner.extent;
    if !extent_valid(e)
        || epoch != owner.epoch
        || identity(context)? != owner.context
        || identity(device)? != owner.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
        || plan.passes().len() != 3
        || !plan.history().is_empty()
    {
        return Err(error);
    }
    let read = |p, domain| input(plan, p, domain, e);
    let sc = |p, domain, role| scratch(plan, p, domain, e, role);
    let first_domains = [
        Domain::CloudSelfShadowBaselineColor,
        Domain::CloudSelfShadowBaselineScatterT,
        Domain::CloudSelfShadowBaselineGeometry,
    ];
    let single_domains = [
        Domain::CloudMultipleScatterSingleColor,
        Domain::CloudMultipleScatterSingleScatterT,
        Domain::CloudMultipleScatterSingleDiagnostic,
    ];
    let (buffer, size, registration) = match selected {
        PassRecipe::CloudMultipleScatterBaseline(_) => {
            let [base, ray, c, s, g] = pass.ports() else {
                return Err(error);
            };
            if !read(base, Domain::SceneLinearRec709)
                || !read(ray, Domain::CloudRayDepth)
                || [c, s, g]
                    .into_iter()
                    .zip(first_domains)
                    .any(|(p, d)| !sc(p, d, PortRole::Write))
            {
                return Err(error);
            }
            (&owner.baseline, cloud_temporal::CLOUD_VOLUME_BYTES, None)
        }
        PassRecipe::CloudMultipleScatterSingle(_) => {
            let [base, ray, first_c, first_s, first_g, c, s, diag] = pass.ports() else {
                return Err(error);
            };
            if !read(base, Domain::SceneLinearRec709)
                || !read(ray, Domain::CloudRayDepth)
                || [first_c, first_s, first_g]
                    .into_iter()
                    .zip(first_domains)
                    .any(|(p, d)| !sc(p, d, PortRole::Read))
                || [c, s, diag]
                    .into_iter()
                    .zip(single_domains)
                    .any(|(p, d)| !sc(p, d, PortRole::Write))
            {
                return Err(error);
            }
            (&owner.buffer, super::CONSTANT_BYTES, None)
        }
        PassRecipe::CloudMultipleScatter(_) => {
            let [
                base,
                ray,
                first_c,
                first_s,
                first_g,
                single_c,
                single_s,
                diag,
                out,
                scatter,
            ] = pass.ports()
            else {
                return Err(error);
            };
            if !read(base, Domain::SceneLinearRec709)
                || !read(ray, Domain::CloudRayDepth)
                || [first_c, first_s, first_g]
                    .into_iter()
                    .zip(first_domains)
                    .any(|(p, d)| !sc(p, d, PortRole::Read))
                || [single_c, single_s, diag]
                    .into_iter()
                    .zip(single_domains)
                    .any(|(p, d)| !sc(p, d, PortRole::Read))
                || !sc(out, Domain::SceneLinearRec709, PortRole::Write)
                || !sc(
                    scatter,
                    Domain::CloudMultipleScatterScatterT,
                    PortRole::Write,
                )
                || !plan.exports().eq([out.id])
            {
                return Err(error);
            }
            let baseline = writer(plan, first_c.id).ok_or(error)?;
            let single = writer(plan, single_c.id).ok_or(error)?;
            let [bbase, bray, bc, bs, bg] = baseline.ports() else {
                return Err(error);
            };
            let [sbase, sray, sbc, sbs, sbg, sc0, ss0, sd] = single.ports() else {
                return Err(error);
            };
            if [
                bbase.id, bray.id, bc.id, bs.id, bg.id, sbase.id, sray.id, sbc.id, sbs.id, sbg.id,
                sc0.id, ss0.id, sd.id,
            ] != [
                base.id,
                ray.id,
                first_c.id,
                first_s.id,
                first_g.id,
                base.id,
                ray.id,
                first_c.id,
                first_s.id,
                first_g.id,
                single_c.id,
                single_s.id,
                diag.id,
            ] || [first_s, first_g]
                .into_iter()
                .any(|p| writer(plan, p.id).map(PlannedPass::id) != Some(baseline.id()))
                || [single_s, diag]
                    .into_iter()
                    .any(|p| writer(plan, p.id).map(PlannedPass::id) != Some(single.id()))
            {
                return Err(error);
            }
            let Some(PassRecipe::CloudMultipleScatterBaseline(b)) = registered
                .iter()
                .find(|v| v.key() == (plan.id(), baseline.id()))
                .copied()
            else {
                return Err(error);
            };
            let Some(PassRecipe::CloudMultipleScatterSingle(s)) = registered
                .iter()
                .find(|v| v.key() == (plan.id(), single.id()))
                .copied()
            else {
                return Err(error);
            };
            if !std::ptr::eq(b.constants, r.constants)
                || !std::ptr::eq(s.constants, r.constants)
                || identity(b.shader)? == identity(s.shader)?
                || identity(b.shader)? == identity(r.shader)?
                || identity(s.shader)? == identity(r.shader)?
            {
                return Err(error);
            }
            // The final closed chain registers the original canonical input
            // proof exactly once, consumed by the existing native admission.
            (
                &r.constants.buffer,
                MULTIPLE_BYTES,
                Some(super::Registration {
                    plan: plan.id(),
                    pass: pass.id(),
                    source: base.id,
                    rays: ray.id,
                    constants: owner,
                }),
            )
        }
        _ => return Err(error),
    };
    let cb = buffer[0].as_ref().ok_or(error)?;
    let mut desc = D3D11_BUFFER_DESC::default();
    unsafe { cb.GetDesc(&mut desc) };
    if desc.ByteWidth != size as u32
        || desc.Usage != D3D11_USAGE_DEFAULT
        || desc.BindFlags != D3D11_BIND_CONSTANT_BUFFER.0 as u32
        || desc.CPUAccessFlags != 0
        || desc.MiscFlags != 0
        || desc.StructureByteStride != 0
        || !same(device, &native(unsafe { cb.GetDevice() })?)?
    {
        return Err(error);
    }
    Ok((
        ComputeRecipe {
            plan: r.plan,
            pass: r.pass,
            shader: r.shader,
            classes: &[],
            constants: buffer,
            samplers: &[],
            threads: [8, 8],
        },
        [e[0].div_ceil(8), e[1].div_ceil(8), 1],
        registration,
    ))
}
pub(in crate::graph_executor) fn check_family(
    registered: &[PassRecipe<'_>],
) -> Result<(), GraphError> {
    let counts = [
        registered
            .iter()
            .filter(|r| matches!(r, PassRecipe::CloudMultipleScatterBaseline(_)))
            .count(),
        registered
            .iter()
            .filter(|r| matches!(r, PassRecipe::CloudMultipleScatterSingle(_)))
            .count(),
        registered
            .iter()
            .filter(|r| matches!(r, PassRecipe::CloudMultipleScatter(_)))
            .count(),
    ];
    if counts != [0; 3]
        && (counts != [1; 3]
            || registered.len() != 3
            || registered
                .iter()
                .any(|r| r.key().0 != registered[0].key().0))
    {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
