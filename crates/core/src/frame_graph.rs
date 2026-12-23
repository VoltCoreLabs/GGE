//! Compile a bounded logical render plan outside the immediate-context hot path.
//! Imported resource identity/content is an assertion the native adapter must verify.
//! No COM access, resource allocation on a GPU, shader execution or implicit resolve.
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_RESOURCES: usize = 128;
pub const MAX_PASSES: usize = 64;
pub const MAX_PORTS_PER_PASS: usize = 32;
pub const MAX_AFTER: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct ResourceId(pub u16);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct PassId(pub u16);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Rgba8Unorm,
    Rgba16Float,
    Rgba32Float,
    R32Uint,
    /// Resource family R32_TYPELESS, with D32_FLOAT DSV / R32_FLOAT SRV as appropriate.
    R32DepthFamily,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Domain {
    SceneLinearRec709,
    DisplayEncodedSrgb,
    WorldNormalAndValid,
    /// xy = previousUV-currentUV, Y down; z/w validity/rejection.
    UvMotionStatus,
    DeviceDepthLess,
    DeviceDepthReversed,
    VisibleWaterMask,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shape {
    pub width: u32,
    pub height: u32,
    pub samples: u8,
    pub format: Format,
    pub domain: Domain,
}

impl Shape {
    fn valid(self) -> bool {
        (1..=16384).contains(&self.width)
            && (1..=16384).contains(&self.height)
            && matches!(self.samples, 1 | 2 | 4 | 8)
            && matches!(
                (self.format, self.domain),
                (
                    Format::Rgba16Float | Format::Rgba32Float,
                    Domain::SceneLinearRec709
                        | Domain::WorldNormalAndValid
                        | Domain::UvMotionStatus
                ) | (Format::Rgba8Unorm, Domain::DisplayEncodedSrgb)
                    | (
                        Format::R32DepthFamily,
                        Domain::DeviceDepthLess | Domain::DeviceDepthReversed
                    )
                    | (Format::R32Uint, Domain::VisibleWaterMask)
            )
    }
}

/// External aliases refer to the whole resource, conservatively including all view
/// subresources. Use one logical id for shared reads. Previous frame history is a
/// distinct read-only import, never an in-place read/write of the same texture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Storage {
    Input { backing: u64 },
    PreviousHistory { backing: u64 },
    ExternalOutput { backing: u64 },
    Transient,
    Retained,
    NextHistory,
}
impl Storage {
    fn backing(self) -> Option<u64> {
        match self {
            Self::Input { backing }
            | Self::PreviousHistory { backing }
            | Self::ExternalOutput { backing } => Some(backing),
            _ => None,
        }
    }
    fn initially_readable(self) -> bool {
        matches!(self, Self::Input { .. } | Self::PreviousHistory { .. })
    }
    fn keep_after(self) -> bool {
        matches!(
            self,
            Self::ExternalOutput { .. } | Self::Retained | Self::NextHistory
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Resource {
    pub id: ResourceId,
    pub shape: Shape,
    pub storage: Storage,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Port {
    pub id: ResourceId,
    pub expected: Shape,
}

/// Opaque host-supplied quality variant index, unrelated to performance claims.
/// A graph can include alternate producers whose masks do not overlap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Variant(u8);
impl Variant {
    pub const fn new(n: u8) -> Option<Self> {
        if n < 32 { Some(Self(n)) } else { None }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Variants(u32);
impl Variants {
    pub const ALL: Self = Self(u32::MAX);
    pub const fn only(v: Variant) -> Self {
        Self(1 << v.0)
    }
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    fn includes(self, v: Variant) -> bool {
        self.0 & (1 << v.0) != 0
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Pass<'a> {
    pub id: PassId,
    pub name: &'a str,
    pub reads: &'a [Port],
    pub writes: &'a [Port],
    pub after: &'a [PassId],
    pub variants: Variants,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Lifetime {
    pub resource: ResourceId,
    /// Inclusive pass indices. order.len() is the post-graph export boundary.
    pub first: usize,
    pub last: usize,
    /// Logical reuse hint only. None for imports, external or retained/history targets.
    pub transient_slot: Option<u16>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Compiled {
    pub order: Vec<PassId>,
    pub lifetimes: Vec<Lifetime>,
    pub transient_slot_count: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PlanError {
    Limit,
    DuplicateResource(ResourceId),
    InvalidShape(ResourceId),
    InvalidBacking(ResourceId),
    AmbiguousBacking(ResourceId, ResourceId),
    DuplicatePass(PassId),
    InvalidPass(PassId),
    UnknownResource {
        pass: Option<PassId>,
        resource: ResourceId,
    },
    ShapeMismatch(PassId, ResourceId),
    DuplicatePort(PassId, ResourceId),
    ReadWriteAlias(PassId, ResourceId),
    ReadOnlyImport(PassId, ResourceId),
    MultipleWriters(ResourceId, PassId, PassId),
    Uninitialized {
        pass: Option<PassId>,
        resource: ResourceId,
    },
    UnknownDependency(PassId, PassId),
    InactiveDependency(PassId, PassId),
    DuplicateDependency(PassId, PassId),
    DuplicateExport(ResourceId),
    Cycle,
}

/// Deterministic topological order (ascending id breaks ties). Each selected local
/// resource has at most one writer. Subresource aliasing, implicit conversions,
/// auto-resolve and native alias identification are expressly outside this compiler.
pub fn compile(
    resources: &[Resource],
    passes: &[Pass<'_>],
    exports: &[ResourceId],
    variant: Variant,
) -> Result<Compiled, PlanError> {
    if resources.len() > MAX_RESOURCES || passes.len() > MAX_PASSES || exports.len() > MAX_RESOURCES
    {
        return Err(PlanError::Limit);
    }
    let mut res = BTreeMap::new();
    let mut backings = BTreeMap::new();
    for r in resources {
        if res.insert(r.id, r).is_some() {
            return Err(PlanError::DuplicateResource(r.id));
        }
        if !r.shape.valid() {
            return Err(PlanError::InvalidShape(r.id));
        }
        if let Some(b) = r.storage.backing() {
            if b == 0 {
                return Err(PlanError::InvalidBacking(r.id));
            }
            if let Some(old) = backings.insert(b, r.id) {
                return Err(PlanError::AmbiguousBacking(old, r.id));
            }
        }
    }
    let mut all = BTreeMap::new();
    for p in passes {
        if all.insert(p.id, p).is_some() {
            return Err(PlanError::DuplicatePass(p.id));
        }
        if p.name.len() > 64
            || p.name.trim().is_empty()
            || p.name.chars().any(char::is_control)
            || (p.reads.is_empty() && p.writes.is_empty())
        {
            return Err(PlanError::InvalidPass(p.id));
        }
        if p.reads.len() > MAX_PORTS_PER_PASS
            || p.writes.len() > MAX_PORTS_PER_PASS
            || p.reads.len() + p.writes.len() > MAX_PORTS_PER_PASS
            || p.after.len() > MAX_AFTER
        {
            return Err(PlanError::Limit);
        }
    }
    let mut output_set = BTreeSet::new();
    for &id in exports {
        if !res.contains_key(&id) {
            return Err(PlanError::UnknownResource {
                pass: None,
                resource: id,
            });
        }
        if !output_set.insert(id) {
            return Err(PlanError::DuplicateExport(id));
        }
    }
    let mut selected = BTreeMap::new();
    let mut producer = BTreeMap::new();
    for (&id, p) in &all {
        let active = p.variants.includes(variant);
        if active {
            selected.insert(id, *p);
        }
        let mut read = BTreeSet::new();
        let mut written = BTreeSet::new();
        for (port, is_write) in p
            .reads
            .iter()
            .map(|u| (u, false))
            .chain(p.writes.iter().map(|u| (u, true)))
        {
            let r = res.get(&port.id).ok_or(PlanError::UnknownResource {
                pass: Some(id),
                resource: port.id,
            })?;
            if r.shape != port.expected {
                return Err(PlanError::ShapeMismatch(id, port.id));
            }
            if is_write {
                if read.contains(&port.id) {
                    return Err(PlanError::ReadWriteAlias(id, port.id));
                }
                if !written.insert(port.id) {
                    return Err(PlanError::DuplicatePort(id, port.id));
                }
                if r.storage.initially_readable() {
                    return Err(PlanError::ReadOnlyImport(id, port.id));
                }
                if active && let Some(old) = producer.insert(port.id, id) {
                    return Err(PlanError::MultipleWriters(port.id, old, id));
                }
            } else if !read.insert(port.id) {
                return Err(PlanError::DuplicatePort(id, port.id));
            }
        }
        let mut seen = BTreeSet::new();
        for &prior in p.after {
            let dep = all
                .get(&prior)
                .ok_or(PlanError::UnknownDependency(id, prior))?;
            if !seen.insert(prior) {
                return Err(PlanError::DuplicateDependency(id, prior));
            }
            if active && !dep.variants.includes(variant) {
                return Err(PlanError::InactiveDependency(id, prior));
            }
        }
    }
    for &id in exports {
        if !res[&id].storage.initially_readable() && !producer.contains_key(&id) {
            return Err(PlanError::Uninitialized {
                pass: None,
                resource: id,
            });
        }
    }

    let mut next: BTreeMap<PassId, BTreeSet<PassId>> = selected
        .keys()
        .copied()
        .map(|k| (k, BTreeSet::new()))
        .collect();
    let mut indegree: BTreeMap<PassId, usize> = selected.keys().copied().map(|k| (k, 0)).collect();
    for (&id, p) in &selected {
        let mut add_edge = |before| {
            if next.get_mut(&before).expect("validated pass").insert(id) {
                *indegree.get_mut(&id).expect("selected pass") += 1;
            }
        };
        for &dep in p.after {
            add_edge(dep);
        }
        for u in p.reads {
            if !res[&u.id].storage.initially_readable() {
                let from = producer.get(&u.id).ok_or(PlanError::Uninitialized {
                    pass: Some(id),
                    resource: u.id,
                })?;
                add_edge(*from);
            }
        }
    }
    let mut ready: BTreeSet<_> = indegree
        .iter()
        .filter(|(_, n)| **n == 0)
        .map(|(&id, _)| id)
        .collect();
    let mut order = Vec::with_capacity(selected.len());
    while let Some(id) = ready.pop_first() {
        order.push(id);
        for dep in &next[&id] {
            let n = indegree.get_mut(dep).expect("known pass");
            *n -= 1;
            if *n == 0 {
                ready.insert(*dep);
            }
        }
    }
    if order.len() != selected.len() {
        return Err(PlanError::Cycle);
    }

    // Inclusive intervals: a new output cannot reuse an input's slot in the same pass.
    let mut spans: BTreeMap<ResourceId, (usize, usize)> = BTreeMap::new();
    for (i, p) in order.iter().enumerate() {
        let pass = selected[p];
        for port in pass.reads.iter().chain(pass.writes) {
            spans
                .entry(port.id)
                .and_modify(|r| r.1 = i)
                .or_insert((i, i));
        }
    }
    let end = order.len();
    for &id in exports {
        spans
            .entry(id)
            .and_modify(|r| r.1 = end)
            .or_insert((0, end));
    }
    let mut sorted: Vec<_> = spans
        .into_iter()
        .map(|(id, (first, last))| {
            (
                first,
                id,
                if res[&id].storage.keep_after() {
                    end
                } else {
                    last
                },
            )
        })
        .collect();
    sorted.sort_unstable();
    let mut slots: Vec<(Shape, usize)> = Vec::new();
    let mut lifetimes = Vec::with_capacity(sorted.len());
    for (first, id, last) in sorted {
        let r = res[&id];
        let transient_slot = if r.storage == Storage::Transient {
            let at = slots
                .iter()
                .position(|(shape, previous_last)| *shape == r.shape && *previous_last < first);
            let slot = if let Some(i) = at {
                slots[i].1 = last;
                i
            } else {
                slots.push((r.shape, last));
                slots.len() - 1
            };
            Some(slot as u16)
        } else {
            None
        };
        lifetimes.push(Lifetime {
            resource: id,
            first,
            last,
            transient_slot,
        });
    }
    Ok(Compiled {
        order,
        lifetimes,
        transient_slot_count: slots.len(),
    })
}
