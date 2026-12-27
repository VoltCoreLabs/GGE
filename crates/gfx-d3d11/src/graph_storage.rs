//! One setup-time native arena for an exact mutually-exclusive checked plan
//! family. Uses the existing scratch/retained descriptor policies and executor;
//! no frame scheduling authority, import, native work or history retagging.
use crate::{
    graph_retained::{GraphRetainedFamily, RetainedError, RetainedVariant},
    graph_scratch::{GraphScratchLayout, ScratchError, Writer},
    resources::{
        ArenaError, CheckedRetireError, Configured, MAX_LOGICAL_BYTES, MAX_RESOURCES,
        OwnedResources, ResourceDesc, ResourceSet, Ticket,
    },
};
use gge_core::{
    execution_plan::{CheckedExecutionPlan, MAX_EXECUTION_VARIANTS, PortRole},
    frame_graph::{PassId, ResourceId, Shape, Storage},
};
use std::num::NonZeroU64;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext};

/// Exact checked variant and one ordered entry for every selected pass
/// writing scratch or retained storage, including a pass writing both.
/// The actual registered shader recipe remains independently checked.
pub struct StorageVariant<'a> {
    pub plan: &'a CheckedExecutionPlan,
    pub writers: &'a [(PassId, Writer)],
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StorageError {
    PlanFamily,
    NoStorage,
    WriterMap,
    RoleChanged(ResourceId),
    InvalidLayout,
    WrongPlan,
    NotScratch(ResourceId),
    NotRetained(ResourceId),
    ExtraIndex,
    Scratch(ScratchError),
    Retained(RetainedError),
    Arena(ArenaError),
}
impl From<ArenaError> for StorageError {
    fn from(error: ArenaError) -> Self {
        Self::Arena(error)
    }
}
impl From<ScratchError> for StorageError {
    fn from(error: ScratchError) -> Self {
        match error {
            ScratchError::Arena(e) => Self::Arena(e),
            other => Self::Scratch(other),
        }
    }
}
impl From<RetainedError> for StorageError {
    fn from(error: RetainedError) -> Self {
        match error {
            RetainedError::Arena(e) => Self::Arena(e),
            RetainedError::NotRetained(id) => Self::NotRetained(id),
            other => Self::Retained(other),
        }
    }
}

type Writers = Vec<(PassId, Writer)>;
fn split_writers(variant: &StorageVariant<'_>) -> Result<(Writers, Writers), StorageError> {
    let mut scratch = Vec::new();
    let mut retained = Vec::new();
    scratch
        .try_reserve_exact(variant.plan.passes().len())
        .map_err(|_| ArenaError::Allocation)?;
    retained
        .try_reserve_exact(variant.plan.passes().len())
        .map_err(|_| ArenaError::Allocation)?;
    let mut supplied = variant.writers.iter();
    for pass in variant.plan.passes() {
        let mut writes_scratch = false;
        let mut writes_retained = false;
        for port in pass.ports().iter().filter(|p| p.role == PortRole::Write) {
            let resource = variant
                .plan
                .resources()
                .iter()
                .find(|r| r.resource.id == port.id)
                .ok_or(StorageError::InvalidLayout)?;
            match resource.resource.storage {
                Storage::Transient => writes_scratch = true,
                Storage::Retained => writes_retained = true,
                _ => (),
            }
        }
        if !writes_scratch && !writes_retained {
            continue;
        }
        let entry = *supplied
            .next()
            .filter(|(id, _)| *id == pass.id())
            .ok_or(StorageError::WriterMap)?;
        if writes_scratch {
            scratch.push(entry);
        }
        if writes_retained {
            retained.push(entry);
        }
    }
    if supplied.next().is_some() {
        return Err(StorageError::WriterMap);
    }
    Ok((scratch, retained))
}

/// One immutable checked allocation description. Only transient physical slots
/// may share across mutually-exclusive variants, and only on exact full
/// Shape (including domain), ResourceDesc and lowest unused slot in the
/// supplied exact variant order. Distinct slots in one variant remain
/// distinct. The graph compiler alone decides intra-variant lifetimes.
/// Retained IDs use the existing exact same-writer family policy in their
/// independent region; caller extras are a separate tail, never implicit
/// previous/next history or any other logical input/output permission.
pub struct GraphStorageFamily {
    plans: Vec<CheckedExecutionPlan>,
    slot_maps: Vec<Vec<usize>>,
    retained: Option<GraphRetainedFamily>,
    descs: Vec<ResourceDesc>,
    scratch_count: usize,
    retained_count: usize,
    logical_bytes: u64,
}
impl GraphStorageFamily {
    pub fn new(
        variants: &[StorageVariant<'_>],
        extras: &[ResourceDesc],
    ) -> Result<Self, StorageError> {
        if variants.is_empty() || variants.len() > MAX_EXECUTION_VARIANTS {
            return Err(StorageError::PlanFamily);
        }
        let mut plans = Vec::new();
        let mut slot_maps = Vec::new();
        let mut retained_writers = Vec::new();
        for v in variants {
            if plans
                .iter()
                .any(|p: &CheckedExecutionPlan| p.id() == v.plan.id())
            {
                return Err(StorageError::PlanFamily);
            }
            plans.try_reserve(1).map_err(|_| ArenaError::Allocation)?;
            plans.push(v.plan.clone());
        }
        slot_maps
            .try_reserve_exact(variants.len())
            .map_err(|_| ArenaError::Allocation)?;
        retained_writers
            .try_reserve_exact(variants.len())
            .map_err(|_| ArenaError::Allocation)?;
        // An owned scratch/retained ID cannot become any other storage role
        // in another active member. Missing inactive IDs are fine.
        for plan in &plans {
            for owned in plan
                .resources()
                .iter()
                .filter(|r| matches!(r.resource.storage, Storage::Retained | Storage::Transient))
            {
                if plans.iter().flat_map(|p| p.resources()).any(|r| {
                    r.resource.id == owned.resource.id
                        && r.resource.storage != owned.resource.storage
                }) {
                    return Err(StorageError::RoleChanged(owned.resource.id));
                }
            }
        }
        let mut global: Vec<(Shape, ResourceDesc)> = Vec::new();
        global
            .try_reserve_exact(MAX_RESOURCES)
            .map_err(|_| ArenaError::Allocation)?;
        for v in variants {
            let (scratch, retained) = split_writers(v)?;
            retained_writers.push(retained);
            let shapes = v.plan.scratch().slot_shapes();
            let mut selected = Vec::new();
            if shapes.is_empty() {
                if !scratch.is_empty() {
                    return Err(StorageError::InvalidLayout);
                }
            } else {
                let layout = GraphScratchLayout::new(v.plan, &scratch, &[])?;
                let descs = layout.scratch_descriptors();
                if descs.len() != shapes.len() {
                    return Err(StorageError::InvalidLayout);
                }
                selected
                    .try_reserve_exact(shapes.len())
                    .map_err(|_| ArenaError::Allocation)?;
                for (&shape, &desc) in shapes.iter().zip(descs) {
                    let slot = if let Some(index) =
                        global.iter().enumerate().find_map(|(i, &entry)| {
                            (entry == (shape, desc) && !selected.contains(&i)).then_some(i)
                        }) {
                        index
                    } else {
                        if global.len() == MAX_RESOURCES {
                            return Err(ArenaError::Capacity.into());
                        }
                        let index = global.len();
                        global.push((shape, desc));
                        index
                    };
                    selected.push(slot);
                }
            }
            slot_maps.push(selected);
        }
        let retained = if retained_writers.iter().all(Vec::is_empty) {
            // Checked plan with a retained port but no writer is not silently
            // converted into an independent extra or dropped.
            if plans
                .iter()
                .flat_map(|p| p.resources())
                .any(|r| r.resource.storage == Storage::Retained)
            {
                return Err(StorageError::WriterMap);
            }
            None
        } else {
            let mut selected = Vec::new();
            selected
                .try_reserve_exact(variants.len())
                .map_err(|_| ArenaError::Allocation)?;
            for (v, writers) in variants.iter().zip(&retained_writers) {
                selected.push(RetainedVariant {
                    plan: v.plan,
                    writers,
                });
            }
            Some(GraphRetainedFamily::new(&selected, &[])?)
        };
        let scratch_count = global.len();
        let retained_descs: &[ResourceDesc] = retained
            .as_ref()
            .map_or(&[], GraphRetainedFamily::retained_descriptors);
        let retained_count = retained_descs.len();
        if scratch_count == 0 && retained_count == 0 {
            return Err(StorageError::NoStorage);
        }
        let count = scratch_count
            .checked_add(retained_count)
            .and_then(|n| n.checked_add(extras.len()))
            .filter(|&n| n <= MAX_RESOURCES)
            .ok_or(ArenaError::Capacity)?;
        let mut descs = Vec::new();
        descs
            .try_reserve_exact(count)
            .map_err(|_| ArenaError::Allocation)?;
        descs.extend(global.into_iter().map(|(_, d)| d));
        descs.extend_from_slice(retained_descs);
        descs.extend_from_slice(extras);
        let mut logical_bytes = 0u64;
        for desc in &descs {
            logical_bytes = logical_bytes
                .checked_add(desc.logical_bytes()?)
                .filter(|&n| n <= MAX_LOGICAL_BYTES)
                .ok_or(ArenaError::OverBudget)?;
        }
        Ok(Self {
            plans,
            slot_maps,
            retained,
            descs,
            scratch_count,
            retained_count,
            logical_bytes,
        })
    }
    pub fn scratch_descriptors(&self) -> &[ResourceDesc] {
        &self.descs[..self.scratch_count]
    }
    pub fn retained_descriptors(&self) -> &[ResourceDesc] {
        &self.descs[self.scratch_count..self.scratch_count + self.retained_count]
    }
    pub fn logical_bytes(&self) -> u64 {
        self.logical_bytes
    }
    fn member(&self, plan: &CheckedExecutionPlan) -> Result<usize, StorageError> {
        self.plans
            .iter()
            .position(|p| p == plan)
            .ok_or(StorageError::WrongPlan)
    }

    /// Complete family and extras counted together, before any native create.
    /// # Safety
    /// Same explicit serialized legitimate own-device/thread contract as
    /// OwnedResources. No imported/external/shared backing.
    pub unsafe fn allocate(
        self,
        device: &ID3D11Device,
        budget: NonZeroU64,
    ) -> Result<GraphStorageArena, StorageError> {
        if self.logical_bytes > budget.get() {
            return Err(ArenaError::OverBudget.into());
        }
        let mut arena = unsafe { OwnedResources::new(device, budget)? };
        let Configured::Allocated(set) = arena.configure(&self.descs)? else {
            return Err(StorageError::InvalidLayout);
        };
        Ok(GraphStorageArena {
            family: self,
            arena,
            set,
        })
    }
}

/// One actual generation for exact variants; no implicit allocation/reconfigure
/// during frame selection. Tickets grant only the existing current arena view,
/// not initialization proof or permission to schedule a native call.
pub struct GraphStorageArena {
    family: GraphStorageFamily,
    arena: OwnedResources,
    set: ResourceSet,
}
impl GraphStorageArena {
    pub fn arena(&self) -> &OwnedResources {
        &self.arena
    }
    pub fn plans(&self) -> &[CheckedExecutionPlan] {
        &self.family.plans
    }
    pub fn generation(&self) -> u64 {
        self.set.generation()
    }
    pub fn scratch_ticket(
        &self,
        plan: &CheckedExecutionPlan,
        id: ResourceId,
    ) -> Result<Ticket, StorageError> {
        let member = self.family.member(plan)?;
        let local = plan
            .scratch()
            .assignments()
            .iter()
            .find(|a| a.resource == id)
            .ok_or(StorageError::NotScratch(id))?
            .slot;
        let global = *self
            .family
            .slot_maps
            .get(member)
            .and_then(|m| m.get(local))
            .filter(|&&slot| slot < self.family.scratch_count)
            .ok_or(StorageError::InvalidLayout)?;
        Ok(self.arena.ticket(self.set, global)?)
    }
    pub fn retained_ticket(
        &self,
        plan: &CheckedExecutionPlan,
        id: ResourceId,
    ) -> Result<Ticket, StorageError> {
        self.family.member(plan)?;
        let retained = self
            .family
            .retained
            .as_ref()
            .ok_or(StorageError::NotRetained(id))?;
        let local = retained.retained_index(plan, id)?;
        if local >= self.family.retained_count {
            return Err(StorageError::InvalidLayout);
        }
        Ok(self
            .arena
            .ticket(self.set, self.family.scratch_count + local)?)
    }
    /// Explicit independent allocation only; no history port authority.
    pub fn extra_ticket(&self, index: usize) -> Result<Ticket, StorageError> {
        let first = self.family.scratch_count + self.family.retained_count;
        let slot = first
            .checked_add(index)
            .filter(|&n| n < self.family.descs.len())
            .ok_or(StorageError::ExtraIndex)?;
        Ok(self.arena.ticket(self.set, slot)?)
    }
    pub fn check_health(&mut self) -> Result<(), StorageError> {
        self.arena.check_health()?;
        Ok(())
    }
    /// Refuse a still-bound/unqualified exact layout without mutation; actual
    /// device removal stays distinct. No implicit unbind/Flush/ClearState/wait.
    /// # Safety
    /// Same serialized owning canonical immediate context contract as
    /// OwnedResources::retire_layout_unbound, no context alias interleaving.
    pub unsafe fn retire_layout_unbound(
        &mut self,
        context: &ID3D11DeviceContext,
    ) -> Result<(), CheckedRetireError> {
        unsafe { self.arena.retire_layout_unbound(self.set, context) }
    }
}
