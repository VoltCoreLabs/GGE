//! Closed same-owner actual raster material chart and current relief shadow.
//! No old contact history/marker, inferred geometry or world occlusion.
use super::*;
use gge_shader_pack::contact_relief::{CONSTANT_BYTES, Work};
use std::{
    cell::{Cell, RefCell},
    marker::PhantomData,
    rc::Rc,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContactReliefControlError {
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
fn n<T>(r: windows::core::Result<T>) -> Result<T, ContactReliefControlError> {
    r.map_err(|e| ContactReliefControlError::Native(e.code().0))
}
fn extent_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|v| (1..=4096).contains(&v))
        && e[0].checked_mul(e[1]).is_some_and(|v| v <= 262144)
}
fn atlas_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|v| (2..=256).contains(&v))
}
fn shape(e: [u32; 2], domain: Domain) -> Shape {
    Shape {
        width: e[0],
        height: e[1],
        samples: 1,
        domain,
        format: if domain == Domain::ContactReliefDepth {
            Format::R32DepthFamily
        } else {
            Format::Rgba32Float
        },
    }
}
#[derive(Clone, Copy)]
pub struct ContactReliefNativeInput<'a> {
    pub texture: &'a ID3D11Texture2D,
    pub srv: &'a ID3D11ShaderResourceView,
}
struct Pin {
    texture: IUnknown,
    srv: IUnknown,
}
struct Uploaded {
    submission: u64,
    pins: [Pin; 3],
}
/// Exact private 80-byte current controls and canonical source/direct/atlas
/// native pins. The same current registered actual geometry writer supplies
/// the remaining current depth/normal/receiver/tangent/chart inputs.
pub struct ContactReliefConstants {
    values: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    atlas_extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: RefCell<Option<Uploaded>>,
    _thread: PhantomData<Rc<()>>,
}
impl ContactReliefConstants {
    /// # Safety
    /// Actual legitimate owner-thread serialized immediate context.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
        atlas_extent: [u32; 2],
    ) -> Result<Self, ContactReliefControlError> {
        if epoch.device_owner == 0 || epoch.device_generation == 0 || epoch.resource_generation == 0
        {
            return Err(ContactReliefControlError::InvalidEpoch);
        }
        if !extent_valid(extent) || !atlas_valid(atlas_extent) {
            return Err(ContactReliefControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(ContactReliefControlError::NotImmediate);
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
            values: [Some(cb.ok_or(ContactReliefControlError::MissingBuffer)?)],
            context: n(context.cast())?,
            device: n(d.cast())?,
            epoch,
            extent,
            atlas_extent,
            last_attempt: Cell::new(None),
            current: RefCell::new(None),
            _thread: PhantomData,
        })
    }
    /// # Safety
    /// Actual same owner selected exact current geometry projection/chart
    /// producer, explicitly authored opaque height atlas and known separated
    /// unshadowed direct component for this local light. Ordered native inputs
    /// [base,direct,atlas] are current immutable loans during execution.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        work: Work,
        inputs: [ContactReliefNativeInput<'_>; 3],
    ) -> Result<(), ContactReliefControlError> {
        drop(self.current.replace(None));
        if epoch != self.epoch {
            return Err(ContactReliefControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(ContactReliefControlError::NotImmediate);
        }
        let d = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context || n(d.cast::<IUnknown>())? != self.device
        {
            return Err(ContactReliefControlError::ForeignContext);
        }
        if submission == 0 || self.last_attempt.get().is_some_and(|v| submission <= v) {
            return Err(ContactReliefControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        let f = work.frame();
        if f.stamp.generation.get() != epoch.resource_generation
            || f.stamp.submission.get() != submission
            || f.extent != self.extent
            || work.settings().atlas_extent != self.atlas_extent
        {
            return Err(ContactReliefControlError::InvalidControls);
        }
        let domains = [
            Domain::SceneLinearRec709,
            Domain::ContactReliefDirect,
            Domain::ContactReliefAtlas,
        ];
        let mut pins: [Option<Pin>; 3] = std::array::from_fn(|_| None);
        for (i, input) in inputs.into_iter().enumerate() {
            let e = if i == 2 {
                self.atlas_extent
            } else {
                self.extent
            };
            qualify(
                &d,
                ResourceId(i as u16),
                shape(e, domains[i]),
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
            .map_err(|_| ContactReliefControlError::InvalidInputs)?;
            let texture = n(input.texture.cast::<IUnknown>())?;
            if texture.as_raw() as usize as u64 != work.inputs()[i].resource.get()
                || pins[..i].iter().flatten().any(|v| v.texture == texture)
            {
                return Err(ContactReliefControlError::InvalidInputs);
            }
            pins[i] = Some(Pin {
                texture,
                srv: n(input.srv.cast::<IUnknown>())?,
            });
        }
        let bytes = work.constants();
        n(unsafe { d.GetDeviceRemovedReason() })?;
        unsafe {
            context.UpdateSubresource(
                self.values[0].as_ref().expect("private relief CB"),
                0,
                None,
                bytes.as_ptr().cast(),
                0,
                0,
            )
        };
        n(unsafe { d.GetDeviceRemovedReason() })?;
        drop(self.current.replace(Some(Uploaded {
            submission,
            pins: pins.map(|p| p.expect("three canonical current relief inputs")),
        })));
        Ok(())
    }
}
/// Legitimate owner selects exact trusted native relief program and matching
/// material geometry chart producer; COM identity alone does not attest DXBC.
#[derive(Clone, Copy)]
pub struct ContactReliefRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a ContactReliefConstants,
}
#[derive(Clone, Copy)]
pub(super) struct Registration<'a> {
    plan: PlanId,
    pass: PassId,
    inputs: [ResourceId; 3],
    constants: &'a ContactReliefConstants,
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
        let error = GraphError::InvalidContactReliefControls(plan, self.pass);
        let current = self.constants.current.borrow();
        let current = current.as_ref().ok_or(error)?;
        if self.constants.epoch != epoch || current.submission != submission {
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
const GEOMETRY_DOMAINS: [Domain; 5] = [
    Domain::ContactReliefNormal,
    Domain::ContactReliefReceiver,
    Domain::ContactReliefTangent,
    Domain::ContactReliefCoordinate,
    Domain::ContactReliefDepth,
];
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
/// Exact current actual material geometry draw (four color outputs and D32
/// last). No imported geometry, prior history, arbitrary full-screen shader,
/// vertex reads or samplers. The owner chooses its actual known chart shader.
pub(super) fn check_geometry(
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: GraphicsRecipe<'_>,
    extent: [u32; 2],
) -> Result<(), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    if !extent_valid(extent)
        || plan.passes().len() != 2
        || !plan.history().is_empty()
        || pass.ports().len() != 5
        || pass
            .ports()
            .iter()
            .zip(GEOMETRY_DOMAINS)
            .any(|(p, d)| !scratch(plan, p, extent, d, PortRole::Write))
        || r.vertex_reads != 0
        || !r.vertex_classes.is_empty()
        || !r.pixel_classes.is_empty()
        || !r.vertex_samplers.is_empty()
        || !r.pixel_samplers.is_empty()
    {
        return Err(error);
    }
    Ok(())
}
fn writer(plan: &CheckedExecutionPlan, id: ResourceId) -> Option<&PlannedPass> {
    plan.passes().iter().find(|p| {
        p.ports()
            .iter()
            .any(|q| q.id == id && q.role == PortRole::Write)
    })
}
pub(super) fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: ContactReliefRecipe<'a>,
    registered: &[PassRecipe<'a>],
) -> Result<(ComputeRecipe<'a>, [u32; 3], Registration<'a>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let e = r.constants.extent;
    if plan.passes().len() != 2
        || !plan.history().is_empty()
        || !extent_valid(e)
        || !atlas_valid(r.constants.atlas_extent)
        || epoch != r.constants.epoch
        || identity(context)? != r.constants.context
        || identity(device)? != r.constants.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    let [
        base,
        direct,
        depth,
        normal,
        mask,
        tangent,
        coord,
        atlas,
        out,
        diag,
    ] = pass.ports()
    else {
        return Err(error);
    };
    if [
        (base, e, Domain::SceneLinearRec709),
        (direct, e, Domain::ContactReliefDirect),
        (atlas, r.constants.atlas_extent, Domain::ContactReliefAtlas),
    ]
    .into_iter()
    .any(|(p, e, d)| {
        p.role != PortRole::Read
            || p.shape != shape(e, d)
            || !matches!(storage(plan, p.id), Some(Storage::Input { .. }))
    }) || [normal, mask, tangent, coord, depth]
        .into_iter()
        .zip(GEOMETRY_DOMAINS)
        .any(|(p, d)| !scratch(plan, p, e, d, PortRole::Read))
        || !scratch(plan, out, e, Domain::SceneLinearRec709, PortRole::Write)
        || !scratch(
            plan,
            diag,
            e,
            Domain::ContactReliefDiagnostic,
            PortRole::Write,
        )
        || !plan.exports().eq([out.id])
    {
        return Err(error);
    }
    let geo = writer(plan, depth.id).ok_or(error)?;
    let [gn, gm, gt, gc, gd] = geo.ports() else {
        return Err(error);
    };
    if [gn.id, gm.id, gt.id, gc.id, gd.id] != [normal.id, mask.id, tangent.id, coord.id, depth.id]
        || [normal, mask, tangent, coord]
            .into_iter()
            .any(|p| writer(plan, p.id).map(PlannedPass::id) != Some(geo.id()))
        || !registered.iter().any(|v| {
            v.key() == (plan.id(), geo.id()) && matches!(v, PassRecipe::ContactReliefGeometry(_))
        })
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
        [e[0].div_ceil(8), e[1].div_ceil(8), 1],
        Registration {
            plan: plan.id(),
            pass: pass.id(),
            inputs: [base.id, direct.id, atlas.id],
            constants: r.constants,
        },
    ))
}
pub(super) fn check_family(registered: &[PassRecipe<'_>]) -> Result<(), GraphError> {
    let geometry = registered
        .iter()
        .filter(|r| matches!(r, PassRecipe::ContactReliefGeometry(_)))
        .count();
    let relief = registered
        .iter()
        .filter(|r| matches!(r, PassRecipe::ContactRelief(_)))
        .count();
    if geometry + relief != 0
        && (geometry != 1
            || relief != 1
            || registered.len() != 2
            || registered[0].key().0 != registered[1].key().0)
    {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
