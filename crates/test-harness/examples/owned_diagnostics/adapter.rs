//! Single-owner, nonblocking per-effect native query adapter. Each configured
//! pass has an independent tiny ring keyed by the actual owner frame index.
//! Calls are sequential: NEVER overlap disjoint intervals with any other ring,
//! including the separate P04.2 aggregate budget profiler.
use crate::recorder::{self as ledger, Error, FrameTicket, Ledger, Pass, RecordStatus};
use gge_ipc::diagnostics::{
    AdapterClass, AdapterInfo, Backend, FeatureLevel, LabReport, QueryUnavailable, SkipReason,
};
use gge_profiler::{
    Submission,
    d3d11::{InitError, TimestampRing},
};
use std::{
    marker::PhantomData,
    num::NonZeroU64,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    rc::Rc,
};
use windows::{
    Win32::Graphics::{
        Direct3D::{D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1},
        Direct3D11::*,
        Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice},
    },
    core::{IUnknown, Interface},
};

fn native(error: windows::core::Error) -> Error {
    Error::Native(error.code().0)
}
fn init_unavailable(error: InitError) -> QueryUnavailable {
    match error {
        InitError::SlotCountOutOfRange => QueryUnavailable::InitSlotCountOutOfRange,
        InitError::NotAnImmediateContext => QueryUnavailable::InitNotImmediateContext,
        InitError::MissingQuery => QueryUnavailable::InitMissingQuery,
        InitError::Native(hresult) if hresult < 0 => {
            QueryUnavailable::InitNativeFailure { hresult }
        }
        InitError::Native(_) => QueryUnavailable::SubmissionUnavailable,
    }
}
fn qualified_adapter(device: &ID3D11Device, backend: Backend) -> Result<AdapterInfo, Error> {
    let feature = match unsafe { device.GetFeatureLevel() } {
        D3D_FEATURE_LEVEL_11_0 => FeatureLevel::L11_0,
        D3D_FEATURE_LEVEL_11_1 => FeatureLevel::L11_1,
        _ => return Err(Error::InvalidSetup),
    };
    let dxgi = device.cast::<IDXGIDevice>().map_err(native)?;
    let adapter = unsafe { dxgi.GetAdapter() }.map_err(native)?;
    let adapter = adapter.cast::<IDXGIAdapter1>().map_err(native)?;
    let desc = unsafe { adapter.GetDesc1() }.map_err(native)?;
    let software = desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
    // Do not store or export description, LUID, subsystem IDs, driver strings,
    // machine identifiers or actual/estimated VRAM. Software has no PCI class.
    let class = match (
        backend,
        u16::try_from(desc.VendorId),
        u16::try_from(desc.DeviceId),
    ) {
        (Backend::Hardware, Ok(vendor_id), Ok(device_id)) if vendor_id != 0 && device_id != 0 => {
            AdapterClass::Pci {
                vendor_id,
                device_id,
            }
        }
        _ => AdapterClass::NotReported,
    };
    Ok(AdapterInfo::new(backend, software, feature, class)?)
}
struct Lane<'ctx> {
    ring: Option<TimestampRing<'ctx>>,
    unavailable: Option<QueryUnavailable>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Submitted {
    pub ticket: FrameTicket,
}

/// Finite setup allocation; queries and ledger slots are never reallocated or
/// reassigned across epochs. Recreate this object for a new owned device/epoch.
pub(super) struct OwnedRecorder<'ctx> {
    ctx: &'ctx ID3D11DeviceContext,
    device: ID3D11Device,
    adapter: AdapterInfo,
    ledger: Ledger,
    lanes: Vec<Lane<'ctx>>,
    next_poll: usize,
    _owner_thread: PhantomData<Rc<()>>,
}

impl<'ctx> OwnedRecorder<'ctx> {
    /// # Safety
    /// Caller is the genuine sole local owner of this immediate device/context
    /// and associated frame epoch. Render callbacks are real, trusted declared
    /// effects/pass recipes; no arbitrary foreign context, no nested/parallel
    /// disjoint query interval (including aggregate profiling). Only this
    /// standalone offscreen owner's explicit native submission is acknowledged.
    /// No state restoration promise for arbitrary caller rendering.
    pub unsafe fn new(
        ctx: &'ctx ID3D11DeviceContext,
        epoch: NonZeroU64,
        backend: Backend,
        passes: &[Pass],
        slots: usize,
        maximum_rows: usize,
    ) -> Result<Self, Error> {
        let ledger = Ledger::new(epoch, passes, slots, maximum_rows)?;
        if unsafe { ctx.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(Error::InvalidSetup);
        }
        let device = unsafe { ctx.GetDevice() }.map_err(native)?;
        let immediate = unsafe { device.GetImmediateContext() }.map_err(native)?;
        if ctx.cast::<IUnknown>().map_err(native)?
            != immediate.cast::<IUnknown>().map_err(native)?
        {
            return Err(Error::InvalidSetup);
        }
        unsafe { device.GetDeviceRemovedReason() }.map_err(native)?;
        let adapter = qualified_adapter(&device, backend)?;
        let mut lanes = Vec::new();
        lanes
            .try_reserve_exact(passes.len())
            .map_err(|_| Error::Allocation)?;
        for _ in passes {
            match unsafe { TimestampRing::new(ctx, slots) } {
                Ok(ring) => lanes.push(Lane {
                    ring: Some(ring),
                    unavailable: None,
                }),
                Err(error) => lanes.push(Lane {
                    ring: None,
                    unavailable: Some(init_unavailable(error)),
                }),
            }
        }
        Ok(Self {
            ctx,
            device,
            adapter,
            ledger,
            lanes,
            next_poll: 0,
            _owner_thread: PhantomData,
        })
    }

    pub fn begin(&mut self, frame_index: u64) -> Result<FrameTicket, Error> {
        self.ledger.begin(frame_index)
    }

    /// The callback runs exactly once for a valid new frame/pass even when all
    /// ring slots/report rows are occupied or native queries are unavailable.
    /// Invalid/foreign/stale/duplicate admission never invokes it. No Flush,
    /// Map, sleep, GetData or allocation in this path.
    pub fn record<T, E>(
        &mut self,
        ticket: FrameTicket,
        pass: Pass,
        render: impl FnOnce(&ID3D11DeviceContext) -> Result<T, E>,
    ) -> Result<(Result<T, E>, RecordStatus), Error> {
        let admission = self.ledger.admit(ticket, pass)?;
        let lane = &mut self.lanes[admission.lane];
        let before = lane.ring.as_ref().map_or(0, TimestampRing::pending_count);
        let sampled = admission.row.is_some() && lane.unavailable.is_none();
        let scoped = catch_unwind(AssertUnwindSafe(|| {
            if admission.row.is_none() {
                (render(self.ctx), RecordStatus::ReportFull)
            } else if let Some(reason) = lane.unavailable {
                (render(self.ctx), RecordStatus::Unavailable(reason))
            } else {
                let (result, status) = lane
                    .ring
                    .as_mut()
                    .expect("available queried lane")
                    .record(ticket.frame(), render);
                (
                    result,
                    match status {
                        Submission::Recorded => RecordStatus::Queued,
                        Submission::SkippedFull => RecordStatus::Skipped(SkipReason::RingFull),
                        Submission::SkippedDuplicateOrOlder => {
                            RecordStatus::Skipped(SkipReason::DuplicateOrOlder)
                        }
                        Submission::Unavailable => {
                            RecordStatus::Unavailable(QueryUnavailable::SubmissionUnavailable)
                        }
                    },
                )
            }
        }));
        match scoped {
            Ok((result, status)) => {
                self.ledger
                    .record(ticket, admission, status, result.is_err())?;
                Ok((result, status))
            }
            Err(payload) => {
                // TimestampRing closes the actual interval on unwind. Determine
                // whether it really reserved a query before recording the row.
                // A skipped/unavailable callback never fabricates a queued query.
                let after = lane.ring.as_ref().map_or(0, TimestampRing::pending_count);
                let status = if admission.row.is_none() {
                    RecordStatus::ReportFull
                } else if sampled && after == before + 1 {
                    RecordStatus::Queued
                } else {
                    RecordStatus::Unavailable(QueryUnavailable::SubmissionUnavailable)
                };
                if self.ledger.record(ticket, admission, status, true).is_err() {
                    self.ledger
                        .fail_lane(admission.lane, QueryUnavailable::SubmissionUnavailable);
                    lane.unavailable = Some(QueryUnavailable::SubmissionUnavailable);
                }
                resume_unwind(payload)
            }
        }
    }

    /// Explicit non-dispatched recipe, no native callback/getter or timing.
    pub fn skip(
        &mut self,
        ticket: FrameTicket,
        pass: Pass,
        reason: SkipReason,
    ) -> Result<RecordStatus, Error> {
        if matches!(reason, SkipReason::RingFull | SkipReason::DuplicateOrOlder) {
            // These are actual ring outcomes, not caller-declared conditions.
            return Err(Error::InvalidSetup);
        }
        let admission = self.ledger.admit(ticket, pass)?;
        let status = if admission.row.is_some() {
            RecordStatus::Skipped(reason)
        } else {
            RecordStatus::ReportFull
        };
        self.ledger.record(ticket, admission, status, false)?;
        Ok(status)
    }

    /// Explicit standalone offscreen owner submission. The actual native Flush
    /// occurs here (not in record/poll), followed by device-removal observation.
    /// Every configured pass must have one exact settled admission (actual
    /// callback or explicit skip) before any native submission/ACK.
    /// No arbitrary callback can fabricate this ACK. This is not Present or GPU
    /// completion; a future real presenter requires its own checked boundary.
    pub fn submit_offscreen(&mut self, ticket: FrameTicket) -> Result<Submitted, Error> {
        if let Err(error) = self.ledger.can_submit(ticket) {
            if matches!(error, Error::FailedFrame | Error::IncompleteFrame) {
                self.ledger.finish(ticket, false)?;
            }
            return Err(error);
        }
        // SAFETY: explicit local offscreen owner submission, never hidden inside
        // timestamp collection. Flush does not certify GPU completion.
        unsafe { self.ctx.Flush() };
        if let Err(error) = unsafe { self.device.GetDeviceRemovedReason() } {
            self.ledger.finish(ticket, false)?;
            return Err(native(error));
        }
        self.ledger.finish(ticket, true)?;
        Ok(Submitted { ticket })
    }

    pub fn abandon(&mut self, ticket: FrameTicket) -> Result<(), Error> {
        self.ledger.finish(ticket, false)
    }

    pub fn pending_count(&self) -> usize {
        self.ledger.total_pending()
    }

    /// One lane's oldest slot, once, at most three native DONOTFLUSH getters.
    /// No spin/wait/flush or unbounded queue. Actual driver failure quarantines
    /// this lane and maps only its exact pending rows to unavailable.
    pub fn poll_once(&mut self) -> Result<(), Error> {
        self.ledger.idle()?;
        let i = self.next_poll;
        self.next_poll = (i + 1) % self.lanes.len();
        let lane = &mut self.lanes[i];
        if lane.unavailable.is_some() || self.ledger.pending_count(i) == 0 {
            return Ok(());
        }
        let poll = lane.ring.as_mut().expect("available lane").poll_oldest();
        match self.ledger.poll(i, poll) {
            Ok(reason) => {
                // Only the already-pending rows were abandoned. Future
                // actual render callbacks report the quarantined query lane as
                // unavailable, not falsely abandoned themselves.
                lane.unavailable = reason.map(|reason| match reason {
                    QueryUnavailable::AbandonedNativeQueryFailure { hresult } => {
                        QueryUnavailable::NativeQueriesUnavailable { hresult }
                    }
                    other => other,
                });
                Ok(())
            }
            Err(error) => {
                self.ledger
                    .fail_lane(i, QueryUnavailable::SubmissionUnavailable);
                lane.unavailable = Some(QueryUnavailable::SubmissionUnavailable);
                Err(error)
            }
        }
    }

    pub fn report(&self) -> Result<LabReport, Error> {
        self.ledger.snapshot(self.adapter, false)
    }

    /// Only the explicit owner teardown deadline may finalize outstanding
    /// intervals as unresolved. Consume all old query objects; never recycle old
    /// pending rows or correlate a new device/session against them.
    pub fn retire_after_timeout(self) -> Result<LabReport, Error> {
        self.ledger.snapshot(self.adapter, true)
    }
}

const _: () = assert!(gge_profiler::d3d11::MAX_SLOTS == ledger::MAX_PENDING);
