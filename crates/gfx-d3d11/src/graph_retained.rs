//! Dedicated setup-time retained storage for an exact checked plan family.
//! Logical roles and lifetimes stay owned by the graph, and actual native
//! allocation, device identity and frame admission by the existing arena/executor.
use crate::{
    graph_scratch::{Writer, single_writer_descriptor},
    resources::{
        ArenaError, Configured, MAX_LOGICAL_BYTES, MAX_RESOURCES, OwnedResources, ResourceDesc,
        ResourceSet, Ticket,
    },
};
use gge_core::{
    execution_plan::{CheckedExecutionPlan, MAX_EXECUTION_VARIANTS, PortRole},
    frame_graph::{Domain, Format, PassId, ResourceId, Shape, Storage},
};
use std::num::NonZeroU64;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

/// One exact selected plan and its native writer kinds, in checked pass order.
/// Include all and only passes with a retained write. Kinds size the views,
/// not shader semantics or authority to initialize a port.
pub struct RetainedVariant<'a> {
    pub plan: &'a CheckedExecutionPlan,
    pub writers: &'a [(PassId, Writer)],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetainedError {
    NoRetained,
    PlanFamily,
    WriterMap,
    MultipleWriters(ResourceId),
    RoleChanged(ResourceId),
    UnsupportedShape(Shape),
    InvalidLayout,
    WrongPlan,
    NotRetained(ResourceId),
    ExtraIndex,
    Arena(ArenaError),
}
impl From<ArenaError> for RetainedError {
    fn from(error: ArenaError) -> Self {
        Self::Arena(error)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Retained {
    id: ResourceId,
    shape: Shape,
    pass: PassId,
    writer: Writer,
}
impl Retained {
    fn descriptor(self) -> Result<ResourceDesc, RetainedError> {
        if self.shape.is_histogram() {
            const HISTOGRAM: Shape = Shape {
                width: 256,
                height: 1,
                samples: 1,
                format: Format::R32Uint,
                domain: Domain::LuminanceHistogram,
            };
            // Only the exact native typed buffer. Never substitute a
            // same-shaped R32 texture, or retag an exposure history.
            if self.shape == HISTOGRAM && self.writer == Writer::Compute {
                return Ok(ResourceDesc::LuminanceHistogram);
            }
            return Err(RetainedError::UnsupportedShape(self.shape));
        }
        // Keep the existing narrow ordinary descriptor policy. Unlike
        // physical scratch slots, retained IDs do not union writer kinds.
        single_writer_descriptor(self.shape, self.writer)
            .map_err(|_| RetainedError::UnsupportedShape(self.shape))
    }
}

/// A dedicated allocation per distinct retained logical ID in the family.
/// Sharing is allowed only for that very same ID, full shape/domain and
/// selected writer across exact variants. No pooling by shape or lifetime,
/// no promotion from scratch/history/import/export storage.
pub struct GraphRetainedFamily {
    plans: Vec<CheckedExecutionPlan>,
    retained: Vec<Retained>,
    descs: Vec<ResourceDesc>,
    logical_bytes: u64,
}
impl GraphRetainedFamily {
    pub fn new(
        variants: &[RetainedVariant<'_>],
        extras: &[ResourceDesc],
    ) -> Result<Self, RetainedError> {
        if variants.is_empty() || variants.len() > MAX_EXECUTION_VARIANTS {
            return Err(RetainedError::PlanFamily);
        }
        let mut plans: Vec<CheckedExecutionPlan> = Vec::new();
        plans
            .try_reserve_exact(variants.len())
            .map_err(|_| ArenaError::Allocation)?;
        let mut retained: Vec<Retained> = Vec::new();
        retained
            .try_reserve_exact(MAX_RESOURCES)
            .map_err(|_| ArenaError::Allocation)?;

        for variant in variants {
            let plan = variant.plan;
            if plans.iter().any(|existing| existing.id() == plan.id()) {
                return Err(RetainedError::PlanFamily);
            }
            let mut selected = [None; MAX_RESOURCES];
            let mut count = 0;
            let mut supplied = variant.writers.iter();
            for pass in plan.passes() {
                let mut writes = pass
                    .ports()
                    .iter()
                    .filter(|port| {
                        port.role == PortRole::Write
                            && plan.resources().iter().any(|r| {
                                r.resource.id == port.id && r.resource.storage == Storage::Retained
                            })
                    })
                    .peekable();
                if writes.peek().is_none() {
                    continue;
                }
                let (_, writer) = supplied
                    .next()
                    .filter(|(id, _)| *id == pass.id())
                    .ok_or(RetainedError::WriterMap)?;
                for write in writes {
                    if selected[..count].contains(&Some(write.id)) {
                        return Err(RetainedError::MultipleWriters(write.id));
                    }
                    *selected.get_mut(count).ok_or(ArenaError::Capacity)? = Some(write.id);
                    count += 1;
                    let entry = Retained {
                        id: write.id,
                        shape: write.shape,
                        pass: pass.id(),
                        writer: *writer,
                    };
                    if let Some(existing) = retained.iter().find(|r| r.id == entry.id) {
                        if *existing != entry {
                            return Err(RetainedError::RoleChanged(entry.id));
                        }
                    } else {
                        if retained.len() == MAX_RESOURCES {
                            return Err(ArenaError::Capacity.into());
                        }
                        retained.push(entry);
                    }
                }
            }
            if supplied.next().is_some()
                || plan
                    .resources()
                    .iter()
                    .filter(|r| r.resource.storage == Storage::Retained)
                    .any(|r| !selected[..count].contains(&Some(r.resource.id)))
            {
                return Err(RetainedError::WriterMap);
            }
            plans.push(plan.clone());
        }
        if retained.is_empty() {
            return Err(RetainedError::NoRetained);
        }
        // Check the whole selected family, including variants where a
        // retained member would otherwise silently turn into another role.
        for plan in &plans {
            for r in plan.resources() {
                if r.resource.storage != Storage::Retained
                    && retained.iter().any(|entry| entry.id == r.resource.id)
                {
                    return Err(RetainedError::RoleChanged(r.resource.id));
                }
            }
        }
        retained.sort_unstable_by_key(|r| r.id);
        let count = retained
            .len()
            .checked_add(extras.len())
            .filter(|&n| n <= MAX_RESOURCES)
            .ok_or(ArenaError::Capacity)?;
        let mut descs = Vec::new();
        descs
            .try_reserve_exact(count)
            .map_err(|_| ArenaError::Allocation)?;
        for entry in &retained {
            descs.push(entry.descriptor()?);
        }
        // Explicit independent owner extras only. This table neither infers
        // next/previous history nor gives these tickets a logical role.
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
            retained,
            descs,
            logical_bytes,
        })
    }

    // Shared only by the checked unified storage family. The original
    // standalone allocator and ticket qualification remain unchanged.
    pub(crate) fn retained_descriptors(&self) -> &[ResourceDesc] {
        &self.descs[..self.retained.len()]
    }

    pub(crate) fn retained_index(
        &self,
        plan: &CheckedExecutionPlan,
        id: ResourceId,
    ) -> Result<usize, RetainedError> {
        if !self.plans.contains(plan) {
            return Err(RetainedError::WrongPlan);
        }
        if !plan
            .resources()
            .iter()
            .any(|r| r.resource.id == id && r.resource.storage == Storage::Retained)
        {
            return Err(RetainedError::NotRetained(id));
        }
        self.retained
            .binary_search_by_key(&id, |entry| entry.id)
            .map_err(|_| RetainedError::NotRetained(id))
    }

    /// The exact ordered checked family and descriptor count are fixed before
    /// any native allocation. An OFF-only/no-retained family never allocates.
    ///
    /// # Safety
    /// The caller is the serialized legitimate owning render thread of this
    /// actual ordinary native device, per OwnedResources' existing contract.
    pub unsafe fn allocate(
        self,
        device: &ID3D11Device,
        budget: NonZeroU64,
    ) -> Result<GraphRetainedArena, RetainedError> {
        if self.logical_bytes > budget.get() {
            return Err(ArenaError::OverBudget.into());
        }
        // SAFETY: exactly the same explicit owner contract.
        let mut arena = unsafe { OwnedResources::new(device, budget)? };
        let Configured::Allocated(set) = arena.configure(&self.descs)? else {
            return Err(RetainedError::InvalidLayout);
        };
        Ok(GraphRetainedArena {
            family: self,
            arena,
            set,
        })
    }
}

/// Allocated for this exact family. Only shared access to the actual existing
/// native arena is available; no unchecked reconfiguration or retag.
pub struct GraphRetainedArena {
    family: GraphRetainedFamily,
    arena: OwnedResources,
    set: ResourceSet,
}
impl GraphRetainedArena {
    pub fn arena(&self) -> &OwnedResources {
        &self.arena
    }
    pub fn plans(&self) -> &[CheckedExecutionPlan] {
        &self.family.plans
    }
    pub fn generation(&self) -> u64 {
        self.set.generation()
    }

    /// Only a retained ID actually active in this exact checked member plan.
    /// No ticket for OFF/inactive/nonretained, no initialization proof or frame
    /// advance. GraphExecutor still validates all actual bindings and writes.
    pub fn retained_ticket(
        &self,
        plan: &CheckedExecutionPlan,
        id: ResourceId,
    ) -> Result<Ticket, RetainedError> {
        let index = self.family.retained_index(plan, id)?;
        Ok(self.arena.ticket(self.set, index)?)
    }

    /// Separate tail; unlike retained lookups, these tickets confer no
    /// active plan membership and no permission for a history port.
    pub fn extra_ticket(&self, index: usize) -> Result<Ticket, RetainedError> {
        let index = self
            .family
            .retained
            .len()
            .checked_add(index)
            .filter(|&n| n < self.family.descs.len())
            .ok_or(RetainedError::ExtraIndex)?;
        Ok(self.arena.ticket(self.set, index)?)
    }
}
