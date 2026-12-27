//! Closed owned current cloud quarter-area optical scratch and full fallback.
//! No previous history, old G08 marker, game source or measured timing.
use super::*;
use gge_shader_pack::cloud::reduced::{CONSTANT_BYTES, Work};
use std::{cell::Cell, marker::PhantomData, rc::Rc};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloudReducedControlError {
    InvalidEpoch,
    InvalidExtent,
    NotImmediate,
    ForeignContext,
    StaleSubmission,
    InvalidControls,
    Native(i32),
    MissingBuffer,
}
fn native_result<T>(r: windows::core::Result<T>) -> Result<T, CloudReducedControlError> {
    r.map_err(|e| CloudReducedControlError::Native(e.code().0))
}
fn extent_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|v| (1..=4096).contains(&v))
        && e[0].checked_mul(e[1]).is_some_and(|v| v <= 262144)
}
fn half(e: [u32; 2]) -> [u32; 2] {
    e.map(|x| x.div_ceil(2))
}
/// One exact private 192-byte native b0 is shared by the actual registered
/// coarse and full shaders; there is no raw CB escape or separate retag.
pub struct CloudReducedConstants {
    buffer: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: Cell<Option<u64>>,
    _thread: PhantomData<Rc<()>>,
}
impl CloudReducedConstants {
    /// # Safety
    /// The caller owns a serialized immediate context on its owner thread.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, CloudReducedControlError> {
        if epoch.device_owner == 0 || epoch.device_generation == 0 || epoch.resource_generation == 0
        {
            return Err(CloudReducedControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(CloudReducedControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(CloudReducedControlError::NotImmediate);
        }
        let d = native_result(unsafe { context.GetDevice() })?;
        native_result(unsafe { d.GetDeviceRemovedReason() })?;
        let mut b = None;
        native_result(unsafe {
            d.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: CONSTANT_BYTES as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut b),
            )
        })?;
        Ok(Self {
            buffer: [Some(b.ok_or(CloudReducedControlError::MissingBuffer)?)],
            context: native_result(context.cast())?,
            device: native_result(d.cast())?,
            epoch,
            extent,
            last_attempt: Cell::new(None),
            current: Cell::new(None),
            _thread: PhantomData,
        })
    }
    /// # Safety
    /// The current Work is selected from the actual owner camera/weather and
    /// full current authored metric ray source. Update only between frames.
    /// A failed attempt always revokes the previous current native proof.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        work: Work,
    ) -> Result<(), CloudReducedControlError> {
        self.current.set(None);
        if epoch != self.epoch {
            return Err(CloudReducedControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(CloudReducedControlError::NotImmediate);
        }
        let d = native_result(unsafe { context.GetDevice() })?;
        if native_result(context.cast::<IUnknown>())? != self.context
            || native_result(d.cast::<IUnknown>())? != self.device
        {
            return Err(CloudReducedControlError::ForeignContext);
        }
        if submission == 0 || self.last_attempt.get().is_some_and(|v| submission <= v) {
            return Err(CloudReducedControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        let f = work.current().frame;
        if f.generation != epoch.resource_generation
            || f.sequence != submission
            || f.extent != self.extent
            || f.camera.origin.map(f32::to_bits) != f.params.cloud.origin.map(f32::to_bits)
        {
            return Err(CloudReducedControlError::InvalidControls);
        }
        let bytes = work
            .constants()
            .map_err(|_| CloudReducedControlError::InvalidControls)?;
        let prefix: &[u8; cloud_temporal::CLOUD_VOLUME_BYTES] = bytes
            [..cloud_temporal::CLOUD_VOLUME_BYTES]
            .try_into()
            .expect("fixed cloud reduced prefix");
        if !cloud_temporal::volume_valid(prefix, self.extent) {
            return Err(CloudReducedControlError::InvalidControls);
        }
        native_result(unsafe { d.GetDeviceRemovedReason() })?;
        unsafe {
            context.UpdateSubresource(
                self.buffer[0].as_ref().expect("private exact cloud CB"),
                0,
                None,
                bytes.as_ptr().cast(),
                0,
                0,
            );
        }
        native_result(unsafe { d.GetDeviceRemovedReason() })?;
        self.current.set(Some(submission));
        Ok(())
    }
    fn is_current(&self, epoch: GraphEpoch, submission: u64) -> bool {
        self.epoch == epoch && self.current.get() == Some(submission)
    }
}
#[derive(Clone, Copy)]
pub struct CloudReducedRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a CloudReducedConstants,
}
pub(super) struct Registration<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    constants: &'a CloudReducedConstants,
}
impl Registration<'_> {
    pub(super) fn check_current(
        &self,
        plan: PlanId,
        epoch: GraphEpoch,
        submission: u64,
    ) -> Result<(), GraphError> {
        if self.plan == plan && !self.constants.is_current(epoch, submission) {
            return Err(GraphError::InvalidCloudReducedControls(plan, self.pass));
        }
        Ok(())
    }
    // Consume on real logical/native admission, never during a refused binding.
    pub(super) fn admit(
        &self,
        plan: PlanId,
        epoch: GraphEpoch,
        submission: u64,
    ) -> Result<(), GraphError> {
        if self.plan == plan {
            self.check_current(plan, epoch, submission)?;
            self.constants.current.set(None);
        } else if self
            .constants
            .current
            .get()
            .is_some_and(|v| v <= submission)
        {
            self.constants.current.set(None);
        }
        Ok(())
    }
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
fn port(p: &PlannedPort, role: PortRole, domain: Domain, extent: [u32; 2]) -> bool {
    p.role == role
        && p.shape.domain == domain
        && p.shape.format == Format::Rgba32Float
        && p.shape.samples == 1
        && [p.shape.width, p.shape.height] == extent
}
fn scratch(plan: &CheckedExecutionPlan, p: &PlannedPort) -> bool {
    matches!(
        storage(plan, p.id),
        Some(Storage::Retained | Storage::Transient)
    )
}
fn input(plan: &CheckedExecutionPlan, p: &PlannedPort) -> bool {
    matches!(storage(plan, p.id), Some(Storage::Input { .. }))
}
#[allow(
    clippy::too_many_arguments,
    reason = "same exact native owner and closed registered recipe admission"
)]
pub(super) fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    selected: PassRecipe<'a>,
    r: CloudReducedRecipe<'a>,
    registered: &[PassRecipe<'a>],
) -> Result<(ComputeRecipe<'a>, [u32; 3], Option<Registration<'a>>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let extent = r.constants.extent;
    let he = half(extent);
    if !extent_valid(extent)
        || epoch != r.constants.epoch
        || identity(context)? != r.constants.context
        || identity(device)? != r.constants.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
        || !plan.history().is_empty()
    {
        return Err(error);
    }
    let cb = r.constants.buffer[0].as_ref().ok_or(error)?;
    let mut desc = D3D11_BUFFER_DESC::default();
    unsafe {
        cb.GetDesc(&mut desc);
    }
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
    let (dispatch, registration) = match selected {
        PassRecipe::CloudReducedMarch(_) => {
            let [ray, tau] = pass.ports() else {
                return Err(error);
            };
            if !port(ray, PortRole::Read, Domain::CloudRayDepth, extent)
                || !input(plan, ray)
                || !port(tau, PortRole::Write, Domain::CloudReducedTau, he)
                || !scratch(plan, tau)
            {
                return Err(error);
            }
            (he, None)
        }
        PassRecipe::CloudReducedCompose(_) => {
            let [base, ray, tau, out, diag] = pass.ports() else {
                return Err(error);
            };
            if !port(base, PortRole::Read, Domain::SceneLinearRec709, extent)
                || !input(plan, base)
                || !port(ray, PortRole::Read, Domain::CloudRayDepth, extent)
                || !input(plan, ray)
                || !port(tau, PortRole::Read, Domain::CloudReducedTau, he)
                || !scratch(plan, tau)
                || !port(out, PortRole::Write, Domain::SceneLinearRec709, extent)
                || !scratch(plan, out)
                || !port(
                    diag,
                    PortRole::Write,
                    Domain::CloudReducedDiagnostic,
                    extent,
                )
                || !scratch(plan, diag)
            {
                return Err(error);
            }
            let march = writer(plan, tau.id).ok_or(error)?;
            let [mr, mt] = march.ports() else {
                return Err(error);
            };
            if mr.id != ray.id || mt.id != tau.id {
                return Err(error);
            }
            let Some(PassRecipe::CloudReducedMarch(m)) = registered
                .iter()
                .find(|v| v.key() == (plan.id(), march.id()))
                .copied()
            else {
                return Err(error);
            };
            if !std::ptr::eq(m.constants, r.constants) {
                return Err(error);
            }
            (
                extent,
                Some(Registration {
                    plan: plan.id(),
                    pass: pass.id(),
                    constants: r.constants,
                }),
            )
        }
        _ => return Err(error),
    };
    Ok((
        ComputeRecipe {
            plan: r.plan,
            pass: r.pass,
            shader: r.shader,
            classes: &[],
            constants: &r.constants.buffer,
            samplers: &[],
            threads: [8, 8],
        },
        [dispatch[0].div_ceil(8), dispatch[1].div_ceil(8), 1],
        registration,
    ))
}
pub(super) fn check_plan(plan: PlanId, registered: &[PassRecipe<'_>]) -> Result<(), GraphError> {
    let mut counts = [0usize; 2];
    for r in registered.iter().filter(|r| r.key().0 == plan) {
        match r {
            PassRecipe::CloudReducedMarch(_) => counts[0] += 1,
            PassRecipe::CloudReducedCompose(_) => counts[1] += 1,
            _ => {}
        }
    }
    if counts != [0; 2] && counts != [1; 2] {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
pub(super) fn check_family(registered: &[PassRecipe<'_>]) -> Result<(), GraphError> {
    let marches = registered
        .iter()
        .filter(|r| matches!(r, PassRecipe::CloudReducedMarch(_)))
        .count();
    let composes = registered
        .iter()
        .filter(|r| matches!(r, PassRecipe::CloudReducedCompose(_)))
        .count();
    if marches != composes || marches > 1 {
        return Err(GraphError::RecipeCount);
    }
    if marches != 0
        && registered.iter().any(|r| {
            matches!(
                r,
                PassRecipe::CloudTemporalMarch(_)
                    | PassRecipe::CloudTemporalResolve(_)
                    | PassRecipe::CloudShadow(_)
            )
        })
    {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
