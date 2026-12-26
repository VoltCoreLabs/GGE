//! Closed reduced G02 companion. Actual current D32/normal and exact same-frame
//! shared level 1; private identical 48-byte controls for both passes. No inferred
//! geometry, temporal feedback, game capability, or performance claim.
use super::*;
use gge_core::{execution_plan::SessionTicket, frame_graph::depth_hierarchy::DepthProjection};
use std::{cell::Cell, marker::PhantomData, rc::Rc};

pub const REDUCED_AO_CONSTANT_BYTES: usize = 48;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReducedAoQuality {
    Performance,
    Balanced,
}
impl ReducedAoQuality {
    pub const fn kernel(self) -> [u32; 2] {
        match self {
            Self::Performance => [4, 2],
            Self::Balanced => [8, 2],
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReducedAoControlError {
    InvalidEpoch,
    InvalidExtent,
    InvalidWork,
    NotImmediate,
    UnsupportedFeatureLevel,
    ForeignContext,
    ForeignOwner,
    StaleSubmission,
    UnknownPlan,
    Depth(DepthHierarchyControlError),
    Logical(ExecutionError),
    Native(i32),
    MissingBuffer,
}
fn n<T>(r: windows::core::Result<T>) -> Result<T, ReducedAoControlError> {
    r.map_err(|e| ReducedAoControlError::Native(e.code().0))
}
fn valid_extent(extent: [u32; 2]) -> bool {
    extent.into_iter().all(|v| (1..=4096).contains(&v))
        && extent[0]
            .checked_mul(extent[1])
            .is_some_and(|p| p <= 262144)
}
fn work_projection(
    bytes: &[u8; REDUCED_AO_CONSTANT_BYTES],
    extent: [u32; 2],
    quality: ReducedAoQuality,
) -> Option<DepthProjection> {
    let words: [u32; 12] = std::array::from_fn(|i| {
        u32::from_le_bytes(bytes[i * 4..(i + 1) * 4].try_into().expect("fixed AO wire"))
    });
    let f = words.map(f32::from_bits);
    if f[..8].iter().any(|v| !v.is_finite())
        || f[2..4].iter().any(|v| !(0.05..=2.).contains(v))
        || !(0.05..=5.).contains(&f[4])
        || !(0. ..=0.25).contains(&f[5])
        || words[5] & 0x80000000 != 0 && words[5] != 0x80000000
        || !(0x00800000..=0x3f800000).contains(&words[6])
        || words[7] != 0
        || words[8..10] != extent
        || words[10..12] != quality.kernel()
    {
        return None;
    }
    DepthProjection::new(f[0], f[1])
}
#[derive(Clone, Copy)]
struct Prepared {
    owner: SessionTicket,
    plan: PlanId,
    source: ResourceId,
    normal: ResourceId,
    submission: u64,
    projection: DepthProjection,
}
/// Private one-buffer setup; exclusive first preparing graph session and no raw
/// handle getter. Depth and AO updates are authorized together by the graph.
pub struct ReducedAoConstants {
    buffer: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    owner: Cell<Option<SessionTicket>>,
    last: Cell<Option<u64>>,
    current: Cell<Option<Prepared>>,
    _thread: PhantomData<Rc<()>>,
}
impl ReducedAoConstants {
    /// # Safety
    /// Actual legitimate private immediate context/device on serialized owner
    /// thread. No raw aliases during setup or graph work.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, ReducedAoControlError> {
        if epoch.device_owner == 0 || epoch.device_generation == 0 || epoch.resource_generation == 0
        {
            return Err(ReducedAoControlError::InvalidEpoch);
        }
        if !valid_extent(extent) {
            return Err(ReducedAoControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(ReducedAoControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        if unsafe { device.GetFeatureLevel() }.0
            < windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0.0
        {
            return Err(ReducedAoControlError::UnsupportedFeatureLevel);
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        let mut buffer = None;
        n(unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: REDUCED_AO_CONSTANT_BYTES as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut buffer),
            )
        })?;
        n(unsafe { device.GetDeviceRemovedReason() })?;
        Ok(Self {
            buffer: [Some(buffer.ok_or(ReducedAoControlError::MissingBuffer)?)],
            context: n(context.cast())?,
            device: n(device.cast())?,
            epoch,
            extent,
            owner: Cell::new(None),
            last: Cell::new(None),
            current: Cell::new(None),
            _thread: PhantomData,
        })
    }
    fn preflight(
        &self,
        owner: SessionTicket,
        epoch: GraphEpoch,
        submission: u64,
        quality: ReducedAoQuality,
        bytes: &[u8; REDUCED_AO_CONSTANT_BYTES],
    ) -> Result<DepthProjection, ReducedAoControlError> {
        if self.owner.get().is_some_and(|o| o != owner) {
            return Err(ReducedAoControlError::ForeignOwner);
        }
        if self.epoch != epoch {
            return Err(ReducedAoControlError::InvalidEpoch);
        }
        if self.last.get().is_some_and(|last| submission <= last) {
            return Err(ReducedAoControlError::StaleSubmission);
        }
        work_projection(bytes, self.extent, quality).ok_or(ReducedAoControlError::InvalidWork)
    }
    pub(super) fn clear_owner(&self, owner: SessionTicket) {
        if self.current.get().is_some_and(|p| p.owner == owner) {
            self.current.set(None);
        }
    }
}
#[derive(Clone, Copy)]
pub struct ReducedAoRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub controls: &'a ReducedAoConstants,
    pub quality: ReducedAoQuality,
}
#[derive(Clone, Copy)]
pub(super) struct Registration<'a> {
    pub(super) plan: PlanId,
    pub(super) pass: PassId,
    source: ResourceId,
    normal: ResourceId,
    controls: &'a ReducedAoConstants,
    quality: ReducedAoQuality,
    depth: &'a DepthHierarchyConstants,
}
impl Registration<'_> {
    pub(super) fn same_controls(self, other: Self) -> bool {
        std::ptr::eq(self.controls, other.controls)
    }
    pub(super) fn clear(self, owner: SessionTicket) {
        self.controls.clear_owner(owner);
    }
    pub(super) fn current(
        self,
        depth: depth_hierarchy::Registration<'_>,
        owner: SessionTicket,
        epoch: GraphEpoch,
        submission: u64,
    ) -> bool {
        std::ptr::eq(self.depth, depth.controls)
            && self.source == depth.source
            && self.plan == depth.plan
            && self.controls.epoch == epoch
            && self.controls.current.get().is_some_and(|p| {
                p.owner == owner
                    && p.plan == self.plan
                    && p.source == self.source
                    && p.normal == self.normal
                    && p.submission == submission
                    && depth.projection(owner, epoch, submission) == Some(p.projection)
            })
    }
    /// All structural work and source matching is checked before either upload.
    /// A failed upload keeps no usable proof for either private control.
    pub(super) unsafe fn prepare(
        self,
        depth: depth_hierarchy::Registration<'_>,
        context: &ID3D11DeviceContext,
        owner: SessionTicket,
        epoch: GraphEpoch,
        submission: u64,
        bytes: &[u8; REDUCED_AO_CONSTANT_BYTES],
    ) -> Result<(), ReducedAoControlError> {
        self.clear(owner);
        depth.controls.clear_owner(owner);
        if !std::ptr::eq(self.depth, depth.controls)
            || self.source != depth.source
            || self.plan != depth.plan
        {
            return Err(ReducedAoControlError::InvalidWork);
        }
        let projection = self
            .controls
            .preflight(owner, epoch, submission, self.quality, bytes)?;
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(ReducedAoControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.controls.context
            || n(device.cast::<IUnknown>())? != self.controls.device
        {
            return Err(ReducedAoControlError::ForeignContext);
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        // Both actual control objects are private to the checked graph owner.
        unsafe {
            depth.controls.prepare(
                context,
                owner,
                self.plan,
                self.source,
                epoch,
                submission,
                projection,
            )
        }
        .map_err(ReducedAoControlError::Depth)?;
        self.controls.owner.set(Some(owner));
        self.controls.last.set(Some(submission));
        unsafe {
            context.UpdateSubresource(
                self.controls.buffer[0]
                    .as_ref()
                    .expect("private reduced AO CB"),
                0,
                None,
                bytes.as_ptr().cast(),
                0,
                0,
            )
        };
        if let Err(e) = n(unsafe { device.GetDeviceRemovedReason() }) {
            depth.controls.clear_owner(owner);
            return Err(e);
        }
        self.controls.current.set(Some(Prepared {
            owner,
            plan: self.plan,
            source: self.source,
            normal: self.normal,
            submission,
            projection,
        }));
        Ok(())
    }
    pub(super) fn consume(
        self,
        depth: depth_hierarchy::Registration<'_>,
        owner: SessionTicket,
        epoch: GraphEpoch,
        submission: u64,
    ) -> Result<(), GraphError> {
        if !self.current(depth, owner, epoch, submission) {
            return Err(GraphError::InvalidReducedAoControls(self.plan, self.pass));
        }
        self.clear(owner);
        Ok(())
    }
}
#[allow(
    clippy::too_many_arguments,
    reason = "explicit actual checked owner, typed pass and exact same-frame predecessor lineage"
)]
pub(super) fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    selected: PassRecipe<'a>,
    r: ReducedAoRecipe<'a>,
    registered: &[PassRecipe<'a>],
) -> Result<(ComputeRecipe<'a>, [u32; 3], Option<Registration<'a>>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let extent = r.controls.extent;
    let half = extent.map(|v| v.div_ceil(2));
    if r.controls.epoch != epoch
        || identity(context)? != r.controls.context
        || identity(device)? != r.controls.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    let port = |p: &PlannedPort, role, domain, format, size| {
        p.role == role
            && p.shape.domain == domain
            && p.shape.format == format
            && p.shape.samples == 1
            && [p.shape.width, p.shape.height] == size
    };
    let depth_read = |p: &PlannedPort| {
        port(
            p,
            PortRole::Read,
            Domain::DeviceDepthLess,
            Format::R32DepthFamily,
            extent,
        )
    };
    let normal_read = |p: &PlannedPort| {
        port(
            p,
            PortRole::Read,
            Domain::WorldNormalAndValid,
            Format::Rgba32Float,
            extent,
        )
    };
    let range_read = |p: &PlannedPort| {
        port(
            p,
            PortRole::Read,
            Domain::MetricDepthRange,
            Format::Rgba32Float,
            half,
        )
    };
    let sample =
        |p: &PlannedPort, role| port(p, role, Domain::AoReducedSample, Format::Rgba32Float, half);
    let storage = |id| {
        plan.resources()
            .iter()
            .find(|r| r.resource.id == id)
            .map(|r| r.resource.storage)
    };
    let internal = |id| matches!(storage(id), Some(Storage::Transient | Storage::Retained));
    let next = |id| storage(id) == Some(Storage::NextHistory);
    let writer = |id| {
        plan.passes().iter().find(|p| {
            p.ports()
                .iter()
                .any(|q| q.id == id && q.role == PortRole::Write)
        })
    };
    let recipe_for = |id| {
        registered
            .iter()
            .find(|p| p.key() == (plan.id(), id))
            .copied()
    };
    let (size, registration) = match selected {
        PassRecipe::AmbientOcclusionReducedGather(_) => {
            let [depth, normal, range, out] = pass.ports() else {
                return Err(error);
            };
            if !depth_read(depth)
                || !normal_read(normal)
                || !range_read(range)
                || !sample(out, PortRole::Write)
                || !next(depth.id)
                || !next(normal.id)
                || !internal(out.id)
                || !internal(range.id)
            {
                return Err(error);
            }
            let geometry = writer(depth.id).ok_or(error)?;
            if writer(normal.id).map(|p| p.id()) != Some(geometry.id())
                || !matches!(recipe_for(geometry.id()), Some(PassRecipe::Fullscreen(_)))
            {
                return Err(error);
            }
            let seed = writer(range.id).ok_or(error)?;
            let Some(PassRecipe::DepthHierarchySeed(seed_recipe)) = recipe_for(seed.id()) else {
                return Err(error);
            };
            let [seed_depth, seed_range] = seed.ports() else {
                return Err(error);
            };
            if seed_depth.id != depth.id
                || seed_range.id != range.id
                || seed_recipe.level != 1
                || seed_recipe.controls.layout().source() != extent
            {
                return Err(error);
            }
            // Exactly one reduced pair per active plan; no orphan/duplicate gather.
            let mut gathers = 0;
            let mut resolves = 0;
            for candidate in registered {
                match *candidate {
                    PassRecipe::AmbientOcclusionReducedGather(other) if other.plan == plan.id() => {
                        if !std::ptr::eq(other.controls, r.controls) || other.quality != r.quality {
                            return Err(error);
                        }
                        gathers += 1;
                    }
                    PassRecipe::AmbientOcclusionUpsample(other) if other.plan == plan.id() => {
                        if !std::ptr::eq(other.controls, r.controls) || other.quality != r.quality {
                            return Err(error);
                        }
                        resolves += 1;
                    }
                    _ => {}
                }
            }
            if gathers != 1 || resolves != 1 {
                return Err(error);
            }
            (
                half,
                Some(Registration {
                    plan: plan.id(),
                    pass: pass.id(),
                    source: depth.id,
                    normal: normal.id,
                    controls: r.controls,
                    quality: r.quality,
                    depth: seed_recipe.controls,
                }),
            )
        }
        PassRecipe::AmbientOcclusionUpsample(_) => {
            let [depth, normal, range, half_ao, fresh, pos] = pass.ports() else {
                return Err(error);
            };
            if !depth_read(depth)
                || !normal_read(normal)
                || !range_read(range)
                || !sample(half_ao, PortRole::Read)
                || !internal(half_ao.id)
                || !internal(fresh.id)
                || !internal(pos.id)
                || !port(
                    fresh,
                    PortRole::Write,
                    Domain::AmbientOcclusionFactor,
                    Format::Rgba32Float,
                    extent,
                )
                || !port(
                    pos,
                    PortRole::Write,
                    Domain::MetricViewPosition,
                    Format::Rgba32Float,
                    extent,
                )
            {
                return Err(error);
            }
            let gather = writer(half_ao.id).ok_or(error)?;
            let Some(PassRecipe::AmbientOcclusionReducedGather(prior)) = recipe_for(gather.id())
            else {
                return Err(error);
            };
            let [g_depth, g_normal, g_range, g_sample] = gather.ports() else {
                return Err(error);
            };
            if [g_depth.id, g_normal.id, g_range.id, g_sample.id]
                != [depth.id, normal.id, range.id, half_ao.id]
                || !std::ptr::eq(prior.controls, r.controls)
                || prior.quality != r.quality
            {
                return Err(error);
            }
            // Only current full-resolution cold consumers can claim this data;
            // a reduced half or interpolated field is not independent history.
            (extent, None)
        }
        _ => return Err(error),
    };
    Ok((
        ComputeRecipe {
            plan: r.plan,
            pass: r.pass,
            shader: r.shader,
            classes: &[],
            constants: &r.controls.buffer,
            samplers: &[],
            threads: [8, 8],
        },
        [size[0].div_ceil(8), size[1].div_ceil(8), 1],
        registration,
    ))
}
