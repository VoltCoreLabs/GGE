//! One native disjoint bracket per explicitly owned aggregate frame and ordered
//! timestamp marker pairs. Existing TimestampRing is untouched. No nested
//! disjoint, per-frame allocations, GetData wait loop, Map or Flush.
use super::{
    FrameOwner, FrameReceipt, FrameStatus, MAX_FRAME_SLOTS, MAX_PASSES, Markers, PassKey, Plan,
    PlanError, Schedule, classify,
};
use std::{
    marker::PhantomData,
    num::NonZeroU64,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);
use windows::{Win32::Graphics::Direct3D11::*, core::Interface};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InitError {
    SlotCount,
    DeferredContext,
    Native(i32),
    MissingQuery,
    Allocation,
    Exhausted,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Admission {
    Recorded,
    NoDispatch,
    Full,
    DuplicateOrOlder,
    Unavailable,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScopeError {
    WrongOrder,
    AlreadyFailed,
}
#[derive(Debug)]
pub struct RecordResult<T, E> {
    pub render: Result<T, E>,
    pub admission: Admission,
    pub status: FrameStatus,
}
// Deliberate fixed stack receipt; boxing would allocate per native frame/poll.
#[allow(
    clippy::large_enum_variant,
    reason = "bounded stack-only calibrated frame receipt"
)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FramePoll {
    Empty,
    Pending {
        frame: NonZeroU64,
    },
    Completed(FrameReceipt),
    Unavailable {
        hresult: i32,
        abandoned: usize,
    },
    CorrelationLost {
        abandoned: usize,
    },
    /// Terminal native failure was returned once; do not duplicate abandoned rows.
    Quarantined,
}
trait Payload: Default {
    const KIND: D3D11_QUERY;
}
impl Payload for u64 {
    const KIND: D3D11_QUERY = D3D11_QUERY_TIMESTAMP;
}
impl Payload for D3D11_QUERY_DATA_TIMESTAMP_DISJOINT {
    const KIND: D3D11_QUERY = D3D11_QUERY_TIMESTAMP_DISJOINT;
}
struct Query<T> {
    object: ID3D11Asynchronous,
    _payload: PhantomData<T>,
}
enum Read<T> {
    Ready(T),
    Pending,
    Failed(i32),
}
impl<T: Payload> Query<T> {
    fn new(device: &ID3D11Device) -> Result<Self, InitError> {
        let mut query = None;
        // SAFETY: private typed query descriptor, no flags, live writable output.
        unsafe {
            device.CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: T::KIND,
                    MiscFlags: 0,
                },
                Some(&mut query),
            )
        }
        .map_err(|e| InitError::Native(e.code().0))?;
        let object = query
            .ok_or(InitError::MissingQuery)?
            .cast::<ID3D11Asynchronous>()
            .map_err(|e| InitError::Native(e.code().0))?;
        Ok(Self {
            object,
            _payload: PhantomData,
        })
    }
    fn poll(&self, ctx: &ID3D11DeviceContext) -> Read<T> {
        let mut data = T::default();
        // SAFETY: private Payload ties exact native query kind to writable output
        // type/size on the actual same immediate context. Preserve raw HRESULT;
        // S_FALSE cannot be mistaken for successful zeroed payload.
        let hr = unsafe {
            (ctx.vtable().GetData)(
                ctx.as_raw(),
                self.object.as_raw(),
                std::ptr::from_mut(&mut data).cast(),
                size_of::<T>() as u32,
                D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
            )
        }
        .0;
        match hr {
            0 => Read::Ready(data),
            1 => Read::Pending,
            other => Read::Failed(other),
        }
    }
}
struct Pair {
    start: Query<u64>,
    end: Query<u64>,
}
impl Pair {
    fn new(d: &ID3D11Device) -> Result<Self, InitError> {
        Ok(Self {
            start: Query::new(d)?,
            end: Query::new(d)?,
        })
    }
}
struct Slot {
    clock: Query<D3D11_QUERY_DATA_TIMESTAMP_DISJOINT>,
    aggregate: Pair,
    lanes: Box<[Pair]>,
    frame: NonZeroU64,
    schedule: Option<Schedule>,
    status: FrameStatus,
}
impl Slot {
    fn new(device: &ID3D11Device, lanes: usize) -> Result<Self, InitError> {
        let mut pairs = Vec::new();
        pairs
            .try_reserve_exact(lanes)
            .map_err(|_| InitError::Allocation)?;
        for _ in 0..lanes {
            pairs.push(Pair::new(device)?)
        }
        Ok(Self {
            clock: Query::new(device)?,
            aggregate: Pair::new(device)?,
            lanes: pairs.into_boxed_slice(),
            frame: NonZeroU64::MIN,
            schedule: None,
            status: FrameStatus::Incomplete,
        })
    }
}
struct EndTimestamp<'a> {
    ctx: &'a ID3D11DeviceContext,
    end: &'a ID3D11Asynchronous,
}
impl Drop for EndTimestamp<'_> {
    fn drop(&mut self) {
        unsafe { self.ctx.End(self.end) }
    }
}
struct EndFrame<'a> {
    ctx: &'a ID3D11DeviceContext,
    end: &'a ID3D11Asynchronous,
    clock: &'a ID3D11Asynchronous,
}
impl Drop for EndFrame<'_> {
    fn drop(&mut self) {
        unsafe {
            self.ctx.End(self.end);
            self.ctx.End(self.clock);
        }
    }
}
/// A private finite ordered pass scope. It cannot issue or nest a disjoint query.
/// Each active pass must be supplied exactly once in declared order. An error,
/// missing pass, wrong order or caught unwinding cannot produce a complete frame.
pub struct FrameScope<'a> {
    ctx: &'a ID3D11DeviceContext,
    schedule: Schedule,
    lanes: Option<&'a [Pair]>,
    status: &'a mut FrameStatus,
    cursor: usize,
    failed: bool,
}
impl FrameScope<'_> {
    /// A valid admitted pass callback executes exactly once, including if native
    /// timing for the whole frame is unavailable/full. Wrong/duplicate/extra
    /// passes refuse before callback instead of silently shifting marker identity.
    /// Original callback error value is retained. The whole outer scope still
    /// needs completion of every scheduled active lane.
    pub fn pass<T, E>(
        &mut self,
        key: PassKey,
        render: impl FnOnce(&ID3D11DeviceContext) -> Result<T, E>,
    ) -> Result<Result<T, E>, ScopeError> {
        if self.failed {
            return Err(ScopeError::AlreadyFailed);
        }
        let Some(index) = self
            .schedule
            .next_active(self.cursor)
            .filter(|&i| self.schedule.plan.keys[i] == Some(key))
        else {
            self.failed = true;
            *self.status = FrameStatus::WrongOrder;
            return Err(ScopeError::WrongOrder);
        };
        self.failed = true;
        *self.status = FrameStatus::PassUnwound;
        let end = self.lanes.map(|lanes| {
            let pair = &lanes[index];
            // SAFETY: this exact preallocated same-device timestamp is unused
            // in this slot; End-only native timestamp within one disjoint bracket.
            unsafe { self.ctx.End(&pair.start.object) };
            EndTimestamp {
                ctx: self.ctx,
                end: &pair.end.object,
            }
        });
        let result = render(self.ctx);
        drop(end);
        if result.is_ok() {
            self.failed = false;
            self.cursor = index + 1;
            *self.status = FrameStatus::CallbackUnwound;
        } else {
            *self.status = FrameStatus::PassFailed;
        }
        Ok(result)
    }
}
fn run<T, E>(
    ctx: &ID3D11DeviceContext,
    schedule: Schedule,
    lanes: Option<&[Pair]>,
    status: &mut FrameStatus,
    render: impl FnOnce(&mut FrameScope<'_>) -> Result<T, E>,
) -> Result<T, E> {
    *status = FrameStatus::CallbackUnwound;
    let mut scope = FrameScope {
        ctx,
        schedule,
        lanes,
        status,
        cursor: 0,
        failed: false,
    };
    let result = render(&mut scope);
    if !scope.failed {
        *scope.status = if result.is_err() {
            FrameStatus::CallbackFailed
        } else if scope.schedule.next_active(scope.cursor).is_some() {
            FrameStatus::Incomplete
        } else if scope.schedule.active_count() == 0 {
            FrameStatus::NoDispatch
        } else {
            FrameStatus::Complete
        };
    }
    result
}
fn check_device(device: &ID3D11Device, status: &mut FrameStatus) {
    if *status == FrameStatus::Complete
        && let Err(e) = unsafe { device.GetDeviceRemovedReason() }
    {
        *status = FrameStatus::DeviceLost(e.code().0);
    }
}
/// Fixed setup allocation and one oldest bounded nonblocking poll. The ring is
/// render-thread affine; no query slot is reused while unresolved. The caller's
/// frame/pass labels are an explicit trusted owner contract, not inferred from
/// D3D11 command buffers. Aggregate and per-pass endpoints share one clock;
/// native intervals are not proof of actual game/physical performance.
pub struct FrameRing<'a> {
    owner: FrameOwner,
    ctx: &'a ID3D11DeviceContext,
    device: ID3D11Device,
    plan: Plan,
    slots: Box<[Slot]>,
    head: usize,
    used: usize,
    last_frame: Option<NonZeroU64>,
    quarantined: bool,
    _thread: PhantomData<Rc<()>>,
}
impl<'a> FrameRing<'a> {
    /// # Safety
    /// Explicit same-thread owned immediate context/device, all calls serialized.
    /// No other overlapping disjoint query interval on this context and no
    /// nested profiling inside passes. Ordinary native lifetime/alias rules apply.
    pub unsafe fn new(
        ctx: &'a ID3D11DeviceContext,
        plan: Plan,
        slots: usize,
    ) -> Result<Self, InitError> {
        if !(1..=MAX_FRAME_SLOTS).contains(&slots) {
            return Err(InitError::SlotCount);
        }
        if unsafe { ctx.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(InitError::DeferredContext);
        }
        let device = unsafe { ctx.GetDevice() }.map_err(|e| InitError::Native(e.code().0))?;
        let mut allocated = Vec::new();
        allocated
            .try_reserve_exact(slots)
            .map_err(|_| InitError::Allocation)?;
        for _ in 0..slots {
            allocated.push(Slot::new(&device, plan.len())?)
        }
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .ok()
            .and_then(NonZeroU64::new)
            .map(FrameOwner)
            .ok_or(InitError::Exhausted)?;
        Ok(Self {
            owner,
            ctx,
            device,
            plan,
            slots: allocated.into_boxed_slice(),
            head: 0,
            used: 0,
            last_frame: None,
            quarantined: false,
            _thread: PhantomData,
        })
    }
    pub fn owner(&self) -> FrameOwner {
        self.owner
    }
    pub fn pending_count(&self) -> usize {
        self.used
    }
    pub fn plan(&self) -> Plan {
        self.plan
    }
    /// Foreign plan/schedule refuses before rendering. For any well-qualified
    /// schedule, callback runs once even with ring full/unavailable, duplicate or
    /// older timing frame (profiling is not frame-render authority), or no active
    /// dispatch. Only Recorded submits aggregate/marker queries. A no-active
    /// schedule submits no query or native getter; owner original is outside.
    /// # Safety
    /// The callback exclusively submits the actual complete intended owned
    /// aggregate native work; each pass callback identifies the exact trusted
    /// lane and contains all its intended commands, returns Ok only for complete
    /// submission. No unrelated context alias calls, nested disjoint, native
    /// state or owner mutation interleaving, waits or staging readbacks here.
    pub unsafe fn record<T, E>(
        &mut self,
        frame: NonZeroU64,
        schedule: Schedule,
        render: impl FnOnce(&mut FrameScope<'_>) -> Result<T, E>,
    ) -> Result<RecordResult<T, E>, PlanError> {
        if schedule.plan() != self.plan {
            return Err(PlanError::ForeignSchedule);
        }
        let admission = if self.last_frame.is_some_and(|last| frame <= last) {
            Admission::DuplicateOrOlder
        } else {
            self.last_frame = Some(frame);
            if schedule.active_count() == 0 {
                Admission::NoDispatch
            } else if self.quarantined {
                Admission::Unavailable
            } else if self.used == self.slots.len() {
                Admission::Full
            } else {
                Admission::Recorded
            }
        };
        if admission != Admission::Recorded {
            let mut status = FrameStatus::Incomplete;
            let render = run(self.ctx, schedule, None, &mut status, render);
            check_device(&self.device, &mut status);
            return Ok(RecordResult {
                render,
                admission,
                status,
            });
        }
        let index = (self.head + self.used) % self.slots.len();
        self.used += 1;
        let slot = &mut self.slots[index];
        slot.frame = frame;
        slot.schedule = Some(schedule);
        slot.status = FrameStatus::CallbackUnwound;
        // SAFETY: exact same-device private unused queries in a serial owned
        // context; one clock and one pair per scope, no disjoint nesting.
        unsafe {
            self.ctx.Begin(&slot.clock.object);
            self.ctx.End(&slot.aggregate.start.object);
        }
        let end = EndFrame {
            ctx: self.ctx,
            end: &slot.aggregate.end.object,
            clock: &slot.clock.object,
        };
        let render = run(
            self.ctx,
            schedule,
            Some(&slot.lanes),
            &mut slot.status,
            render,
        );
        drop(end);
        // End the GPU scope before the separate actual device-health observation.
        check_device(&self.device, &mut slot.status);
        Ok(RecordResult {
            render,
            admission,
            status: slot.status,
        })
    }
    /// Exactly one oldest nonblocking poll: at most 1 clock + 2 aggregate + 2
    /// timestamps per active lane (35 calls max). S_FALSE stays Pending; no
    /// native Flush, sleep, wait, allocation or readback. Native failure
    /// quarantines the entire ring, reports unresolved count, never recycles.
    pub fn poll_oldest(&mut self) -> FramePoll {
        if self.quarantined {
            return FramePoll::Quarantined;
        }
        if self.used == 0 {
            return FramePoll::Empty;
        }
        let slot = &self.slots[self.head];
        let frame = slot.frame;
        let Some(schedule) = slot.schedule else {
            let failed = FramePoll::CorrelationLost {
                abandoned: self.used,
            };
            self.quarantined = true;
            self.used = 0;
            return failed;
        };
        macro_rules! read {
            ($q:expr) => {
                match $q.poll(self.ctx) {
                    Read::Ready(data) => data,
                    Read::Pending => return FramePoll::Pending { frame },
                    Read::Failed(hresult) => {
                        let failed = FramePoll::Unavailable {
                            hresult,
                            abandoned: self.used,
                        };
                        self.quarantined = true;
                        self.used = 0;
                        return failed;
                    }
                }
            };
        }
        let clock = read!(slot.clock);
        let mut markers = Markers {
            clock_hz: clock.Frequency,
            disjoint: clock.Disjoint.as_bool(),
            aggregate: [0; 2],
            lanes: [None; MAX_PASSES],
        };
        // Unqualified scopes have no observed numeric endpoints; only read
        // actual timestamps after complete status and valid common calibration.
        if slot.status == FrameStatus::Complete && !markers.disjoint && markers.clock_hz != 0 {
            markers.aggregate = [read!(slot.aggregate.start), read!(slot.aggregate.end)];
            for i in 0..schedule.plan.len() {
                if schedule.lanes[i] == Some(super::Lane::Active) {
                    let pair = &slot.lanes[i];
                    markers.lanes[i] = Some([read!(pair.start), read!(pair.end)]);
                }
            }
        }
        let receipt = classify(self.owner, frame, schedule, slot.status, markers);
        self.slots[self.head].schedule = None;
        self.head = (self.head + 1) % self.slots.len();
        self.used -= 1;
        FramePoll::Completed(receipt)
    }
}
