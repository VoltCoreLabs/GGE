//! Closed same-owner actual G09 detail baseline, native G05 trace and
//! separate owned wet-land puddle composition.
use super::*;
use gge_shader_pack::water::{
    CONSTANT_BYTES,
    puddle::{CONSTANT_BYTES as PUDDLE_BYTES, TRACE_BYTES, Work as PuddleWork},
};
use std::{
    cell::{Cell, RefCell},
    marker::PhantomData,
    rc::Rc,
};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WaterPuddleControlError {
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
fn n<T>(r: windows::core::Result<T>) -> Result<T, WaterPuddleControlError> {
    r.map_err(|e| WaterPuddleControlError::Native(e.code().0))
}
fn extent_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|v| (1..=4096).contains(&v))
        && e[0].checked_mul(e[1]).is_some_and(|v| v <= 262144)
}
const INPUT_DOMAINS: [Domain; 11] = [
    Domain::SceneLinearRec709,
    Domain::WaterSurfaceDepth,
    Domain::WaterSurfaceNormal,
    Domain::WaterMaterial,
    Domain::WaterDiffuseComponent,
    Domain::WaterBackgroundDepth,
    Domain::WaterBackgroundNormal,
    Domain::WaterBackgroundColor,
    Domain::WaterDetailFoam,
    Domain::WaterPuddleReflectionMaterial,
    Domain::WaterPuddleFilm,
];
const BASELINE_DOMAINS: [Domain; 4] = [
    Domain::WaterPuddleBaselineColor,
    Domain::WaterPuddleBaselineReflection,
    Domain::WaterPuddleBaselineTransmission,
    Domain::WaterPuddleBaselineDiagnostic,
];
const TRACE_DOMAINS: [Domain; 2] = [Domain::WaterPuddleFreshReflection, Domain::WaterPuddleHit];
const FINAL_DOMAINS: [Domain; 4] = [
    Domain::SceneLinearRec709,
    Domain::WaterReflectionHit,
    Domain::WaterTransmissionHit,
    Domain::WaterDiagnostic,
];
fn shape(e: [u32; 2], domain: Domain) -> Shape {
    Shape {
        width: e[0],
        height: e[1],
        samples: 1,
        format: if matches!(
            domain,
            Domain::WaterSurfaceDepth | Domain::WaterBackgroundDepth
        ) {
            Format::R32DepthFamily
        } else {
            Format::Rgba32Float
        },
        domain,
    }
}
#[derive(Clone, Copy)]
pub struct WaterPuddleNativeInput<'a> {
    pub texture: &'a ID3D11Texture2D,
    pub srv: &'a ID3D11ShaderResourceView,
}
struct Pin {
    texture: IUnknown,
    srv: IUnknown,
}
struct Uploaded {
    submission: u64,
    pins: [Pin; 11],
}
/// Private old96, actual G05 trace48 and new144 composition values share
/// the exact validated same-frame projection, owner and eleven SRV pins.
pub struct WaterPuddleConstants {
    baseline: [Option<ID3D11Buffer>; 1],
    trace: [Option<ID3D11Buffer>; 1],
    compose: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: RefCell<Option<Uploaded>>,
    _thread: PhantomData<Rc<()>>,
}
impl WaterPuddleConstants {
    /// # Safety
    /// Actual legitimate owner-thread serialized immediate context.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, WaterPuddleControlError> {
        if epoch.device_owner == 0 || epoch.device_generation == 0 || epoch.resource_generation == 0
        {
            return Err(WaterPuddleControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(WaterPuddleControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(WaterPuddleControlError::NotImmediate);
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
            b.ok_or(WaterPuddleControlError::MissingBuffer)
        };
        Ok(Self {
            baseline: [Some(make_buffer(CONSTANT_BYTES as u32)?)],
            trace: [Some(make_buffer(TRACE_BYTES as u32)?)],
            compose: [Some(make_buffer(PUDDLE_BYTES as u32)?)],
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
    /// Actual current loan identities from the same authorized native
    /// producer: old t0..8 original, front D32, normal, material, diffuse,
    /// background D32, normal, radiance, detail; actual current puddle
    /// reflection material and film. No independently mutating native loans.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        work: PuddleWork,
        inputs: [WaterPuddleNativeInput<'_>; 11],
    ) -> Result<(), WaterPuddleControlError> {
        drop(self.current.replace(None));
        if epoch != self.epoch {
            return Err(WaterPuddleControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(WaterPuddleControlError::NotImmediate);
        }
        let d = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context || n(d.cast::<IUnknown>())? != self.device
        {
            return Err(WaterPuddleControlError::ForeignContext);
        }
        if submission == 0 || self.last_attempt.get().is_some_and(|v| submission <= v) {
            return Err(WaterPuddleControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        let g = work.wave().frame().weather.geometry;
        if g.stamp.generation.get() != epoch.resource_generation
            || g.stamp.submission.get() != submission
            || g.extent != self.extent
        {
            return Err(WaterPuddleControlError::InvalidControls);
        }
        let bytes = work.constants();
        let prefix: &[u8; CONSTANT_BYTES] = bytes[..CONSTANT_BYTES]
            .try_into()
            .expect("fixed water prefix");
        if !water::controls_valid(prefix, self.extent) {
            return Err(WaterPuddleControlError::InvalidControls);
        }
        let trace = work.trace_constants();
        let settings = work.settings();
        if bytes[CONSTANT_BYTES..] != trace
            || trace[..16] != prefix[..16]
            || trace[32..48] != prefix[80..96]
            || !(1. ..=12.).contains(&settings.max_distance)
            || !(0.025..=0.5).contains(&settings.thickness)
            || !(f32::MIN_POSITIVE..=1.).contains(&settings.strength)
            || work.wave().wetness() < f32::MIN_POSITIVE
        {
            return Err(WaterPuddleControlError::InvalidControls);
        }
        let mut pins: [Option<Pin>; 11] = std::array::from_fn(|_| None);
        for (i, input) in inputs.into_iter().enumerate() {
            qualify(
                &d,
                ResourceId(i as u16),
                shape(self.extent, INPUT_DOMAINS[i]),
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
            .map_err(|_| WaterPuddleControlError::InvalidInputs)?;
            if matches!(
                INPUT_DOMAINS[i],
                Domain::WaterSurfaceDepth | Domain::WaterBackgroundDepth
            ) {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                unsafe {
                    input.texture.GetDesc(&mut desc);
                }
                if desc.BindFlags & D3D11_BIND_DEPTH_STENCIL.0 as u32 == 0 {
                    return Err(WaterPuddleControlError::InvalidInputs);
                }
            }
            let texture = n(input.texture.cast::<IUnknown>())?;
            if texture.as_raw() as usize as u64 != work.inputs()[i].get()
                || pins[..i].iter().flatten().any(|v| v.texture == texture)
            {
                return Err(WaterPuddleControlError::InvalidInputs);
            }
            pins[i] = Some(Pin {
                texture,
                srv: n(input.srv.cast::<IUnknown>())?,
            });
        }
        n(unsafe { d.GetDeviceRemovedReason() })?;
        unsafe {
            context.UpdateSubresource(
                self.baseline[0]
                    .as_ref()
                    .expect("private water baseline CB"),
                0,
                None,
                prefix.as_ptr().cast(),
                0,
                0,
            );
            context.UpdateSubresource(
                self.trace[0].as_ref().expect("private puddle G05 trace CB"),
                0,
                None,
                trace.as_ptr().cast(),
                0,
                0,
            );
            context.UpdateSubresource(
                self.compose[0].as_ref().expect("private water puddle CB"),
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
            pins: pins.map(|p| p.expect("eleven qualified native water pins")),
        })));
        Ok(())
    }
}
/// Legitimate owner selects exact unchanged compiled CSWaterDetailFoam,
/// CSSsrTrace, and distinct CSWaterPuddle from its trusted verified pack;
/// an arbitrary COM shader alone does not authenticate these semantics.
#[derive(Clone, Copy)]
pub struct WaterPuddleRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a WaterPuddleConstants,
}
#[derive(Clone, Copy)]
pub(super) struct Registration<'a> {
    plan: PlanId,
    pass: PassId,
    inputs: [ResourceId; 11],
    constants: &'a WaterPuddleConstants,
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
        let error = GraphError::InvalidWaterPuddleControls(plan, self.pass);
        let current = self.constants.current.borrow();
        let pin = current.as_ref().ok_or(error)?;
        if epoch != self.constants.epoch || pin.submission != submission {
            return Err(error);
        }
        for (id, pin) in self.inputs.into_iter().zip(&pin.pins) {
            let Some(NativeBinding {
                source:
                    Source::Input {
                        texture,
                        srv,
                        producer_epoch,
                        producer_submission,
                    },
                ..
            }) = resources.iter().find(|r| r.id == id)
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
fn input(plan: &CheckedExecutionPlan, p: &PlannedPort, domain: Domain, e: [u32; 2]) -> bool {
    p.role == PortRole::Read
        && p.shape == shape(e, domain)
        && matches!(storage(plan, p.id), Some(Storage::Input { .. }))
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
        && matches!(storage(plan, p.id), Some(Storage::Transient))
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
    reason = "exact same-holder current native G09/G05/puddle recipe admission"
)]
pub(super) fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    selected: PassRecipe<'a>,
    r: WaterPuddleRecipe<'a>,
    registered: &[PassRecipe<'a>],
) -> Result<(ComputeRecipe<'a>, [u32; 3], Option<Registration<'a>>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let e = r.constants.extent;
    if !extent_valid(e)
        || epoch != r.constants.epoch
        || identity(context)? != r.constants.context
        || identity(device)? != r.constants.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
        || plan.passes().len() != 3
        || !plan.history().is_empty()
    {
        return Err(error);
    }
    let (buffer, size, registration) = match selected {
        PassRecipe::WaterPuddleBaseline(_) => {
            let Some((reads, writes)) = pass.ports().split_at_checked(9) else {
                return Err(error);
            };
            if writes.len() != 4
                || reads
                    .iter()
                    .zip(INPUT_DOMAINS[..9].iter().copied())
                    .any(|(p, d)| !input(plan, p, d, e))
                || writes
                    .iter()
                    .zip(BASELINE_DOMAINS)
                    .any(|(p, d)| !scratch(plan, p, d, e, PortRole::Write))
            {
                return Err(error);
            }
            (&r.constants.baseline, CONSTANT_BYTES, None)
        }
        PassRecipe::WaterPuddleTrace(_) => {
            let [depth, normal, material, source, fresh, hit] = pass.ports() else {
                return Err(error);
            };
            if [depth, normal, material, source]
                .into_iter()
                .zip([
                    INPUT_DOMAINS[5],
                    INPUT_DOMAINS[6],
                    INPUT_DOMAINS[9],
                    INPUT_DOMAINS[7],
                ])
                .any(|(p, d)| !input(plan, p, d, e))
                || [fresh, hit]
                    .into_iter()
                    .zip(TRACE_DOMAINS)
                    .any(|(p, d)| !scratch(plan, p, d, e, PortRole::Write))
            {
                return Err(error);
            }
            (&r.constants.trace, TRACE_BYTES, None)
        }
        PassRecipe::WaterPuddle(_) => {
            let Some((old, rest)) = pass.ports().split_at_checked(4) else {
                return Err(error);
            };
            let Some((inputs, rest)) = rest.split_at_checked(11) else {
                return Err(error);
            };
            let Some((trace, output)) = rest.split_at_checked(2) else {
                return Err(error);
            };
            if output.len() != 4
                || old
                    .iter()
                    .zip(BASELINE_DOMAINS)
                    .any(|(p, d)| !scratch(plan, p, d, e, PortRole::Read))
                || inputs
                    .iter()
                    .zip(INPUT_DOMAINS)
                    .any(|(p, d)| !input(plan, p, d, e))
                || trace
                    .iter()
                    .zip(TRACE_DOMAINS)
                    .any(|(p, d)| !scratch(plan, p, d, e, PortRole::Read))
                || output.iter().zip(FINAL_DOMAINS).any(|(p, d)| {
                    p.role != PortRole::Write
                        || p.shape != shape(e, d)
                        || !matches!(
                            storage(plan, p.id),
                            Some(Storage::Transient | Storage::Retained)
                        )
                })
                || !plan.exports().eq([output[0].id])
            {
                return Err(error);
            }
            let baseline = writer(plan, old[0].id).ok_or(error)?;
            let trace_writer = writer(plan, trace[0].id).ok_or(error)?;
            if old
                .iter()
                .any(|p| writer(plan, p.id).map(PlannedPass::id) != Some(baseline.id()))
                || trace
                    .iter()
                    .any(|p| writer(plan, p.id).map(PlannedPass::id) != Some(trace_writer.id()))
                || !baseline
                    .ports()
                    .iter()
                    .map(|p| p.id)
                    .eq(inputs[..9].iter().chain(old).map(|p| p.id))
                || !trace_writer.ports().iter().map(|p| p.id).eq([
                    inputs[5].id,
                    inputs[6].id,
                    inputs[9].id,
                    inputs[7].id,
                    trace[0].id,
                    trace[1].id,
                ])
                || !plan.passes().iter().map(PlannedPass::id).eq([
                    baseline.id(),
                    trace_writer.id(),
                    pass.id(),
                ])
            {
                return Err(error);
            }
            let Some(PassRecipe::WaterPuddleBaseline(b)) = registered
                .iter()
                .find(|v| v.key() == (plan.id(), baseline.id()))
                .copied()
            else {
                return Err(error);
            };
            let Some(PassRecipe::WaterPuddleTrace(t)) = registered
                .iter()
                .find(|v| v.key() == (plan.id(), trace_writer.id()))
                .copied()
            else {
                return Err(error);
            };
            if !std::ptr::eq(b.constants, r.constants)
                || !std::ptr::eq(t.constants, r.constants)
                || identity(b.shader)? == identity(t.shader)?
                || identity(b.shader)? == identity(r.shader)?
                || identity(t.shader)? == identity(r.shader)?
            {
                return Err(error);
            }
            let inputs = std::array::from_fn(|i| inputs[i].id);
            (
                &r.constants.compose,
                PUDDLE_BYTES,
                Some(Registration {
                    plan: plan.id(),
                    pass: pass.id(),
                    inputs,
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
        .filter(|v| matches!(v, PassRecipe::WaterPuddleBaseline(_)))
        .count();
    let trace = registered
        .iter()
        .filter(|v| matches!(v, PassRecipe::WaterPuddleTrace(_)))
        .count();
    let compose = registered
        .iter()
        .filter(|v| matches!(v, PassRecipe::WaterPuddle(_)))
        .count();
    if baseline + trace + compose != 0
        && (baseline != 1
            || trace != 1
            || compose != 1
            || registered.len() != 3
            || registered
                .iter()
                .any(|r| r.key().0 != registered[0].key().0))
    {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
