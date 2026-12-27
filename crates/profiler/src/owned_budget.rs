//! Provisional aggregate owned D3D11 timing → adaptive policy bridge. One whole
//! scope, not a sum of per-effect timers. No game, physical performance claim,
//! GPU wait, forced flush, render graph mutation or preset/IPC authority.
use crate::{
    Discard, Poll, Submission,
    d3d11::{AdapterError, InitError, MAX_SLOTS, TimestampRing, describe_adapter},
    report::{AdapterEvidence, Backend},
};
use gge_core::adaptive_budget::{
    Adapter, Controller, Error as PolicyError, GpuEvidence, InvalidTiming, MemoryEvidence,
    Observation, ObservedDecision, ProcessVideoMemory, Proposal, Settings, Settled, Settlement,
    StateKey, Unavailable,
};
use std::{
    marker::PhantomData,
    num::NonZeroU64,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::{
        Direct3D11::{D3D11_DEVICE_CONTEXT_IMMEDIATE, ID3D11Device, ID3D11DeviceContext},
        Dxgi::{
            DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_MEMORY_SEGMENT_GROUP, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
            DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter1,
            IDXGIAdapter3, IDXGIDevice,
        },
    },
    core::Interface,
};

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);
/// Conservative engineering freshness bound, not a GPU timing target.
pub const MAX_MEMORY_SAMPLE_AGE: Duration = crate::memory_freshness::MAX_AGE;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Adapter(AdapterError),
    Policy(PolicyError),
    Native(i32),
    InvalidCapacity,
    DeferredContext,
    ForeignState,
    StaleFrame,
    ForeignMemory,
    StaleMemory,
    DisabledScope,
    NewDeviceRequired,
    Exhausted,
}
impl From<PolicyError> for Error {
    fn from(value: PolicyError) -> Self {
        Self::Policy(value)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProcessMemoryRead {
    Reported(ProcessVideoMemory),
    UnavailableNative(i32),
    UnavailableZeroBudget,
}

/// Raw process totals reported by DXGI for one adapter/node/segment only.
/// None of these fields is GGE-owned bytes, physical residency or VRAM peak.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProcessSegmentMemory {
    pub budget_bytes: NonZeroU64,
    pub current_usage_bytes: u64,
    pub available_for_reservation_bytes: u64,
    pub current_reservation_bytes: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SegmentRead {
    Reported(ProcessSegmentMemory),
    UnavailableNative(i32),
    UnavailableZeroBudget,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemoryAdapterKind {
    Hardware,
    Software,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VideoMemoryUnavailable {
    DeviceRemoved(i32),
    AdapterIdentityNative(i32),
    BackendMismatch,
    SoftwareAdapter,
    Adapter3Unavailable(i32),
}
/// Explicit one-shot process memory observation, not a live/periodic metric,
/// timing result, a reservation request, or advice to change allocation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedVideoMemory {
    Hardware {
        // Both independently sampled at node zero. Never sum them or infer
        // physical/dedicated memory from either segment or its absence.
        local: SegmentRead,
        non_local: SegmentRead,
    },
    Unavailable {
        observed_adapter: Option<MemoryAdapterKind>,
        reason: VideoMemoryUnavailable,
    },
}

fn read_segment(adapter: &IDXGIAdapter3, group: DXGI_MEMORY_SEGMENT_GROUP) -> SegmentRead {
    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    // SAFETY: this is the selected actual owned device's IDXGIAdapter3.
    // The query reads process budget/usage/reservation into a live native
    // structure, not other processes, and never changes reservations.
    match unsafe { adapter.QueryVideoMemoryInfo(0, group, &mut info) } {
        Err(e) => SegmentRead::UnavailableNative(e.code().0),
        Ok(()) => match NonZeroU64::new(info.Budget) {
            Some(budget_bytes) => SegmentRead::Reported(ProcessSegmentMemory {
                budget_bytes,
                current_usage_bytes: info.CurrentUsage,
                available_for_reservation_bytes: info.AvailableForReservation,
                current_reservation_bytes: info.CurrentReservation,
            }),
            None => SegmentRead::UnavailableZeroBudget,
        },
    }
}

fn memory_health(
    device: &ID3D11Device,
    observed_adapter: Option<MemoryAdapterKind>,
) -> Option<OwnedVideoMemory> {
    // SAFETY: query this actual live owned device; no context or GPU work.
    unsafe { device.GetDeviceRemovedReason() }
        .err()
        .map(|error| OwnedVideoMemory::Unavailable {
            observed_adapter,
            reason: VideoMemoryUnavailable::DeviceRemoved(error.code().0),
        })
}

fn memory_unavailable(
    device: &ID3D11Device,
    observed_adapter: Option<MemoryAdapterKind>,
    reason: VideoMemoryUnavailable,
) -> OwnedVideoMemory {
    memory_health(device, observed_adapter).unwrap_or(OwnedVideoMemory::Unavailable {
        observed_adapter,
        reason,
    })
}

/// Explicit selected-owner control/reporting-path observation. Only a
/// qualified actual hardware device may yield native segment numbers.
/// QueryVideoMemoryInfo is not a GPU fence, frame timing or allocation
/// accounting API. LOCAL and NON_LOCAL are independent node-zero process
/// observations; on UMA neither identifies dedicated physical VRAM.
///
/// # Safety
/// Caller is the genuine local owner of this actual live D3D11 device and
/// serializes native use on its owner thread. Call outside measured work,
/// not on each frame. Never pass a game, imported or unknown device.
pub unsafe fn sample_owned_video_memory(
    device: &ID3D11Device,
    requested: Backend,
) -> OwnedVideoMemory {
    if let Some(failure) = memory_health(device, None) {
        return failure;
    }
    // Query only the adapter of this exact device; no enumeration, fallback
    // or description/name/LUID/PCI identity is exported here.
    let adapter = match device
        .cast::<IDXGIDevice>()
        .and_then(|d| unsafe { d.GetAdapter() })
        .and_then(|a| a.cast::<IDXGIAdapter1>())
    {
        Ok(adapter) => adapter,
        Err(error) => {
            return memory_unavailable(
                device,
                None,
                VideoMemoryUnavailable::AdapterIdentityNative(error.code().0),
            );
        }
    };
    let desc = match unsafe { adapter.GetDesc1() } {
        Ok(desc) => desc,
        Err(error) => {
            return memory_unavailable(
                device,
                None,
                VideoMemoryUnavailable::AdapterIdentityNative(error.code().0),
            );
        }
    };
    let software = desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
    let observed = Some(if software {
        MemoryAdapterKind::Software
    } else {
        MemoryAdapterKind::Hardware
    });
    if software != (requested == Backend::Warp) {
        return memory_unavailable(device, observed, VideoMemoryUnavailable::BackendMismatch);
    }
    if software {
        return memory_unavailable(device, observed, VideoMemoryUnavailable::SoftwareAdapter);
    }
    let adapter = match adapter.cast::<IDXGIAdapter3>() {
        Ok(adapter) => adapter,
        Err(error) => {
            return memory_unavailable(
                device,
                observed,
                VideoMemoryUnavailable::Adapter3Unavailable(error.code().0),
            );
        }
    };
    if let Some(failure) = memory_health(device, observed) {
        return failure;
    }
    let local = read_segment(&adapter, DXGI_MEMORY_SEGMENT_GROUP_LOCAL);
    if let Some(failure) = memory_health(device, observed) {
        return failure;
    }
    let non_local = read_segment(&adapter, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL);
    if let Some(failure) = memory_health(device, observed) {
        return failure;
    }
    OwnedVideoMemory::Hardware { local, non_local }
}
/// A sample from this adapter's actual selected DXGI adapter, bound to one exact
/// future owner frame and state. Logical bytes are a caller's actual admitted
/// planner observation; no native physical attribution is inferred from them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct MemoryBinding {
    owner: NonZeroU64,
    state: StateKey,
    frame: NonZeroU64,
    attempted: Option<NonZeroU64>,
    policy_frame: Option<NonZeroU64>,
    boundary: u64,
    quarantine: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemoryReceipt {
    binding: MemoryBinding,
    sampled_at: Instant,
    logical: Option<u64>,
    process: ProcessMemoryRead,
}
impl MemoryReceipt {
    pub fn state(self) -> StateKey {
        self.binding.state
    }
    pub fn frame(self) -> NonZeroU64 {
        self.binding.frame
    }
    pub fn logical(self) -> Option<u64> {
        self.logical
    }
    pub fn process(self) -> ProcessMemoryRead {
        self.process
    }
    fn is_fresh(self, binding: MemoryBinding, now: Instant) -> bool {
        crate::memory_freshness::exact(self.binding, binding, self.sampled_at, now)
    }
    fn evidence(self) -> MemoryEvidence {
        MemoryEvidence {
            owned_logical_bytes: self.logical,
            process: match self.process {
                ProcessMemoryRead::Reported(value) => Some(value),
                _ => None,
            },
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnerCompletion {
    Submitted,
    Failed,
    DeviceLost(i32),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Suppression {
    NoSubmission,
    RetiredState,
    GapOrUnqualified,
    AlreadyObserved,
    CorrelationLost,
    Quarantined,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PolicyReceipt {
    Observed(Result<ObservedDecision, PolicyError>),
    Suppressed(Suppression),
}
/// The original callback result is retained. A successful callback and actual
/// device check are distinct from a recorded timing or a physical GPU completion.
#[derive(Debug)]
pub struct ScopeResult<T, E> {
    pub render: Result<T, E>,
    pub completion: OwnerCompletion,
    pub query: Submission,
    pub immediate_policy: Option<PolicyReceipt>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TimedReceipt {
    pub state: StateKey,
    pub frame: NonZeroU64,
    pub raw: Poll,
    pub owner_completion: OwnerCompletion,
    pub memory: MemoryEvidence,
    pub policy: PolicyReceipt,
}
// Deliberately bounded stack-only receipt; boxing would allocate per poll.
#[allow(
    clippy::large_enum_variant,
    reason = "constant-size stack receipt, no per-poll heap allocation"
)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PollResult {
    Empty,
    Pending {
        state: StateKey,
        frame: NonZeroU64,
    },
    Completed(TimedReceipt),
    /// Real native failure and exact count of abandoned unresolved queries; no
    /// timing or fake samples are generated. Never re-use quarantined queries.
    NativeUnavailable {
        hresult: i32,
        abandoned: usize,
    },
    CorrelationLost,
    UnavailableAtSetup(InitError),
    Quarantined,
}
#[derive(Clone, Copy)]
struct Meta {
    state: StateKey,
    frame: NonZeroU64,
    memory: MemoryEvidence,
    completion: OwnerCompletion,
}
/// Private fixed-capacity FIFO stays strictly in native query submission order.
/// No extra memory proportional to missed frames or per-frame allocation.
struct Queue {
    entries: [Option<Meta>; MAX_SLOTS],
    head: usize,
    len: usize,
}
impl Queue {
    fn new() -> Self {
        Self {
            entries: [None; MAX_SLOTS],
            head: 0,
            len: 0,
        }
    }
    fn push(&mut self, meta: Meta) -> bool {
        if self.len >= MAX_SLOTS {
            return false;
        }
        let index = (self.head + self.len) % MAX_SLOTS;
        if self.entries[index].is_some() {
            return false;
        }
        self.entries[index] = Some(meta);
        self.len += 1;
        true
    }
    fn front(&self) -> Option<Meta> {
        if self.len == 0 {
            None
        } else {
            self.entries[self.head]
        }
    }
    fn pop(&mut self) -> Option<Meta> {
        let first = self.front()?;
        self.entries[self.head] = None;
        self.head = (self.head + 1) % MAX_SLOTS;
        self.len -= 1;
        Some(first)
    }
    fn clear(&mut self) {
        *self = Self::new();
    }
}

/// One aggregate ring on one explicitly owned immediate context. The caller
/// must not nest it with another disjoint query interval on that context, e.g.
/// a per-effect recorder. Future shared multi-marker instrumentation is separate.
pub struct OwnedBudget<'a> {
    identity: NonZeroU64,
    ctx: &'a ID3D11DeviceContext,
    device: ID3D11Device,
    adapter: AdapterEvidence,
    memory_adapter: Result<IDXGIAdapter3, i32>,
    ring: Option<TimestampRing<'a>>,
    init_error: Option<InitError>,
    capacity: usize,
    quarantine: bool,
    queue: Queue,
    policy: Controller,
    attempted: Option<NonZeroU64>,
    barrier: Option<NonZeroU64>,
    boundary: u64,
    _thread: PhantomData<Rc<()>>,
}
impl<'a> OwnedBudget<'a> {
    /// # Safety
    /// The caller explicitly owns the actual ordinary same-thread D3D11 device
    /// and immediate context and serializes all native/owner/policy operations.
    /// State device epoch belongs to that real device. Never nest disjoint scopes
    /// or use an external/unknown/game context. A new native device needs a new adapter.
    pub unsafe fn new(
        ctx: &'a ID3D11DeviceContext,
        slots: usize,
        settings: Settings,
        state: StateKey,
        owner_frame: Option<NonZeroU64>,
    ) -> Result<Self, Error> {
        if !(1..=MAX_SLOTS).contains(&slots) {
            return Err(Error::InvalidCapacity);
        }
        if unsafe { ctx.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(Error::DeferredContext);
        }
        let device = unsafe { ctx.GetDevice() }.map_err(|e| Error::Native(e.code().0))?;
        let requested = match state.adapter {
            Adapter::Hardware => Backend::Hardware,
            Adapter::Warp => Backend::Warp,
        };
        let adapter = describe_adapter(&device, requested).map_err(Error::Adapter)?;
        let memory_adapter = device
            .cast::<IDXGIDevice>()
            .and_then(|d| unsafe { d.GetAdapter() })
            .and_then(|a| a.cast::<IDXGIAdapter3>())
            .map_err(|e| e.code().0);
        let policy = Controller::new(settings, state, owner_frame)?;
        let identity = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .ok()
            .and_then(NonZeroU64::new)
            .ok_or(Error::Exhausted)?;
        let (ring, init_error) = match unsafe { TimestampRing::new(ctx, slots) } {
            Ok(r) => (Some(r), None),
            Err(error) => (None, Some(error)),
        };
        Ok(Self {
            identity,
            ctx,
            device,
            adapter,
            memory_adapter,
            ring,
            init_error,
            capacity: slots,
            quarantine: false,
            queue: Queue::new(),
            policy,
            attempted: owner_frame,
            barrier: None,
            boundary: 0,
            _thread: PhantomData,
        })
    }
    pub fn adapter(&self) -> &AdapterEvidence {
        &self.adapter
    }
    pub fn controller(&self) -> &Controller {
        &self.policy
    }
    pub fn query_init_error(&self) -> Option<InitError> {
        self.init_error
    }
    pub fn pending_count(&self) -> usize {
        self.queue.len
    }
    fn validate(&self, state: StateKey, frame: NonZeroU64) -> Result<(), Error> {
        if state != self.policy.active() {
            return Err(Error::ForeignState);
        }
        if self.attempted.is_some_and(|last| frame <= last)
            || self.policy.last_frame().is_some_and(|last| frame <= last)
        {
            return Err(Error::StaleFrame);
        }
        Ok(())
    }
    fn memory_binding(&self, state: StateKey, frame: NonZeroU64) -> MemoryBinding {
        MemoryBinding {
            owner: self.identity,
            state,
            frame,
            attempted: self.attempted,
            policy_frame: self.policy.last_frame(),
            boundary: self.boundary,
            quarantine: self.quarantine,
        }
    }
    /// Explicit owner/control-path memory observation, not an automatic render
    /// hot-path query. DXGI node 0 LOCAL segment process total usage/budget only.
    /// A native refusal/zero budget is typed unavailable (not measured zero).
    pub fn sample_memory(
        &self,
        state: StateKey,
        frame: NonZeroU64,
        owned_logical_bytes: Option<u64>,
    ) -> Result<MemoryReceipt, Error> {
        self.validate(state, frame)?;
        let binding = self.memory_binding(state, frame);
        let sampled_at = Instant::now();
        let process = match &self.memory_adapter {
            Err(hr) => ProcessMemoryRead::UnavailableNative(*hr),
            Ok(adapter) => match read_segment(adapter, DXGI_MEMORY_SEGMENT_GROUP_LOCAL) {
                SegmentRead::Reported(info) => ProcessMemoryRead::Reported(ProcessVideoMemory {
                    usage_bytes: info.current_usage_bytes,
                    budget_bytes: info.budget_bytes,
                }),
                SegmentRead::UnavailableNative(hr) => ProcessMemoryRead::UnavailableNative(hr),
                SegmentRead::UnavailableZeroBudget => ProcessMemoryRead::UnavailableZeroBudget,
            },
        };
        Ok(MemoryReceipt {
            binding,
            sampled_at,
            logical: owned_logical_bytes,
            process,
        })
    }
    fn barrier(&mut self, frame: NonZeroU64) {
        self.barrier = Some(self.barrier.map_or(frame, |old| old.max(frame)));
        self.policy.invalidate_evidence();
    }
    fn attempt(&mut self, frame: NonZeroU64) {
        if self
            .attempted
            .is_some_and(|old| old.get().checked_add(1) != Some(frame.get()))
        {
            // Older asynchronous rows remain diagnostic, but a known missing
            // frame may not let a previous streak produce a new tier decision.
            if let Some(gap) = NonZeroU64::new(frame.get() - 1) {
                self.barrier(gap);
            }
        }
        self.attempted = Some(frame);
    }
    fn observe(&mut self, meta: Meta, gpu: GpuEvidence) -> PolicyReceipt {
        if meta.completion != OwnerCompletion::Submitted {
            return PolicyReceipt::Suppressed(Suppression::NoSubmission);
        }
        if meta.state != self.policy.active() {
            return PolicyReceipt::Suppressed(Suppression::RetiredState);
        }
        if self.barrier.is_some_and(|g| meta.frame < g) {
            return PolicyReceipt::Suppressed(Suppression::GapOrUnqualified);
        }
        if self
            .policy
            .last_frame()
            .is_some_and(|last| meta.frame <= last)
        {
            return PolicyReceipt::Suppressed(Suppression::AlreadyObserved);
        }
        PolicyReceipt::Observed(self.policy.observe(Observation {
            state: meta.state,
            frame: meta.frame,
            gpu,
            memory: meta.memory,
        }))
    }
    fn lose_correlation(&mut self) {
        self.quarantine = true;
        self.queue.clear();
        self.policy.invalidate_evidence();
        if let Some(frame) = self.attempted {
            self.barrier(frame);
        }
    }
    /// An actual owner original/no-GGE submission. No context getter, query,
    /// callback or native mutation; no optional memory pressure can produce a
    /// proposal from this no-dispatch observation.
    /// # Safety
    /// This exact native owner really submitted its unchanged original frame.
    pub unsafe fn skip_frame(
        &mut self,
        state: StateKey,
        frame: NonZeroU64,
    ) -> Result<PolicyReceipt, Error> {
        self.validate(state, frame)?;
        self.attempt(frame);
        self.barrier(frame);
        Ok(self.observe(
            Meta {
                state,
                frame,
                memory: MemoryEvidence::default(),
                completion: OwnerCompletion::Submitted,
            },
            GpuEvidence::Unavailable(Unavailable::NoDispatch),
        ))
    }
    /// Calls the owner exactly once for an admitted frame even when queries are
    /// unavailable or the ring is full. Only complete successful submissions may
    /// become policy observations, never a partial/error/unwound callback.
    /// # Safety
    /// Exact current owner state, frame and ordinary D3D11 resources. The callback
    /// exclusively submits the **complete intended aggregate GGE scope** on this
    /// context, returns Ok only for an actual successful full submission, no
    /// nested profiling, no interleaved other context/owner operations, no CPU
    /// readback/wait. The caller's actual resource observations remain trusted
    /// owner evidence, not proof inferred from this API. OFF uses skip_frame.
    pub unsafe fn record_scope<T, E>(
        &mut self,
        state: StateKey,
        frame: NonZeroU64,
        memory: Option<MemoryReceipt>,
        render: impl FnOnce(&ID3D11DeviceContext) -> Result<T, E>,
    ) -> Result<ScopeResult<T, E>, Error> {
        self.validate(state, frame)?;
        if !self.policy.settings().enabled {
            return Err(Error::DisabledScope);
        }
        if let Some(m) = memory {
            let binding = self.memory_binding(state, frame);
            if m.binding.owner != self.identity
                || m.binding.state != state
                || m.binding.frame != frame
            {
                return Err(Error::ForeignMemory);
            }
            // Validate before attempt watermark, native getter, query or callback.
            if !m.is_fresh(binding, Instant::now()) {
                return Err(Error::StaleMemory);
            }
        }
        self.attempt(frame);
        let memory = memory.map_or_else(MemoryEvidence::default, MemoryReceipt::evidence);
        let before = self.ring.as_ref().map_or(0, TimestampRing::pending_count);
        // Catch solely to preserve exact query/attempt metadata on a native callback
        // unwind, then resume the original panic. Ring guard itself closes queries.
        let result = catch_unwind(AssertUnwindSafe(|| {
            if !self.quarantine
                && let Some(ring) = self.ring.as_mut()
            {
                ring.record(frame.get(), render)
            } else {
                (render(self.ctx), Submission::Unavailable)
            }
        }));
        let after = self.ring.as_ref().map_or(0, TimestampRing::pending_count);
        let (render, query) = match result {
            Ok(pair) => pair,
            Err(payload) => {
                self.barrier(frame);
                if !self.quarantine
                    && after == before + 1
                    && self.queue.len == before
                    && before < self.capacity
                {
                    if !self.queue.push(Meta {
                        state,
                        frame,
                        memory,
                        completion: OwnerCompletion::Failed,
                    }) {
                        self.lose_correlation();
                    }
                } else if after != before || (!self.quarantine && before != self.queue.len) {
                    self.lose_correlation();
                }
                resume_unwind(payload)
            }
        };
        let completion = if render.is_err() {
            OwnerCompletion::Failed
        } else {
            match unsafe { self.device.GetDeviceRemovedReason() } {
                Ok(()) => OwnerCompletion::Submitted,
                Err(e) => OwnerCompletion::DeviceLost(e.code().0),
            }
        };
        let meta = Meta {
            state,
            frame,
            memory,
            completion,
        };
        if completion != OwnerCompletion::Submitted {
            self.barrier(frame);
        }
        let mut immediate_policy = None;
        if !self.quarantine
            && (self.queue.len != before
                || query == Submission::Recorded
                    && (after != before + 1 || before >= self.capacity)
                || query != Submission::Recorded && after != before
                || query == Submission::SkippedDuplicateOrOlder)
        {
            self.lose_correlation();
            immediate_policy = Some(PolicyReceipt::Suppressed(Suppression::CorrelationLost));
        } else if self.quarantine {
            immediate_policy = Some(PolicyReceipt::Suppressed(Suppression::Quarantined));
        } else if query == Submission::Recorded {
            if !self.queue.push(meta) {
                self.lose_correlation();
                immediate_policy = Some(PolicyReceipt::Suppressed(Suppression::CorrelationLost));
            }
        } else if completion == OwnerCompletion::Submitted {
            self.barrier(frame);
            let reason = match query {
                Submission::SkippedFull => Unavailable::RingFull,
                _ => Unavailable::NativeQueryFailure,
            };
            immediate_policy = Some(self.observe(meta, GpuEvidence::Unavailable(reason)));
        } else {
            immediate_policy = Some(PolicyReceipt::Suppressed(Suppression::NoSubmission));
        }
        Ok(ScopeResult {
            render,
            completion,
            query,
            immediate_policy,
        })
    }
    /// Exactly one oldest, nonflushing native poll. Earlier raw samples may be
    /// diagnostic while no longer eligible to inform adaptive policy, due to a
    /// known later gap, failed scope, owner state change or newer observation.
    pub fn poll_once(&mut self) -> PollResult {
        if self.quarantine {
            return PollResult::Quarantined;
        }
        let Some(ring) = self.ring.as_mut() else {
            return self
                .init_error
                .map_or(PollResult::Empty, PollResult::UnavailableAtSetup);
        };
        let before = ring.pending_count();
        if before != self.queue.len {
            self.lose_correlation();
            return PollResult::CorrelationLost;
        }
        let raw = ring.poll_oldest();
        match raw {
            Poll::Empty if before == 0 => PollResult::Empty,
            Poll::Pending { frame } if before > 0 => match self.queue.front() {
                Some(m) if m.frame.get() == frame => PollResult::Pending {
                    state: m.state,
                    frame: m.frame,
                },
                _ => {
                    self.lose_correlation();
                    PollResult::CorrelationLost
                }
            },
            Poll::Unavailable { hresult, abandoned } if abandoned == before => {
                self.lose_correlation();
                PollResult::NativeUnavailable { hresult, abandoned }
            }
            Poll::Ready(_) | Poll::Discarded { .. } => {
                let raw_frame = match raw {
                    Poll::Ready(sample) => sample.frame,
                    Poll::Discarded { frame, .. } => frame,
                    _ => unreachable!(),
                };
                let Some(meta) = self.queue.pop() else {
                    self.lose_correlation();
                    return PollResult::CorrelationLost;
                };
                if meta.frame.get() != raw_frame || ring.pending_count() != self.queue.len {
                    self.lose_correlation();
                    return PollResult::CorrelationLost;
                }
                let gpu = match raw {
                    Poll::Ready(s) => GpuEvidence::Interval {
                        start_tick: s.start_tick,
                        end_tick: s.end_tick,
                        frequency_hz: s.frequency_hz,
                    },
                    Poll::Discarded { reason, .. } => match reason {
                        Discard::ClockDisjoint => {
                            GpuEvidence::Unavailable(Unavailable::ClockDisjoint)
                        }
                        Discard::ZeroFrequency => {
                            GpuEvidence::Invalid(InvalidTiming::ZeroFrequency)
                        }
                        Discard::ReversedTicks => {
                            GpuEvidence::Invalid(InvalidTiming::ReversedTicks)
                        }
                        Discard::PassFailed => GpuEvidence::Unavailable(Unavailable::PassFailed),
                        Discard::PassUnwound => GpuEvidence::Unavailable(Unavailable::PassUnwound),
                    },
                    _ => unreachable!(),
                };
                let policy = self.observe(meta, gpu);
                PollResult::Completed(TimedReceipt {
                    state: meta.state,
                    frame: meta.frame,
                    raw,
                    owner_completion: meta.completion,
                    memory: meta.memory,
                    policy,
                })
            }
            _ => {
                self.lose_correlation();
                PollResult::CorrelationLost
            }
        }
    }
    /// # Safety
    /// Exact actual native owner settlement. It does not execute/apply a quality
    /// change; the owner has already done so or confirmed refusal/uncertainty.
    pub unsafe fn settle(&mut self, p: Proposal, result: Settlement) -> Result<Settled, Error> {
        // The pure policy watermark may lag real *attempted* owner frames while
        // queries remain in flight. A claimed past applied boundary cannot
        // retag an already attempted old-plan frame as new quality.
        if self.policy.pending() != Some(p) {
            return Err(Error::Policy(PolicyError::StaleProposal));
        }
        let boundary = self.boundary.checked_add(1).ok_or(Error::Exhausted)?;
        let too_old = match result {
            Settlement::Applied { frame, .. } => self.attempted.is_some_and(|last| frame <= last),
            Settlement::RefusedUnchanged { frame, .. } => {
                self.attempted.is_some_and(|last| frame < last)
            }
            Settlement::Uncertain => false,
        };
        if too_old {
            self.policy.settle(p, Settlement::Uncertain)?;
            self.boundary = boundary;
            return Err(Error::Policy(PolicyError::InvalidSettlement));
        }
        let settled = self.policy.settle(p, result);
        self.boundary = boundary;
        Ok(settled?)
    }
    /// # Safety
    /// Exact actual owner reconfiguration/reconciliation; same actual device.
    /// A new device uses a new adapter. Unresolved old queries may be drained
    /// only as diagnostics for their original state, not retagged.
    pub unsafe fn rebind(
        &mut self,
        settings: Settings,
        state: StateKey,
        frame: Option<NonZeroU64>,
    ) -> Result<(), Error> {
        if state.device_epoch != self.policy.active().device_epoch {
            return Err(Error::NewDeviceRequired);
        }
        if frame.is_none_or(|current| self.attempted.is_some_and(|last| current <= last)) {
            return Err(Error::Policy(PolicyError::RebindNotFresh));
        }
        let boundary = self.boundary.checked_add(1).ok_or(Error::Exhausted)?;
        self.policy.rebind(settings, state, frame)?;
        self.boundary = boundary;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gge_core::adaptive_budget::Tier;
    #[test]
    fn memory_receipt_exact_watermarks_boundary_and_monotonic_age() {
        let n = NonZeroU64::new;
        let state = StateKey {
            device_epoch: n(1).unwrap(),
            graph_generation: n(2).unwrap(),
            config_revision: 0,
            quality_revision: 0,
            adapter: Adapter::Warp,
            active_tier: Tier::Quality,
        };
        let binding = MemoryBinding {
            owner: n(3).unwrap(),
            state,
            frame: n(1000).unwrap(),
            attempted: n(1),
            policy_frame: None,
            boundary: 7,
            quarantine: false,
        };
        let now = Instant::now();
        let memory = MemoryReceipt {
            binding,
            sampled_at: now,
            logical: Some(128),
            process: ProcessMemoryRead::UnavailableZeroBudget,
        };
        assert!(memory.is_fresh(binding, now));
        assert!(memory.is_fresh(binding, now.checked_add(MAX_MEMORY_SAMPLE_AGE).unwrap()));
        assert!(
            !memory.is_fresh(
                binding,
                now.checked_add(MAX_MEMORY_SAMPLE_AGE + Duration::from_nanos(1))
                    .unwrap()
            )
        );
        for changed in [
            MemoryBinding {
                attempted: n(999),
                ..binding
            },
            MemoryBinding {
                policy_frame: n(1),
                ..binding
            },
            MemoryBinding {
                boundary: 8,
                ..binding
            },
            MemoryBinding {
                quarantine: true,
                ..binding
            },
        ] {
            assert!(!memory.is_fresh(changed, now));
        }
    }
}
