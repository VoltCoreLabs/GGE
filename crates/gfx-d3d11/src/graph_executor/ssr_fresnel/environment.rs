//! Closed same-owner current environment presentation. The actual old
//! trace/resolve/Fresnel programs are unchanged and remain unweighted history.
use super::*;
use gge_shader_pack::ssr::environment::{CONSTANT_BYTES, Work as EnvironmentWork};
use std::cell::RefCell;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SsrEnvironmentControlError {
    Reference(SsrFresnelControlError),
    InvalidInputs,
    InvalidControls,
    Native(i32),
    MissingBuffer,
}
fn native_error<T>(v: windows::core::Result<T>) -> Result<T, SsrEnvironmentControlError> {
    v.map_err(|e| SsrEnvironmentControlError::Native(e.code().0))
}
#[derive(Clone, Copy)]
pub struct SsrEnvironmentNativeInput<'a> {
    pub texture: &'a ID3D11Texture2D,
    pub srv: &'a ID3D11ShaderResourceView,
}
struct Pin {
    texture: IUnknown,
    srv: IUnknown,
}
struct Uploaded {
    submission: u64,
    pins: [Pin; 2],
}
/// Private same current old48/64 and new160 b0. The explicit current
/// original/F0 loans are pinned independently of the authored six-axis light.
pub struct SsrEnvironmentConstants {
    reference: SsrFresnelConstants,
    values: [Option<ID3D11Buffer>; 1],
    last_attempt: Cell<Option<u64>>,
    current: RefCell<Option<Uploaded>>,
}
fn shape(e: [u32; 2], domain: Domain, format: Format) -> Shape {
    Shape {
        width: e[0],
        height: e[1],
        samples: 1,
        domain,
        format,
    }
}
impl SsrEnvironmentConstants {
    /// # Safety
    /// Actual serialized legitimate owner-thread immediate context.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, SsrEnvironmentControlError> {
        let reference = unsafe { SsrFresnelConstants::new(context, epoch, extent) }
            .map_err(SsrEnvironmentControlError::Reference)?;
        let d = native_error(unsafe { context.GetDevice() })?;
        let mut cb = None;
        native_error(unsafe {
            d.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: CONSTANT_BYTES as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut cb),
            )
        })?;
        native_error(unsafe { d.GetDeviceRemovedReason() })?;
        Ok(Self {
            reference,
            values: [Some(cb.ok_or(SsrEnvironmentControlError::MissingBuffer)?)],
            last_attempt: Cell::new(None),
            current: RefCell::new(None),
        })
    }
    /// # Safety
    /// Current exact source and independently authored F0 native views in
    /// [original,F0] order, selected by the actual owner for its current
    /// ReflectionGeometry/SSR Work. No independently mutating native loans.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        work: EnvironmentWork,
        inputs: [SsrEnvironmentNativeInput<'_>; 2],
    ) -> Result<(), SsrEnvironmentControlError> {
        drop(self.current.replace(None));
        let result = (|| {
            if epoch != self.reference.epoch
                || submission == 0
                || self.last_attempt.get().is_some_and(|v| submission <= v)
            {
                return Err(SsrEnvironmentControlError::InvalidControls);
            }
            if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
                return Err(SsrEnvironmentControlError::InvalidControls);
            }
            let d = native_error(unsafe { context.GetDevice() })?;
            if native_error(context.cast::<IUnknown>())? != self.reference.context
                || native_error(d.cast::<IUnknown>())? != self.reference.device
            {
                return Err(SsrEnvironmentControlError::InvalidControls);
            }
            self.last_attempt.set(Some(submission));
            let bytes = work
                .constants()
                .map_err(|_| SsrEnvironmentControlError::InvalidControls)?;
            let domains = [Domain::SceneLinearRec709, Domain::ReflectionOpticalF0];
            let mut pins: [Option<Pin>; 2] = std::array::from_fn(|_| None);
            for (i, input) in inputs.into_iter().enumerate() {
                qualify(
                    &d,
                    ResourceId(i as u16),
                    shape(self.reference.extent, domains[i], Format::Rgba32Float),
                    RequiredView::Read,
                    ResourceViews {
                        texture: Some(input.texture),
                        histogram: None,
                        srv: input.srv,
                        uav: None,
                        rtv: None,
                        dsv: None,
                    },
                )
                .map_err(|_| SsrEnvironmentControlError::InvalidInputs)?;
                let texture = native_error(input.texture.cast::<IUnknown>())?;
                if pins[..i].iter().flatten().any(|v| v.texture == texture) {
                    return Err(SsrEnvironmentControlError::InvalidInputs);
                }
                pins[i] = Some(Pin {
                    texture,
                    srv: native_error(input.srv.cast::<IUnknown>())?,
                });
            }
            // Only the private old holder may authorize the actual matching
            // original trace/resolve; the new b0 contains its literal prefix.
            unsafe {
                self.reference
                    .update(context, epoch, submission, work.ssr())
            }
            .map_err(SsrEnvironmentControlError::Reference)?;
            native_error(unsafe { d.GetDeviceRemovedReason() })?;
            unsafe {
                context.UpdateSubresource(
                    self.values[0].as_ref().expect("private environment b0"),
                    0,
                    None,
                    bytes.as_ptr().cast(),
                    0,
                    0,
                )
            };
            native_error(unsafe { d.GetDeviceRemovedReason() })?;
            drop(self.current.replace(Some(Uploaded {
                submission,
                pins: pins.map(|p| p.expect("two canonical current inputs")),
            })));
            Ok(())
        })();
        if result.is_err() {
            self.reference.uploaded.set(None);
            self.reference.committed.set(None);
        }
        result
    }
}
/// Legitimate owner selects exact verified old and new native programs;
/// an arbitrary COM shader alone does not authenticate these semantics.
#[derive(Clone, Copy)]
pub struct SsrEnvironmentRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a SsrEnvironmentConstants,
}
#[derive(Clone, Copy)]
pub(in crate::graph_executor) struct Registration<'a> {
    plan: PlanId,
    pass: PassId,
    inputs: [ResourceId; 2],
    constants: &'a SsrEnvironmentConstants,
}
impl Registration<'_> {
    pub(in crate::graph_executor) fn check_current(
        &self,
        plan: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        resources: &[NativeBinding<'_>],
    ) -> Result<(), GraphError> {
        if self.plan != plan {
            return Ok(());
        }
        let error = GraphError::InvalidSsrEnvironmentControls(plan, self.pass);
        let current = self.constants.current.borrow();
        let current = current.as_ref().ok_or(error)?;
        if self.constants.reference.epoch != epoch || current.submission != submission {
            return Err(error);
        }
        for (resource, pin) in self.inputs.into_iter().zip(&current.pins) {
            let Some(NativeBinding {
                source:
                    Source::Input {
                        texture,
                        srv,
                        producer_epoch,
                        producer_submission,
                    },
                ..
            }) = resources.iter().find(|r| r.id == resource)
            else {
                return Err(error);
            };
            if *producer_epoch != epoch
                || *producer_submission != submission
                || identity(*texture)? != pin.texture
                || identity(*srv)? != pin.srv
            {
                return Err(error);
            }
        }
        Ok(())
    }
    pub(in crate::graph_executor) fn admit(&self, plan: PlanId, submission: u64) {
        if self.plan == plan
            || self
                .constants
                .current
                .borrow()
                .as_ref()
                .is_some_and(|v| v.submission <= submission)
        {
            drop(self.constants.current.replace(None));
        }
    }
}
pub(in crate::graph_executor) fn reference_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: SsrEnvironmentRecipe<'a>,
    resolve: bool,
) -> Result<ComputeRecipe<'a>, GraphError> {
    compute_recipe(
        context,
        device,
        epoch,
        plan,
        pass,
        SsrFresnelRecipe {
            plan: r.plan,
            pass: r.pass,
            shader: r.shader,
            constants: &r.constants.reference,
        },
        resolve,
    )
}
fn ports_valid(plan: &CheckedExecutionPlan, ports: &[PlannedPort], extent: [u32; 2]) -> bool {
    let [base, mat, resolved, depth, normal, f0, hit] = ports else {
        return false;
    };
    let roles = [
        (base, Domain::SceneLinearRec709, Format::Rgba32Float),
        (mat, Domain::ReflectionMaterial, Format::Rgba32Float),
        (resolved, Domain::ReflectionSignal, Format::Rgba32Float),
        (depth, Domain::DeviceDepthLess, Format::R32DepthFamily),
        (normal, Domain::WorldNormalAndValid, Format::Rgba32Float),
        (f0, Domain::ReflectionOpticalF0, Format::Rgba32Float),
        (hit, Domain::ReflectionHit, Format::Rgba32Float),
    ];
    roles.into_iter().all(|(p, domain, format)| {
        p.role == PortRole::Read && p.shape == shape(extent, domain, format)
    }) && [base, f0]
        .into_iter()
        .all(|p| matches!(storage(plan, p.id), Some(Storage::Input { .. })))
        && [mat, resolved, depth, normal, hit]
            .into_iter()
            .all(|p| storage(plan, p.id) == Some(Storage::NextHistory))
}
pub(in crate::graph_executor) fn check_reference<'a>(
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: SsrEnvironmentRecipe<'a>,
    registered: &[PassRecipe<'a>],
) -> Result<([u32; 3], super::Registration<'a>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [base, mat, resolved, depth, normal, _f0, hit, out] = pass.ports() else {
        return Err(error);
    };
    let extent = r.constants.reference.extent;
    if !ports_valid(plan, &pass.ports()[..7], extent)
        || out.role != PortRole::Write
        || out.shape
            != shape(
                extent,
                Domain::ReflectionEnvironmentReference,
                Format::Rgba32Float,
            )
        || !matches!(
            storage(plan, out.id),
            Some(Storage::Transient | Storage::Retained)
        )
        || plan.exports().any(|id| id == out.id)
    {
        return Err(error);
    }
    let resolve = writer(plan, resolved.id).ok_or(error)?;
    let Some(PassRecipe::ReflectionEnvironmentResolve(rr)) = registered
        .iter()
        .find(|v| v.key() == (plan.id(), resolve.id()))
        .copied()
    else {
        return Err(error);
    };
    if !std::ptr::eq(r.constants, rr.constants) {
        return Err(error);
    }
    let (fresh, rh, rd, rn, rm, ro, warm) = match resolve.ports() {
        [f, h, d, n, m, o, _] => (f, h, d, n, m, o, false),
        [f, h, d, n, m, _, _, _, _, _, _, o, _] => (f, h, d, n, m, o, true),
        _ => return Err(error),
    };
    if [rh.id, rd.id, rn.id, rm.id, ro.id] != [hit.id, depth.id, normal.id, mat.id, resolved.id] {
        return Err(error);
    }
    let trace = writer(plan, fresh.id).ok_or(error)?;
    let Some(PassRecipe::ReflectionEnvironmentTrace(tr)) = registered
        .iter()
        .find(|v| v.key() == (plan.id(), trace.id()))
        .copied()
    else {
        return Err(error);
    };
    let [td, tn, tm, tb, tf, th] = trace.ports() else {
        return Err(error);
    };
    if !std::ptr::eq(r.constants, tr.constants)
        || [td.id, tn.id, tm.id, tb.id, tf.id, th.id]
            != [depth.id, normal.id, mat.id, base.id, fresh.id, hit.id]
    {
        return Err(error);
    }
    let geo = writer(plan, depth.id).ok_or(error)?;
    if !registered
        .iter()
        .any(|v| v.key() == (plan.id(), geo.id()) && matches!(v, PassRecipe::ReflectionGeometry(_)))
    {
        return Err(error);
    }
    Ok((
        [extent[0].div_ceil(8), extent[1].div_ceil(8), 1],
        super::Registration {
            plan: plan.id(),
            controls: &r.constants.reference,
            warm,
        },
    ))
}
pub(in crate::graph_executor) fn check_final<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: SsrEnvironmentRecipe<'a>,
    registered: &[PassRecipe<'a>],
) -> Result<(ComputeRecipe<'a>, [u32; 3], Registration<'a>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let p = pass.ports();
    let [base, _, _, _, _, f0, _, reference, out] = p else {
        return Err(error);
    };
    let extent = r.constants.reference.extent;
    if plan.passes().len() != 5
        || !ports_valid(plan, &p[..7], extent)
        || reference.role != PortRole::Read
        || reference.shape
            != shape(
                extent,
                Domain::ReflectionEnvironmentReference,
                Format::Rgba32Float,
            )
        || !matches!(
            storage(plan, reference.id),
            Some(Storage::Transient | Storage::Retained)
        )
        || out.role != PortRole::Write
        || out.shape != shape(extent, Domain::SceneLinearRec709, Format::Rgba32Float)
        || !matches!(
            storage(plan, out.id),
            Some(Storage::Transient | Storage::Retained)
        )
        || !plan.exports().eq([out.id])
    {
        return Err(error);
    }
    let baseline = writer(plan, reference.id).ok_or(error)?;
    let Some(PassRecipe::ReflectionEnvironmentReference(br)) = registered
        .iter()
        .find(|v| v.key() == (plan.id(), baseline.id()))
        .copied()
    else {
        return Err(error);
    };
    let rports = baseline.ports();
    if !std::ptr::eq(r.constants, br.constants)
        || rports.len() != 8
        || rports[..7].iter().zip(&p[..7]).any(|(a, b)| a.id != b.id)
        || rports[7].id != reference.id
    {
        return Err(error);
    }
    if !extent_valid(extent)
        || epoch != r.constants.reference.epoch
        || identity(context)? != r.constants.reference.context
        || identity(device)? != r.constants.reference.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    let cb = r.constants.values[0].as_ref().ok_or(error)?;
    let mut desc = D3D11_BUFFER_DESC::default();
    unsafe { cb.GetDesc(&mut desc) };
    if desc.ByteWidth != CONSTANT_BYTES as u32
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
            constants: &r.constants.values,
            samplers: &[],
            threads: [8, 8],
        },
        [extent[0].div_ceil(8), extent[1].div_ceil(8), 1],
        Registration {
            plan: plan.id(),
            pass: pass.id(),
            inputs: [base.id, f0.id],
            constants: r.constants,
        },
    ))
}
pub(in crate::graph_executor) fn check_plan(
    plan: PlanId,
    registered: &[PassRecipe<'_>],
) -> Result<(), GraphError> {
    let mut counts = [0usize; 4];
    for r in registered.iter().filter(|r| r.key().0 == plan) {
        match r {
            PassRecipe::ReflectionEnvironmentTrace(_) => counts[0] += 1,
            PassRecipe::ReflectionEnvironmentResolve(_) => counts[1] += 1,
            PassRecipe::ReflectionEnvironmentReference(_) => counts[2] += 1,
            PassRecipe::ReflectionEnvironmentComposite(_) => counts[3] += 1,
            _ => {}
        }
    }
    if counts != [0; 4] && counts != [1; 4] {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
pub(in crate::graph_executor) fn check_family(
    registered: &[PassRecipe<'_>],
) -> Result<(), GraphError> {
    let env = |r: &PassRecipe<'_>| {
        matches!(
            r,
            PassRecipe::ReflectionEnvironmentTrace(_)
                | PassRecipe::ReflectionEnvironmentResolve(_)
                | PassRecipe::ReflectionEnvironmentReference(_)
                | PassRecipe::ReflectionEnvironmentComposite(_)
        )
    };
    if registered.iter().any(env) {
        for r in registered {
            if env(r) {
                continue;
            }
            if !matches!(r, PassRecipe::ReflectionGeometry(_))
                || !registered.iter().any(|candidate| {
                    candidate.key().0 == r.key().0
                        && matches!(candidate, PassRecipe::ReflectionEnvironmentComposite(_))
                })
            {
                return Err(GraphError::RecipeCount);
            }
        }
    }
    Ok(())
}
