//! Closed actual current owned scene-linear and metric ray pair, no history.
use super::*;
use gge_shader_pack::cloud::self_shadow::{CONSTANT_BYTES, Work};
use std::{
    cell::{Cell, RefCell},
    marker::PhantomData,
    rc::Rc,
};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloudSelfShadowControlError {
    InvalidEpoch,
    InvalidExtent,
    NotImmediate,
    ForeignContext,
    StaleSubmission,
    InvalidControls,
    InvalidInputs,
    Native(i32),
    MissingBuffer,
}
fn n<T>(r: windows::core::Result<T>) -> Result<T, CloudSelfShadowControlError> {
    r.map_err(|e| CloudSelfShadowControlError::Native(e.code().0))
}
fn extent_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|x| (1..=4096).contains(&x))
        && e[0].checked_mul(e[1]).is_some_and(|x| x <= 262144)
}
fn shape(e: [u32; 2], domain: Domain) -> Shape {
    Shape {
        width: e[0],
        height: e[1],
        samples: 1,
        format: Format::Rgba32Float,
        domain,
    }
}
#[derive(Clone, Copy)]
pub struct CloudSelfShadowNativeInputs<'a> {
    pub source: &'a ID3D11Texture2D,
    pub source_srv: &'a ID3D11ShaderResourceView,
    pub rays: &'a ID3D11Texture2D,
    pub rays_srv: &'a ID3D11ShaderResourceView,
}
struct Uploaded {
    submission: u64,
    source: IUnknown,
    source_srv: IUnknown,
    rays: IUnknown,
    rays_srv: IUnknown,
}
/// One private 160-byte native b0 and canonical pins for the actual current
/// owner scene-linear source and metric ray/depth SRV. No retagged loan.
pub struct CloudSelfShadowConstants {
    buffer: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: RefCell<Option<Uploaded>>,
    _thread: PhantomData<Rc<()>>,
}
impl CloudSelfShadowConstants {
    /// # Safety
    /// Actual legitimate owner-thread serialized immediate context.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, CloudSelfShadowControlError> {
        if epoch.device_owner == 0 || epoch.device_generation == 0 || epoch.resource_generation == 0
        {
            return Err(CloudSelfShadowControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(CloudSelfShadowControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(CloudSelfShadowControlError::NotImmediate);
        }
        let d = n(unsafe { context.GetDevice() })?;
        n(unsafe { d.GetDeviceRemovedReason() })?;
        let mut b = None;
        n(unsafe {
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
            buffer: [Some(b.ok_or(CloudSelfShadowControlError::MissingBuffer)?)],
            context: n(context.cast())?,
            device: n(d.cast())?,
            epoch,
            extent,
            last_attempt: Cell::new(None),
            current: RefCell::new(None),
            _thread: PhantomData,
        })
    }
    /// # Safety
    /// Current Work is explicitly selected by the actual owner for the exact
    /// current camera/weather, metric world rays and scene-linear source,
    /// not an inferred render stage. Inputs must be current serialized native
    /// producer loans, without independent mutation during graph execution.
    /// Any failed attempt revokes the previous current proof.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        work: Work,
        inputs: CloudSelfShadowNativeInputs<'_>,
    ) -> Result<(), CloudSelfShadowControlError> {
        drop(self.current.replace(None));
        if epoch != self.epoch {
            return Err(CloudSelfShadowControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(CloudSelfShadowControlError::NotImmediate);
        }
        let d = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context || n(d.cast::<IUnknown>())? != self.device
        {
            return Err(CloudSelfShadowControlError::ForeignContext);
        }
        if submission == 0 || self.last_attempt.get().is_some_and(|v| submission <= v) {
            return Err(CloudSelfShadowControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        let f = work.current().frame;
        if f.generation != epoch.resource_generation
            || f.sequence != submission
            || f.extent != self.extent
            || f.camera.origin.map(f32::to_bits) != f.params.cloud.origin.map(f32::to_bits)
        {
            return Err(CloudSelfShadowControlError::InvalidControls);
        }
        let qualified = |texture, srv, rays| {
            qualify(
                &d,
                ResourceId(if rays { 1 } else { 0 }),
                shape(
                    self.extent,
                    if rays {
                        Domain::CloudRayDepth
                    } else {
                        Domain::SceneLinearRec709
                    },
                ),
                RequiredView::Read,
                ResourceViews {
                    texture: Some(texture),
                    histogram: None,
                    srv,
                    uav: None,
                    rtv: None,
                    dsv: None,
                },
            )
            .map(|_| ())
            .map_err(|_| CloudSelfShadowControlError::InvalidInputs)
        };
        qualified(inputs.source, inputs.source_srv, false)?;
        qualified(inputs.rays, inputs.rays_srv, true)?;
        let source = n(inputs.source.cast::<IUnknown>())?;
        let rays = n(inputs.rays.cast::<IUnknown>())?;
        if source == rays
            || source.as_raw() as usize as u64 != work.inputs().source.resource.get()
            || rays.as_raw() as usize as u64 != work.inputs().rays.resource.get()
        {
            return Err(CloudSelfShadowControlError::InvalidInputs);
        }
        let source_srv = n(inputs.source_srv.cast::<IUnknown>())?;
        let rays_srv = n(inputs.rays_srv.cast::<IUnknown>())?;
        let bytes = work
            .constants()
            .map_err(|_| CloudSelfShadowControlError::InvalidControls)?;
        let prefix: &[u8; cloud_temporal::CLOUD_VOLUME_BYTES] = bytes
            [..cloud_temporal::CLOUD_VOLUME_BYTES]
            .try_into()
            .expect("fixed cloud weather prefix");
        if !cloud_temporal::volume_valid(prefix, self.extent) {
            return Err(CloudSelfShadowControlError::InvalidControls);
        }
        n(unsafe { d.GetDeviceRemovedReason() })?;
        unsafe {
            context.UpdateSubresource(
                self.buffer[0]
                    .as_ref()
                    .expect("private exact self-shadow CB"),
                0,
                None,
                bytes.as_ptr().cast(),
                0,
                0,
            );
        }
        n(unsafe { d.GetDeviceRemovedReason() })?;
        drop(self.current.replace(Some(Uploaded {
            submission,
            source,
            source_srv,
            rays,
            rays_srv,
        })));
        Ok(())
    }
}
#[derive(Clone, Copy)]
pub struct CloudSelfShadowRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a CloudSelfShadowConstants,
}
#[derive(Clone, Copy)]
pub(super) struct Registration<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    source: ResourceId,
    rays: ResourceId,
    constants: &'a CloudSelfShadowConstants,
}
impl Registration<'_> {
    pub(super) fn check_current(
        &self,
        plan: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        resources: &[NativeBinding<'_>],
    ) -> Result<(), GraphError> {
        if self.plan != plan {
            return Ok(());
        }
        let error = GraphError::InvalidCloudSelfShadowControls(plan, self.pass);
        let current = self.constants.current.borrow();
        let Some(pin) = current.as_ref() else {
            return Err(error);
        };
        if epoch != self.constants.epoch || pin.submission != submission {
            return Err(error);
        }
        for (resource, texture_pin, srv_pin) in [
            (self.source, &pin.source, &pin.source_srv),
            (self.rays, &pin.rays, &pin.rays_srv),
        ] {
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
                || identity(*texture)? != *texture_pin
                || identity(*srv)? != *srv_pin
            {
                return Err(error);
            }
        }
        Ok(())
    }
    // Real binding/logical admission consumes the single-attempt proof.
    pub(super) fn admit(&self, plan: PlanId, submission: u64) {
        let clear = self.plan == plan
            || self
                .constants
                .current
                .borrow()
                .as_ref()
                .is_some_and(|v| v.submission <= submission);
        if clear {
            drop(self.constants.current.replace(None));
        }
    }
}
fn storage(plan: &CheckedExecutionPlan, id: ResourceId) -> Option<Storage> {
    plan.resources()
        .iter()
        .find(|r| r.resource.id == id)
        .map(|r| r.resource.storage)
}
pub(super) fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: CloudSelfShadowRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3], Registration<'a>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [base, rays, out, scatter, diagnostic] = pass.ports() else {
        return Err(error);
    };
    let e = r.constants.extent;
    if !extent_valid(e)
        || epoch != r.constants.epoch
        || identity(context)? != r.constants.context
        || identity(device)? != r.constants.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
        || base.role != PortRole::Read
        || rays.role != PortRole::Read
        || [out, scatter, diagnostic]
            .into_iter()
            .any(|p| p.role != PortRole::Write)
        || base.shape != shape(e, Domain::SceneLinearRec709)
        || rays.shape != shape(e, Domain::CloudRayDepth)
        || out.shape != shape(e, Domain::SceneLinearRec709)
        || scatter.shape != shape(e, Domain::CloudSelfShadowScatterT)
        || diagnostic.shape != shape(e, Domain::CloudSelfShadowDiagnostic)
        || [base, rays]
            .into_iter()
            .any(|p| !matches!(storage(plan, p.id), Some(Storage::Input { .. })))
        || [out, scatter, diagnostic].into_iter().any(|p| {
            !matches!(
                storage(plan, p.id),
                Some(Storage::Transient | Storage::Retained)
            )
        })
        || !plan.exports().eq([out.id])
        || plan.passes().len() != 1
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
        [e[0].div_ceil(8), e[1].div_ceil(8), 1],
        Registration {
            plan: plan.id(),
            pass: pass.id(),
            source: base.id,
            rays: rays.id,
            constants: r.constants,
        },
    ))
}
pub(super) fn check_family(registered: &[PassRecipe<'_>]) -> Result<(), GraphError> {
    let count = registered
        .iter()
        .filter(|r| matches!(r, PassRecipe::CloudSelfShadow(_)))
        .count();
    if count != 0 && (count != 1 || registered.len() != 1) {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
