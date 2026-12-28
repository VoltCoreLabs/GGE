//! Closed current owned G04 hemisphere ambient replacement; no history.
use super::*;
use gge_shader_pack::hemisphere_ambient::{CONSTANT_BYTES, Work};
use std::{
    cell::{Cell, RefCell},
    marker::PhantomData,
    rc::Rc,
};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HemisphereAmbientControlError {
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
fn n<T>(r: windows::core::Result<T>) -> Result<T, HemisphereAmbientControlError> {
    r.map_err(|e| HemisphereAmbientControlError::Native(e.code().0))
}
fn extent_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|v| (1..=4096).contains(&v))
        && e[0].checked_mul(e[1]).is_some_and(|v| v <= 262144)
}
const INPUT_DOMAINS: [Domain; 6] = [
    Domain::SceneLinearRec709,
    Domain::HemisphereAmbientDepth,
    Domain::HemisphereAmbientNormal,
    Domain::HemisphereAmbientAlbedo,
    Domain::HemisphereAmbientPrior,
    Domain::HemisphereAmbientVisibility,
];
const OUTPUT_DOMAINS: [Domain; 3] = [
    Domain::SceneLinearRec709,
    Domain::HemisphereAmbientTarget,
    Domain::HemisphereAmbientDiagnostic,
];
fn shape(e: [u32; 2], domain: Domain) -> Shape {
    Shape {
        width: e[0],
        height: e[1],
        samples: 1,
        format: if domain == Domain::HemisphereAmbientDepth {
            Format::R32DepthFamily
        } else {
            Format::Rgba32Float
        },
        domain,
    }
}
#[derive(Clone, Copy)]
pub struct HemisphereAmbientNativeInput<'a> {
    pub texture: &'a ID3D11Texture2D,
    pub srv: &'a ID3D11ShaderResourceView,
}
struct Pin {
    texture: IUnknown,
    srv: IUnknown,
}
struct Uploaded {
    submission: u64,
    pins: [Pin; 6],
}
/// Private exact current 80-byte b0 and canonical six-input pins. The
/// trusted owner separately attests the actual paired original/known
/// additive ambient component and normal-specific irradiance visibility.
pub struct HemisphereAmbientConstants {
    values: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: RefCell<Option<Uploaded>>,
    _thread: PhantomData<Rc<()>>,
}
impl HemisphereAmbientConstants {
    /// # Safety
    /// Actual legitimate owner-thread serialized immediate context.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, HemisphereAmbientControlError> {
        if epoch.device_owner == 0 || epoch.device_generation == 0 || epoch.resource_generation == 0
        {
            return Err(HemisphereAmbientControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(HemisphereAmbientControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(HemisphereAmbientControlError::NotImmediate);
        }
        let d = n(unsafe { context.GetDevice() })?;
        n(unsafe { d.GetDeviceRemovedReason() })?;
        let mut cb = None;
        n(unsafe {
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
        Ok(Self {
            values: [Some(
                cb.ok_or(HemisphereAmbientControlError::MissingBuffer)?,
            )],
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
    /// Actual serialized same owner only. Inputs in t0..5 order are native
    /// current original (with known ambient lane), D32, world normal, known
    /// albedo, actual additive ambient component and explicit cosine-weighted
    /// upper/lower availability. No unrelated or independently mutating loans.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        work: Work,
        inputs: [HemisphereAmbientNativeInput<'_>; 6],
    ) -> Result<(), HemisphereAmbientControlError> {
        drop(self.current.replace(None));
        if epoch != self.epoch {
            return Err(HemisphereAmbientControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(HemisphereAmbientControlError::NotImmediate);
        }
        let d = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context || n(d.cast::<IUnknown>())? != self.device
        {
            return Err(HemisphereAmbientControlError::ForeignContext);
        }
        if submission == 0 || self.last_attempt.get().is_some_and(|v| submission <= v) {
            return Err(HemisphereAmbientControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        let f = work.frame();
        if f.stamp.generation.get() != epoch.resource_generation
            || f.stamp.submission.get() != submission
            || f.extent != self.extent
            || f.strength.to_bits() & 0x7fff_ffff == 0
            || f.validate().is_err()
        {
            return Err(HemisphereAmbientControlError::InvalidControls);
        }
        let bytes = work.constants();
        let mut pins: [Option<Pin>; 6] = std::array::from_fn(|_| None);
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
            .map_err(|_| HemisphereAmbientControlError::InvalidInputs)?;
            if INPUT_DOMAINS[i] == Domain::HemisphereAmbientDepth {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                unsafe {
                    input.texture.GetDesc(&mut desc);
                }
                if desc.BindFlags & D3D11_BIND_DEPTH_STENCIL.0 as u32 == 0 {
                    return Err(HemisphereAmbientControlError::InvalidInputs);
                }
            }
            let texture = n(input.texture.cast::<IUnknown>())?;
            if texture.as_raw() as usize as u64 != work.inputs()[i].get()
                || pins[..i].iter().flatten().any(|v| v.texture == texture)
            {
                return Err(HemisphereAmbientControlError::InvalidInputs);
            }
            pins[i] = Some(Pin {
                texture,
                srv: n(input.srv.cast::<IUnknown>())?,
            });
        }
        n(unsafe { d.GetDeviceRemovedReason() })?;
        unsafe {
            context.UpdateSubresource(
                self.values[0]
                    .as_ref()
                    .expect("private hemisphere ambient CB"),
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
            pins: pins.map(|p| p.expect("six qualified native hemisphere inputs")),
        })));
        Ok(())
    }
}
/// Legitimate owner selects exact trusted verified CSHemisphereAmbient;
/// an arbitrary COM shader alone does not authenticate these semantics.
#[derive(Clone, Copy)]
pub struct HemisphereAmbientRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a HemisphereAmbientConstants,
}
#[derive(Clone, Copy)]
pub(super) struct Registration<'a> {
    plan: PlanId,
    pass: PassId,
    inputs: [ResourceId; 6],
    constants: &'a HemisphereAmbientConstants,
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
        let error = GraphError::InvalidHemisphereAmbientControls(plan, self.pass);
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
    r: HemisphereAmbientRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3], Registration<'a>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let e = r.constants.extent;
    if !extent_valid(e)
        || epoch != r.constants.epoch
        || identity(context)? != r.constants.context
        || identity(device)? != r.constants.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
        || plan.passes().len() != 1
        || !plan.history().is_empty()
    {
        return Err(error);
    }
    let [
        base,
        depth,
        normal,
        albedo,
        prior,
        visibility,
        out,
        target,
        diagnostic,
    ] = pass.ports()
    else {
        return Err(error);
    };
    let read = [base, depth, normal, albedo, prior, visibility];
    if read.into_iter().zip(INPUT_DOMAINS).any(|(p, d)| {
        p.role != PortRole::Read
            || p.shape != shape(e, d)
            || !matches!(storage(plan, p.id), Some(Storage::Input { .. }))
    }) || [out, target, diagnostic]
        .into_iter()
        .zip(OUTPUT_DOMAINS)
        .any(|(p, d)| {
            p.role != PortRole::Write
                || p.shape != shape(e, d)
                || !matches!(
                    storage(plan, p.id),
                    Some(Storage::Transient | Storage::Retained)
                )
        })
        || !plan.exports().eq([out.id])
    {
        return Err(error);
    }
    let cb = r.constants.values[0].as_ref().ok_or(error)?;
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
            constants: &r.constants.values,
            samplers: &[],
            threads: [8, 8],
        },
        [e[0].div_ceil(8), e[1].div_ceil(8), 1],
        Registration {
            plan: plan.id(),
            pass: pass.id(),
            inputs: read.map(|p| p.id),
            constants: r.constants,
        },
    ))
}
pub(super) fn check_family(registered: &[PassRecipe<'_>]) -> Result<(), GraphError> {
    // Exclusive closed route: no old AO/SSGI/material ambient writer may
    // enter this graph's same color lane or duplicate the original marker.
    if registered
        .iter()
        .any(|r| matches!(r, PassRecipe::HemisphereAmbient(_)))
        && registered.len() != 1
    {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
