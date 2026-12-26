//! Closed shared current-frame depth seed/reduction recipes. Source depth and
//! its exact conventional camera mapping are explicitly attested by the owner.
use super::*;
use gge_core::{
    execution_plan::SessionTicket,
    frame_graph::depth_hierarchy::{DepthHierarchyLayout, DepthProjection},
};
use std::{cell::Cell, marker::PhantomData, rc::Rc};

pub const DEPTH_HIERARCHY_CONSTANT_BYTES: usize = 32;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DepthHierarchyControlError {
    InvalidEpoch,
    NotImmediate,
    UnsupportedFeatureLevel,
    Logical(ExecutionError),
    ForeignContext,
    ForeignOwner,
    UnknownPlan,
    PairedPreparationRequired,
    StaleSubmission,
    Native(i32),
    MissingBuffer,
}
fn n<T>(r: windows::core::Result<T>) -> Result<T, DepthHierarchyControlError> {
    r.map_err(|e| DepthHierarchyControlError::Native(e.code().0))
}
fn wire(layout: DepthHierarchyLayout, level: u8, projection: Option<DepthProjection>) -> [u8; 32] {
    let [width, height] = layout.source();
    let [near, far] = projection.map_or([0, 0], |p| [p.near().to_bits(), p.far().to_bits()]);
    let words = [near, far, 0, 0, width, height, u32::from(level), 0];
    let mut bytes = [0; 32];
    for (out, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        out.copy_from_slice(&word.to_le_bytes());
    }
    bytes
}
#[derive(Clone, Copy)]
struct Prepared {
    owner: SessionTicket,
    plan: PlanId,
    source: ResourceId,
    submission: u64,
    projection: DepthProjection,
}
/// Thread-affine private controls on the actual owner context, fixed to one
/// depth source layout/generation. All CBs are allocated once at setup. The seed
/// is updated once per explicit active preparation; reductions use fixed immutable layout
/// bytes, never repeat/mutate camera data. No raw control handle escapes. A live
/// controls object belongs to its first successful preparing graph session.
pub struct DepthHierarchyConstants {
    buffers: Vec<[Option<ID3D11Buffer>; 1]>,
    layout: DepthHierarchyLayout,
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    owner: Cell<Option<SessionTicket>>,
    last_attempt: Cell<Option<u64>>,
    current: Cell<Option<Prepared>>,
    _thread: PhantomData<Rc<()>>,
}
impl DepthHierarchyConstants {
    /// # Safety
    /// Actual legitimate private immediate context/device on the serialized
    /// render owner thread. No raw alias calls during this setup or graph work.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        layout: DepthHierarchyLayout,
    ) -> Result<Self, DepthHierarchyControlError> {
        if epoch.device_owner == 0 || epoch.device_generation == 0 || epoch.resource_generation == 0
        {
            return Err(DepthHierarchyControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(DepthHierarchyControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        if unsafe { device.GetFeatureLevel() }.0
            < windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0.0
        {
            return Err(DepthHierarchyControlError::UnsupportedFeatureLevel);
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        let mut buffers = Vec::with_capacity(usize::from(layout.levels()));
        for level in 1..=layout.levels() {
            let bytes = wire(layout, level, None);
            let data = D3D11_SUBRESOURCE_DATA {
                pSysMem: bytes.as_ptr().cast(),
                ..Default::default()
            };
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: DEPTH_HIERARCHY_CONSTANT_BYTES as u32,
                Usage: if level == 1 {
                    D3D11_USAGE_DEFAULT
                } else {
                    D3D11_USAGE_IMMUTABLE
                },
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            let mut buffer = None;
            n(unsafe { device.CreateBuffer(&desc, Some(&data), Some(&mut buffer)) })?;
            buffers.push([Some(
                buffer.ok_or(DepthHierarchyControlError::MissingBuffer)?,
            )]);
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        Ok(Self {
            buffers,
            layout,
            context: n(context.cast())?,
            device: n(device.cast())?,
            epoch,
            owner: Cell::new(None),
            last_attempt: Cell::new(None),
            current: Cell::new(None),
            _thread: PhantomData,
        })
    }
    pub const fn layout(&self) -> DepthHierarchyLayout {
        self.layout
    }
    fn buffer(&self, level: u8) -> Option<&[Option<ID3D11Buffer>; 1]> {
        self.buffers.get(usize::from(level.checked_sub(1)?))
    }
    // Only the graph's actual private session ticket can create a stamp. A
    // foreign executor cannot steal/replace an already-owned proof. A failed
    // owner preparation clears its previous stamp, never authorizing stale data.
    #[allow(
        clippy::too_many_arguments,
        reason = "exact owner/session/source and current camera proof"
    )]
    pub(super) unsafe fn prepare(
        &self,
        context: &ID3D11DeviceContext,
        owner: SessionTicket,
        plan: PlanId,
        source: ResourceId,
        epoch: GraphEpoch,
        submission: u64,
        projection: DepthProjection,
    ) -> Result<(), DepthHierarchyControlError> {
        if self.owner.get().is_some_and(|prior| prior != owner) {
            return Err(DepthHierarchyControlError::ForeignOwner);
        }
        self.current.set(None);
        if epoch != self.epoch {
            return Err(DepthHierarchyControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(DepthHierarchyControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context
            || n(device.cast::<IUnknown>())? != self.device
        {
            return Err(DepthHierarchyControlError::ForeignContext);
        }
        if self
            .last_attempt
            .get()
            .is_some_and(|last| submission <= last)
        {
            return Err(DepthHierarchyControlError::StaleSubmission);
        }
        // A failed native update cannot be retried as if the old contents were
        // known. Pre-admission resource errors after a successful update may retry.
        self.owner.set(Some(owner));
        self.last_attempt.set(Some(submission));
        let bytes = wire(self.layout, 1, Some(projection));
        n(unsafe { device.GetDeviceRemovedReason() })?;
        unsafe {
            context.UpdateSubresource(
                self.buffers[0][0].as_ref().expect("private seed CB"),
                0,
                None,
                bytes.as_ptr().cast(),
                0,
                0,
            );
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        self.current.set(Some(Prepared {
            owner,
            plan,
            source,
            submission,
            projection,
        }));
        Ok(())
    }
    fn projection(
        &self,
        registration: Registration<'_>,
        owner: SessionTicket,
        epoch: GraphEpoch,
        submission: u64,
    ) -> Option<DepthProjection> {
        if epoch != self.epoch {
            return None;
        }
        self.current
            .get()
            .filter(|p| {
                p.owner == owner
                    && p.plan == registration.plan
                    && p.source == registration.source
                    && p.submission == submission
            })
            .map(|p| p.projection)
    }
    pub(super) fn clear_owner(&self, owner: SessionTicket) {
        if self.current.get().is_some_and(|p| p.owner == owner) {
            self.current.set(None);
        }
    }
}

/// The exact offline seed/reducer program, its actual level and private controls.
/// As for the parent graph's other fixed recipes, the trusted native adapter
/// attests the actual reviewed bytecode and current input semantics. No shader
/// compilation or arbitrary native bindings are allowed in the graph.
#[derive(Clone, Copy)]
pub struct DepthHierarchyRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub controls: &'a DepthHierarchyConstants,
    pub level: u8,
}
#[derive(Clone, Copy)]
pub(super) struct Registration<'a> {
    pub(super) plan: PlanId,
    pub(super) pass: PassId,
    pub(super) source: ResourceId,
    pub(super) controls: &'a DepthHierarchyConstants,
}
impl Registration<'_> {
    pub(super) fn projection(
        self,
        owner: SessionTicket,
        epoch: GraphEpoch,
        submission: u64,
    ) -> Option<DepthProjection> {
        self.controls.projection(self, owner, epoch, submission)
    }
    pub(super) fn current(self, owner: SessionTicket, epoch: GraphEpoch, submission: u64) -> bool {
        self.projection(owner, epoch, submission).is_some()
    }
    pub(super) fn consume(
        self,
        owner: SessionTicket,
        epoch: GraphEpoch,
        submission: u64,
    ) -> Result<(), GraphError> {
        if !self.current(owner, epoch, submission) {
            return Err(GraphError::InvalidDepthHierarchyControls(
                self.plan, self.pass,
            ));
        }
        self.controls.clear_owner(owner);
        Ok(())
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "exact graph setup owner, typed pass and predecessor recipe"
)]
pub(super) fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    selected: PassRecipe<'a>,
    r: DepthHierarchyRecipe<'a>,
    registered: &[PassRecipe<'a>],
) -> Result<(ComputeRecipe<'a>, [u32; 3], Option<Registration<'a>>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [input, output] = pass.ports() else {
        return Err(error);
    };
    let layout = r.controls.layout;
    let expected = layout.shape(r.level).ok_or(error)?;
    let constants = r.controls.buffer(r.level).ok_or(error)?;
    if r.controls.epoch != epoch
        || identity(context)? != r.controls.context
        || identity(device)? != r.controls.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
        || input.role != PortRole::Read
        || output.role != PortRole::Write
        || output.shape != expected
    {
        return Err(error);
    }
    let storage = |id| {
        plan.resources()
            .iter()
            .find(|r| r.resource.id == id)
            .map(|r| r.resource.storage)
    };
    let internal = |id| matches!(storage(id), Some(Storage::Retained | Storage::Transient));
    let writer = |id| {
        plan.passes().iter().find(|p| {
            p.ports()
                .iter()
                .any(|q| q.id == id && q.role == PortRole::Write)
        })
    };
    let registration = match selected {
        PassRecipe::DepthHierarchySeed(_) => {
            if r.level != 1
                || input.shape.domain != Domain::DeviceDepthLess
                || input.shape.format != Format::R32DepthFamily
                || input.shape.samples != 1
                || [input.shape.width, input.shape.height] != layout.source()
                || !(matches!(storage(input.id), Some(Storage::Input { .. }))
                    || (matches!(
                        storage(input.id),
                        Some(Storage::Retained | Storage::Transient | Storage::NextHistory)
                    ) && writer(input.id).is_some()))
                || !internal(output.id)
            {
                return Err(error);
            }
            // Every level in this checked plan has precisely one producer and
            // belongs to the same controls object. A different root/duplicate
            // level is not a shared hierarchy. Reductions below prove the chain.
            let mut seen = 0u16;
            for candidate in registered {
                let other = match *candidate {
                    PassRecipe::DepthHierarchySeed(other)
                    | PassRecipe::DepthHierarchyReduce(other)
                        if other.plan == plan.id() =>
                    {
                        other
                    }
                    _ => continue,
                };
                if !std::ptr::eq(other.controls, r.controls) || layout.shape(other.level).is_none()
                {
                    return Err(error);
                }
                let bit = 1u16 << (other.level - 1);
                if seen & bit != 0 {
                    return Err(error);
                }
                seen |= bit;
            }
            // A prefix has no gaps; count exactly the declared requested work.
            if seen == 0 || (seen & (seen + 1)) != 0 {
                return Err(error);
            }
            Some(Registration {
                plan: plan.id(),
                pass: pass.id(),
                source: input.id,
                controls: r.controls,
            })
        }
        PassRecipe::DepthHierarchyReduce(_) => {
            if r.level < 2
                || layout.shape(r.level - 1) != Some(input.shape)
                || !internal(input.id)
                || !internal(output.id)
            {
                return Err(error);
            }
            let predecessor = writer(input.id).ok_or(error)?;
            let prior = registered
                .iter()
                .find(|p| p.key() == (plan.id(), predecessor.id()))
                .copied()
                .ok_or(error)?;
            let prior = match (r.level, prior) {
                (2, PassRecipe::DepthHierarchySeed(previous)) => previous,
                (3..=12, PassRecipe::DepthHierarchyReduce(previous)) => previous,
                _ => return Err(error),
            };
            if prior.level.checked_add(1) != Some(r.level)
                || !std::ptr::eq(prior.controls, r.controls)
            {
                return Err(error);
            }
            None
        }
        _ => return Err(error),
    };
    Ok((
        ComputeRecipe {
            plan: r.plan,
            pass: r.pass,
            shader: r.shader,
            classes: &[],
            constants,
            samplers: &[],
            threads: [8, 8],
        },
        [expected.width.div_ceil(8), expected.height.div_ceil(8), 1],
        registration,
    ))
}
