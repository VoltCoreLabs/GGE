//! Setup-time admission of the logical compiler's scratch assignments.
//! A public `Compiled` is data, not a proof of native allocation or pixel initialization.
use crate::frame_graph::{
    self, Compiled, Pass, PassId, PlanError, Resource, ResourceId, Shape, Storage, Variant,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccessKind {
    Read,
    Write,
}

/// A single whole-resource scratch port; external/retained/history ports never
/// enter this list. Requests must match the declared order (reads, then writes).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Access {
    pub resource: ResourceId,
    pub shape: Shape,
    pub kind: AccessKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Assignment {
    pub resource: ResourceId,
    pub shape: Shape,
    pub first: usize,
    pub last: usize,
    pub slot: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PassUses {
    id: PassId,
    requests: Vec<Access>,
    slots: Vec<usize>,
}
impl PassUses {
    pub fn id(&self) -> PassId {
        self.id
    }

    pub fn requests(&self) -> &[Access] {
        &self.requests
    }

    pub fn entries(&self) -> impl Iterator<Item = (Access, usize)> + '_ {
        self.requests
            .iter()
            .copied()
            .zip(self.slots.iter().copied())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TransientPlanError {
    Compile(PlanError),
    CompiledMismatch,
    /// This slice has no post-graph native scratch lease; export a dedicated
    /// Retained, NextHistory or ExternalOutput resource instead.
    ExportedScratch(ResourceId),
}

/// Immutable, bounded scratch layout for one selected graph variant. Build at
/// setup/quality change, not per frame; no native handles or unsafe code here.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedTransientPlan {
    slots: Vec<Shape>,
    assignments: Vec<Assignment>,
    passes: Vec<PassUses>,
}

impl CheckedTransientPlan {
    /// Recompile the original declarations and compare the complete public
    /// `Compiled` value. A forged order, lifetime, slot or slot count is
    /// refused even if it would otherwise fit an allocation budget.
    pub fn new(
        resources: &[Resource],
        passes: &[Pass<'_>],
        exports: &[ResourceId],
        variant: Variant,
        compiled: &Compiled,
    ) -> Result<Self, TransientPlanError> {
        let expected = frame_graph::compile(resources, passes, exports, variant)
            .map_err(TransientPlanError::Compile)?;
        if *compiled != expected {
            return Err(TransientPlanError::CompiledMismatch);
        }
        let mut shapes = vec![None; compiled.transient_slot_count];
        let mut assignments = Vec::new();
        for life in &compiled.lifetimes {
            let resource = resources
                .iter()
                .find(|r| r.id == life.resource)
                .ok_or(TransientPlanError::CompiledMismatch)?;
            if resource.storage != Storage::Transient {
                continue;
            }
            if exports.contains(&resource.id) {
                return Err(TransientPlanError::ExportedScratch(resource.id));
            }
            let slot = life
                .transient_slot
                .ok_or(TransientPlanError::CompiledMismatch)? as usize;
            let desc = shapes
                .get_mut(slot)
                .ok_or(TransientPlanError::CompiledMismatch)?;
            if desc.is_some_and(|shape| shape != resource.shape) {
                return Err(TransientPlanError::CompiledMismatch);
            }
            *desc = Some(resource.shape);
            assignments.push(Assignment {
                resource: resource.id,
                shape: resource.shape,
                first: life.first,
                last: life.last,
                slot,
            });
        }
        let slots = shapes
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or(TransientPlanError::CompiledMismatch)?;
        let mut ordered = Vec::with_capacity(compiled.order.len());
        for id in &compiled.order {
            let pass = passes
                .iter()
                .find(|p| p.id == *id)
                .ok_or(TransientPlanError::CompiledMismatch)?;
            let mut step = PassUses {
                id: *id,
                requests: Vec::new(),
                slots: Vec::new(),
            };
            for (port, kind) in pass
                .reads
                .iter()
                .map(|p| (p, AccessKind::Read))
                .chain(pass.writes.iter().map(|p| (p, AccessKind::Write)))
            {
                if let Some(assignment) = assignments.iter().find(|a| a.resource == port.id) {
                    step.requests.push(Access {
                        resource: assignment.resource,
                        shape: assignment.shape,
                        kind,
                    });
                    step.slots.push(assignment.slot);
                }
            }
            ordered.push(step);
        }
        Ok(Self {
            slots,
            assignments,
            passes: ordered,
        })
    }

    pub fn slot_shapes(&self) -> &[Shape] {
        &self.slots
    }

    pub fn assignments(&self) -> &[Assignment] {
        &self.assignments
    }

    pub fn passes(&self) -> &[PassUses] {
        &self.passes
    }
}
