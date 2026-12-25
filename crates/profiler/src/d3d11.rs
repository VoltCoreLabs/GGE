//! Three persistent queries per slot: one DISJOINT interval and two end-only timestamps.
//! No polls in a loop, flush, map, wait, allocation or worker thread in the hot path.
use crate::report::{AdapterEvidence, AdapterMetadata, Backend, FeatureLevel, ReportError};
use crate::{Discard, Poll, Submission, classify};
use std::{marker::PhantomData, rc::Rc};
use windows::{
    Win32::Graphics::{
        Direct3D::{D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1},
        Direct3D11::*,
        Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice},
    },
    core::Interface,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdapterError {
    Native(i32),
    InvalidName,
    UnsupportedLevel,
    Evidence(ReportError),
}

/// Observe the adapter actually used by this owned D3D11 device. No adapter
/// enumeration, driver fallback, or assumption based only on the requested mode.
/// This is a setup/reporting operation, never a render hot-path action.
pub fn describe_adapter(
    device: &ID3D11Device,
    requested: Backend,
) -> Result<AdapterEvidence, AdapterError> {
    let dxgi: IDXGIDevice = device
        .cast()
        .map_err(|e| AdapterError::Native(e.code().0))?;
    // SAFETY: this live COM device is the caller's resource; the APIs only read
    // its actual adapter and feature level. No native state is mutated.
    let adapter: IDXGIAdapter1 = unsafe { dxgi.GetAdapter() }
        .and_then(|a| a.cast())
        .map_err(|e| AdapterError::Native(e.code().0))?;
    let desc = unsafe { adapter.GetDesc1() }.map_err(|e| AdapterError::Native(e.code().0))?;
    let feature_level = match unsafe { device.GetFeatureLevel() } {
        D3D_FEATURE_LEVEL_11_0 => FeatureLevel::L11_0,
        D3D_FEATURE_LEVEL_11_1 => FeatureLevel::L11_1,
        _ => return Err(AdapterError::UnsupportedLevel),
    };
    let len = desc
        .Description
        .iter()
        .position(|&u| u == 0)
        .unwrap_or(desc.Description.len());
    let name =
        String::from_utf16(&desc.Description[..len]).map_err(|_| AdapterError::InvalidName)?;
    AdapterEvidence::checked(
        requested,
        AdapterMetadata {
            name,
            vendor_id: desc.VendorId,
            device_id: desc.DeviceId,
            subsys_id: desc.SubSysId,
            revision: desc.Revision,
            software: desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
            feature_level,
        },
    )
    .map_err(AdapterError::Evidence)
}

pub const MAX_SLOTS: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InitError {
    SlotCountOutOfRange,
    NotAnImmediateContext,
    Native(i32),
    MissingQuery,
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
    Failure(i32),
}

fn decode<T>(hr: i32, data: T) -> Read<T> {
    match hr {
        0 => Read::Ready(data), // S_OK
        1 => Read::Pending,     // S_FALSE, not a usable zero-initialized result
        other => Read::Failure(other),
    }
}

impl<T: Payload> Query<T> {
    fn new(device: &ID3D11Device) -> Result<Self, InitError> {
        let mut query = None;
        // SAFETY: valid descriptor with no flags and an owned writable COM output.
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
        let mut value = T::default();
        // SAFETY: the two private Payload impls tie query creation to the documented
        // output size/type. Both COM objects belong to the same live device; the buffer
        // lives throughout this call. windows-rs's projected GetData converts HRESULT
        // with .ok(), collapsing S_FALSE into S_OK. Preserve HRESULT from the typed
        // COM vtable instead. Never consume the buffer except on exactly S_OK.
        let hr = unsafe {
            (ctx.vtable().GetData)(
                ctx.as_raw(),
                self.object.as_raw(),
                std::ptr::from_mut(&mut value).cast(),
                size_of::<T>() as u32,
                D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
            )
        };
        decode(hr.0, value)
    }
}

struct Slot {
    clock: Query<D3D11_QUERY_DATA_TIMESTAMP_DISJOINT>,
    first: Query<u64>,
    last: Query<u64>,
    frame: u64,
    discard: Option<Discard>,
}

struct EndInterval<'a> {
    ctx: &'a ID3D11DeviceContext,
    clock: &'a ID3D11Asynchronous,
    last: &'a ID3D11Asynchronous,
}

impl Drop for EndInterval<'_> {
    fn drop(&mut self) {
        // SAFETY: interval was begun on this context and no other measurement overlaps
        // this callback. Timestamp queries are end-only. Close even on Rust unwinding.
        unsafe {
            self.ctx.End(self.last);
            self.ctx.End(self.clock);
        }
    }
}

/// One interval at most per strictly increasing host frame id; drive this from a
/// single owner on its render thread. A frame need not be sampled to be rendered.
pub struct TimestampRing<'a> {
    ctx: &'a ID3D11DeviceContext,
    slots: Box<[Slot]>,
    head: usize,
    used: usize,
    last_frame: Option<u64>,
    failed: Option<(i32, usize)>,
    _render_thread: PhantomData<Rc<()>>,
}

impl<'a> TimestampRing<'a> {
    /// Preallocate all resources. If queries are unavailable, omit profiling and
    /// render normally; creation or device recreation is not a render hot-path action.
    ///
    /// # Safety
    /// The caller controls this context legally and serializes every use of its
    /// immediate context on this thread. Do not run overlapping disjoint query
    /// intervals on it from another profiler or inside the measured callback.
    pub unsafe fn new(ctx: &'a ID3D11DeviceContext, count: usize) -> Result<Self, InitError> {
        if !(1..=MAX_SLOTS).contains(&count) {
            return Err(InitError::SlotCountOutOfRange);
        }
        if unsafe { ctx.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(InitError::NotAnImmediateContext);
        }
        let device = unsafe { ctx.GetDevice() }.map_err(|e| InitError::Native(e.code().0))?;
        let slots = (0..count)
            .map(|_| {
                Ok(Slot {
                    clock: Query::new(&device)?,
                    first: Query::new(&device)?,
                    last: Query::new(&device)?,
                    frame: 0,
                    discard: None,
                })
            })
            .collect::<Result<Vec<_>, InitError>>()?
            .into_boxed_slice();
        Ok(Self {
            ctx,
            slots,
            head: 0,
            used: 0,
            last_frame: None,
            failed: None,
            _render_thread: PhantomData,
        })
    }

    pub fn pending_count(&self) -> usize {
        self.used
    }

    /// The rendering callback always runs exactly once, including when a ring is full,
    /// unavailable, or a duplicate/older id is submitted. Its original result is preserved.
    pub fn record<T, E>(
        &mut self,
        frame: u64,
        render: impl FnOnce(&ID3D11DeviceContext) -> Result<T, E>,
    ) -> (Result<T, E>, Submission) {
        if self.failed.is_some() {
            return (render(self.ctx), Submission::Unavailable);
        }
        if self.last_frame.is_some_and(|last| frame <= last) {
            return (render(self.ctx), Submission::SkippedDuplicateOrOlder);
        }
        self.last_frame = Some(frame);
        if self.used == self.slots.len() {
            return (render(self.ctx), Submission::SkippedFull);
        }
        let slot_index = (self.head + self.used) % self.slots.len();
        self.used += 1;
        let slot = &mut self.slots[slot_index];
        slot.frame = frame;
        slot.discard = Some(Discard::PassUnwound);
        // SAFETY: device and queries all came from this context, never reused while in flight.
        unsafe {
            self.ctx.Begin(&slot.clock.object);
            self.ctx.End(&slot.first.object);
        }
        let guard = EndInterval {
            ctx: self.ctx,
            clock: &slot.clock.object,
            last: &slot.last.object,
        };
        let result = render(self.ctx);
        drop(guard);
        slot.discard = result.is_err().then_some(Discard::PassFailed);
        (result, Submission::Recorded)
    }

    /// Examine only the oldest interval, once (at most three DONOTFLUSH GetData calls).
    /// A real presenter submits work normally. If it stops submitting or the GPU is busy,
    /// Pending can persist indefinitely, and new measurements skip rather than wait.
    pub fn poll_oldest(&mut self) -> Poll {
        if let Some((hresult, abandoned)) = self.failed {
            return Poll::Unavailable { hresult, abandoned };
        }
        if self.used == 0 {
            return Poll::Empty;
        }
        let slot = &self.slots[self.head];
        let frame = slot.frame;
        macro_rules! read {
            ($q:expr) => {
                match $q.poll(self.ctx) {
                    Read::Ready(x) => x,
                    Read::Pending => return Poll::Pending { frame },
                    Read::Failure(hresult) => {
                        let abandoned = self.used;
                        self.failed = Some((hresult, abandoned));
                        self.used = 0;
                        return Poll::Unavailable { hresult, abandoned };
                    }
                }
            };
        }
        let clock = read!(slot.clock);
        // A completed disjoint query is the last command in this slot's interval.
        // On failed/invalid frames no time values are invented from unready endpoints.
        let result = if let Some(reason) = slot.discard {
            Poll::Discarded { frame, reason }
        } else if clock.Disjoint.as_bool() || clock.Frequency == 0 {
            classify(frame, clock.Frequency, clock.Disjoint.as_bool(), 0, 0)
        } else {
            let first = read!(slot.first);
            let last = read!(slot.last);
            classify(frame, clock.Frequency, false, first, last)
        };
        self.head = (self.head + 1) % self.slots.len();
        self.used -= 1;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn positive_hresult_pending_not_fake_zero_success() {
        assert!(matches!(decode(1, 0_u64), Read::Pending));
        assert!(matches!(decode(0, 0_u64), Read::Ready(0)));
        assert!(matches!(decode(-2, 99_u64), Read::Failure(-2)));
        assert!(matches!(decode(42, 99_u64), Read::Failure(42)));
    }
}
