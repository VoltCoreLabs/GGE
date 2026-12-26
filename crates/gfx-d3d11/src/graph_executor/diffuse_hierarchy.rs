//! Exact current D32 hierarchy-assisted joint diffuse visibility.
use super::*;
use gge_core::frame_graph::depth_hierarchy::{DepthHierarchyLayout, DepthProjection};

/// Same bounded joint gather quality as the original diffuse program.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiffuseHierarchyQuality {
    Low,
    Balanced,
    High,
}
impl DiffuseHierarchyQuality {
    pub const fn kernel(self) -> [u32; 2] {
        match self {
            Self::Low => [4, 2],
            Self::Balanced => [8, 2],
            Self::High => [8, 4],
        }
    }
}
/// Explicit owner-qualified forward perspective and bounded gather controls.
/// The actual depth/geometry producer remains part of the trusted graph contract.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiffuseHierarchyWork {
    pub projection: DepthProjection,
    pub tan_half_fov: [f32; 2],
    pub radius_m: f32,
    pub thickness_m: f32,
    pub bounce_strength: f32,
    pub sky_strength: f32,
    pub quality: DiffuseHierarchyQuality,
}
impl DiffuseHierarchyWork {
    fn wire(self, extent: [u32; 2]) -> Option<[u8; 48]> {
        let strengths = [self.bounce_strength, self.sky_strength];
        if self.tan_half_fov.iter().any(|v| !(0.05..=2.).contains(v))
            || !(0.5..=5.).contains(&self.radius_m)
            || !(0.025..=0.25).contains(&self.thickness_m)
            || strengths.iter().any(|v| {
                !(0. ..=1.).contains(v)
                    || (v.to_bits() & 0x80000000 != 0 && v.to_bits() != 0x80000000)
            })
            || !strengths.iter().any(|v| v.is_normal())
            || extent[0].checked_mul(extent[1])? > 262144
        {
            return None;
        }
        let kernel = self.quality.kernel();
        let words = [
            self.projection.near().to_bits(),
            self.projection.far().to_bits(),
            self.tan_half_fov[0].to_bits(),
            self.tan_half_fov[1].to_bits(),
            self.radius_m.to_bits(),
            self.thickness_m.to_bits(),
            self.bounce_strength.to_bits(),
            self.sky_strength.to_bits(),
            extent[0],
            extent[1],
            kernel[0],
            kernel[1],
        ];
        let mut bytes = [0; 48];
        for (out, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            out.copy_from_slice(&word.to_le_bytes());
        }
        Some(bytes)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiffuseHierarchyError {
    InvalidLayout,
    InvalidWork,
    Depth(DepthHierarchyControlError),
    Native(i32),
    MissingBuffer,
}
impl From<DepthHierarchyControlError> for DiffuseHierarchyError {
    fn from(e: DepthHierarchyControlError) -> Self {
        Self::Depth(e)
    }
}
fn n<T>(r: windows::core::Result<T>) -> Result<T, DiffuseHierarchyError> {
    r.map_err(|e| DiffuseHierarchyError::Native(e.code().0))
}
/// Owns the exact three-level private hierarchy controls and gather b0 on one
/// immediate context/epoch. The shared depth proof is the *sole* current
/// admission seal: only paired preparation may publish it for a Hi-Z plan.
/// No raw gather CB, alternate depth upload or independently relabelled source.
pub struct DiffuseHierarchyConstants {
    depth: DepthHierarchyConstants,
    gather: [Option<ID3D11Buffer>; 1],
}
impl DiffuseHierarchyConstants {
    /// # Safety
    /// Actual legitimate thread-affine private immediate context/device;
    /// no concurrent alias calls. Same as DepthHierarchyConstants::new.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        layout: DepthHierarchyLayout,
    ) -> Result<Self, DiffuseHierarchyError> {
        let extent = layout.source();
        if layout.levels() != 3 || extent[0].checked_mul(extent[1]).is_none_or(|n| n > 262144) {
            return Err(DiffuseHierarchyError::InvalidLayout);
        }
        let depth = unsafe { DepthHierarchyConstants::new(context, epoch, layout) }?;
        let device = n(unsafe { context.GetDevice() })?;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: 48,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut cb = None;
        n(unsafe { device.CreateBuffer(&desc, None, Some(&mut cb)) })?;
        let gather = [Some(cb.ok_or(DiffuseHierarchyError::MissingBuffer)?)];
        n(unsafe { device.GetDeviceRemovedReason() })?;
        Ok(Self { depth, gather })
    }
    pub const fn depth_controls(&self) -> &DepthHierarchyConstants {
        &self.depth
    }
}
#[derive(Clone, Copy)]
pub struct DiffuseHierarchyRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub controls: &'a DiffuseHierarchyConstants,
}
#[derive(Clone, Copy)]
pub(super) struct Registration<'a> {
    pub(super) plan: PlanId,
    pub(super) controls: &'a DiffuseHierarchyConstants,
}
impl GraphExecutor<'_> {
    /// Prepare both current seed projection and exact matching gather wire.
    /// No raw CPU/GPU resource admission happens here; a failed/uncertain
    /// update clears the seal. OFF has no registered active controls.
    /// # Safety
    /// Same serialized owner/current real forward D32 and geometry convention
    /// as execute_frame. No arbitrary producer or interleaved context alias.
    pub unsafe fn prepare_diffuse_hierarchy(
        &self,
        plan: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        work: DiffuseHierarchyWork,
    ) -> Result<(), DiffuseHierarchyError> {
        let registration = self
            .diffuse_hierarchy_controls
            .iter()
            .find(|r| r.plan == plan)
            .ok_or(DepthHierarchyControlError::UnknownPlan)?;
        let depth = self
            .depth_hierarchy_controls
            .iter()
            .find(|r| r.plan == plan)
            .ok_or(DepthHierarchyControlError::UnknownPlan)?;
        let owner = self.session.ticket();
        if let Err(error) = self.session.preflight_submission(plan, epoch, submission) {
            depth.controls.clear_owner(owner);
            return Err(DepthHierarchyControlError::Logical(error).into());
        }
        let Some(bytes) = work.wire(depth.controls.layout().source()) else {
            depth.controls.clear_owner(owner);
            return Err(DiffuseHierarchyError::InvalidWork);
        };
        // The depth control owns and checks its exact session/context/epoch.
        // On this serialized call no execution can observe an incomplete pair.
        unsafe {
            depth.controls.prepare(
                self.context,
                owner,
                plan,
                depth.source,
                epoch,
                submission,
                work.projection,
            )
        }?;
        let result = (|| {
            n(unsafe { self.device.GetDeviceRemovedReason() })?;
            unsafe {
                self.context.UpdateSubresource(
                    registration.controls.gather[0]
                        .as_ref()
                        .expect("private diffuse b0"),
                    0,
                    None,
                    bytes.as_ptr().cast(),
                    0,
                    0,
                );
            }
            n(unsafe { self.device.GetDeviceRemovedReason() })
        })();
        if result.is_err() {
            depth.controls.clear_owner(owner);
        }
        result
    }
}
pub(super) fn check_recipe<'a>(
    device: &ID3D11Device,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: DiffuseHierarchyRecipe<'a>,
    registered: &[PassRecipe<'a>],
) -> Result<(ComputeRecipe<'a>, [u32; 3], Registration<'a>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [
        depth,
        normal,
        direct,
        albedo,
        sky,
        range2,
        range4,
        range8,
        bounce,
        sky_out,
        diag,
        counts,
    ] = pass.ports()
    else {
        return Err(error);
    };
    let layout = r.controls.depth.layout();
    let extent = layout.source();
    let is = |port: &PlannedPort, role, domain| {
        port.role == role
            && port.shape.domain == domain
            && port.shape.format
                == if domain == Domain::DeviceDepthLess {
                    Format::R32DepthFamily
                } else {
                    Format::Rgba32Float
                }
            && [port.shape.width, port.shape.height] == extent
            && port.shape.samples == 1
    };
    let read = |port: &PlannedPort, domain| is(port, PortRole::Read, domain);
    let write = |port: &PlannedPort, domain| is(port, PortRole::Write, domain);
    let storage = |id| {
        plan.resources()
            .iter()
            .find(|x| x.resource.id == id)
            .map(|x| x.resource.storage)
    };
    let scratch = |id| matches!(storage(id), Some(Storage::Retained | Storage::Transient));
    let next = |id| storage(id) == Some(Storage::NextHistory);
    let input = |id| matches!(storage(id), Some(Storage::Input { .. }));
    let writer = |id| {
        plan.passes().iter().find(|p| {
            p.ports()
                .iter()
                .any(|q| q.id == id && q.role == PortRole::Write)
        })
    };
    let recipe_for = |p: &PlannedPass| {
        registered
            .iter()
            .find(|v| v.key() == (plan.id(), p.id()))
            .copied()
    };
    if !read(depth, Domain::DeviceDepthLess)
        || !read(normal, Domain::WorldNormalAndValid)
        || !read(direct, Domain::DirectDiffuseRadiance)
        || !read(albedo, Domain::DiffuseAlbedo)
        || !read(sky, Domain::VisibleSkyRadiance)
        || !write(bounce, Domain::DiffuseBounceSignal)
        || !write(sky_out, Domain::DiffuseSkySignal)
        || !write(diag, Domain::DiffuseGatherDiagnostic)
        || !write(counts, Domain::DiffuseVisibilityCounts)
        || !next(depth.id)
        || !next(normal.id)
        || !next(albedo.id)
        || !input(direct.id)
        || !input(sky.id)
        || !scratch(bounce.id)
        || !scratch(sky_out.id)
        || !scratch(diag.id)
        || !scratch(counts.id)
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    let geo = writer(depth.id).ok_or(error)?;
    if writer(normal.id).map(|x| x.id()) != Some(geo.id())
        || writer(albedo.id).map(|x| x.id()) != Some(geo.id())
        || !matches!(recipe_for(geo), Some(PassRecipe::DiffuseGeometry(_)))
    {
        return Err(error);
    }
    let mut previous = depth.id;
    for (level, port) in (1u8..=3).zip([range2, range4, range8]) {
        if port.role != PortRole::Read
            || layout.shape(level) != Some(port.shape)
            || !scratch(port.id)
        {
            return Err(error);
        }
        let p = writer(port.id).ok_or(error)?;
        let candidate = match (level, recipe_for(p)) {
            (1, Some(PassRecipe::DepthHierarchySeed(v))) => v,
            (2..=3, Some(PassRecipe::DepthHierarchyReduce(v))) => v,
            _ => return Err(error),
        };
        if candidate.level != level
            || !std::ptr::eq(candidate.controls, &r.controls.depth)
            || p.ports().first().map(|q| q.id) != Some(previous)
        {
            return Err(error);
        }
        previous = port.id;
    }
    // Both lanes go to the same actual cold resolve. No orphan/crossed/partial
    // history, or independent warm variant sharing the family history schema.
    let mut consumers = plan.passes().iter().filter(|p| {
        p.ports()
            .iter()
            .any(|q| (q.id == bounce.id || q.id == sky_out.id) && q.role == PortRole::Read)
    });
    let resolve = consumers.next().ok_or(error)?;
    if consumers.next().is_some()
        || !matches!(recipe_for(resolve), Some(PassRecipe::DiffuseResolve(_)))
        || resolve.ports().len() != 8
        || resolve.ports().first().map(|q| q.id) != Some(bounce.id)
        || resolve.ports().get(1).map(|q| q.id) != Some(sky_out.id)
    {
        return Err(error);
    }
    Ok((
        ComputeRecipe {
            plan: r.plan,
            pass: r.pass,
            shader: r.shader,
            classes: &[],
            constants: &r.controls.gather,
            samplers: &[],
            threads: [8, 8],
        },
        [extent[0].div_ceil(8), extent[1].div_ceil(8), 1],
        Registration {
            plan: r.plan,
            controls: r.controls,
        },
    ))
}
