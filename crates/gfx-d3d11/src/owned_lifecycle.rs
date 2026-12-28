//! Provisional P02.2 lifecycle for an explicitly owned D3D11 renderer.
//! No host discovery, game attachment, external resource import or physical TDR.
//! One finite generation lease avoids storing a self-referential GraphExecutor
//! borrowing an owned device/context/arena. All frame work stays on the owner thread.
use crate::{
    device_session::{
        DeviceEpoch, DeviceQualification, DeviceQualificationError, DeviceSession, Driver, Fault,
        NativeOutcome, Phase, StartError, StateError,
    },
    graph_executor::{
        GraphError, GraphExecutor, NativeBinding, NativeFrameReceipt, PassRecipe, Source,
    },
    resources::{
        ArenaError, CheckedRetireError, Configured, NativeView, OwnedResources, ResourceDesc,
        ResourceSet, Stats, TextureFormat, TextureRole, Ticket,
    },
};
use gge_core::{
    execution_plan::{CheckedExecutionPlan, GraphEpoch, Mode, PlanId},
    frame_graph::{Format, MAX_RESOURCES, ResourceId, Shape, Storage},
};
use std::{
    cell::Cell,
    num::NonZeroU64,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::atomic::{AtomicU64, Ordering},
};
use windows::{Win32::Graphics::Direct3D11::*, core::HRESULT};

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    width: u32,
    height: u32,
    format: TextureFormat,
}
impl Layout {
    /// A zero/minimized surface uses explicit suspend_layout, not a 0x0 allocation.
    /// This finite owned bridge only qualifies ordinary color input formats.
    pub fn new(width: u32, height: u32, format: TextureFormat) -> Option<Self> {
        (width != 0
            && height != 0
            && width <= D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION
            && height <= D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION
            && matches!(
                format,
                TextureFormat::Rgba8Unorm | TextureFormat::Rgba16Float | TextureFormat::Rgba32Float
            ))
        .then_some(Self {
            width,
            height,
            format,
        })
    }
    pub fn extent(self) -> [u32; 2] {
        [self.width, self.height]
    }
    pub fn format(self) -> TextureFormat {
        self.format
    }
    fn original(self) -> ResourceDesc {
        ResourceDesc::Texture {
            width: self.width,
            height: self.height,
            format: self.format,
            role: TextureRole::Color,
        }
    }
    fn matches(self, shape: Shape) -> bool {
        shape.width == self.width
            && shape.height == self.height
            && shape.samples == 1
            && matches!(
                (self.format, shape.format),
                (TextureFormat::Rgba8Unorm, Format::Rgba8Unorm)
                    | (TextureFormat::Rgba16Float, Format::Rgba16Float)
                    | (TextureFormat::Rgba32Float, Format::Rgba32Float)
            )
    }
}

/// Exact current device+layout-state revision, including no-layout/suspended
/// generations. A late old resize/suspend notification cannot retarget a newer
/// layout, even when both were at different empty/no-layout states.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StateTicket {
    owner: u64,
    device: DeviceEpoch,
    revision: u64,
}
impl StateTicket {
    pub fn device_generation(self) -> u64 {
        self.device.generation()
    }
    pub fn revision(self) -> u64 {
        self.revision
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Generation {
    state: StateTicket,
    layout: Layout,
    set: ResourceSet,
    epoch: GraphEpoch,
}
impl Generation {
    pub fn state(self) -> StateTicket {
        self.state
    }
    pub fn layout(self) -> Layout {
        self.layout
    }
    pub fn epoch(self) -> GraphEpoch {
        self.epoch
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LifecycleError {
    OwnerExhausted,
    RevisionExhausted,
    StaleState,
    StaleGeneration,
    State(StateError),
    NativeCreation(i32),
    MissingInterfaces,
    DeviceQualification(DeviceQualificationError),
    Arena(ArenaError),
    CheckedRetirement(CheckedRetireError),
    Graph(GraphError),
    InvalidPlans,
    InvalidBindings,
    OriginalAlias,
    OriginalUnavailable,
    MissingProducedFrame,
    OlderProducerFrame,
    WorkUnwound,
    DeviceFault(Fault),
    Native(i32),
}
impl From<StateError> for LifecycleError {
    fn from(value: StateError) -> Self {
        Self::State(value)
    }
}
impl From<ArenaError> for LifecycleError {
    fn from(value: ArenaError) -> Self {
        Self::Arena(value)
    }
}
impl From<GraphError> for LifecycleError {
    fn from(value: GraphError) -> Self {
        Self::Graph(value)
    }
}

/// Independent per-owner-lease latch. An ordinary Result error is not an
/// unwind; only reaching the normal callback boundary disarms this guard.
/// A panic caught by a caller INSIDE the generation cannot restore authority.
struct UnwindGuard<'a> {
    poison: &'a Cell<bool>,
    armed: bool,
}
impl Drop for UnwindGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.poison.set(true);
        }
    }
}
fn require_unpoisoned(poison: &Cell<bool>) -> Result<(), LifecycleError> {
    if poison.get() {
        Err(LifecycleError::WorkUnwound)
    } else {
        Ok(())
    }
}
fn guarded<T>(
    poison: &Cell<bool>,
    work: impl FnOnce() -> Result<T, LifecycleError>,
) -> Result<T, LifecycleError> {
    require_unpoisoned(poison)?;
    let mut guard = UnwindGuard {
        poison,
        armed: true,
    };
    let result = work();
    guard.armed = false;
    // An inner guarded operation may have panicked and been caught within this
    // outer callback. Normal outer return never clears that independent latch.
    require_unpoisoned(poison)?;
    result
}

/// At lease exit, the old layout and all arena-owned allocations/views have
/// retired. The device remains available for an explicit new layout unless
/// actual health observation retired it. Value cannot borrow the old lease.
#[derive(Debug)]
pub struct GenerationEnd<T> {
    pub value: T,
    pub next_state: Option<StateTicket>,
    pub retired_arena: Stats,
    pub fault: Option<Fault>,
}

/// Owns the exact private device session and its per-layout resource arena.
/// Explicit setup/transition only; never loads or scans a foreign host.
pub struct OwnedLifecycle {
    owner: u64,
    session: DeviceSession<OwnedResources>,
    current: Option<StateTicket>,
    configured: Option<Generation>,
}
impl OwnedLifecycle {
    pub fn new() -> Result<Self, LifecycleError> {
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map_err(|_| LifecycleError::OwnerExhausted)?;
        Ok(Self {
            owner,
            session: DeviceSession::new()?,
            current: None,
            configured: None,
        })
    }

    pub fn phase(&self) -> Phase {
        self.session.phase()
    }
    pub fn last_fault(&self) -> Option<Fault> {
        self.session.last_fault()
    }
    pub fn state(&self) -> Option<StateTicket> {
        (self.phase() == Phase::Active)
            .then_some(self.current)
            .flatten()
    }
    pub fn generation(&self) -> Option<Generation> {
        self.state().and(self.configured)
    }

    /// Build a new actual same-thread private device and empty resource arena.
    /// No implicit retry, hardware/WARP fallback, or reuse after retirement.
    pub fn start(
        &mut self,
        driver: Driver,
        budget: NonZeroU64,
    ) -> Result<StateTicket, LifecycleError> {
        let device = self
            .session
            .start_with(driver, |device, _context| {
                // SAFETY: DeviceSession just created this explicit exclusive private device.
                unsafe { OwnedResources::new(device, budget) }
            })
            .map_err(|error| match error {
                StartError::State(e) => LifecycleError::State(e),
                StartError::Native(hr) => LifecycleError::NativeCreation(hr.0),
                StartError::MissingInterfaces => LifecycleError::MissingInterfaces,
                StartError::Qualification(reason) => LifecycleError::DeviceQualification(reason),
                StartError::Initialize(e) => LifecycleError::Arena(e),
            })?;
        let state = StateTicket {
            owner: self.owner,
            device,
            revision: 1,
        };
        self.current = Some(state);
        self.configured = None;
        Ok(state)
    }

    fn exact(&self, ticket: StateTicket) -> Result<(), LifecycleError> {
        if self.state() != Some(ticket) {
            return Err(LifecycleError::StaleState);
        }
        Ok(())
    }
    fn clear(&mut self) {
        self.current = None;
        self.configured = None;
    }
    fn advance(&mut self, ticket: StateTicket) -> Result<StateTicket, LifecycleError> {
        self.exact(ticket)?;
        let Some(revision) = ticket.revision.checked_add(1) else {
            // No ABA at exhaustion: explicitly retire permanently.
            self.shutdown();
            return Err(LifecycleError::RevisionExhausted);
        };
        let next = StateTicket { revision, ..ticket };
        self.current = Some(next);
        self.configured = None;
        Ok(next)
    }

    /// Actual startup qualification of the device in the exact current
    /// state, including no-layout states. A stale layout ticket cannot
    /// retrieve another generation's observation; this does not query health.
    pub fn device_qualification(
        &self,
        expected: StateTicket,
    ) -> Result<DeviceQualification, LifecycleError> {
        self.exact(expected)?;
        Ok(self.session.qualification(expected.device)?)
    }

    /// Explicit actual native health observation, not a synthetic loss code.
    pub fn check_health(&mut self, state: StateTicket) -> Result<NativeOutcome, LifecycleError> {
        self.exact(state)?;
        let outcome = self.session.check_health(state.device)?;
        if matches!(outcome, NativeOutcome::Retired(_)) {
            self.clear();
        }
        Ok(outcome)
    }
    fn healthy(&mut self, state: StateTicket) -> Result<(), LifecycleError> {
        match self.check_health(state)? {
            NativeOutcome::Forward(_) => Ok(()),
            NativeOutcome::Retired(fault) => Err(LifecycleError::DeviceFault(fault)),
        }
    }

    /// Every explicit accepted layout attempt first retires the prior arena and
    /// advances the exact state revision, including same extent and failed
    /// allocation. On refusal, state() returns the new no-layout revision for a
    /// deliberate retry; the prior generation never becomes current again.
    ///
    /// Index zero is always a separate owned original color texture/SRV/RTV.
    /// Caller supplies other effect resource descriptors; no imported COM refs.
    pub fn configure(
        &mut self,
        expected: StateTicket,
        layout: Layout,
        effects: &[ResourceDesc],
    ) -> Result<Generation, LifecycleError> {
        self.healthy(expected)?;
        let state = self.advance(expected)?;
        let result = self.session.with_current(state.device, |arena, _, _| {
            arena.suspend();
            if effects.len() >= MAX_RESOURCES {
                return Err(ArenaError::Capacity);
            }
            let mut descriptors = [layout.original(); MAX_RESOURCES];
            descriptors[1..effects.len() + 1].copy_from_slice(effects);
            match arena.configure(&descriptors[..effects.len() + 1])? {
                Configured::Allocated(set) => Ok(set),
                _ => Err(ArenaError::NativeMismatch),
            }
        })?;
        // Real removal during allocation must retire the actual device session,
        // not only the arena. Never publish a stale/partially allocated set.
        self.healthy(state)?;
        let set = result?;
        let epoch = GraphEpoch {
            device_owner: self.owner,
            device_generation: state.device.generation(),
            resource_generation: set.generation(),
        };
        let generation = Generation {
            state,
            layout,
            set,
            epoch,
        };
        self.configured = Some(generation);
        Ok(generation)
    }

    pub fn suspend_layout(&mut self, expected: StateTicket) -> Result<StateTicket, LifecycleError> {
        let next = self.advance(expected)?;
        self.session
            .with_current(next.device, |arena, _, _| arena.suspend())?;
        self.healthy(next)?;
        Ok(next)
    }
    pub fn suspend_device(&mut self, expected: StateTicket) -> Result<(), LifecycleError> {
        self.exact(expected)?;
        self.session.suspend(expected.device)?;
        self.clear();
        Ok(())
    }
    /// Exact HRESULT from the cooperating local owner. This is a conservative
    /// retirement signal, not proof of actual TDR: DeviceSession separately
    /// asks the native device and records a distinct optional removal reason.
    pub fn observe_dxgi(
        &mut self,
        expected: StateTicket,
        operation: HRESULT,
    ) -> Result<NativeOutcome, LifecycleError> {
        self.exact(expected)?;
        let outcome = self.session.observe_dxgi(expected.device, operation)?;
        if matches!(outcome, NativeOutcome::Retired(_)) {
            self.clear();
        }
        Ok(outcome)
    }
    pub fn shutdown(&mut self) {
        self.session.shutdown();
        self.clear();
    }

    /// One setup/owner loop per native resource generation. The callback may
    /// create a graph and issue many frames; it cannot return references to
    /// arena resources/executor/context. Independent COM clones are the explicit
    /// native caller's separate lifetime responsibility, not current tickets.
    /// The actual arena is retired on callback return, even on an ordinary
    /// error value, forgotten graph lease or unwinding callback.
    pub fn with_generation<T>(
        &mut self,
        generation: Generation,
        work: impl for<'lease> FnOnce(GenerationLease<'lease>) -> T,
    ) -> Result<GenerationEnd<T>, LifecycleError> {
        self.with_generation_impl(generation, false, work)
    }

    /// An owner handoff that additionally verifies the exact old arena is
    /// actually unbound on its canonical immediate context before publishing
    /// a successful next-layout state. Same serialized owner contract as
    /// `with_generation`; the callback must finish all native use first.
    ///
    /// A binding/unqualified-state refusal on a healthy device ends this
    /// private device session and discards the callback value. No next state
    /// is published; only an explicit fresh device start can recover.
    /// Actual device removal remains distinct, as does callback unwinding.
    /// No implicit unbind, ClearState, Flush, wait or claim that all external
    /// COM references or GPU work have ceased.
    pub fn with_generation_checked<T>(
        &mut self,
        generation: Generation,
        work: impl for<'lease> FnOnce(GenerationLease<'lease>) -> T,
    ) -> Result<GenerationEnd<T>, LifecycleError> {
        self.with_generation_impl(generation, true, work)
    }

    fn with_generation_impl<T>(
        &mut self,
        generation: Generation,
        checked_retire: bool,
        work: impl for<'lease> FnOnce(GenerationLease<'lease>) -> T,
    ) -> Result<GenerationEnd<T>, LifecycleError> {
        if self.generation() != Some(generation) {
            return Err(LifecycleError::StaleGeneration);
        }
        self.healthy(generation.state)?;
        let next = self.advance(generation.state)?;
        let poison = Cell::new(false);
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            self.session
                .with_current(next.device, |arena, device, context| {
                    work(GenerationLease {
                        generation,
                        arena,
                        device,
                        context,
                        poison: &poison,
                    })
                })
        }));
        let value = match outcome {
            Ok(value) => value?,
            Err(panic) => {
                // DeviceSession retired its native generation before rethrow.
                self.clear();
                resume_unwind(panic);
            }
        };
        let retired_arena = if checked_retire && !poison.get() {
            let retired = self.session.with_current(
                next.device,
                |arena, _, context| -> Result<Stats, CheckedRetireError> {
                    // SAFETY: the exact serialized native owner callback has ended.
                    // This is its actual device/context and old generation's set;
                    // no graph or arena borrow survives. Only native getters occur.
                    unsafe { arena.retire_layout_unbound(generation.set, context) }?;
                    Ok(arena.stats())
                },
            )?;
            match retired {
                Ok(stats) => stats,
                Err(error) => {
                    // In particular, a native DeviceRemoved from the arena
                    // must not be relabelled as a work fault or guessed from a
                    // binding refusal. Ask the actual retained session device.
                    match self.check_health(next)? {
                        NativeOutcome::Retired(fault) => {
                            return Err(LifecycleError::DeviceFault(fault));
                        }
                        NativeOutcome::Forward(_) => {
                            // Even an inconsistent removal receipt with a
                            // healthy actual session is a typed refusal, not
                            // grounds for reusing this generation/device.
                            let suspended = self.session.suspend(next.device);
                            self.clear();
                            suspended?;
                            return Err(LifecycleError::CheckedRetirement(error));
                        }
                    }
                }
            }
        } else {
            // Preserve the existing unconditional retirement path, including
            // the prior behavior for a caught actual inner unwind.
            self.session.with_current(next.device, |arena, _, _| {
                arena.suspend();
                arena.stats()
            })?
        };
        let fault = if poison.get() {
            // The caller caught an actual inner unwind, so DeviceSession's
            // outer with_current did not see a panic. Retire the real native
            // owner anyway; do not mislabel it a physical device removal.
            self.session.retire_work_unwound(next.device)?;
            self.clear();
            Some(Fault::WorkUnwound)
        } else {
            match self.check_health(next)? {
                NativeOutcome::Forward(_) => None,
                NativeOutcome::Retired(fault) if checked_retire => {
                    return Err(LifecycleError::DeviceFault(fault));
                }
                NativeOutcome::Retired(fault) => Some(fault),
            }
        };
        Ok(GenerationEnd {
            value,
            next_state: self.state(),
            retired_arena,
            fault,
        })
    }
}

/// Non-owning unique setup lease. Consumed on graph registration; the graph
/// borrows the actual current arena/device/context and local shader recipes.
pub struct GenerationLease<'lease> {
    generation: Generation,
    arena: &'lease OwnedResources,
    device: &'lease ID3D11Device,
    context: &'lease ID3D11DeviceContext,
    poison: &'lease Cell<bool>,
}
impl<'lease> GenerationLease<'lease> {
    pub fn generation(&self) -> Generation {
        self.generation
    }
    pub fn device(&self) -> &ID3D11Device {
        self.device
    }

    /// # Safety
    /// Same trusted serialized owned graph recipe contract as GraphExecutor.
    /// All native ports except the exact original input must be generation
    /// arena-backed; no foreign/external producer/resource loans or arbitrary
    /// shader binding assumption is accepted by this lifecycle.
    pub unsafe fn with_graph<'graph, T>(
        self,
        plans: Vec<CheckedExecutionPlan>,
        recipes: &[PassRecipe<'graph>],
        off: PlanId,
        work: impl for<'scope> FnOnce(&'scope mut GraphGeneration<'graph>) -> T,
    ) -> Result<T, LifecycleError>
    where
        'lease: 'graph,
    {
        let poison = self.poison;
        guarded(poison, || {
            let bypass = plans
                .iter()
                .find(|p| p.id() == off)
                .ok_or(LifecycleError::InvalidPlans)?;
            let Mode::Bypass { original } = bypass.mode() else {
                return Err(LifecycleError::InvalidPlans);
            };
            if bypass.resources().len() != 1
                || !self
                    .generation
                    .layout
                    .matches(bypass.resources()[0].resource.shape)
            {
                return Err(LifecycleError::InvalidPlans);
            }
            let original_decl = bypass.resources()[0].resource;
            if original_decl.id != original {
                return Err(LifecycleError::InvalidPlans);
            }
            let Storage::Input { backing } = original_decl.storage else {
                return Err(LifecycleError::InvalidPlans);
            };
            for plan in &plans {
                if plan.id() != off && plan.mode() != Mode::Execute {
                    return Err(LifecycleError::InvalidPlans);
                }
                if !plan.resources().iter().any(|r| r.resource == original_decl) {
                    return Err(LifecycleError::InvalidPlans);
                }
                for resource in plan.resources() {
                    let r = resource.resource;
                    if r.id == original {
                        if r != original_decl {
                            return Err(LifecycleError::InvalidPlans);
                        }
                    } else if !matches!(
                        r.storage,
                        Storage::Transient
                            | Storage::Retained
                            | Storage::PreviousHistory { .. }
                            | Storage::NextHistory
                    ) {
                        return Err(LifecycleError::InvalidPlans);
                    }
                }
            }
            let original_ticket = self.arena.ticket(self.generation.set, 0)?;
            let NativeView::Texture {
                texture,
                srv,
                rtv: Some(rtv),
                ..
            } = self.arena.view(original_ticket)?.native
            else {
                return Err(LifecycleError::OriginalUnavailable);
            };
            let executor = unsafe {
                GraphExecutor::attach_mixed(self.context, self.generation.epoch, plans, recipes)
            }?;
            // The graph itself stays here, not in caller-owned storage. Forgetting
            // a borrowed graph reference cannot suppress executor/COM destruction.
            let mut graph = GraphGeneration {
                executor,
                generation: self.generation,
                arena: self.arena,
                device: self.device,
                context: self.context,
                original,
                original_backing: backing,
                original_ticket,
                original_texture: texture,
                original_srv: srv,
                original_rtv: rtv,
                off,
                last_producer: None,
                produced: None,
                poison,
            };
            Ok(work(&mut graph))
        })
    }
}

/// Caller can select only an exact logical nonoriginal arena port and its
/// generation checked ticket. Raw external/native input views never accepted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ArenaBinding {
    pub id: ResourceId,
    pub ticket: Ticket,
}
pub enum RenderChoice<'a> {
    Off,
    On {
        plan: PlanId,
        bindings: &'a [ArenaBinding],
    },
}

pub struct GraphGeneration<'graph> {
    executor: GraphExecutor<'graph>,
    generation: Generation,
    arena: &'graph OwnedResources,
    device: &'graph ID3D11Device,
    context: &'graph ID3D11DeviceContext,
    original: ResourceId,
    original_backing: u64,
    original_ticket: Ticket,
    original_texture: &'graph ID3D11Texture2D,
    original_srv: &'graph ID3D11ShaderResourceView,
    original_rtv: &'graph ID3D11RenderTargetView,
    off: PlanId,
    last_producer: Option<u64>,
    produced: Option<u64>,
    poison: &'graph Cell<bool>,
}
impl GraphGeneration<'_> {
    pub fn epoch(&self) -> GraphEpoch {
        self.generation.epoch
    }
    pub fn device(&self) -> &ID3D11Device {
        self.device
    }
    /// Owner is serialized; use only outside the graph's active native guard.
    pub fn context(&self) -> &ID3D11DeviceContext {
        self.context
    }
    pub fn original_texture(&self) -> &ID3D11Texture2D {
        self.original_texture
    }
    pub fn stats(&self) -> Stats {
        self.arena.stats()
    }
    /// Index into the configured nonoriginal descriptor slice.
    pub fn effect_ticket(&self, effect_index: usize) -> Result<Ticket, LifecycleError> {
        require_unpoisoned(self.poison)?;
        let index = effect_index.checked_add(1).ok_or(ArenaError::Slot)?;
        Ok(self.arena.ticket(self.generation.set, index)?)
    }
    pub fn issued_draws(&self) -> u64 {
        self.executor.issued_draws()
    }
    pub fn issued_dispatches(&self) -> u64 {
        self.executor.issued_dispatches()
    }

    fn health(&self) -> Result<(), LifecycleError> {
        unsafe { self.device.GetDeviceRemovedReason() }
            .map_err(|error| LifecycleError::Native(error.code().0))
    }

    /// # Safety
    /// Trusted owner produces the entire current original target, serially, with
    /// the documented frame semantics and leaves it unbound. The actual native
    /// view is the generation-owned original, never a caller-provided stale COM
    /// alias. A successful callback and device health stamp this exact input;
    /// neither implies GPU completion/Present. A failed/unwound or superseded
    /// producer does not authorize an old or partially written original.
    pub unsafe fn produce_original<T, E>(
        &mut self,
        submission: u64,
        produce: impl FnOnce(&ID3D11DeviceContext, &ID3D11RenderTargetView) -> Result<T, E>,
    ) -> Result<Result<T, E>, LifecycleError> {
        let poison = self.poison;
        guarded(poison, || {
            if self.last_producer.is_some_and(|last| submission <= last) {
                return Err(LifecycleError::OlderProducerFrame);
            }
            self.last_producer = Some(submission);
            self.produced = None;
            self.health()?;
            let result = produce(self.context, self.original_rtv);
            if result.is_ok() {
                self.health()?;
                self.produced = Some(submission);
            }
            Ok(result)
        })
    }

    /// Choice OFF has an actual one-input bypass plan and no effect bindings,
    /// dispatch, draw or optional native allocation. ON requires the exact
    /// selected current arena tickets, with the original inserted by this
    /// adapter. The receipt is borrowed only through the synchronous consumer.
    /// Invalid or failed admission consumes the produced frame; no stale retry.
    ///
    /// # Safety
    /// Same serialized private context and trusted complete native recipes as
    /// GraphExecutor. The consumer may perform explicitly owned subsequent
    /// operations after the short pass guard, not claim completion from receipt
    /// or retain independent COM aliases as current-generation authority.
    pub unsafe fn run_frame<T>(
        &mut self,
        submission: u64,
        choice: RenderChoice<'_>,
        consume: impl for<'frame> FnOnce(NativeFrameReceipt<'frame>) -> T,
    ) -> Result<T, LifecycleError> {
        let poison = self.poison;
        guarded(poison, || {
            if self.produced != Some(submission) {
                return Err(LifecycleError::MissingProducedFrame);
            }
            self.produced = None;
            self.health()?;
            let original = NativeBinding {
                id: self.original,
                declared_backing: Some(self.original_backing),
                source: Source::Input {
                    texture: self.original_texture,
                    srv: self.original_srv,
                    producer_epoch: self.generation.epoch,
                    producer_submission: submission,
                },
            };
            let (plan_id, supplied) = match choice {
                RenderChoice::Off => (self.off, &[][..]),
                RenderChoice::On { plan, bindings } if plan != self.off => (plan, bindings),
                _ => return Err(LifecycleError::InvalidPlans),
            };
            let plan = self
                .executor
                .plan(plan_id)
                .ok_or(LifecycleError::InvalidPlans)?;
            if plan.resources().len().checked_sub(1) != Some(supplied.len()) {
                return Err(LifecycleError::InvalidBindings);
            }
            let mut native = [original; MAX_RESOURCES];
            let mut next = supplied.iter();
            for (index, planned) in plan.resources().iter().enumerate() {
                let resource = planned.resource;
                if resource.id == self.original {
                    continue;
                }
                let binding = next.next().ok_or(LifecycleError::InvalidBindings)?;
                if resource.id != binding.id {
                    return Err(LifecycleError::InvalidBindings);
                }
                if binding.ticket == self.original_ticket {
                    return Err(LifecycleError::OriginalAlias);
                }
                // Exact owner/generation/slot before any native pass.
                self.arena.view(binding.ticket)?;
                let declared_backing = match resource.storage {
                    Storage::PreviousHistory { backing } => Some(backing),
                    Storage::Transient | Storage::Retained | Storage::NextHistory => None,
                    _ => return Err(LifecycleError::InvalidBindings),
                };
                native[index] = NativeBinding {
                    id: binding.id,
                    declared_backing,
                    source: Source::Arena {
                        ticket: binding.ticket,
                    },
                };
            }
            if next.next().is_some() {
                return Err(LifecycleError::InvalidBindings);
            }
            let count = plan.resources().len();
            let receipt = unsafe {
                self.executor.execute_frame(
                    plan_id,
                    self.generation.epoch,
                    submission,
                    Some(self.arena),
                    &native[..count],
                )
            }?;
            Ok(consume(receipt))
        })
    }
}
