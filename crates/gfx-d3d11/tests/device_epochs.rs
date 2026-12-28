#![cfg(all(windows, target_arch = "x86_64"))]

use gge_gfx_d3d11::{color_target::*, device_session::*};
use std::{
    cell::Cell,
    num::NonZeroU64,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};
use windows::{
    Win32::Graphics::{
        Direct3D::{D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1},
        Direct3D11::*,
        Dxgi::*,
    },
    core::{HRESULT, IUnknown, Interface},
};

struct Renderer {
    color: ColorSurfaceOwner,
    ticket: SurfaceTicket,
    // Observes the scope at which the owner drops its independently typed state.
    destroyed: Rc<Cell<usize>>,
}
impl Drop for Renderer {
    fn drop(&mut self) {
        self.destroyed.set(self.destroyed.get() + 1);
    }
}
fn start(
    session: &mut DeviceSession<Renderer>,
    driver: Driver,
    dropped: &Rc<Cell<usize>>,
) -> DeviceEpoch {
    session
        .start_with(driver, |device, immediate| {
            assert_eq!(
                unsafe { immediate.GetType() },
                D3D11_DEVICE_CONTEXT_IMMEDIATE
            );
            assert!(unsafe { device.GetDeviceRemovedReason() }.is_ok());
            let mut color =
                unsafe { ColorSurfaceOwner::new(device, NonZeroU64::new(1024).unwrap()) }?;
            let Configured::Allocated(ticket) = color.configure(SurfaceDesc {
                width: 11,
                height: 7,
                format: ColorFormat::Rgba8Unorm,
            })?
            else {
                panic!("fresh resource expected")
            };
            Ok::<_, SurfaceError>(Renderer {
                color,
                ticket,
                destroyed: dropped.clone(),
            })
        })
        .unwrap()
}
// Independently observe the real native pair for each accepted startup
// ticket. The cached qualification must agree with the actual owned COM
// device/context and adapter, without publishing any native identity.
fn verify_startup(
    session: &mut DeviceSession<Renderer>,
    ticket: DeviceEpoch,
    driver: Driver,
) -> DeviceQualification {
    let q = session.qualification(ticket).unwrap();
    assert_eq!(q.epoch(), ticket);
    session
        .with_current(ticket, |_, device, context| {
            let level = match unsafe { device.GetFeatureLevel() } {
                D3D_FEATURE_LEVEL_11_0 => DeviceFeatureLevel::L11_0,
                D3D_FEATURE_LEVEL_11_1 => DeviceFeatureLevel::L11_1,
                _ => panic!("unqualified actual startup feature level"),
            };
            assert_eq!(unsafe { context.GetType() }, D3D11_DEVICE_CONTEXT_IMMEDIATE);
            let id = device.cast::<IUnknown>().unwrap();
            assert_eq!(
                unsafe { context.GetDevice() }
                    .unwrap()
                    .cast::<IUnknown>()
                    .unwrap(),
                id
            );
            assert_eq!(
                unsafe { device.GetImmediateContext() }
                    .unwrap()
                    .cast::<IUnknown>()
                    .unwrap(),
                context.cast::<IUnknown>().unwrap()
            );
            let dxgi = device.cast::<IDXGIDevice>().unwrap();
            let adapter = unsafe { dxgi.GetAdapter() }
                .unwrap()
                .cast::<IDXGIAdapter1>()
                .unwrap();
            let desc = unsafe { adapter.GetDesc1() }.unwrap();
            let software = desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
            assert_eq!(software, driver == Driver::Warp);
            assert_eq!(
                (q.driver(), q.feature_level(), q.software_adapter()),
                (driver, level, software)
            );
            assert!(unsafe { device.GetDeviceRemovedReason() }.is_ok());
        })
        .unwrap();
    q
}
// Native post-write readback of *every* byte, not a texture-creation-only check.
fn paint_and_read(
    renderer: &Renderer,
    dev: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    bytes: [u8; 4],
) -> usize {
    let v = renderer.color.views(renderer.ticket).unwrap();
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        v.texture.GetDesc(&mut desc);
        assert_eq!(
            v.texture
                .GetDevice()
                .unwrap()
                .cast::<windows::core::IUnknown>()
                .unwrap(),
            dev.cast::<windows::core::IUnknown>().unwrap()
        );
        ctx.ClearRenderTargetView(v.target, &bytes.map(|v| f32::from(v) / 255.0));
    }
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..desc
    };
    let mut staging = None;
    unsafe {
        dev.CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .unwrap();
        let staging = staging.unwrap();
        ctx.CopyResource(&staging, v.texture);
        let mut data = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut data))
            .unwrap();
        let mut output = Vec::new();
        for row in 0..desc.Height as usize {
            let p = data.pData.cast::<u8>().add(row * data.RowPitch as usize);
            output.extend_from_slice(std::slice::from_raw_parts(p, desc.Width as usize * 4));
        }
        ctx.Unmap(&staging, 0);
        assert_eq!(
            output,
            bytes.repeat(desc.Width as usize * desc.Height as usize)
        );
        output.len()
    }
}
fn matrix(driver: Driver) {
    let drops = Rc::new(Cell::new(0));
    let mut session = DeviceSession::new().unwrap();
    assert_eq!(session.phase(), Phase::Uninitialized);
    let a = start(&mut session, driver, &drops);
    let qualified_a = verify_startup(&mut session, a, driver);
    assert_eq!(session.phase(), Phase::Active);
    assert_eq!(
        session.check_health(a),
        Ok(NativeOutcome::Forward(HRESULT(0)))
    );
    let mut skipped = false;
    assert!(matches!(
        session.start_with::<()>(driver, |_, _| {
            skipped = true;
            unreachable!()
        }),
        Err(StartError::State(StateError::AlreadyActive))
    ));
    assert!(!skipped);
    let (a_device, a_color, retained_view, mut checked_bytes) = session
        .with_current(a, |r, d, c| {
            (
                d.cast::<windows::core::IUnknown>().unwrap(),
                r.ticket,
                r.color.views(r.ticket).unwrap().source.clone(),
                paint_and_read(r, d, c, [23, 127, 99, 211]),
            )
        })
        .unwrap();
    let other = DeviceSession::<()>::new().unwrap();
    let mut other = other;
    assert_eq!(other.suspend(a), Err(StateError::ForeignOwner));
    assert_eq!(other.qualification(a), Err(StateError::ForeignOwner));

    // An ordinary DXGI call error or nonzero success status must not silently retire the session.
    for ordinary in [
        DXGI_ERROR_INVALID_CALL,
        windows::Win32::Foundation::DXGI_STATUS_OCCLUDED,
    ] {
        assert_eq!(
            session.observe_dxgi(a, ordinary),
            Ok(NativeOutcome::Forward(ordinary))
        );
        assert_eq!(session.phase(), Phase::Active);
    }
    // A caller-supplied removal result on a **healthy** real device. It is not a GPU TDR.
    let reported = Fault::HostReported {
        operation: DXGI_ERROR_DEVICE_REMOVED,
        device_reason: None,
    };
    assert_eq!(
        session.observe_dxgi(a, DXGI_ERROR_DEVICE_REMOVED),
        Ok(NativeOutcome::Retired(reported))
    );
    assert_eq!(session.phase(), Phase::Faulted);
    assert_eq!(session.last_fault(), Some(reported));
    assert_eq!(session.qualification(a), Err(StateError::NotCurrent));
    assert_eq!(drops.get(), 1);
    assert_eq!(
        session.with_current(a, |_, _, _| panic!("stale callback ran")),
        Err::<(), _>(StateError::NotCurrent)
    );
    // An explicit external COM clone remains valid; session revocation is not COM destruction.
    assert_eq!(
        unsafe { retained_view.GetDevice() }
            .unwrap()
            .cast::<windows::core::IUnknown>()
            .unwrap(),
        a_device
    );

    let failed = session.start_with(driver, |_, _| Err::<Renderer, _>("fixture refused"));
    assert_eq!(failed, Err(StartError::Initialize("fixture refused")));
    assert_eq!(session.phase(), Phase::Faulted);
    assert_eq!(session.last_fault(), Some(Fault::Initialization));
    assert_eq!(session.qualification(a), Err(StateError::NotCurrent));
    let b = start(&mut session, driver, &drops);
    let qualified_b = verify_startup(&mut session, b, driver);
    assert_eq!(session.qualification(a), Err(StateError::NotCurrent));
    assert!(b.generation() > a.generation());
    assert_eq!(session.last_fault(), None);
    let mut b_device = None;
    checked_bytes += session
        .with_current(b, |r, d, c| {
            let new = d.cast::<windows::core::IUnknown>().unwrap();
            assert_ne!(
                new, a_device,
                "simultaneously retained devices must be distinct"
            );
            b_device = Some(new);
            assert!(matches!(
                r.color.views(a_color),
                Err(SurfaceError::ForeignTicket)
            ));
            paint_and_read(r, d, c, [97, 1, 244, 31])
        })
        .unwrap();
    assert_eq!(session.suspend(a), Err(StateError::NotCurrent));
    assert_eq!(
        session.observe_dxgi(a, DXGI_ERROR_DEVICE_RESET),
        Err(StateError::NotCurrent)
    );
    assert_eq!(drops.get(), 1);
    drop(retained_view);
    drop(a_device);
    session.suspend(b).unwrap();
    assert_eq!(drops.get(), 2);
    assert_eq!(session.phase(), Phase::Suspended);
    assert_eq!(session.qualification(b), Err(StateError::NotCurrent));
    let c = start(&mut session, driver, &drops);
    let qualified_c = verify_startup(&mut session, c, driver);
    assert_eq!(session.qualification(b), Err(StateError::NotCurrent));
    checked_bytes += session
        .with_current(c, |r, d, ctx| {
            assert_ne!(Some(d.cast::<windows::core::IUnknown>().unwrap()), b_device);
            paint_and_read(r, d, ctx, [0, 151, 3, 200])
        })
        .unwrap();
    drop(b_device);
    assert_eq!(checked_bytes, 924); // 3 distinct native devices × 11 × 7 × 4
    assert_eq!(session.suspend(b), Err(StateError::NotCurrent));
    session.shutdown();
    session.shutdown();
    assert_eq!(session.phase(), Phase::Shutdown);
    assert_eq!(drops.get(), 3);
    assert_eq!(session.check_health(c), Err(StateError::NotCurrent));
    assert_eq!(session.qualification(c), Err(StateError::NotCurrent));
    assert!(matches!(
        session.start_with::<()>(driver, |_, _| panic!("shutdown reopened")),
        Err(StartError::State(StateError::ShutDown))
    ));
    println!(
        "{driver:?}: 3 generations, 924 native RGBA bytes, reported loss on healthy device, old callbacks refused"
    );
    println!(
        "OWNED_DEVICE_START_READY driver={driver:?} feature_levels={:?}/{:?}/{:?} software_adapter={} exact_canonical_immediate=true stale_qualification=refused",
        qualified_a.feature_level(),
        qualified_b.feature_level(),
        qualified_c.feature_level(),
        qualified_c.software_adapter()
    );
}

#[test]
fn warp_retires_one_epoch_without_touching_the_next() {
    matrix(Driver::Warp)
}
#[test]
#[ignore = "explicit physical D3D11 FL11 device required"]
fn hardware_retires_one_epoch_without_touching_the_next() {
    matrix(Driver::Hardware)
}

#[test]
fn unwind_is_fail_closed_and_recovery_is_explicit() {
    let drops = Rc::new(Cell::new(0));
    let mut session = DeviceSession::<Renderer>::new().unwrap();
    let previous = start(&mut session, Driver::Warp, &drops);
    let caught = catch_unwind(AssertUnwindSafe(|| {
        let _ = session.with_current(previous, |_, _, _| panic!("deliberate failing renderer"));
    }));
    assert!(caught.is_err());
    assert_eq!(session.phase(), Phase::Faulted);
    assert_eq!(drops.get(), 1);
    assert_eq!(session.last_fault(), Some(Fault::WorkUnwound));
    let failed_init = catch_unwind(AssertUnwindSafe(|| {
        let _ = session.start_with::<()>(Driver::Warp, |_, _| {
            panic!("deliberate failing initialization")
        });
    }));
    assert!(failed_init.is_err());
    assert_eq!(session.phase(), Phase::Faulted);
    assert_eq!(session.last_fault(), Some(Fault::Initialization));
    let next = start(&mut session, Driver::Warp, &drops);
    assert!(next.generation() > previous.generation());
    assert_eq!(session.check_health(previous), Err(StateError::NotCurrent));
    session.shutdown();
    assert_eq!(drops.get(), 2);
}

/// This diagnostic requires the optional object destruction notifier on the owned
/// D3D11 runtime; never inject a fault or reset a driver to produce a result.
fn native_release_fence(
    driver: Driver,
    dev_count: &'static std::sync::atomic::AtomicUsize,
    tex_count: &'static std::sync::atomic::AtomicUsize,
) {
    use std::{
        ffi::c_void,
        sync::atomic::{AtomicUsize, Ordering},
        time::{Duration, Instant},
    };
    unsafe extern "system" fn observe(ctx: *mut c_void) {
        unsafe { &*ctx.cast::<AtomicUsize>() }.fetch_add(1, Ordering::SeqCst);
    }
    fn monitor<T: Interface>(object: &T, count: &'static AtomicUsize) {
        let n = object
            .cast::<windows::Win32::Graphics::Direct3D::ID3DDestructionNotifier>()
            .expect("runtime must expose native destruction notifier");
        unsafe { n.RegisterDestructionCallback(Some(observe), std::ptr::from_ref(count).cast()) }
            .unwrap();
    }
    let drops = Rc::new(Cell::new(0));
    let mut session = DeviceSession::new().unwrap();
    let a = start(&mut session, driver, &drops);
    let held = session
        .with_current(a, |r, d, _| {
            monitor(d, dev_count);
            let texture = r.color.views(r.ticket).unwrap().texture;
            monitor(texture, tex_count);
            // Keep only an external device reference, not a texture/context, to control order.
            d.clone()
        })
        .unwrap();
    session.suspend(a).unwrap();
    assert_eq!(dev_count.load(Ordering::SeqCst), 0);
    drop(held);
    let until = Instant::now() + Duration::from_secs(3);
    while [
        dev_count.load(Ordering::SeqCst),
        tex_count.load(Ordering::SeqCst),
    ] != [1, 1]
    {
        assert!(
            Instant::now() < until,
            "missing actual release: device={}, texture={}",
            dev_count.load(Ordering::SeqCst),
            tex_count.load(Ordering::SeqCst)
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let b = start(&mut session, driver, &drops);
    assert!(a.generation() < b.generation());
    assert_eq!(session.check_health(a), Err(StateError::NotCurrent));
    session.shutdown();
    println!(
        "{driver:?} destruction callbacks: old device=1, old texture=1, then a new device created."
    );
}

#[test]
#[ignore = "explicit WARP native destruction notifier qualification"]
fn warp_destruction_notifications() {
    use std::sync::atomic::AtomicUsize;
    static DEVICE: AtomicUsize = AtomicUsize::new(0);
    static TEXTURE: AtomicUsize = AtomicUsize::new(0);
    native_release_fence(Driver::Warp, &DEVICE, &TEXTURE);
}

#[test]
#[ignore = "requires physical FL11 GPU supporting object destruction notifications"]
fn hardware_destruction_notifications() {
    use std::sync::atomic::AtomicUsize;
    static DEVICE: AtomicUsize = AtomicUsize::new(0);
    static TEXTURE: AtomicUsize = AtomicUsize::new(0);
    native_release_fence(Driver::Hardware, &DEVICE, &TEXTURE);
}
