//! Closed same-owner current old atmosphere + authored sun disk pair.
//! Entire visible sky base including residual and known boundary are explicitly
//! sunless in the trusted owner Work; no color inference or retagged source.
use super::*;
use gge_shader_pack::weather_light::sun_disk::{CONSTANT_BYTES, Work};
use std::cell::RefCell;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SolarDiskControlError {
    Weather(WeatherControlError),
    InvalidControls,
    InvalidInputs,
    Native(i32),
}
fn native_error<T>(r: windows::core::Result<T>) -> Result<T, SolarDiskControlError> {
    r.map_err(|e| SolarDiskControlError::Native(e.code().0))
}
fn disk_valid(bytes: &[u8; CONSTANT_BYTES], extent: [u32; 2]) -> bool {
    let prefix: &[u8; ATMOSPHERE_CONSTANT_BYTES] = bytes[..ATMOSPHERE_CONSTANT_BYTES]
        .try_into()
        .expect("exact old atmosphere prefix");
    if !atmosphere_controls_valid(prefix, extent) {
        return false;
    }
    let words: [u32; 8] = std::array::from_fn(|i| {
        u32::from_le_bytes(
            bytes[112 + i * 4..116 + i * 4]
                .try_into()
                .expect("exact disk extension"),
        )
    });
    let v = words.map(f32::from_bits);
    let zero = |i: usize| words[i] & 0x7fff_ffff == 0;
    (0..3).all(|i| zero(i) || (words[i] & 0x8000_0000 == 0 && v[i].is_normal() && v[i] <= 64.))
        && (0..3).any(|i| !zero(i))
        && zero(3)
        && v[4].is_normal()
        && v[5].is_normal()
        && v[4] >= 0.00000099
        && v[5] <= 0.0009
        && v[5] - v[4] >= 0.000001
        && zero(6)
        && zero(7)
}
const INPUT_DOMAINS: [Domain; 7] = [
    Domain::SceneLinearRec709,
    Domain::WeatherDirect,
    Domain::WeatherAmbient,
    Domain::WeatherSunlessBoundary,
    Domain::WeatherSurfaceMask,
    Domain::WeatherDeviceDepth,
    Domain::WeatherSkyRay,
];
fn shape(e: [u32; 2], domain: Domain) -> Shape {
    Shape {
        width: e[0],
        height: e[1],
        samples: 1,
        domain,
        format: if domain == Domain::WeatherDeviceDepth {
            Format::R32DepthFamily
        } else {
            Format::Rgba32Float
        },
    }
}
#[derive(Clone, Copy)]
pub struct SolarDiskNativeInput<'a> {
    pub texture: &'a ID3D11Texture2D,
    pub srv: &'a ID3D11ShaderResourceView,
}
struct Pin {
    texture: IUnknown,
    srv: IUnknown,
}
struct Uploaded {
    submission: u64,
    pins: [Pin; 7],
}
/// Private exact old112 and new144 native b0s, both fed from the same
/// explicitly sunless current Work and exact actual native view pins.
pub struct SolarDiskConstants {
    atmosphere: AtmosphereConstants,
    disk: WeatherNative<CONSTANT_BYTES>,
    current: RefCell<Option<Uploaded>>,
    last_attempt: Cell<Option<u64>>,
}
impl SolarDiskConstants {
    /// # Safety
    /// Actual legitimate owner-thread serialized immediate context.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, SolarDiskControlError> {
        Ok(Self {
            atmosphere: unsafe { AtmosphereConstants::new(context, epoch, extent) }
                .map_err(SolarDiskControlError::Weather)?,
            disk: unsafe { WeatherNative::new(context, epoch, extent) }
                .map_err(SolarDiskControlError::Weather)?,
            current: RefCell::new(None),
            last_attempt: Cell::new(None),
        })
    }
    /// # Safety
    /// Actual same owner explicitly attests the entire visible sky original
    /// including residual and boundary sunless; ordered t0..6 inputs are
    /// exact current native producer loans, without independent mutation.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        work: Work,
        inputs: [SolarDiskNativeInput<'_>; 7],
    ) -> Result<(), SolarDiskControlError> {
        drop(self.current.replace(None));
        self.atmosphere.native.current.set(None);
        self.disk.current.set(None);
        let result = (|| {
            if epoch != self.disk.epoch
                || submission == 0
                || self.last_attempt.get().is_some_and(|v| submission <= v)
                || unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE
            {
                return Err(SolarDiskControlError::InvalidControls);
            }
            let d = native_error(unsafe { context.GetDevice() })?;
            if native_error(context.cast::<IUnknown>())? != self.disk.context
                || native_error(d.cast::<IUnknown>())? != self.disk.device
            {
                return Err(SolarDiskControlError::InvalidControls);
            }
            self.last_attempt.set(Some(submission));
            let f = work.atmosphere().frame().geometry;
            if f.stamp.generation.get() != epoch.resource_generation
                || f.stamp.submission.get() != submission
                || f.extent != self.disk.extent
            {
                return Err(SolarDiskControlError::InvalidControls);
            }
            let bytes = work
                .constants()
                .map_err(|_| SolarDiskControlError::InvalidControls)?;
            let prefix: &[u8; ATMOSPHERE_CONSTANT_BYTES] = bytes[..ATMOSPHERE_CONSTANT_BYTES]
                .try_into()
                .expect("exact old atmosphere prefix");
            if !disk_valid(&bytes, self.disk.extent) {
                return Err(SolarDiskControlError::InvalidControls);
            }
            let mut pins: [Option<Pin>; 7] = std::array::from_fn(|_| None);
            for (i, input) in inputs.into_iter().enumerate() {
                qualify(
                    &d,
                    ResourceId(i as u16),
                    shape(self.disk.extent, INPUT_DOMAINS[i]),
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
                .map_err(|_| SolarDiskControlError::InvalidInputs)?;
                if INPUT_DOMAINS[i] == Domain::WeatherDeviceDepth {
                    let mut desc = D3D11_TEXTURE2D_DESC::default();
                    unsafe { input.texture.GetDesc(&mut desc) };
                    if desc.BindFlags & D3D11_BIND_DEPTH_STENCIL.0 as u32 == 0 {
                        return Err(SolarDiskControlError::InvalidInputs);
                    }
                }
                let texture = native_error(input.texture.cast::<IUnknown>())?;
                if texture.as_raw() as usize as u64 != work.views()[i].resource.get()
                    || pins[..i].iter().flatten().any(|v| v.texture == texture)
                {
                    return Err(SolarDiskControlError::InvalidInputs);
                }
                pins[i] = Some(Pin {
                    texture,
                    srv: native_error(input.srv.cast::<IUnknown>())?,
                });
            }
            unsafe { self.atmosphere.update(context, epoch, submission, prefix) }
                .map_err(SolarDiskControlError::Weather)?;
            unsafe {
                self.disk
                    .update(context, epoch, submission, &bytes, disk_valid)
            }
            .map_err(SolarDiskControlError::Weather)?;
            drop(self.current.replace(Some(Uploaded {
                submission,
                pins: pins.map(|p| p.expect("seven canonical current sunless inputs")),
            })));
            Ok(())
        })();
        if result.is_err() {
            self.atmosphere.native.current.set(None);
            self.disk.current.set(None);
        }
        result
    }
}
/// Legitimate owner selects exact verified native old and new programs;
/// COM identity alone does not establish trusted shader semantics.
#[derive(Clone, Copy)]
pub struct SolarDiskRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a SolarDiskConstants,
}
#[derive(Clone, Copy)]
pub(in crate::graph_executor) struct Registration<'a> {
    plan: PlanId,
    pass: PassId,
    inputs: [ResourceId; 7],
    constants: &'a SolarDiskConstants,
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
        let error = GraphError::InvalidSolarDiskControls(plan, self.pass);
        let current = self.constants.current.borrow();
        let current = current.as_ref().ok_or(error)?;
        if self.constants.disk.epoch != epoch
            || current.submission != submission
            || !self.constants.atmosphere.is_current(epoch, submission)
            || !self.constants.disk.is_current(epoch, submission)
        {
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
            self.constants.atmosphere.native.current.set(None);
            self.constants.disk.current.set(None);
        }
    }
}
fn storage(plan: &CheckedExecutionPlan, id: ResourceId) -> Option<Storage> {
    plan.resources()
        .iter()
        .find(|r| r.resource.id == id)
        .map(|r| r.resource.storage)
}
fn reads_valid(plan: &CheckedExecutionPlan, reads: &[PlannedPort], e: [u32; 2]) -> bool {
    reads.len() == 7
        && reads.iter().zip(INPUT_DOMAINS).all(|(p, d)| {
            p.role == PortRole::Read
                && p.shape == shape(e, d)
                && matches!(storage(plan, p.id), Some(Storage::Input { .. }))
        })
}
fn scratch(
    plan: &CheckedExecutionPlan,
    p: &PlannedPort,
    e: [u32; 2],
    domain: Domain,
    role: PortRole,
) -> bool {
    p.role == role
        && p.shape == shape(e, domain)
        && matches!(
            storage(plan, p.id),
            Some(Storage::Transient | Storage::Retained)
        )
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
    reason = "exact private paired current weather reference and disk source writer"
)]
pub(in crate::graph_executor) fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    selected: PassRecipe<'a>,
    r: SolarDiskRecipe<'a>,
    registered: &[PassRecipe<'a>],
) -> Result<(ComputeRecipe<'a>, [u32; 3], Option<Registration<'a>>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let e = r.constants.disk.extent;
    if plan.passes().len() != 2
        || !plan.history().is_empty()
        || !extent_valid(e)
        || epoch != r.constants.disk.epoch
        || identity(context)? != r.constants.disk.context
        || identity(device)? != r.constants.disk.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    let p = pass.ports();
    let (buffer, size, registration) = match selected {
        PassRecipe::WeatherSolarDiskBaseline(_) => {
            let [_, _, _, _, _, _, _, old, diag] = p else {
                return Err(error);
            };
            if !reads_valid(plan, &p[..7], e)
                || !scratch(
                    plan,
                    old,
                    e,
                    Domain::WeatherSolarDiskReferenceColor,
                    PortRole::Write,
                )
                || !scratch(
                    plan,
                    diag,
                    e,
                    Domain::WeatherSolarDiskReferenceDiagnostic,
                    PortRole::Write,
                )
            {
                return Err(error);
            }
            (
                &r.constants.atmosphere.native.values,
                ATMOSPHERE_CONSTANT_BYTES,
                None,
            )
        }
        PassRecipe::WeatherSolarDisk(_) => {
            let [a, b, c, d, mask, depth, ray, old, diag, out] = p else {
                return Err(error);
            };
            if !reads_valid(plan, &p[..7], e)
                || !scratch(
                    plan,
                    old,
                    e,
                    Domain::WeatherSolarDiskReferenceColor,
                    PortRole::Read,
                )
                || !scratch(
                    plan,
                    diag,
                    e,
                    Domain::WeatherSolarDiskReferenceDiagnostic,
                    PortRole::Read,
                )
                || !scratch(plan, out, e, Domain::SceneLinearRec709, PortRole::Write)
                || !plan.exports().eq([out.id])
            {
                return Err(error);
            }
            let baseline = writer(plan, old.id).ok_or(error)?;
            let old_ports = baseline.ports();
            if old_ports.len() != 9
                || old_ports[..7]
                    .iter()
                    .zip(&p[..7])
                    .any(|(a, b)| a.id != b.id)
                || old_ports[7].id != old.id
                || old_ports[8].id != diag.id
                || writer(plan, diag.id).map(PlannedPass::id) != Some(baseline.id())
            {
                return Err(error);
            }
            let Some(PassRecipe::WeatherSolarDiskBaseline(first)) = registered
                .iter()
                .find(|v| v.key() == (plan.id(), baseline.id()))
                .copied()
            else {
                return Err(error);
            };
            if !std::ptr::eq(first.constants, r.constants)
                || identity(first.shader)? == identity(r.shader)?
            {
                return Err(error);
            }
            (
                &r.constants.disk.values,
                CONSTANT_BYTES,
                Some(Registration {
                    plan: plan.id(),
                    pass: pass.id(),
                    inputs: [a.id, b.id, c.id, d.id, mask.id, depth.id, ray.id],
                    constants: r.constants,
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
    let old = registered
        .iter()
        .filter(|r| matches!(r, PassRecipe::WeatherSolarDiskBaseline(_)))
        .count();
    let disk = registered
        .iter()
        .filter(|r| matches!(r, PassRecipe::WeatherSolarDisk(_)))
        .count();
    if old + disk != 0
        && (old != 1
            || disk != 1
            || registered.len() != 2
            || registered[0].key().0 != registered[1].key().0)
    {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
