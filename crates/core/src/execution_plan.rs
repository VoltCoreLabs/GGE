//! Checked all-port frame execution contract (P02.1 laboratory prerequisite).
//! This is a pure CPU admission/receipt model, not a native renderer or proof of
//! initialization. The eventual owned adapter must verify actual native object
//! identity, descriptors, generation and complete pass writes under its state guard.
use crate::{
    frame_graph::{
        Compiled, MAX_RESOURCES, Pass, PassId, Resource, ResourceId, Shape, Storage, Variant,
    },
    transient_plan::{CheckedTransientPlan, TransientPlanError},
};

use std::{
    marker::PhantomData,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

pub const MAX_EXECUTION_VARIANTS: usize = 32;
static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct PlanId(pub u8);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct HistoryKey(pub u16);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryLink {
    pub key: HistoryKey,
    pub previous: ResourceId,
    pub next: ResourceId,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Execute,
    /// A zero-pass plan exporting exactly the original Input, never a scratch loan.
    Bypass {
        original: ResourceId,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PortRole {
    Read,
    Write,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlannedResource {
    pub resource: Resource,
    pub first: usize,
    pub last: usize,
    pub transient_slot: Option<u16>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlannedPort {
    pub id: ResourceId,
    pub shape: Shape,
    pub role: PortRole,
    resource_index: usize,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlannedPass {
    id: PassId,
    ports: Vec<PlannedPort>,
}
impl PlannedPass {
    pub fn id(&self) -> PassId {
        self.id
    }
    /// All selected logical ports, exactly declared order (reads then writes).
    pub fn ports(&self) -> &[PlannedPort] {
        &self.ports
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlannedHistory {
    pub link: HistoryLink,
    pub shape: Shape,
    previous_index: Option<usize>,
    next_index: Option<usize>,
}
impl PlannedHistory {
    pub fn reads_previous(self) -> bool {
        self.previous_index.is_some()
    }
    pub fn writes_next(self) -> bool {
        self.next_index.is_some()
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExecutionPlanError {
    Scratch(TransientPlanError),
    InvalidPlanId,
    InvalidMode,
    InvalidHistory(HistoryKey),
    UnpairedHistory(ResourceId),
    WarmWithoutNext(HistoryKey),
    Limit,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedExecutionPlan {
    id: PlanId,
    mode: Mode,
    scratch: CheckedTransientPlan,
    resources: Vec<PlannedResource>,
    passes: Vec<PlannedPass>,
    exports: Vec<usize>,
    history: Vec<PlannedHistory>,
}
/// The exact setup declarations used to compile a selected variant.
pub struct PlanSpec<'a> {
    pub resources: &'a [Resource],
    pub passes: &'a [Pass<'a>],
    pub exports: &'a [ResourceId],
    pub history: &'a [HistoryLink],
    pub variant: Variant,
}
impl CheckedExecutionPlan {
    // Setup-only: never trust public Compiled's order, lifetimes or slots. Reuse
    // the previously accepted setup verifier, including no transient export.
    pub fn new(
        id: PlanId,
        mode: Mode,
        spec: PlanSpec<'_>,
        compiled: &Compiled,
    ) -> Result<Self, ExecutionPlanError> {
        let PlanSpec {
            resources: declarations,
            passes,
            exports,
            history: links,
            variant,
        } = spec;
        if usize::from(id.0) >= MAX_EXECUTION_VARIANTS {
            return Err(ExecutionPlanError::InvalidPlanId);
        }
        if links.len() > MAX_RESOURCES / 2 {
            return Err(ExecutionPlanError::Limit);
        }
        let scratch = CheckedTransientPlan::new(declarations, passes, exports, variant, compiled)
            .map_err(ExecutionPlanError::Scratch)?;
        let lookup = |id| declarations.iter().find(|r| r.id == id).copied();
        match mode {
            Mode::Execute if compiled.order.is_empty() => {
                return Err(ExecutionPlanError::InvalidMode);
            }
            Mode::Bypass { original }
                if !compiled.order.is_empty()
                    || exports != [original]
                    || !lookup(original)
                        .is_some_and(|r| matches!(r.storage, Storage::Input { .. })) =>
            {
                return Err(ExecutionPlanError::InvalidMode);
            }
            _ => {}
        }
        let resources: Vec<_> = compiled
            .lifetimes
            .iter()
            .map(|l| PlannedResource {
                // CheckedTransientPlan recompiled these exact declarations above.
                resource: lookup(l.resource).expect("checked lifetime declaration"),
                first: l.first,
                last: l.last,
                transient_slot: l.transient_slot,
            })
            .collect();
        let index = |id| resources.iter().position(|r| r.resource.id == id);
        let ordered = compiled
            .order
            .iter()
            .map(|id| {
                let pass = passes
                    .iter()
                    .find(|p| p.id == *id)
                    .expect("checked selected pass");
                PlannedPass {
                    id: *id,
                    ports: pass
                        .reads
                        .iter()
                        .map(|p| (p, PortRole::Read))
                        .chain(pass.writes.iter().map(|p| (p, PortRole::Write)))
                        .map(|(p, role)| PlannedPort {
                            id: p.id,
                            shape: p.expected,
                            role,
                            resource_index: index(p.id).expect("checked port lifetime"),
                        })
                        .collect(),
                }
            })
            .collect();
        let export_indices = exports
            .iter()
            .map(|id| index(*id).expect("checked export lifetime"))
            .collect();
        let mut history: Vec<PlannedHistory> = Vec::with_capacity(links.len());
        for &link in links {
            let previous =
                lookup(link.previous).ok_or(ExecutionPlanError::InvalidHistory(link.key))?;
            let next = lookup(link.next).ok_or(ExecutionPlanError::InvalidHistory(link.key))?;
            if !matches!(previous.storage, Storage::PreviousHistory { .. })
                || next.storage != Storage::NextHistory
                || previous.shape != next.shape
                || history.iter().any(|h| {
                    h.link.key == link.key
                        || h.link.previous == link.previous
                        || h.link.next == link.next
                })
            {
                return Err(ExecutionPlanError::InvalidHistory(link.key));
            }
            let previous_index = index(link.previous);
            let next_index = index(link.next);
            if previous_index.is_some() && next_index.is_none() {
                return Err(ExecutionPlanError::WarmWithoutNext(link.key));
            }
            history.push(PlannedHistory {
                link,
                shape: previous.shape,
                previous_index,
                next_index,
            });
        }
        // Every history declaration belongs to one pair, even when inactive in
        // this variant. This lets a cold and warm registered plan share one schema.
        for resource in declarations {
            let paired = match resource.storage {
                Storage::PreviousHistory { .. } => {
                    history.iter().any(|h| h.link.previous == resource.id)
                }
                Storage::NextHistory => history.iter().any(|h| h.link.next == resource.id),
                _ => true,
            };
            if !paired {
                return Err(ExecutionPlanError::UnpairedHistory(resource.id));
            }
        }
        history.sort_unstable_by_key(|h| h.link.key);
        Ok(Self {
            id,
            mode,
            scratch,
            resources,
            passes: ordered,
            exports: export_indices,
            history,
        })
    }
    pub fn id(&self) -> PlanId {
        self.id
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    pub fn scratch(&self) -> &CheckedTransientPlan {
        &self.scratch
    }
    /// The exact ordered resources to which a native adapter must provide frame
    /// bindings; inactive declarations do not require a resource.
    pub fn resources(&self) -> &[PlannedResource] {
        &self.resources
    }
    pub fn passes(&self) -> &[PlannedPass] {
        &self.passes
    }
    pub fn history(&self) -> &[PlannedHistory] {
        &self.history
    }
    pub fn exports(&self) -> impl ExactSizeIterator<Item = ResourceId> + '_ {
        self.exports.iter().map(|&i| self.resources[i].resource.id)
    }
}

/// The owned adapter supplies one current device-owner/device-epoch/resource
/// generation. A CPU integer is an equality witness only, not a COM handle or
/// authority to attach a context. Changes require a new admitted session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GraphEpoch {
    pub device_owner: u64,
    pub device_generation: u64,
    pub resource_generation: u64,
}
impl GraphEpoch {
    fn valid(self) -> bool {
        self.device_owner != 0 && self.device_generation != 0 && self.resource_generation != 0
    }
}
/// Unique process-local setup identity. Binding receipts cannot be replayed
/// into another session, even if its native epoch numbers happen to match.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SessionTicket {
    owner: u64,
    epoch: GraphEpoch,
}
impl SessionTicket {
    pub fn epoch(self) -> GraphEpoch {
        self.epoch
    }
}
/// Nonzero adapter identity token for a whole backing resource. The future
/// native bridge must derive this from canonical actual resource identities,
/// not invent distinct numbers for aliased views.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackingId(u64);
impl BackingId {
    pub const fn new(id: u64) -> Option<Self> {
        if id == 0 { None } else { Some(Self(id)) }
    }
    pub const fn get(self) -> u64 {
        self.0
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Content {
    Input { submission: u64 },
    PreviousHistory { submission: u64 },
    Uninitialized,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameBinding {
    pub session: SessionTicket,
    pub id: ResourceId,
    pub shape: Shape,
    pub epoch: GraphEpoch,
    /// Logical imported backing declaration, not the native identity. Must
    /// equal the graph's Input/PreviousHistory/ExternalOutput key, where present.
    pub declared_backing: Option<u64>,
    pub backing: BackingId,
    pub content: Content,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryReceipt {
    session: SessionTicket,
    key: HistoryKey,
    shape: Shape,
    epoch: GraphEpoch,
    submission: u64,
    backing: BackingId,
}
impl HistoryReceipt {
    pub fn session(self) -> SessionTicket {
        self.session
    }
    pub fn key(self) -> HistoryKey {
        self.key
    }
    pub fn shape(self) -> Shape {
        self.shape
    }
    pub fn epoch(self) -> GraphEpoch {
        self.epoch
    }
    pub fn submission(self) -> u64 {
        self.submission
    }
    pub fn backing(self) -> BackingId {
        self.backing
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExportOrigin {
    OriginalInput,
    PreviousHistory,
    DeclaredWrite,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExportReceipt {
    /// Original admission binding; its content marker has not been rewritten.
    /// `origin` describes the successful logical export provenance.
    binding: FrameBinding,
    submission: u64,
    origin: ExportOrigin,
}
impl ExportReceipt {
    pub fn binding(self) -> FrameBinding {
        self.binding
    }
    pub fn submission(self) -> u64 {
        self.submission
    }
    pub fn origin(self) -> ExportOrigin {
        self.origin
    }
}
/// CPU-only immutable receipts. A successful callback is an adapter's logical attestation
/// of complete writes, not proof of actual GPU contents, owner submission ACK,
/// actual presentation or GPU completion. A copy cannot retag a receipt.
/// ```compile_fail
/// use gge_core::execution_plan::FrameReceipt;
/// fn forge(r: &mut FrameReceipt) { r.submission = 99; }
/// ```
/// ```compile_fail
/// use gge_core::execution_plan::{ExportReceipt, ExportOrigin};
/// fn forge(r: &mut ExportReceipt) { r.origin = ExportOrigin::OriginalInput; }
/// ```
/// ```compile_fail
/// use gge_core::execution_plan::HistoryReceipt;
/// fn forge(r: &mut HistoryReceipt) { r.submission = 99; }
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrameReceipt {
    session: SessionTicket,
    plan: PlanId,
    epoch: GraphEpoch,
    submission: u64,
    bypass: bool,
    exports: [Option<ExportReceipt>; MAX_RESOURCES],
    export_count: usize,
}
impl FrameReceipt {
    pub fn session(&self) -> SessionTicket {
        self.session
    }
    pub fn plan(&self) -> PlanId {
        self.plan
    }
    pub fn epoch(&self) -> GraphEpoch {
        self.epoch
    }
    pub fn submission(&self) -> u64 {
        self.submission
    }
    pub fn bypass(&self) -> bool {
        self.bypass
    }
    pub fn exports(&self) -> impl ExactSizeIterator<Item = ExportReceipt> + '_ {
        self.exports[..self.export_count]
            .iter()
            .map(|r| r.expect("complete export receipt"))
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutionError {
    InvalidEpoch,
    SessionIdExhausted,
    TooManyPlans,
    DuplicatePlan(PlanId),
    HistorySchemaMismatch,
    UnknownPlan(PlanId),
    ForeignEpoch,
    NonMonotonicSubmission,
    UnfinishedFrame,
    Poisoned,
    BindingCount,
    BindingMismatch(ResourceId),
    Aliased(ResourceId, ResourceId),
    ScratchIdentity(ResourceId, ResourceId),
    HistoryUnavailable(HistoryKey),
    HistoryMismatch(HistoryKey),
    WrongPass {
        expected: Option<PassId>,
        actual: PassId,
    },
    UninitializedRead(ResourceId),
    AlreadyWritten(ResourceId),
    FrameFailed,
    Incomplete,
    UninitializedExport(ResourceId),
}
#[derive(Debug, Eq, PartialEq)]
pub enum RunError<E> {
    Admission(ExecutionError),
    Work(E),
}

/// Registers immutable checked quality/off/cold/warm plans at setup. No graph
/// compilation, allocation or dynamic pass registration occurs per frame.
/// A specifically poisoned session must be replaced, never reused as if clean.
/// The execution session and scoped pass bindings are render-thread affine.
/// ```compile_fail
/// use gge_core::execution_plan::ExecutionSession;
/// fn migrate_session(s: ExecutionSession) {
///     std::thread::spawn(move || drop(s));
/// }
/// ```
pub struct ExecutionSession {
    ticket: SessionTicket,
    epoch: GraphEpoch,
    plans: Vec<CheckedExecutionPlan>,
    history: [Option<HistoryReceipt>; MAX_RESOURCES],
    last_submission: Option<u64>,
    in_flight: bool,
    poisoned: bool,
    _render_thread: PhantomData<Rc<()>>,
}
impl ExecutionSession {
    pub fn new(
        epoch: GraphEpoch,
        plans: Vec<CheckedExecutionPlan>,
    ) -> Result<Self, ExecutionError> {
        if !epoch.valid() {
            return Err(ExecutionError::InvalidEpoch);
        }
        if plans.is_empty() || plans.len() > MAX_EXECUTION_VARIANTS {
            return Err(ExecutionError::TooManyPlans);
        }
        for (i, plan) in plans.iter().enumerate() {
            if plans[..i].iter().any(|p| p.id == plan.id) {
                return Err(ExecutionError::DuplicatePlan(plan.id));
            }
            if !plan
                .history
                .iter()
                .map(|h| (h.link, h.shape))
                .eq(plans[0].history.iter().map(|h| (h.link, h.shape)))
            {
                return Err(ExecutionError::HistorySchemaMismatch);
            }
        }
        let owner = NEXT_SESSION
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| ExecutionError::SessionIdExhausted)?;
        Ok(Self {
            ticket: SessionTicket { owner, epoch },
            epoch,
            plans,
            history: [None; MAX_RESOURCES],
            last_submission: None,
            in_flight: false,
            poisoned: false,
            _render_thread: PhantomData,
        })
    }
    pub fn ticket(&self) -> SessionTicket {
        self.ticket
    }
    pub fn plan(&self, id: PlanId) -> Option<&CheckedExecutionPlan> {
        self.plans.iter().find(|p| p.id == id)
    }
    fn check_idle(&self) -> Result<(), ExecutionError> {
        if self.in_flight {
            return Err(ExecutionError::UnfinishedFrame);
        }
        if self.poisoned {
            return Err(ExecutionError::Poisoned);
        }
        Ok(())
    }
    /// A camera cut/weather discontinuity or other explicit lifecycle invalidation
    /// drops history only while idle. The next frame must use a cold variant.
    pub fn invalidate_history(&mut self) -> Result<(), ExecutionError> {
        self.check_idle()?;
        self.history.fill(None);
        Ok(())
    }
    pub fn history(&self, key: HistoryKey) -> Option<HistoryReceipt> {
        self.check_idle().ok()?;
        self.history
            .iter()
            .flatten()
            .find(|h| h.key == key)
            .copied()
    }
    /// Read-only logical owner/plan/submission preflight for a narrowly scoped
    /// native setup update; this does not admit a frame, verify native loans,
    /// consume a submission or authorize a pass. `begin_frame` rechecks it.
    pub fn preflight_submission(
        &self,
        id: PlanId,
        epoch: GraphEpoch,
        submission: u64,
    ) -> Result<(), ExecutionError> {
        self.qualify_submission(id, epoch, submission).map(|_| ())
    }
    fn qualify_submission(
        &self,
        id: PlanId,
        epoch: GraphEpoch,
        submission: u64,
    ) -> Result<usize, ExecutionError> {
        self.check_idle()?;
        if epoch != self.epoch {
            return Err(ExecutionError::ForeignEpoch);
        }
        if self.last_submission.is_some_and(|last| submission <= last) {
            return Err(ExecutionError::NonMonotonicSubmission);
        }
        self.plans
            .iter()
            .position(|p| p.id == id)
            .ok_or(ExecutionError::UnknownPlan(id))
    }
    pub fn begin_frame<'a>(
        &'a mut self,
        id: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        bindings: &'a [FrameBinding],
    ) -> Result<ExecutionFrame<'a>, ExecutionError> {
        let plan_index = self.qualify_submission(id, epoch, submission)?;
        let plan = &self.plans[plan_index];
        if bindings.len() != plan.resources.len() {
            return Err(ExecutionError::BindingCount);
        }
        let mut initialized = [false; MAX_RESOURCES];
        for (i, (planned, binding)) in plan.resources.iter().zip(bindings).enumerate() {
            let r = planned.resource;
            let (declared, content_ok) = match r.storage {
                Storage::Input { backing } => (
                    Some(backing),
                    binding.content == Content::Input { submission },
                ),
                Storage::PreviousHistory { backing } => (
                    Some(backing),
                    matches!(binding.content, Content::PreviousHistory { .. }),
                ),
                Storage::ExternalOutput { backing } => {
                    (Some(backing), binding.content == Content::Uninitialized)
                }
                Storage::Transient | Storage::Retained | Storage::NextHistory => {
                    (None, binding.content == Content::Uninitialized)
                }
            };
            if binding.session != self.ticket
                || binding.id != r.id
                || binding.shape != r.shape
                || binding.epoch != epoch
                || binding.declared_backing != declared
                || !content_ok
            {
                return Err(ExecutionError::BindingMismatch(r.id));
            }
            initialized[i] = matches!(
                r.storage,
                Storage::Input { .. } | Storage::PreviousHistory { .. }
            );
            for (j, other) in bindings[..i].iter().enumerate() {
                let other_slot = plan.resources[j].transient_slot;
                let same_slot =
                    planned.transient_slot.is_some() && planned.transient_slot == other_slot;
                if same_slot && binding.backing != other.backing {
                    return Err(ExecutionError::ScratchIdentity(r.id, other.id));
                }
                if !same_slot && binding.backing == other.backing {
                    return Err(ExecutionError::Aliased(r.id, other.id));
                }
            }
        }
        for (i, history) in plan.history.iter().enumerate() {
            if let Some(previous) = history.previous_index {
                let prior =
                    self.history[i].ok_or(ExecutionError::HistoryUnavailable(history.link.key))?;
                let binding = bindings[previous];
                if prior.session != self.ticket
                    || prior.key != history.link.key
                    || prior.epoch != epoch
                    || prior.shape != history.shape
                    || prior.submission.checked_add(1) != Some(submission)
                    || binding.backing != prior.backing
                    || binding.content
                        != (Content::PreviousHistory {
                            submission: prior.submission,
                        })
                {
                    return Err(ExecutionError::HistoryMismatch(history.link.key));
                }
            }
        }
        // All setup, bindings, whole-resource alias and history checks predate
        // the frame latch. An admission refusal consumes no submission or history.
        self.last_submission = Some(submission);
        self.in_flight = true;
        Ok(ExecutionFrame {
            session: self,
            plan_index,
            bindings,
            submission,
            initialized,
            cursor: 0,
            tainted: false,
            complete: false,
        })
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PortBinding {
    pub role: PortRole,
    pub binding: FrameBinding,
}
pub struct PassBindings<'a> {
    step: &'a PlannedPass,
    bindings: &'a [FrameBinding],
    _render_thread: PhantomData<Rc<()>>,
}
impl PassBindings<'_> {
    pub fn id(&self) -> PassId {
        self.step.id
    }
    pub fn ports(&self) -> impl ExactSizeIterator<Item = PortBinding> + '_ {
        self.step.ports.iter().map(|p| PortBinding {
            role: p.role,
            binding: self.bindings[p.resource_index],
        })
    }
}
pub struct ExecutionFrame<'a> {
    session: &'a mut ExecutionSession,
    plan_index: usize,
    bindings: &'a [FrameBinding],
    submission: u64,
    initialized: [bool; MAX_RESOURCES],
    cursor: usize,
    tainted: bool,
    complete: bool,
}
impl ExecutionFrame<'_> {
    pub fn next_pass(&self) -> Option<PassId> {
        if self.tainted {
            return None;
        }
        self.session.plans[self.plan_index]
            .passes
            .get(self.cursor)
            .map(|p| p.id)
    }
    /// The trusted owned adapter must return Ok only after the actual pass
    /// completed its full declared writes and restored its scoped native state.
    /// This CPU model neither performs the pass nor inspects the pixels. A failed
    /// or unwinding callback cannot be turned into initialization evidence.
    pub fn run_pass<T, E>(
        &mut self,
        pass: PassId,
        work: impl for<'scope> FnOnce(PassBindings<'scope>) -> Result<T, E>,
    ) -> Result<T, RunError<E>> {
        if self.tainted {
            return Err(RunError::Admission(ExecutionError::FrameFailed));
        }
        let plan = &self.session.plans[self.plan_index];
        let step = plan
            .passes
            .get(self.cursor)
            .filter(|p| p.id == pass)
            .ok_or(RunError::Admission(ExecutionError::WrongPass {
                expected: plan.passes.get(self.cursor).map(|p| p.id),
                actual: pass,
            }))?;
        for port in &step.ports {
            match port.role {
                PortRole::Read if !self.initialized[port.resource_index] => {
                    return Err(RunError::Admission(ExecutionError::UninitializedRead(
                        port.id,
                    )));
                }
                PortRole::Write if self.initialized[port.resource_index] => {
                    return Err(RunError::Admission(ExecutionError::AlreadyWritten(port.id)));
                }
                _ => {}
            }
        }
        // Set before invoking user code. If unwinding is caught outside this
        // method but the frame survives, no subsequent pass/finish can succeed.
        self.tainted = true;
        let result = work(PassBindings {
            step,
            bindings: self.bindings,
            _render_thread: PhantomData,
        })
        .map_err(RunError::Work)?;
        for port in step.ports.iter().filter(|p| p.role == PortRole::Write) {
            let index = port.resource_index;
            let backing = self.bindings[index].backing;
            // Exact scratch slot alias is legal only for disjoint inclusive lives.
            // The new write invalidates any earlier logical occupant of that slot.
            for (other, binding) in self.bindings.iter().enumerate() {
                if other != index && binding.backing == backing {
                    self.initialized[other] = false;
                }
            }
            self.initialized[index] = true;
        }
        self.cursor += 1;
        self.tainted = false;
        Ok(result)
    }
    pub fn finish(mut self) -> Result<FrameReceipt, ExecutionError> {
        if self.tainted {
            return Err(ExecutionError::FrameFailed);
        }
        let plan = &self.session.plans[self.plan_index];
        if self.cursor != plan.passes.len() {
            return Err(ExecutionError::Incomplete);
        }
        let mut exports = [None; MAX_RESOURCES];
        for (out, &index) in exports.iter_mut().zip(&plan.exports) {
            if !self.initialized[index] {
                return Err(ExecutionError::UninitializedExport(self.bindings[index].id));
            }
            let origin = match plan.resources[index].resource.storage {
                Storage::Input { .. } => ExportOrigin::OriginalInput,
                Storage::PreviousHistory { .. } => ExportOrigin::PreviousHistory,
                _ => ExportOrigin::DeclaredWrite,
            };
            *out = Some(ExportReceipt {
                binding: self.bindings[index],
                submission: self.submission,
                origin,
            });
        }
        let mut history = [None; MAX_RESOURCES];
        for (out, link) in history.iter_mut().zip(&plan.history) {
            if let Some(index) = link.next_index {
                if !self.initialized[index] {
                    return Err(ExecutionError::UninitializedExport(self.bindings[index].id));
                }
                *out = Some(HistoryReceipt {
                    session: self.session.ticket,
                    key: link.link.key,
                    shape: link.shape,
                    epoch: self.session.epoch,
                    submission: self.submission,
                    backing: self.bindings[index].backing,
                });
            }
        }
        // Bypass and any inactive history slot deliberately clear history. No
        // pending/partially completed pass may replace the prior history receipt.
        self.session.history = history;
        self.session.in_flight = false;
        self.complete = true;
        Ok(FrameReceipt {
            session: self.session.ticket,
            plan: plan.id,
            epoch: self.session.epoch,
            submission: self.submission,
            bypass: matches!(plan.mode, Mode::Bypass { .. }),
            exports,
            export_count: plan.exports.len(),
        })
    }
}
impl Drop for ExecutionFrame<'_> {
    fn drop(&mut self) {
        if !self.complete {
            self.session.in_flight = false;
            self.session.poisoned = true;
            self.session.history.fill(None);
        }
        // If safe mem::forget skips Drop, the separate in_flight latch remains
        // true forever for this session, so no new frame can be admitted.
    }
}
