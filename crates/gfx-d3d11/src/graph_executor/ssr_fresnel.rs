//! Closed owned SSR optical Fresnel presentation. Original trace/resolve
//! bytes use one private current pair, and composition reuses that trace b0.
pub(super) mod environment;
use super::*;
use gge_core::execution_plan::SessionTicket;
use gge_shader_pack::ssr::{Frame, RESOLVE_BYTES, TRACE_BYTES, Work};
use std::{cell::Cell, marker::PhantomData, rc::Rc};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SsrFresnelControlError {
    InvalidEpoch,
    InvalidExtent,
    NotImmediate,
    ForeignContext,
    StaleSubmission,
    InvalidControls,
    Native(i32),
    MissingBuffer,
}
fn n<T>(v: windows::core::Result<T>) -> Result<T, SsrFresnelControlError> {
    v.map_err(|e| SsrFresnelControlError::Native(e.code().0))
}
fn extent_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|v| (1..=4096).contains(&v))
        && e[0].checked_mul(e[1]).is_some_and(|v| v <= 262144)
}
#[derive(Clone, Copy)]
struct Committed {
    owner: SessionTicket,
    frame: Frame,
}
fn same_frame(a: Frame, b: Frame) -> bool {
    a == b
        && a.geometry.origin.map(f32::to_bits) == b.geometry.origin.map(f32::to_bits)
        && a.trace_constants().ok() == b.trace_constants().ok()
}
/// Exact current owned controls and actual previously submitted unweighted
/// frame. No raw constant-buffer escape or independent composition projection.
pub struct SsrFresnelConstants {
    trace: [Option<ID3D11Buffer>; 1],
    resolve: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    uploaded: Cell<Option<Work>>,
    committed: Cell<Option<Committed>>,
    _thread: PhantomData<Rc<()>>,
}
impl SsrFresnelConstants {
    /// # Safety
    /// Actual serialized owner-thread private immediate context.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, SsrFresnelControlError> {
        if epoch.device_owner == 0 || epoch.device_generation == 0 || epoch.resource_generation == 0
        {
            return Err(SsrFresnelControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(SsrFresnelControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(SsrFresnelControlError::NotImmediate);
        }
        let d = n(unsafe { context.GetDevice() })?;
        n(unsafe { d.GetDeviceRemovedReason() })?;
        let make = |bytes: usize| -> Result<[Option<ID3D11Buffer>; 1], SsrFresnelControlError> {
            let mut cb = None;
            n(unsafe {
                d.CreateBuffer(
                    &D3D11_BUFFER_DESC {
                        ByteWidth: bytes as u32,
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut cb),
                )
            })?;
            Ok([Some(cb.ok_or(SsrFresnelControlError::MissingBuffer)?)])
        };
        Ok(Self {
            trace: make(TRACE_BYTES)?,
            resolve: make(RESOLVE_BYTES)?,
            context: n(context.cast())?,
            device: n(d.cast())?,
            epoch,
            extent,
            last_attempt: Cell::new(None),
            uploaded: Cell::new(None),
            committed: Cell::new(None),
            _thread: PhantomData,
        })
    }
    /// # Safety
    /// Work must be selected by the actual owner for its current explicit
    /// native geometry/projection and current inputs, between executions only.
    /// Invalid uploads clear the previous native proof, never retag history.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        work: Work,
    ) -> Result<(), SsrFresnelControlError> {
        self.uploaded.set(None);
        let result = (|| {
            if epoch != self.epoch {
                return Err(SsrFresnelControlError::InvalidEpoch);
            }
            if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
                return Err(SsrFresnelControlError::NotImmediate);
            }
            let d = n(unsafe { context.GetDevice() })?;
            if n(context.cast::<IUnknown>())? != self.context
                || n(d.cast::<IUnknown>())? != self.device
            {
                return Err(SsrFresnelControlError::ForeignContext);
            }
            if submission == 0 || self.last_attempt.get().is_some_and(|v| submission <= v) {
                return Err(SsrFresnelControlError::StaleSubmission);
            }
            self.last_attempt.set(Some(submission));
            let f = work.current();
            let g = f.geometry;
            if g.stamp.generation.get() != epoch.resource_generation
                || g.stamp.submission.get() != submission
                || g.extent != self.extent
                || !f.settings.strength.is_normal()
                || f.settings.strength < 0.
            {
                return Err(SsrFresnelControlError::InvalidControls);
            }
            let trace = f
                .trace_constants()
                .map_err(|_| SsrFresnelControlError::InvalidControls)?;
            let resolve = work.resolve_constants();
            if trace[..16] != resolve[..16] || trace[32..40] != resolve[48..56] {
                return Err(SsrFresnelControlError::InvalidControls);
            }
            if let Some(prior) = work.prior()
                && !self
                    .committed
                    .get()
                    .is_some_and(|old| same_frame(old.frame, prior))
            {
                return Err(SsrFresnelControlError::InvalidControls);
            }
            n(unsafe { d.GetDeviceRemovedReason() })?;
            for (cb, bytes) in [
                (&self.trace, trace.as_slice()),
                (&self.resolve, resolve.as_slice()),
            ] {
                unsafe {
                    context.UpdateSubresource(
                        cb[0].as_ref().expect("private exact SSR CB"),
                        0,
                        None,
                        bytes.as_ptr().cast(),
                        0,
                        0,
                    );
                }
            }
            n(unsafe { d.GetDeviceRemovedReason() })?;
            self.uploaded.set(Some(work));
            Ok(())
        })();
        if result.is_err() {
            self.committed.set(None);
        }
        result
    }
    pub(super) fn is_current(
        &self,
        owner: SessionTicket,
        epoch: GraphEpoch,
        submission: u64,
        warm: bool,
    ) -> bool {
        epoch == self.epoch
            && self.uploaded.get().is_some_and(|work| {
                work.current().geometry.stamp.submission.get() == submission
                    && work.prior().is_some() == warm
                    && work.prior().is_none_or(|prior| {
                        self.committed
                            .get()
                            .is_some_and(|old| old.owner == owner && same_frame(old.frame, prior))
                    })
            })
    }
    pub(super) fn admit(
        &self,
        owner: SessionTicket,
        epoch: GraphEpoch,
        submission: u64,
        warm: bool,
        plan: PlanId,
    ) -> Result<Admitted<'_>, GraphError> {
        if !self.is_current(owner, epoch, submission, warm) {
            return Err(GraphError::InvalidSsrFresnelControls(plan));
        }
        let work = self.uploaded.take().expect("exact current proof");
        self.committed.set(None);
        Ok(Admitted {
            controls: self,
            owner,
            frame: work.current(),
        })
    }
    pub(super) fn clear_owner(&self, owner: SessionTicket) {
        if self.committed.get().is_some_and(|v| v.owner == owner) {
            self.committed.set(None);
            self.uploaded.set(None);
        }
    }
    pub(super) fn clear_unselected(&self, owner: SessionTicket, submission: u64) {
        self.clear_owner(owner);
        if self
            .uploaded
            .get()
            .is_some_and(|v| v.current().geometry.stamp.submission.get() <= submission)
        {
            self.uploaded.set(None);
        }
    }
}
pub(super) struct Admitted<'a> {
    controls: &'a SsrFresnelConstants,
    owner: SessionTicket,
    frame: Frame,
}
impl Admitted<'_> {
    pub(super) fn commit(self) {
        self.controls.committed.set(Some(Committed {
            owner: self.owner,
            frame: self.frame,
        }));
    }
}
#[derive(Clone, Copy)]
pub struct SsrFresnelRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a SsrFresnelConstants,
}
#[derive(Clone, Copy)]
pub(super) struct Registration<'a> {
    pub plan: PlanId,
    pub controls: &'a SsrFresnelConstants,
    pub warm: bool,
}
pub(super) fn compute_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: SsrFresnelRecipe<'a>,
    resolve: bool,
) -> Result<ComputeRecipe<'a>, GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let Some(p) = pass.ports().first() else {
        return Err(error);
    };
    let extent = [p.shape.width, p.shape.height];
    if !extent_valid(extent)
        || extent != r.constants.extent
        || epoch != r.constants.epoch
        || identity(context)? != r.constants.context
        || identity(device)? != r.constants.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    let (constants, size) = if resolve {
        (&r.constants.resolve, RESOLVE_BYTES)
    } else {
        (&r.constants.trace, TRACE_BYTES)
    };
    let cb = constants[0].as_ref().ok_or(error)?;
    let mut desc = D3D11_BUFFER_DESC::default();
    unsafe {
        cb.GetDesc(&mut desc);
    }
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
    Ok(ComputeRecipe {
        plan: r.plan,
        pass: r.pass,
        shader: r.shader,
        classes: &[],
        constants,
        samplers: &[],
        threads: [8, 8],
    })
}
fn storage(plan: &CheckedExecutionPlan, id: ResourceId) -> Option<Storage> {
    plan.resources()
        .iter()
        .find(|r| r.resource.id == id)
        .map(|r| r.resource.storage)
}
fn writer(plan: &CheckedExecutionPlan, id: ResourceId) -> Option<&PlannedPass> {
    plan.passes().iter().find(|p| {
        p.ports()
            .iter()
            .any(|q| q.id == id && q.role == PortRole::Write)
    })
}
pub(super) fn check_composite<'a>(
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: SsrFresnelRecipe<'a>,
    registered: &[PassRecipe<'a>],
) -> Result<([u32; 3], Registration<'a>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [base, mat, resolved, depth, normal, f0, hit, out] = pass.ports() else {
        return Err(error);
    };
    let extent = r.constants.extent;
    let roles = [
        (
            base,
            PortRole::Read,
            Domain::SceneLinearRec709,
            Format::Rgba32Float,
        ),
        (
            mat,
            PortRole::Read,
            Domain::ReflectionMaterial,
            Format::Rgba32Float,
        ),
        (
            resolved,
            PortRole::Read,
            Domain::ReflectionSignal,
            Format::Rgba32Float,
        ),
        (
            depth,
            PortRole::Read,
            Domain::DeviceDepthLess,
            Format::R32DepthFamily,
        ),
        (
            normal,
            PortRole::Read,
            Domain::WorldNormalAndValid,
            Format::Rgba32Float,
        ),
        (
            f0,
            PortRole::Read,
            Domain::ReflectionOpticalF0,
            Format::Rgba32Float,
        ),
        (
            hit,
            PortRole::Read,
            Domain::ReflectionHit,
            Format::Rgba32Float,
        ),
        (
            out,
            PortRole::Write,
            Domain::SceneLinearRec709,
            Format::Rgba32Float,
        ),
    ];
    if roles.into_iter().any(|(p, role, domain, format)| {
        p.role != role
            || p.shape.domain != domain
            || p.shape.format != format
            || p.shape.samples != 1
            || [p.shape.width, p.shape.height] != extent
    }) || [base, f0]
        .into_iter()
        .any(|p| !matches!(storage(plan, p.id), Some(Storage::Input { .. })))
        || [mat, resolved, depth, normal, hit]
            .into_iter()
            .any(|p| storage(plan, p.id) != Some(Storage::NextHistory))
        || !matches!(
            storage(plan, out.id),
            Some(Storage::Transient | Storage::Retained)
        )
        || !plan.exports().eq([out.id])
    {
        return Err(error);
    }
    let resolve = writer(plan, resolved.id).ok_or(error)?;
    let Some(PassRecipe::ReflectionFresnelResolve(rr)) = registered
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
    let Some(PassRecipe::ReflectionFresnelTrace(tr)) = registered
        .iter()
        .find(|v| v.key() == (plan.id(), trace.id()))
        .copied()
    else {
        return Err(error);
    };
    if !std::ptr::eq(r.constants, tr.constants) {
        return Err(error);
    }
    let [td, tn, tm, tb, tf, th] = trace.ports() else {
        return Err(error);
    };
    if [td.id, tn.id, tm.id, tb.id, tf.id, th.id]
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
        Registration {
            plan: plan.id(),
            controls: r.constants,
            warm,
        },
    ))
}
pub(super) fn check_plan(plan: PlanId, registered: &[PassRecipe<'_>]) -> Result<(), GraphError> {
    let mut counts = [0usize; 3];
    for r in registered.iter().filter(|r| r.key().0 == plan) {
        match r {
            PassRecipe::ReflectionFresnelTrace(_) => counts[0] += 1,
            PassRecipe::ReflectionFresnelResolve(_) => counts[1] += 1,
            PassRecipe::ReflectionFresnelComposite(_) => counts[2] += 1,
            _ => {}
        }
    }
    if counts != [0; 3] && counts != [1; 3] {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
pub(super) fn check_family(registered: &[PassRecipe<'_>]) -> Result<(), GraphError> {
    let new = registered.iter().any(|r| {
        matches!(
            r,
            PassRecipe::ReflectionFresnelTrace(_)
                | PassRecipe::ReflectionFresnelResolve(_)
                | PassRecipe::ReflectionFresnelComposite(_)
        )
    });
    if new
        && registered.iter().any(|r| {
            matches!(
                r,
                PassRecipe::ReflectionTrace(_)
                    | PassRecipe::ReflectionHierarchyTrace(_)
                    | PassRecipe::ReflectionResolve(_)
                    | PassRecipe::ReflectionSpatial(_)
                    | PassRecipe::ReflectionComposite(_)
                    | PassRecipe::LayeredReflectionTrace(_)
                    | PassRecipe::LayeredReflectionComposite(_)
            )
        })
    {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
