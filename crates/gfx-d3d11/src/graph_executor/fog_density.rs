//! Closed actual current owned fog baseline and explicit local density medium pair.
use super::*;
use gge_shader_pack::fog::density::{CONSTANT_BYTES, Work};
use std::{
    cell::{Cell, RefCell},
    marker::PhantomData,
    rc::Rc,
};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FogDensityControlError {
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
fn n<T>(r: windows::core::Result<T>) -> Result<T, FogDensityControlError> {
    r.map_err(|e| FogDensityControlError::Native(e.code().0))
}
fn extent_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|x| (1..=4096).contains(&x))
        && e[0].checked_mul(e[1]).is_some_and(|x| x <= 262144)
}
const SOURCES: [Domain; 6] = [
    Domain::SceneLinearRec709,
    Domain::FogBackground,
    Domain::FogBackDepth,
    Domain::FogFrontLayer,
    Domain::FogFrontDepth,
    Domain::FogSurfaceMask,
];
fn shape(e: [u32; 2], domain: Domain) -> Shape {
    Shape {
        width: e[0],
        height: e[1],
        samples: 1,
        format: if matches!(domain, Domain::FogBackDepth | Domain::FogFrontDepth) {
            Format::R32DepthFamily
        } else {
            Format::Rgba32Float
        },
        domain,
    }
}
#[derive(Clone, Copy)]
pub struct FogDensityNativeInput<'a> {
    pub texture: &'a ID3D11Texture2D,
    pub srv: &'a ID3D11ShaderResourceView,
}
struct Uploaded {
    submission: u64,
    textures: [IUnknown; 6],
    srvs: [IUnknown; 6],
}
/// Paired private native 128- and 160-byte b0s and canonical pins for all
/// six actual current owner source roles. No retagged source or depth loan.
pub struct FogDensityConstants {
    baseline: [Option<ID3D11Buffer>; 1],
    buffer: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: RefCell<Option<Uploaded>>,
    _thread: PhantomData<Rc<()>>,
}
impl FogDensityConstants {
    /// # Safety
    /// Actual legitimate owner-thread serialized immediate context.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, FogDensityControlError> {
        if epoch.device_owner == 0 || epoch.device_generation == 0 || epoch.resource_generation == 0
        {
            return Err(FogDensityControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(FogDensityControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(FogDensityControlError::NotImmediate);
        }
        let d = n(unsafe { context.GetDevice() })?;
        n(unsafe { d.GetDeviceRemovedReason() })?;
        let make_buffer = |size| {
            let mut b = None;
            n(unsafe {
                d.CreateBuffer(
                    &D3D11_BUFFER_DESC {
                        ByteWidth: size,
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut b),
                )
            })?;
            b.ok_or(FogDensityControlError::MissingBuffer)
        };
        Ok(Self {
            baseline: [Some(make_buffer(fog::FOG_CONSTANT_BYTES as u32)?)],
            buffer: [Some(make_buffer(CONSTANT_BYTES as u32)?)],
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
    /// current weather, authored local source and six scene/depth/front roles,
    /// not an inferred render stage. Inputs must be current serialized native
    /// producer loans, without independent mutation during graph execution.
    /// Any failed attempt revokes the previous current proof.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        work: Work,
        inputs: [FogDensityNativeInput<'_>; 6],
    ) -> Result<(), FogDensityControlError> {
        drop(self.current.replace(None));
        if epoch != self.epoch {
            return Err(FogDensityControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(FogDensityControlError::NotImmediate);
        }
        let d = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context || n(d.cast::<IUnknown>())? != self.device
        {
            return Err(FogDensityControlError::ForeignContext);
        }
        if submission == 0 || self.last_attempt.get().is_some_and(|v| submission <= v) {
            return Err(FogDensityControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        let g = work.fog().frame().weather.geometry;
        if g.stamp.generation.get() != epoch.resource_generation
            || g.stamp.submission.get() != submission
            || g.extent != self.extent
        {
            return Err(FogDensityControlError::InvalidControls);
        }
        let mut textures: [Option<IUnknown>; 6] = Default::default();
        let mut srvs: [Option<IUnknown>; 6] = Default::default();
        for (i, (input, proof)) in inputs.into_iter().zip(work.views()).enumerate() {
            qualify(
                &d,
                ResourceId(i as u16),
                shape(self.extent, SOURCES[i]),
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
            .map_err(|_| FogDensityControlError::InvalidInputs)?;
            if matches!(SOURCES[i], Domain::FogBackDepth | Domain::FogFrontDepth) {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                unsafe {
                    input.texture.GetDesc(&mut desc);
                }
                if desc.BindFlags & D3D11_BIND_DEPTH_STENCIL.0 as u32 == 0 {
                    return Err(FogDensityControlError::InvalidInputs);
                }
            }
            let texture = n(input.texture.cast::<IUnknown>())?;
            if texture.as_raw() as usize as u64 != proof.resource.get()
                || textures[..i].iter().flatten().any(|v| *v == texture)
            {
                return Err(FogDensityControlError::InvalidInputs);
            }
            textures[i] = Some(texture);
            srvs[i] = Some(n(input.srv.cast::<IUnknown>())?);
        }
        let bytes = work.constants();
        let prefix: &[u8; fog::FOG_CONSTANT_BYTES] = bytes[..fog::FOG_CONSTANT_BYTES]
            .try_into()
            .expect("fixed fog baseline prefix");
        if !fog::controls_valid(prefix, self.extent) {
            return Err(FogDensityControlError::InvalidControls);
        }
        n(unsafe { d.GetDeviceRemovedReason() })?;
        unsafe {
            context.UpdateSubresource(
                self.baseline[0]
                    .as_ref()
                    .expect("private exact fog baseline CB"),
                0,
                None,
                prefix.as_ptr().cast(),
                0,
                0,
            );
            context.UpdateSubresource(
                self.buffer[0]
                    .as_ref()
                    .expect("private exact density fog CB"),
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
            textures: textures.map(|v| v.expect("all six validated textures")),
            srvs: srvs.map(|v| v.expect("all six validated SRVs")),
        })));
        Ok(())
    }
}
/// Trusted native owner recipe. Baseline uses actual unchanged CSFogVolume
/// and final uses CSFogLocalDensity from the verified pair. COM identity
/// qualifies lineage/device, not arbitrary shader bytecode.
#[derive(Clone, Copy)]
pub struct FogDensityRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a FogDensityConstants,
}
#[derive(Clone, Copy)]
pub(super) struct Registration<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    sources: [ResourceId; 6],
    constants: &'a FogDensityConstants,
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
        let error = GraphError::InvalidFogDensityControls(plan, self.pass);
        let current = self.constants.current.borrow();
        let Some(pin) = current.as_ref() else {
            return Err(error);
        };
        if epoch != self.constants.epoch || pin.submission != submission {
            return Err(error);
        }
        for (i, resource) in self.sources.into_iter().enumerate() {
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
                || identity(*texture)? != pin.textures[i]
                || identity(*srv)? != pin.srvs[i]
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
fn scratch(
    plan: &CheckedExecutionPlan,
    p: &PlannedPort,
    domain: Domain,
    e: [u32; 2],
    role: PortRole,
) -> bool {
    p.role == role
        && p.shape == shape(e, domain)
        && matches!(
            storage(plan, p.id),
            Some(Storage::Transient | Storage::Retained)
        )
}
fn input(plan: &CheckedExecutionPlan, p: &PlannedPort, domain: Domain, e: [u32; 2]) -> bool {
    p.role == PortRole::Read
        && p.shape == shape(e, domain)
        && matches!(storage(plan, p.id), Some(Storage::Input { .. }))
}
fn writer(plan: &CheckedExecutionPlan, id: ResourceId) -> Option<&PlannedPass> {
    plan.passes().iter().find(|p| {
        p.ports()
            .iter()
            .any(|q| q.id == id && q.role == PortRole::Write)
    })
}
#[allow(
    clippy::too_many_arguments,
    reason = "exact paired current native fog baseline/density admission"
)]
pub(super) fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    selected: PassRecipe<'a>,
    r: FogDensityRecipe<'a>,
    registered: &[PassRecipe<'a>],
) -> Result<(ComputeRecipe<'a>, [u32; 3], Option<Registration<'a>>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let e = r.constants.extent;
    if !extent_valid(e)
        || epoch != r.constants.epoch
        || identity(context)? != r.constants.context
        || identity(device)? != r.constants.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
        || plan.passes().len() != 2
        || !plan.history().is_empty()
    {
        return Err(error);
    }
    let scratch_port = |p: &PlannedPort, domain, role| scratch(plan, p, domain, e, role);
    let read = |p, domain| input(plan, p, domain, e);
    let (buffer, size, registration) = match selected {
        PassRecipe::FogDensityBaseline(_) => {
            let [p0, p1, p2, p3, p4, p5, color, optical, samples] = pass.ports() else {
                return Err(error);
            };
            if [p0, p1, p2, p3, p4, p5]
                .into_iter()
                .zip(SOURCES)
                .any(|(p, d)| !read(p, d))
                || !scratch_port(color, Domain::FogDensityBaselineColor, PortRole::Write)
                || !scratch_port(optical, Domain::FogDensityBaselineOptical, PortRole::Write)
                || !scratch_port(samples, Domain::FogDensityBaselineSamples, PortRole::Write)
            {
                return Err(error);
            }
            (&r.constants.baseline, fog::FOG_CONSTANT_BYTES, None)
        }
        PassRecipe::FogDensityApply(_) => {
            let [
                color,
                optical,
                samples,
                original,
                background,
                front,
                out,
                diagnostic,
            ] = pass.ports()
            else {
                return Err(error);
            };
            if !scratch_port(color, Domain::FogDensityBaselineColor, PortRole::Read)
                || !scratch_port(optical, Domain::FogDensityBaselineOptical, PortRole::Read)
                || !scratch_port(samples, Domain::FogDensityBaselineSamples, PortRole::Read)
                || !read(original, Domain::SceneLinearRec709)
                || !read(background, Domain::FogBackground)
                || !read(front, Domain::FogFrontLayer)
                || !scratch_port(out, Domain::SceneLinearRec709, PortRole::Write)
                || !scratch_port(diagnostic, Domain::FogDensityDiagnostic, PortRole::Write)
                || !plan.exports().eq([out.id])
            {
                return Err(error);
            }
            let baseline = writer(plan, color.id).ok_or(error)?;
            let [p0, p1, p2, p3, p4, p5, bcolor, boptical, bsamples] = baseline.ports() else {
                return Err(error);
            };
            let ids = [p0.id, p1.id, p2.id, p3.id, p4.id, p5.id];
            if [bcolor.id, boptical.id, bsamples.id] != [color.id, optical.id, samples.id]
                || [original.id, background.id, front.id] != [p0.id, p1.id, p3.id]
                || writer(plan, optical.id).map(PlannedPass::id) != Some(baseline.id())
                || writer(plan, samples.id).map(PlannedPass::id) != Some(baseline.id())
            {
                return Err(error);
            }
            let Some(PassRecipe::FogDensityBaseline(b)) = registered
                .iter()
                .find(|v| v.key() == (plan.id(), baseline.id()))
                .copied()
            else {
                return Err(error);
            };
            if !std::ptr::eq(b.constants, r.constants) || identity(b.shader)? == identity(r.shader)?
            {
                return Err(error);
            }
            (
                &r.constants.buffer,
                CONSTANT_BYTES,
                Some(Registration {
                    plan: plan.id(),
                    pass: pass.id(),
                    sources: ids,
                    constants: r.constants,
                }),
            )
        }
        _ => return Err(error),
    };
    let cb = buffer[0].as_ref().ok_or(error)?;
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
pub(super) fn check_family(registered: &[PassRecipe<'_>]) -> Result<(), GraphError> {
    let baseline = registered
        .iter()
        .filter(|r| matches!(r, PassRecipe::FogDensityBaseline(_)))
        .count();
    let compose = registered
        .iter()
        .filter(|r| matches!(r, PassRecipe::FogDensityApply(_)))
        .count();
    if baseline + compose != 0
        && (baseline != 1
            || compose != 1
            || registered.len() != 2
            || registered[0].key().0 != registered[1].key().0)
    {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
