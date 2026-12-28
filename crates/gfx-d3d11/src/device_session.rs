//! Device-generation fence for a stand that creates and explicitly owns its D3D11 renderer.
//! This is not a game device observer. Nothing scans processes or attempts to reset a GPU.
use std::{
    marker::PhantomData,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{
                D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_11_1,
            },
            Direct3D11::*,
            Dxgi::{
                DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED,
                DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_DRIVER_INTERNAL_ERROR, IDXGIAdapter,
                IDXGIAdapter1, IDXGIDevice,
            },
        },
    },
    core::{HRESULT, IUnknown, Interface},
};

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Driver {
    Hardware,
    Warp,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Uninitialized,
    Active,
    Suspended,
    Faulted,
    Shutdown,
}

/// A process-local fence for *one* owner and one successful native initialization.
/// Not a SurfaceTicket, frame ID, access token, or indication that pixels are initialized.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeviceEpoch {
    owner: u64,
    generation: u64,
}
impl DeviceEpoch {
    pub fn generation(self) -> u64 {
        self.generation
    }
}

/// Qualified startup native feature level, not a game capability.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceFeatureLevel {
    L11_0,
    L11_1,
}

/// Immutable startup observation for this exact private native device
/// generation. No COM pointer, adapter LUID, name or persistent identity
/// is carried. It is not a later device health observation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeviceQualification {
    epoch: DeviceEpoch,
    driver: Driver,
    feature_level: DeviceFeatureLevel,
    software_adapter: bool,
}
impl DeviceQualification {
    pub fn epoch(self) -> DeviceEpoch {
        self.epoch
    }
    pub fn driver(self) -> Driver {
        self.driver
    }
    pub fn feature_level(self) -> DeviceFeatureLevel {
        self.feature_level
    }
    pub fn software_adapter(self) -> bool {
        self.software_adapter
    }
}

/// Actual startup qualification failure. Structural mismatches carry no
/// invented HRESULT; native HRESULTs come from the exact observed getter
/// or GetDeviceRemovedReason on the newly created device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceQualificationError {
    NativeGetter(HRESULT),
    DeviceRemoved(HRESULT),
    UnsupportedFeatureLevel,
    NotImmediateContext,
    ForeignContextDevice,
    NonCanonicalImmediate,
    DriverMismatch,
}

fn getter<T>(value: windows::core::Result<T>) -> Result<T, DeviceQualificationError> {
    value.map_err(|e| DeviceQualificationError::NativeGetter(e.code()))
}
fn identity<T: Interface>(value: &T) -> Result<IUnknown, DeviceQualificationError> {
    getter(value.cast())
}
fn startup_health(device: &ID3D11Device) -> Result<(), DeviceQualificationError> {
    // SAFETY: this is the newly created private device on its owner thread.
    unsafe { device.GetDeviceRemovedReason() }
        .map_err(|e| DeviceQualificationError::DeviceRemoved(e.code()))
}

fn qualify_startup(
    device: &ID3D11Device,
    immediate: &ID3D11DeviceContext,
    epoch: DeviceEpoch,
    driver: Driver,
) -> Result<DeviceQualification, DeviceQualificationError> {
    startup_health(device)?;
    let observed = (|| {
        // SAFETY: both native interfaces are this owner's newly created
        // private pair. Property/identity getters only, no binding/mutation.
        let feature_level = match unsafe { device.GetFeatureLevel() } {
            D3D_FEATURE_LEVEL_11_0 => DeviceFeatureLevel::L11_0,
            D3D_FEATURE_LEVEL_11_1 => DeviceFeatureLevel::L11_1,
            _ => return Err(DeviceQualificationError::UnsupportedFeatureLevel),
        };
        if unsafe { immediate.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(DeviceQualificationError::NotImmediateContext);
        }
        let context_device = getter(unsafe { immediate.GetDevice() })?;
        if identity(&context_device)? != identity(device)? {
            return Err(DeviceQualificationError::ForeignContextDevice);
        }
        let canonical_immediate = getter(unsafe { device.GetImmediateContext() })?;
        if identity(&canonical_immediate)? != identity(immediate)? {
            return Err(DeviceQualificationError::NonCanonicalImmediate);
        }
        // Exactly the actual device's adapter, not an enumerated or
        // caller-described adapter, and no inferred hardware fallback.
        let dxgi: IDXGIDevice = getter(device.cast())?;
        let adapter = getter(unsafe { dxgi.GetAdapter() })?;
        let adapter: IDXGIAdapter1 = getter(adapter.cast())?;
        let desc = getter(unsafe { adapter.GetDesc1() })?;
        let software_adapter = desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
        if software_adapter != (driver == Driver::Warp) {
            return Err(DeviceQualificationError::DriverMismatch);
        }
        Ok(DeviceQualification {
            epoch,
            driver,
            feature_level,
            software_adapter,
        })
    })();
    // Check actual native loss even when a structural/native getter failed.
    // The short qualification COM references have already been released.
    startup_health(device)?;
    observed
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StateError {
    IdExhausted,
    GenerationExhausted,
    AlreadyActive,
    ShutDown,
    ForeignOwner,
    NotCurrent,
}

#[derive(Debug, Eq, PartialEq)]
pub enum StartError<E> {
    State(StateError),
    Native(HRESULT),
    MissingInterfaces,
    Qualification(DeviceQualificationError),
    Initialize(E),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    /// Initialization did not complete (including an unwinding initialization callback).
    Initialization,
    NativeCreation(HRESULT),
    /// Startup pair/adapter qualification failed on a device which has
    /// not reported removal. No fake native failure code is invented.
    Qualification(DeviceQualificationError),
    WorkUnwound,
    /// Host returned a device-family error; reason is None if the device itself still reports S_OK.
    HostReported {
        operation: HRESULT,
        device_reason: Option<HRESULT>,
    },
    /// GetDeviceRemovedReason itself returned failure when explicitly polled.
    DeviceReported(HRESULT),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeOutcome {
    /// Forward non-device errors or ordinary positive DXGI statuses without retiring the epoch.
    Forward(HRESULT),
    Retired(Fault),
}

struct Live<R> {
    // Drop the renderer data before our immediate context, then the device.
    renderer: R,
    immediate: ID3D11DeviceContext,
    device: ID3D11Device,
    qualification: DeviceQualification,
}

/// Thread-affine owner of a newly created device, its immediate context and one
/// renderer resource set. A stopped/faulted generation can never be reacquired by
/// a stale callback, even when a new native device happens to reuse a COM address.
///
/// External COM clones and queued GPU commands have their normal D3D lifetimes.
/// This owner releases only its own references. It does not ClearState, Flush,
/// alter any external context or move work off the render thread.
pub struct DeviceSession<R> {
    owner: u64,
    generation: u64,
    phase: Phase,
    fault: Option<Fault>,
    live: Option<Live<R>>,
    _render_thread: PhantomData<Rc<()>>,
}

impl<R> DeviceSession<R> {
    /// Does not create any GPU objects.
    pub fn new() -> Result<Self, StateError> {
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| StateError::IdExhausted)?;
        Ok(Self {
            owner,
            generation: 0,
            phase: Phase::Uninitialized,
            fault: None,
            live: None,
            _render_thread: PhantomData,
        })
    }
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn last_fault(&self) -> Option<Fault> {
        self.fault
    }

    /// Explicit owner operation, after render-thread startup (never under loader lock).
    /// No automatic retry or hardware/WARP fallback. Qualify the actual new
    /// private device/context/adapter before renderer initialization and also
    /// require actual device health after initialization. A failed startup
    /// never publishes a ticket. Starting after suspension/failure means trying a new device.
    pub fn start_with<E>(
        &mut self,
        driver: Driver,
        initialize: impl FnOnce(&ID3D11Device, &ID3D11DeviceContext) -> Result<R, E>,
    ) -> Result<DeviceEpoch, StartError<E>> {
        match self.phase {
            Phase::Shutdown => return Err(StartError::State(StateError::ShutDown)),
            Phase::Active => return Err(StartError::State(StateError::AlreadyActive)),
            _ => {}
        }
        let generation = self
            .generation
            .checked_add(1)
            .ok_or(StartError::State(StateError::GenerationExhausted))?;
        self.phase = Phase::Faulted;
        self.fault = Some(Fault::Initialization);
        let (mut device, mut immediate) = (None, None);
        let kind = match driver {
            Driver::Hardware => D3D_DRIVER_TYPE_HARDWARE,
            Driver::Warp => D3D_DRIVER_TYPE_WARP,
        };
        // SAFETY: private device, null adapter, valid bounded feature list and COM outputs.
        let create = unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut immediate),
            )
        };
        if let Err(e) = create {
            self.fault = Some(Fault::NativeCreation(e.code()));
            return Err(StartError::Native(e.code()));
        }
        let (Some(device), Some(immediate)) = (device, immediate) else {
            return Err(StartError::MissingInterfaces);
        };
        let epoch = DeviceEpoch {
            owner: self.owner,
            generation,
        };
        let qualification = qualify_startup(&device, &immediate, epoch, driver)
            .map_err(|reason| self.startup_failure::<E>(reason))?;
        let initialized = initialize(&device, &immediate);
        // Actual native removal during setup takes precedence even over
        // an ordinary initialization error. On loss, the unpublished
        // renderer drops before the private immediate/device on this thread.
        startup_health(&device).map_err(|reason| self.startup_failure::<E>(reason))?;
        let renderer = initialized.map_err(StartError::Initialize)?;
        self.live = Some(Live {
            renderer,
            immediate,
            device,
            qualification,
        });
        self.generation = generation;
        self.phase = Phase::Active;
        self.fault = None;
        Ok(epoch)
    }

    fn startup_failure<E>(&mut self, reason: DeviceQualificationError) -> StartError<E> {
        self.fault = Some(match reason {
            DeviceQualificationError::DeviceRemoved(hr) => Fault::DeviceReported(hr),
            other => Fault::Qualification(other),
        });
        StartError::Qualification(reason)
    }

    /// The immutable actual startup observation of the exact current epoch.
    /// No native query here; explicitly call check_health for current health.
    pub fn qualification(&self, ticket: DeviceEpoch) -> Result<DeviceQualification, StateError> {
        self.validate(ticket)?;
        Ok(self
            .live
            .as_ref()
            .expect("active session owns native objects")
            .qualification)
    }

    fn validate(&self, ticket: DeviceEpoch) -> Result<(), StateError> {
        if ticket.owner != self.owner {
            return Err(StateError::ForeignOwner);
        }
        if self.phase != Phase::Active || ticket.generation != self.generation {
            return Err(StateError::NotCurrent);
        }
        Ok(())
    }

    /// Work must be serialized on this owner's thread. Cloned COM handles can
    /// outlive the fence and are then the caller's separate responsibility.
    /// A panicking renderer is retired before Rust resumes unwinding.
    pub fn with_current<T>(
        &mut self,
        ticket: DeviceEpoch,
        work: impl FnOnce(&mut R, &ID3D11Device, &ID3D11DeviceContext) -> T,
    ) -> Result<T, StateError> {
        self.validate(ticket)?;
        let live = self
            .live
            .as_mut()
            .expect("active session owns native objects");
        match catch_unwind(AssertUnwindSafe(|| {
            work(&mut live.renderer, &live.device, &live.immediate)
        })) {
            Ok(value) => Ok(value),
            Err(panic) => {
                self.retire(Fault::WorkUnwound);
                resume_unwind(panic);
            }
        }
    }

    fn retire(&mut self, reason: Fault) {
        self.phase = Phase::Faulted;
        self.fault = Some(reason);
        self.live = None;
    }

    /// A higher owner lease observed a real callback unwind that its local
    /// caller caught before it escaped with_current. Retire that exact device
    /// generation; this is a work fault, not a fabricated native removal.
    pub(crate) fn retire_work_unwound(&mut self, ticket: DeviceEpoch) -> Result<(), StateError> {
        self.validate(ticket)?;
        self.retire(Fault::WorkUnwound);
        Ok(())
    }

    /// Consume an HRESULT from this exact epoch's own graphics call. Do not treat
    /// a host-reported code as proof of hardware loss: query the device separately.
    pub fn observe_dxgi(
        &mut self,
        ticket: DeviceEpoch,
        operation: HRESULT,
    ) -> Result<NativeOutcome, StateError> {
        self.validate(ticket)?;
        if !matches!(
            operation,
            DXGI_ERROR_DEVICE_REMOVED
                | DXGI_ERROR_DEVICE_RESET
                | DXGI_ERROR_DEVICE_HUNG
                | DXGI_ERROR_DRIVER_INTERNAL_ERROR
        ) {
            return Ok(NativeOutcome::Forward(operation));
        }
        let live = self
            .live
            .as_ref()
            .expect("active session owns native objects");
        // SAFETY: the session still owns this exact native device.
        let device_reason = unsafe { live.device.GetDeviceRemovedReason() }
            .err()
            .map(|e| e.code());
        let fault = Fault::HostReported {
            operation,
            device_reason,
        };
        self.retire(fault);
        Ok(NativeOutcome::Retired(fault))
    }

    /// Explicit health diagnostic, not issued on each draw; never forces a device reset.
    pub fn check_health(&mut self, ticket: DeviceEpoch) -> Result<NativeOutcome, StateError> {
        self.validate(ticket)?;
        let live = self
            .live
            .as_ref()
            .expect("active session owns native objects");
        match unsafe { live.device.GetDeviceRemovedReason() } {
            Ok(()) => Ok(NativeOutcome::Forward(HRESULT(0))),
            Err(e) => {
                let fault = Fault::DeviceReported(e.code());
                self.retire(fault);
                Ok(NativeOutcome::Retired(fault))
            }
        }
    }

    /// Cooperating host explicitly retires the current epoch before recreating.
    /// Stale suspend notifications cannot tear down a later device.
    pub fn suspend(&mut self, ticket: DeviceEpoch) -> Result<(), StateError> {
        self.validate(ticket)?;
        self.phase = Phase::Suspended;
        self.live = None;
        Ok(())
    }

    /// Terminal owner command. May also be called after a failed start. Old
    /// notifications cannot reopen the session (a new session has another owner).
    pub fn shutdown(&mut self) {
        self.phase = Phase::Shutdown;
        self.live = None;
    }
}
