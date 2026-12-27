//! Setup-time physical allocation for one checked mixed GraphExecutor variant.
//! The existing compiler, native arena, and executor remain the authorities for
//! lifetimes, actual resource identity, and frame admission respectively.
use crate::resources::{
    ArenaError, Configured, DepthFormat, MAX_LOGICAL_BYTES, MAX_RESOURCES, OwnedResources,
    ResourceDesc, ResourceSet, TextureFormat, TextureRole, Ticket,
};
use gge_core::{
    execution_plan::CheckedExecutionPlan,
    frame_graph::{Format, PassId, ResourceId, Shape},
    transient_plan::AccessKind,
};
use std::num::NonZeroU64;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

/// The owner's intended native recipe kind, used only to size view capabilities.
/// This is not a shader or recipe receipt; GraphExecutor still independently
/// checks the actual registered recipe and views before issuing any work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Writer {
    Compute,
    Fullscreen,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScratchError {
    NoScratch,
    WriterMap,
    UnsupportedShape(Shape),
    InvalidLayout,
    WrongPlan,
    NotScratch(ResourceId),
    ExtraIndex,
    Arena(ArenaError),
}
impl From<ArenaError> for ScratchError {
    fn from(error: ArenaError) -> Self {
        Self::Arena(error)
    }
}

#[derive(Clone, Copy, Default)]
struct Views {
    compute: bool,
    fullscreen: bool,
}
impl Views {
    fn add(&mut self, writer: Writer) {
        match writer {
            Writer::Compute => self.compute = true,
            Writer::Fullscreen => self.fullscreen = true,
        }
    }

    fn descriptor(self, shape: Shape) -> Result<ResourceDesc, ScratchError> {
        let unsupported = ScratchError::UnsupportedShape(shape);
        if shape.samples != 1 || shape.is_histogram() {
            return Err(unsupported);
        }
        let role = match (self.compute, self.fullscreen) {
            (true, true) => TextureRole::ColorStorage,
            (true, false) => TextureRole::Storage,
            (false, true) => TextureRole::Color,
            (false, false) => return Err(ScratchError::InvalidLayout),
        };
        let format = match shape.format {
            Format::Rgba8Unorm => TextureFormat::Rgba8Unorm,
            Format::Rgba16Float => TextureFormat::Rgba16Float,
            Format::Rgba32Float => TextureFormat::Rgba32Float,
            // This narrow allocator admits integer storage, not integer RTVs.
            Format::R32Uint if !self.fullscreen => TextureFormat::R32Uint,
            Format::R32DepthFamily if !self.compute => {
                return Ok(ResourceDesc::Depth {
                    width: shape.width,
                    height: shape.height,
                    format: DepthFormat::D32Float,
                });
            }
            _ => return Err(unsupported),
        };
        Ok(ResourceDesc::Texture {
            width: shape.width,
            height: shape.height,
            format,
            role,
        })
    }
}

/// Reuse the exact single-writer ordinary descriptor policy in the dedicated
/// retained allocator. Typed histogram handling remains separate.
pub(crate) fn single_writer_descriptor(
    shape: Shape,
    writer: Writer,
) -> Result<ResourceDesc, ScratchError> {
    let mut views = Views::default();
    views.add(writer);
    views.descriptor(shape)
}

/// Immutable setup description of one selected plan, not a variant-family
/// union. Each physical scratch slot gets the union of view roles required
/// by its *actual checked logical writers*, never of arbitrary resources.
/// Additional owner allocations are a separate tail of the same arena,
/// outside the scratch map. They confer no history/import/export permission.
pub struct GraphScratchLayout {
    plan: CheckedExecutionPlan,
    descs: Vec<ResourceDesc>,
    slots: usize,
    logical_bytes: u64,
}
impl GraphScratchLayout {
    /// Supply exactly one writer kind for each selected pass which writes at
    /// least one scratch resource, in the checked execution order. Extra,
    /// duplicate, missing, or reordered entries refuse. A disabled or empty
    /// scratch variant does not allocate, even with extras.
    pub fn new(
        plan: &CheckedExecutionPlan,
        writers: &[(PassId, Writer)],
        extras: &[ResourceDesc],
    ) -> Result<Self, ScratchError> {
        let scratch = plan.scratch();
        let slots = scratch.slot_shapes().len();
        if slots == 0 {
            return Err(ScratchError::NoScratch);
        }
        let count = slots
            .checked_add(extras.len())
            .filter(|&n| n <= MAX_RESOURCES)
            .ok_or(ArenaError::Capacity)?;
        let mut roles = [Views::default(); MAX_RESOURCES];
        let mut supplied = writers.iter();
        for pass in scratch.passes() {
            let writes = || {
                pass.entries()
                    .filter(|(access, _)| access.kind == AccessKind::Write)
            };
            if writes().next().is_none() {
                continue;
            }
            let (_, kind) = supplied
                .next()
                .filter(|(id, _)| *id == pass.id())
                .ok_or(ScratchError::WriterMap)?;
            for (_, slot) in writes() {
                roles
                    .get_mut(slot)
                    .filter(|_| slot < slots)
                    .ok_or(ScratchError::InvalidLayout)?
                    .add(*kind);
            }
        }
        if supplied.next().is_some() {
            return Err(ScratchError::WriterMap);
        }
        let mut descs = Vec::new();
        descs
            .try_reserve_exact(count)
            .map_err(|_| ArenaError::Allocation)?;
        for (&shape, role) in scratch.slot_shapes().iter().zip(roles) {
            descs.push(role.descriptor(shape)?);
        }
        descs.extend_from_slice(extras);
        // Validate ALL logical descriptors and the complete checked logical
        // total before any native allocation, including the owner's tail.
        let mut logical_bytes = 0u64;
        for desc in &descs {
            logical_bytes = logical_bytes
                .checked_add(desc.logical_bytes()?)
                .filter(|&n| n <= MAX_LOGICAL_BYTES)
                .ok_or(ArenaError::OverBudget)?;
        }
        Ok(Self {
            plan: plan.clone(),
            descs,
            slots,
            logical_bytes,
        })
    }

    /// Physical scratch descriptors in compiler slot order, not one per
    /// logical scratch resource. The independent extras follow afterwards.
    pub fn scratch_descriptors(&self) -> &[ResourceDesc] {
        &self.descs[..self.slots]
    }
    pub fn logical_bytes(&self) -> u64 {
        self.logical_bytes
    }

    /// Allocate a dedicated generation for this exact layout. All native
    /// allocation, uniqueness/device/view verification and failure cleanup
    /// are delegated to the existing OwnedResources boundary.
    ///
    /// # Safety
    /// The caller explicitly owns this actual ordinary device, confines the
    /// arena and device use to its serialized owning render thread, and
    /// follows the existing OwnedResources/GraphExecutor lifetime contracts.
    pub unsafe fn allocate(
        self,
        device: &ID3D11Device,
        budget: NonZeroU64,
    ) -> Result<GraphScratchArena, ScratchError> {
        if self.logical_bytes > budget.get() {
            return Err(ArenaError::OverBudget.into());
        }
        // SAFETY: exactly the same explicit owner contract as this method.
        let mut arena = unsafe { OwnedResources::new(device, budget)? };
        let Configured::Allocated(set) = arena.configure(&self.descs)? else {
            return Err(ScratchError::InvalidLayout);
        };
        Ok(GraphScratchArena {
            layout: self,
            arena,
            set,
        })
    }
}

/// One owned native table, bound to the exact selected plan and generation.
/// The underlying arena is available only by shared borrow for the original
/// GraphExecutor's native validation. Replacing the layout creates a new
/// owner/generation; no silent reconfiguration, retag or optimistic reuse.
pub struct GraphScratchArena {
    layout: GraphScratchLayout,
    arena: OwnedResources,
    set: ResourceSet,
}
impl GraphScratchArena {
    pub fn arena(&self) -> &OwnedResources {
        &self.arena
    }
    pub fn generation(&self) -> u64 {
        self.set.generation()
    }
    /// Exact plan equality, not merely a reused PlanId. Two logical scratch
    /// resources with the same checked slot get the very same native ticket.
    /// No allocations, binding, frame advancement, or initialization proof.
    pub fn scratch_ticket(
        &self,
        plan: &CheckedExecutionPlan,
        id: ResourceId,
    ) -> Result<Ticket, ScratchError> {
        if plan != &self.layout.plan {
            return Err(ScratchError::WrongPlan);
        }
        let slot = plan
            .scratch()
            .assignments()
            .iter()
            .find(|a| a.resource == id)
            .ok_or(ScratchError::NotScratch(id))?
            .slot;
        Ok(self.arena.ticket(self.set, slot)?)
    }
    /// Only the separate explicitly allocated tail. These are native
    /// allocation tickets, not authority to populate any particular port.
    pub fn extra_ticket(&self, index: usize) -> Result<Ticket, ScratchError> {
        let slot = self
            .layout
            .slots
            .checked_add(index)
            .filter(|&n| n < self.layout.descs.len())
            .ok_or(ScratchError::ExtraIndex)?;
        Ok(self.arena.ticket(self.set, slot)?)
    }
    pub fn check_health(&mut self) -> Result<(), ScratchError> {
        self.arena.check_health()?;
        Ok(())
    }
    pub fn retire(&mut self) {
        self.arena.retire_device();
    }
}
