//! Closed current joint diffuse spatial route. The three exact private CBs
//! agree on geometry projection, extent, lane mask and actual submission.
use super::*;
use std::{cell::Cell, marker::PhantomData, rc::Rc};
pub const DIFFUSE_SPATIAL_GATHER_BYTES: usize = 48;
pub const DIFFUSE_SPATIAL_RESOLVE_BYTES: usize = 64;
pub const DIFFUSE_SPATIAL_BYTES: usize = 32;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiffuseSpatialControlError {
    InvalidEpoch,
    InvalidExtent,
    NotImmediate,
    ForeignContext,
    StaleSubmission,
    InvalidControls,
    Native(i32),
    MissingBuffer,
}
fn native_result<T>(r: windows::core::Result<T>) -> Result<T, DiffuseSpatialControlError> {
    r.map_err(|e| DiffuseSpatialControlError::Native(e.code().0))
}
fn extent_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|v| (1..=4096).contains(&v))
        && e[0].checked_mul(e[1]).is_some_and(|v| v <= 262144)
}
fn words<const N: usize>(bytes: &[u8]) -> [u32; N] {
    std::array::from_fn(|i| {
        u32::from_le_bytes(
            bytes[i * 4..i * 4 + 4]
                .try_into()
                .expect("fixed diffuse wire"),
        )
    })
}
fn zero(b: u32) -> bool {
    b & 0x7fff_ffff == 0
}
fn positive(b: u32) -> bool {
    b >= f32::MIN_POSITIVE.to_bits() && b <= 1f32.to_bits()
}
fn wire_valid(
    gather: &[u8; DIFFUSE_SPATIAL_GATHER_BYTES],
    resolve: &[u8; DIFFUSE_SPATIAL_RESOLVE_BYTES],
    extent: [u32; 2],
) -> Option<([u8; DIFFUSE_SPATIAL_BYTES], bool)> {
    let g = words::<12>(gather);
    let r = words::<16>(resolve);
    let p: [f32; 4] = std::array::from_fn(|i| f32::from_bits(g[i]));
    if g[..4] != r[..4]
        || !(0.05..=10.).contains(&p[0])
        || !p[1].is_finite()
        || p[1] <= p[0] + 0.01
        || p[1] > 1024.
        || p[1] / p[0] > 4096.
        || !p[2..].iter().all(|v| (0.05..=2.).contains(v))
    {
        return None;
    }
    let lane = u32::from(positive(g[6])) | (u32::from(positive(g[7])) << 1);
    if !(0.5..=5.).contains(&f32::from_bits(g[4]))
        || !(0.025..=0.25).contains(&f32::from_bits(g[5]))
        || (!zero(g[6]) && !positive(g[6]))
        || (!zero(g[7]) && !positive(g[7]))
        || lane == 0
        || r[15] != lane
        || g[8..10] != extent
        || r[12..14] != extent
        || !matches!([g[10], g[11]], [4, 2] | [8, 2] | [8, 4])
        || [4, 5, 6, 8, 9, 10]
            .into_iter()
            .any(|i| !(-1024. ..=1024.).contains(&f32::from_bits(r[i])))
        || !zero(r[11])
    {
        return None;
    }
    let warm = match r[14] {
        0 if zero(r[7]) && r[4..7] == r[8..11] => false,
        1 if r[7] == 0.625f32.to_bits() => true,
        _ => return None,
    };
    let mut spatial = [0; DIFFUSE_SPATIAL_BYTES];
    spatial[..16].copy_from_slice(&gather[..16]);
    for (i, w) in [extent[0], extent[1], lane, 0].into_iter().enumerate() {
        spatial[16 + i * 4..20 + i * 4].copy_from_slice(&w.to_le_bytes());
    }
    Some((spatial, warm))
}

/// No raw CB handle exposed. Gather/resolve/filter share this actual
/// context-bound holder and one exact private three-upload current proof.
pub struct DiffuseSpatialConstants {
    gather: [Option<ID3D11Buffer>; 1],
    resolve: [Option<ID3D11Buffer>; 1],
    spatial: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: Cell<Option<(u64, bool)>>,
    _thread: PhantomData<Rc<()>>,
}
impl DiffuseSpatialConstants {
    /// # Safety
    /// Private serialized immediate context and device on its owner thread.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, DiffuseSpatialControlError> {
        if epoch.device_owner == 0 || epoch.device_generation == 0 || epoch.resource_generation == 0
        {
            return Err(DiffuseSpatialControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(DiffuseSpatialControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(DiffuseSpatialControlError::NotImmediate);
        }
        let device = native_result(unsafe { context.GetDevice() })?;
        native_result(unsafe { device.GetDeviceRemovedReason() })?;
        let create =
            |bytes: usize| -> Result<[Option<ID3D11Buffer>; 1], DiffuseSpatialControlError> {
                let mut cb = None;
                native_result(unsafe {
                    device.CreateBuffer(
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
                Ok([Some(cb.ok_or(DiffuseSpatialControlError::MissingBuffer)?)])
            };
        Ok(Self {
            gather: create(DIFFUSE_SPATIAL_GATHER_BYTES)?,
            resolve: create(DIFFUSE_SPATIAL_RESOLVE_BYTES)?,
            spatial: create(DIFFUSE_SPATIAL_BYTES)?,
            context: native_result(context.cast())?,
            device: native_result(device.cast())?,
            epoch,
            extent,
            last_attempt: Cell::new(None),
            current: Cell::new(None),
            _thread: PhantomData,
        })
    }
    /// # Safety
    /// Current owner supplies both exact old Work wires from the actual
    /// current geometry once, between serialized graph executions only.
    /// Any failed attempt revokes the previous current proof.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        gather: &[u8; DIFFUSE_SPATIAL_GATHER_BYTES],
        resolve: &[u8; DIFFUSE_SPATIAL_RESOLVE_BYTES],
    ) -> Result<(), DiffuseSpatialControlError> {
        self.current.set(None);
        if epoch != self.epoch {
            return Err(DiffuseSpatialControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(DiffuseSpatialControlError::NotImmediate);
        }
        let d = native_result(unsafe { context.GetDevice() })?;
        if native_result(context.cast::<IUnknown>())? != self.context
            || native_result(d.cast::<IUnknown>())? != self.device
        {
            return Err(DiffuseSpatialControlError::ForeignContext);
        }
        if submission == 0 || self.last_attempt.get().is_some_and(|v| submission <= v) {
            return Err(DiffuseSpatialControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        let (spatial, warm) = wire_valid(gather, resolve, self.extent)
            .ok_or(DiffuseSpatialControlError::InvalidControls)?;
        native_result(unsafe { d.GetDeviceRemovedReason() })?;
        for (cb, bytes) in [
            (&self.gather, gather.as_slice()),
            (&self.resolve, resolve.as_slice()),
            (&self.spatial, spatial.as_slice()),
        ] {
            unsafe {
                context.UpdateSubresource(
                    cb[0].as_ref().expect("private exact diffuse CB"),
                    0,
                    None,
                    bytes.as_ptr().cast(),
                    0,
                    0,
                );
            }
        }
        native_result(unsafe { d.GetDeviceRemovedReason() })?;
        self.current.set(Some((submission, warm)));
        Ok(())
    }
    fn is_current(&self, epoch: GraphEpoch, submission: u64, warm: bool) -> bool {
        self.epoch == epoch && self.current.get() == Some((submission, warm))
    }
}
#[derive(Clone, Copy)]
pub struct DiffuseSpatialRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a DiffuseSpatialConstants,
}
#[derive(Clone, Copy)]
pub(super) enum Stage {
    Gather,
    Resolve,
    Filter,
}
pub(super) struct Registration<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    constants: &'a DiffuseSpatialConstants,
    warm: bool,
}
impl Registration<'_> {
    pub(super) fn check_current(
        &self,
        plan: PlanId,
        epoch: GraphEpoch,
        submission: u64,
    ) -> Result<(), GraphError> {
        if self.plan == plan && !self.constants.is_current(epoch, submission, self.warm) {
            return Err(GraphError::InvalidDiffuseSpatialControls(plan, self.pass));
        }
        Ok(())
    }
}
pub(super) fn compute_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: DiffuseSpatialRecipe<'a>,
    stage: Stage,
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
    let (constants, size) = match stage {
        Stage::Gather => (&r.constants.gather, DIFFUSE_SPATIAL_GATHER_BYTES),
        Stage::Resolve => (&r.constants.resolve, DIFFUSE_SPATIAL_RESOLVE_BYTES),
        Stage::Filter => (&r.constants.spatial, DIFFUSE_SPATIAL_BYTES),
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
fn writer(plan: &CheckedExecutionPlan, id: ResourceId) -> Option<&PlannedPass> {
    plan.passes().iter().find(|p| {
        p.ports()
            .iter()
            .any(|p| p.role == PortRole::Write && p.id == id)
    })
}
fn storage(plan: &CheckedExecutionPlan, id: ResourceId) -> Option<Storage> {
    plan.resources()
        .iter()
        .find(|r| r.resource.id == id)
        .map(|r| r.resource.storage)
}
pub(super) fn check_filter<'a>(
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: DiffuseSpatialRecipe<'a>,
    registered: &[PassRecipe<'a>],
) -> Result<([u32; 3], Registration<'a>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [b, s, d, n, a, ob, os, diag] = pass.ports() else {
        return Err(error);
    };
    let extent = [b.shape.width, b.shape.height];
    let roles = [
        (
            b,
            PortRole::Read,
            Domain::DiffuseBounceSignal,
            Format::Rgba32Float,
        ),
        (
            s,
            PortRole::Read,
            Domain::DiffuseSkySignal,
            Format::Rgba32Float,
        ),
        (
            d,
            PortRole::Read,
            Domain::DeviceDepthLess,
            Format::R32DepthFamily,
        ),
        (
            n,
            PortRole::Read,
            Domain::WorldNormalAndValid,
            Format::Rgba32Float,
        ),
        (
            a,
            PortRole::Read,
            Domain::DiffuseAlbedo,
            Format::Rgba32Float,
        ),
        (
            ob,
            PortRole::Write,
            Domain::DiffuseSpatialBounce,
            Format::Rgba32Float,
        ),
        (
            os,
            PortRole::Write,
            Domain::DiffuseSpatialSky,
            Format::Rgba32Float,
        ),
        (
            diag,
            PortRole::Write,
            Domain::DiffuseSpatialDiagnostic,
            Format::Rgba32Float,
        ),
    ];
    if roles.into_iter().any(|(p, role, domain, format)| {
        p.role != role
            || p.shape.domain != domain
            || p.shape.format != format
            || p.shape.samples != 1
            || [p.shape.width, p.shape.height] != extent
            || if role == PortRole::Read {
                storage(plan, p.id) != Some(Storage::NextHistory)
            } else {
                !matches!(
                    storage(plan, p.id),
                    Some(Storage::Transient | Storage::Retained)
                )
            }
    }) {
        return Err(error);
    }
    let resolve = writer(plan, b.id).ok_or(error)?;
    if writer(plan, s.id).map(PlannedPass::id) != Some(resolve.id()) {
        return Err(error);
    }
    let Some(PassRecipe::DiffuseSpatialResolve(rr)) = registered
        .iter()
        .find(|x| x.key() == (plan.id(), resolve.id()))
        .copied()
    else {
        return Err(error);
    };
    if !std::ptr::eq(r.constants, rr.constants) {
        return Err(error);
    }
    let (fb, fs, rd, rn, ra, rb, rs, warm) = match resolve.ports() {
        [fb, fs, d, n, a, b, s, _] => (fb, fs, d, n, a, b, s, false),
        [fb, fs, d, n, a, _, _, _, _, _, _, b, s, _] => (fb, fs, d, n, a, b, s, true),
        _ => return Err(error),
    };
    if [rd.id, rn.id, ra.id, rb.id, rs.id] != [d.id, n.id, a.id, b.id, s.id] {
        return Err(error);
    }
    let gather = writer(plan, fb.id).ok_or(error)?;
    if writer(plan, fs.id).map(PlannedPass::id) != Some(gather.id()) {
        return Err(error);
    }
    let Some(PassRecipe::DiffuseSpatialGather(gr)) = registered
        .iter()
        .find(|x| x.key() == (plan.id(), gather.id()))
        .copied()
    else {
        return Err(error);
    };
    if !std::ptr::eq(r.constants, gr.constants) {
        return Err(error);
    }
    Ok((
        [extent[0].div_ceil(8), extent[1].div_ceil(8), 1],
        Registration {
            plan: plan.id(),
            pass: pass.id(),
            constants: r.constants,
            warm,
        },
    ))
}
pub(super) fn check_composite(
    device: &ID3D11Device,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: ComputeRecipe<'_>,
    registered: &[PassRecipe<'_>],
) -> Result<[u32; 3], GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [base, b, s, out] = pass.ports() else {
        return Err(error);
    };
    let extent = [base.shape.width, base.shape.height];
    if !extent_valid(extent)
        || r.threads != [8, 8]
        || !r.classes.is_empty()
        || !r.constants.is_empty()
        || !r.samplers.is_empty()
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    let roles = [
        (base, PortRole::Read, Domain::SceneLinearRec709),
        (b, PortRole::Read, Domain::DiffuseSpatialBounce),
        (s, PortRole::Read, Domain::DiffuseSpatialSky),
        (out, PortRole::Write, Domain::SceneLinearRec709),
    ];
    if roles.into_iter().any(|(p, role, domain)| {
        p.role != role
            || p.shape.domain != domain
            || p.shape.format != Format::Rgba32Float
            || p.shape.samples != 1
            || [p.shape.width, p.shape.height] != extent
    }) || !matches!(storage(plan, base.id), Some(Storage::Input { .. }))
    {
        return Err(error);
    }
    let filter = writer(plan, b.id).ok_or(error)?;
    if writer(plan, s.id).map(PlannedPass::id) != Some(filter.id())
        || !registered.iter().any(|x| {
            x.key() == (plan.id(), filter.id()) && matches!(x, PassRecipe::DiffuseSpatialFilter(_))
        })
    {
        return Err(error);
    }
    let [_, _, _, _, _, fb, fs, _] = filter.ports() else {
        return Err(error);
    };
    if [fb.id, fs.id] != [b.id, s.id] {
        return Err(error);
    }
    Ok([extent[0].div_ceil(8), extent[1].div_ceil(8), 1])
}
pub(super) fn check_plan(plan: PlanId, registered: &[PassRecipe<'_>]) -> Result<(), GraphError> {
    let mut counts = [0usize; 4];
    let mut old = false;
    for r in registered.iter().filter(|r| r.key().0 == plan) {
        match r {
            PassRecipe::DiffuseSpatialGather(_) => counts[0] += 1,
            PassRecipe::DiffuseSpatialResolve(_) => counts[1] += 1,
            PassRecipe::DiffuseSpatialFilter(_) => counts[2] += 1,
            PassRecipe::DiffuseSpatialComposite(_) => counts[3] += 1,
            PassRecipe::DiffuseGather(_)
            | PassRecipe::DiffuseHierarchyGather(_)
            | PassRecipe::DiffuseResolve(_)
            | PassRecipe::DiffuseComposite(_)
            | PassRecipe::LayeredDiffuseComposite(_) => old = true,
            _ => {}
        }
    }
    if counts != [0; 4] && (old || counts != [1; 4]) {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}

pub(super) fn check_family(registered: &[PassRecipe<'_>]) -> Result<(), GraphError> {
    let new = registered.iter().any(|r| {
        matches!(
            r,
            PassRecipe::DiffuseSpatialGather(_)
                | PassRecipe::DiffuseSpatialResolve(_)
                | PassRecipe::DiffuseSpatialFilter(_)
                | PassRecipe::DiffuseSpatialComposite(_)
        )
    });
    if new
        && registered.iter().any(|r| {
            matches!(
                r,
                PassRecipe::DiffuseGather(_)
                    | PassRecipe::DiffuseHierarchyGather(_)
                    | PassRecipe::DiffuseResolve(_)
                    | PassRecipe::DiffuseComposite(_)
                    | PassRecipe::LayeredAmbientComposite(_)
                    | PassRecipe::LayeredDiffuseComposite(_)
                    | PassRecipe::LayeredReflectionTrace(_)
                    | PassRecipe::LayeredReflectionComposite(_)
            )
        })
    {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
