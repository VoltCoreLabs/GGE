//! Closed same-owner current G10 local spotlight and actual old baseline.
use super::*;
use gge_shader_pack::material::{
    CONSTANT_BYTES,
    spotlight::{CONSTANT_BYTES_SPOTLIGHT, Work as SpotlightWork},
};
use std::{
    cell::{Cell, RefCell},
    marker::PhantomData,
    rc::Rc,
};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MaterialSpotlightControlError {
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
fn n<T>(r: windows::core::Result<T>) -> Result<T, MaterialSpotlightControlError> {
    r.map_err(|e| MaterialSpotlightControlError::Native(e.code().0))
}
fn extent_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|v| (1..=4096).contains(&v))
        && e[0].checked_mul(e[1]).is_some_and(|v| v <= 262144)
}
const INPUT_DOMAINS: [Domain; 9] = [
    Domain::MaterialSpotlightFreeOriginal,
    Domain::MaterialDeviceDepth,
    Domain::MaterialWorldNormal,
    Domain::MaterialClassMask,
    Domain::MaterialAlbedo,
    Domain::MaterialSpotlightFreeDirect,
    Domain::MaterialSpotlightFreeAmbient,
    Domain::MaterialSkinProfile,
    Domain::MaterialSpotlightVisibility,
];
const BASELINE_DOMAINS: [Domain; 4] = [
    Domain::MaterialSpotlightBaselineColor,
    Domain::MaterialSpotlightBaselineDirect,
    Domain::MaterialSpotlightBaselineAmbient,
    Domain::MaterialSpotlightBaselineDiagnostic,
];
const FINAL_DOMAINS: [Domain; 4] = [
    Domain::SceneLinearRec709,
    Domain::MaterialDirectTarget,
    Domain::MaterialAmbientTarget,
    Domain::MaterialDiagnostic,
];
fn shape(e: [u32; 2], domain: Domain) -> Shape {
    Shape {
        width: e[0],
        height: e[1],
        samples: 1,
        format: if domain == Domain::MaterialDeviceDepth {
            Format::R32DepthFamily
        } else {
            Format::Rgba32Float
        },
        domain,
    }
}
#[derive(Clone, Copy)]
pub struct MaterialSpotlightNativeInput<'a> {
    pub texture: &'a ID3D11Texture2D,
    pub srv: &'a ID3D11ShaderResourceView,
}
struct Pin {
    texture: IUnknown,
    srv: IUnknown,
}
struct Uploaded {
    submission: u64,
    pins: [Pin; 9],
}
/// Private paired b0 values use the same validated old80 prefix and actual
/// native current eight material SRVs and distinct visibility in exact order.
pub struct MaterialSpotlightConstants {
    baseline: [Option<ID3D11Buffer>; 1],
    spotlight: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: RefCell<Option<Uploaded>>,
    _thread: PhantomData<Rc<()>>,
}
impl MaterialSpotlightConstants {
    /// # Safety
    /// Actual legitimate owner-thread serialized immediate context.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, MaterialSpotlightControlError> {
        if epoch.device_owner == 0 || epoch.device_generation == 0 || epoch.resource_generation == 0
        {
            return Err(MaterialSpotlightControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(MaterialSpotlightControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(MaterialSpotlightControlError::NotImmediate);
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
            b.ok_or(MaterialSpotlightControlError::MissingBuffer)
        };
        Ok(Self {
            baseline: [Some(make_buffer(CONSTANT_BYTES as u32)?)],
            spotlight: [Some(make_buffer(CONSTANT_BYTES_SPOTLIGHT as u32)?)],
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
    /// Actual current loan identities in original t0..7 order (Original,
    /// native D32, normal, material, albedo, old direct/ambient, skin), plus
    /// distinct current keyed visibility. The owner asserts the exact keyed
    /// source is absent from the entire original and both old components; no
    /// inferred light or independent mutation during
    /// serialized graph execution.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        work: SpotlightWork,
        inputs: [MaterialSpotlightNativeInput<'_>; 9],
    ) -> Result<(), MaterialSpotlightControlError> {
        drop(self.current.replace(None));
        if epoch != self.epoch {
            return Err(MaterialSpotlightControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(MaterialSpotlightControlError::NotImmediate);
        }
        let d = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context || n(d.cast::<IUnknown>())? != self.device
        {
            return Err(MaterialSpotlightControlError::ForeignContext);
        }
        if submission == 0 || self.last_attempt.get().is_some_and(|v| submission <= v) {
            return Err(MaterialSpotlightControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        let g = work.frame().geometry;
        if g.stamp.generation.get() != epoch.resource_generation
            || g.stamp.submission.get() != submission
            || g.extent != self.extent
        {
            return Err(MaterialSpotlightControlError::InvalidControls);
        }
        let bytes = work.constants();
        let prefix: &[u8; CONSTANT_BYTES] = bytes[..CONSTANT_BYTES]
            .try_into()
            .expect("fixed material prefix");
        if !material::controls_valid(prefix, self.extent) {
            return Err(MaterialSpotlightControlError::InvalidControls);
        }
        let spot = work.spotlight();
        if spot.validate().is_err()
            || spot
                .intensity
                .into_iter()
                .all(|v| v.to_bits() & 0x7fff_ffff == 0)
        {
            return Err(MaterialSpotlightControlError::InvalidControls);
        }
        let mut pins: [Option<Pin>; 9] = std::array::from_fn(|_| None);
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
            .map_err(|_| MaterialSpotlightControlError::InvalidInputs)?;
            if INPUT_DOMAINS[i] == Domain::MaterialDeviceDepth {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                unsafe {
                    input.texture.GetDesc(&mut desc);
                }
                if desc.BindFlags & D3D11_BIND_DEPTH_STENCIL.0 as u32 == 0 {
                    return Err(MaterialSpotlightControlError::InvalidInputs);
                }
            }
            let texture = n(input.texture.cast::<IUnknown>())?;
            if texture.as_raw() as usize as u64 != work.inputs()[i].get()
                || pins[..i].iter().flatten().any(|v| v.texture == texture)
            {
                return Err(MaterialSpotlightControlError::InvalidInputs);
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
                    .expect("private material baseline CB"),
                0,
                None,
                prefix.as_ptr().cast(),
                0,
                0,
            );
            context.UpdateSubresource(
                self.spotlight[0].as_ref().expect("private spotlight CB"),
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
            pins: pins.map(|p| p.expect("nine qualified native material and visibility pins")),
        })));
        Ok(())
    }
}
/// Legitimate owner selects exact unchanged compiled CSMaterialLighting and
/// distinct CSMaterialSpotlight from trusted verified pack, not a bytecode
/// authentication claim about arbitrary COM objects.
#[derive(Clone, Copy)]
pub struct MaterialSpotlightRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a MaterialSpotlightConstants,
}
#[derive(Clone, Copy)]
pub(super) struct Registration<'a> {
    plan: PlanId,
    pass: PassId,
    inputs: [ResourceId; 9],
    constants: &'a MaterialSpotlightConstants,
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
        let error = GraphError::InvalidMaterialSpotlightControls(plan, self.pass);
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
    reason = "exact paired same-owner current G10 baseline and spotlight recipe admission"
)]
pub(super) fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    selected: PassRecipe<'a>,
    r: MaterialSpotlightRecipe<'a>,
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
    let (buffer, size, registration) = match selected {
        PassRecipe::MaterialSpotlightBaseline(_) => {
            let Some((reads, writes)) = pass.ports().split_at_checked(8) else {
                return Err(error);
            };
            if writes.len() != 4
                || reads
                    .iter()
                    .zip(INPUT_DOMAINS[..8].iter().copied())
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
        PassRecipe::MaterialSpotlight(_) => {
            let [
                old_color,
                old_direct,
                old_ambient,
                old_diag,
                original,
                depth,
                normal,
                material,
                albedo,
                skin,
                visibility,
                out,
                direct,
                ambient,
                diag,
            ] = pass.ports()
            else {
                return Err(error);
            };
            let old = [old_color, old_direct, old_ambient, old_diag];
            let output = [out, direct, ambient, diag];
            if old
                .into_iter()
                .zip(BASELINE_DOMAINS)
                .any(|(p, d)| !scratch(plan, p, d, e, PortRole::Read))
                || [original, depth, normal, material, albedo, skin, visibility]
                    .into_iter()
                    .zip([
                        INPUT_DOMAINS[0],
                        INPUT_DOMAINS[1],
                        INPUT_DOMAINS[2],
                        INPUT_DOMAINS[3],
                        INPUT_DOMAINS[4],
                        INPUT_DOMAINS[7],
                        INPUT_DOMAINS[8],
                    ])
                    .any(|(p, d)| !input(plan, p, d, e))
                || output.into_iter().zip(FINAL_DOMAINS).any(|(p, d)| {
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
            let baseline = writer(plan, old_color.id).ok_or(error)?;
            let [b0, b1, b2, b3, b4, b5, b6, b7, c0, c1, c2, c3] = baseline.ports() else {
                return Err(error);
            };
            if [
                b0.id, b1.id, b2.id, b3.id, b4.id, b7.id, c0.id, c1.id, c2.id, c3.id,
            ] != [
                original.id,
                depth.id,
                normal.id,
                material.id,
                albedo.id,
                skin.id,
                old_color.id,
                old_direct.id,
                old_ambient.id,
                old_diag.id,
            ] || old
                .into_iter()
                .any(|p| writer(plan, p.id).map(PlannedPass::id) != Some(baseline.id()))
            {
                return Err(error);
            }
            let Some(PassRecipe::MaterialSpotlightBaseline(b)) = registered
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
            let inputs = [b0, b1, b2, b3, b4, b5, b6, b7, visibility].map(|p| p.id);
            (
                &r.constants.spotlight,
                CONSTANT_BYTES_SPOTLIGHT,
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
        .filter(|v| matches!(v, PassRecipe::MaterialSpotlightBaseline(_)))
        .count();
    let compose = registered
        .iter()
        .filter(|v| matches!(v, PassRecipe::MaterialSpotlight(_)))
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
