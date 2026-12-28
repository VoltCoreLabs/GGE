//! Closed owned current display-linear lens finish. No inferred game stage,
//! history, old G01 marker or physical optical timing claim.
use super::*;
use gge_shader_pack::lens_optics::{CONSTANT_BYTES, Work};
use std::{
    cell::{Cell, RefCell},
    marker::PhantomData,
    rc::Rc,
};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LensOpticsControlError {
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
fn n<T>(r: windows::core::Result<T>) -> Result<T, LensOpticsControlError> {
    r.map_err(|e| LensOpticsControlError::Native(e.code().0))
}
fn extent_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|x| (1..=4096).contains(&x))
        && e[0].checked_mul(e[1]).is_some_and(|x| x <= 262144)
}
fn shape(e: [u32; 2]) -> Shape {
    Shape {
        width: e[0],
        height: e[1],
        samples: 1,
        format: Format::Rgba32Float,
        domain: Domain::DisplayLinearRec709,
    }
}
#[derive(Clone, Copy)]
pub struct LensOpticsNativeInput<'a> {
    pub source: &'a ID3D11Texture2D,
    pub source_srv: &'a ID3D11ShaderResourceView,
}
struct Uploaded {
    submission: u64,
    source: IUnknown,
    source_srv: IUnknown,
}
/// One private 32-byte native b0 and canonical pins for the actual current
/// display-linear owner source. No separate retagged source loan.
pub struct LensOpticsConstants {
    buffer: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: RefCell<Option<Uploaded>>,
    _thread: PhantomData<Rc<()>>,
}
impl LensOpticsConstants {
    /// # Safety
    /// Actual legitimate owner-thread serialized immediate context.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, LensOpticsControlError> {
        if epoch.device_owner == 0 || epoch.device_generation == 0 || epoch.resource_generation == 0
        {
            return Err(LensOpticsControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(LensOpticsControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(LensOpticsControlError::NotImmediate);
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
            buffer: [Some(b.ok_or(LensOpticsControlError::MissingBuffer)?)],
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
    /// current display-linear post-tone source, not an inferred render stage.
    /// Input must be a current serialized native producer loan, without
    /// independent mutation during graph execution.
    /// Any failed attempt revokes the previous current proof.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        work: Work,
        inputs: LensOpticsNativeInput<'_>,
    ) -> Result<(), LensOpticsControlError> {
        drop(self.current.replace(None));
        if epoch != self.epoch {
            return Err(LensOpticsControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(LensOpticsControlError::NotImmediate);
        }
        let d = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context || n(d.cast::<IUnknown>())? != self.device
        {
            return Err(LensOpticsControlError::ForeignContext);
        }
        if submission == 0 || self.last_attempt.get().is_some_and(|v| submission <= v) {
            return Err(LensOpticsControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        let stamp = work.stamp();
        if stamp.generation.get() != epoch.resource_generation
            || stamp.submission.get() != submission
            || work.extent() != self.extent
        {
            return Err(LensOpticsControlError::InvalidControls);
        }
        qualify(
            &d,
            ResourceId(0),
            shape(self.extent),
            RequiredView::Read,
            ResourceViews {
                texture: Some(inputs.source),
                histogram: None,
                srv: inputs.source_srv,
                uav: None,
                rtv: None,
                dsv: None,
            },
        )
        .map_err(|_| LensOpticsControlError::InvalidInputs)?;
        let source = n(inputs.source.cast::<IUnknown>())?;
        if source.as_raw() as usize as u64 != work.source().resource.get() {
            return Err(LensOpticsControlError::InvalidInputs);
        }
        let source_srv = n(inputs.source_srv.cast::<IUnknown>())?;
        let bytes = work.constants();
        n(unsafe { d.GetDeviceRemovedReason() })?;
        unsafe {
            context.UpdateSubresource(
                self.buffer[0]
                    .as_ref()
                    .expect("private exact lens optics CB"),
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
        })));
        Ok(())
    }
}
#[derive(Clone, Copy)]
pub struct LensOpticsRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a LensOpticsConstants,
}
#[derive(Clone, Copy)]
pub(super) struct Registration<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    source: ResourceId,
    constants: &'a LensOpticsConstants,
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
        let error = GraphError::InvalidLensOpticsControls(plan, self.pass);
        let current = self.constants.current.borrow();
        let Some(pin) = current.as_ref() else {
            return Err(error);
        };
        if epoch != self.constants.epoch || pin.submission != submission {
            return Err(error);
        }
        let Some(NativeBinding {
            source:
                Source::Input {
                    texture,
                    srv,
                    producer_epoch,
                    producer_submission,
                },
            ..
        }) = resources.iter().find(|r| r.id == self.source)
        else {
            return Err(error);
        };
        if *producer_epoch != epoch
            || *producer_submission != submission
            || identity(*texture)? != pin.source
            || identity(*srv)? != pin.source_srv
        {
            return Err(error);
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
    r: LensOpticsRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3], Registration<'a>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [base, out] = pass.ports() else {
        return Err(error);
    };
    let e = r.constants.extent;
    if !extent_valid(e)
        || epoch != r.constants.epoch
        || identity(context)? != r.constants.context
        || identity(device)? != r.constants.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
        || base.role != PortRole::Read
        || out.role != PortRole::Write
        || base.shape != shape(e)
        || out.shape != shape(e)
        || !matches!(storage(plan, base.id), Some(Storage::Input { .. }))
        || !matches!(
            storage(plan, out.id),
            Some(Storage::Transient | Storage::Retained)
        )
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
            constants: r.constants,
        },
    ))
}
pub(super) fn check_family(registered: &[PassRecipe<'_>]) -> Result<(), GraphError> {
    let count = registered
        .iter()
        .filter(|r| matches!(r, PassRecipe::DisplayLensOptics(_)))
        .count();
    if count != 0 && (count != 1 || registered.len() != 1) {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
