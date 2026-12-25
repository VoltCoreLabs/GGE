#![cfg(all(windows, target_arch = "x86_64"))]
//! Optional actual Windows Graphics Tools + native destruction notification
//! qualification. No fake success on absence, no driver-wide leak/VRAM claim.
use gge_gfx_d3d11::resources::{
    ArenaError, Configured, DepthFormat, NativeView, OwnedResources, ResourceDesc, TextureFormat,
    TextureRole,
};
use std::{
    collections::HashSet,
    ffi::c_void,
    num::NonZeroU64,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice},
        },
    },
    core::{IUnknown, Interface},
};
const GENERATIONS: usize = 6;
const NATIVE_PER_GENERATION: usize = 8; // color+storage 4, depth 3, constants 1
// A callback may be delayed even on test failure; stable process-lifetime
// addresses avoid use-after-free. Separate counters expose missing/duplicate
// object callbacks, not merely a coincidentally matching aggregate count.
static RELEASED: [AtomicUsize; GENERATIONS * NATIVE_PER_GENERATION] =
    [const { AtomicUsize::new(0) }; GENERATIONS * NATIVE_PER_GENERATION];
unsafe extern "system" fn released(context: *mut c_void) {
    unsafe { &*context.cast::<AtomicUsize>() }.fetch_add(1, Ordering::SeqCst);
}
fn identity<T: Interface>(value: &T) -> usize {
    value.cast::<IUnknown>().unwrap().as_raw() as usize
}
fn monitor<T: Interface>(value: &T, index: usize, seen: &mut HashSet<usize>) {
    assert!(
        seen.insert(identity(value)),
        "actual duplicate native reference"
    );
    assert_eq!(RELEASED[index].load(Ordering::SeqCst), 0);
    let notifier = value
        .cast::<ID3DDestructionNotifier>()
        .expect("optional real native destruction-notifier capability required");
    unsafe {
        notifier
            .RegisterDestructionCallback(
                Some(released),
                std::ptr::from_ref(&RELEASED[index]).cast(),
            )
            .expect("actual native callback registration");
    }
}
fn debug_warp() -> (ID3D11Device, ID3D11DeviceContext, ID3D11InfoQueue) {
    let (mut device, mut context) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_DEBUG,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .expect("requires actual Windows Graphics Tools / D3D11 debug layer");
    }
    let device = device.unwrap();
    let context = context.unwrap();
    let dxgi: IDXGIDevice = device.cast().unwrap();
    let adapter: IDXGIAdapter1 = unsafe { dxgi.GetAdapter().unwrap().cast().unwrap() };
    assert_ne!(
        unsafe { adapter.GetDesc1().unwrap() }.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32,
        0
    );
    assert_eq!(unsafe { device.GetFeatureLevel() }, D3D_FEATURE_LEVEL_11_0);
    let queue = device
        .cast::<ID3D11InfoQueue>()
        .expect("actual native InfoQueue required");
    let mut severity = [
        D3D11_MESSAGE_SEVERITY_WARNING,
        D3D11_MESSAGE_SEVERITY_ERROR,
        D3D11_MESSAGE_SEVERITY_CORRUPTION,
    ];
    let filter = D3D11_INFO_QUEUE_FILTER {
        AllowList: D3D11_INFO_QUEUE_FILTER_DESC {
            NumSeverities: 3,
            pSeverityList: severity.as_mut_ptr(),
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        queue.ClearStorageFilter();
        queue.ClearRetrievalFilter();
        queue.ClearStoredMessages();
        queue.AddRetrievalFilterEntries(&filter).unwrap();
    }
    (device, context, queue)
}
fn no_debug_errors(queue: &ID3D11InfoQueue) {
    let count = unsafe { queue.GetNumStoredMessagesAllowedByRetrievalFilter() };
    assert_eq!(
        count, 0,
        "native D3D11 warning/error/corruption during owned fixture"
    );
    // Discarding messages is not a clean witness. This small fixed workload
    // must not exhaust the real InfoQueue storage.
    assert_eq!(
        unsafe { queue.GetNumMessagesDiscardedByMessageCountLimit() },
        0
    );
}
fn await_exact_notifiers(context: &ID3D11DeviceContext, from: usize, to: usize) {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let counts: Vec<_> = RELEASED[from..to]
            .iter()
            .map(|v| v.load(Ordering::SeqCst))
            .collect();
        assert!(
            counts.iter().all(|&v| v <= 1),
            "actual duplicate notifier: {counts:?}"
        );
        if counts.iter().all(|&v| v == 1) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "actual missing notification: {counts:?}"
        );
        // Fixture-only flush to force deferred runtime destruction. Production
        // arena retirement never flushes, waits or clears other bindings.
        unsafe { context.Flush() };
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[test]
#[ignore = "requires actual Windows Graphics Tools / native destruction notifier capability"]
fn debug_warp_repeated_owned_retirement_exact_native_object_callbacks() {
    let (device, context, queue) = debug_warp();
    let mut arena =
        unsafe { OwnedResources::new(&device, NonZeroU64::new(65536).unwrap()).unwrap() };
    unsafe { context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_LINELIST) };
    let mut last_generation = 0;
    for generation in 0..GENERATIONS {
        let width = if generation % 2 == 0 { 4 } else { 5 };
        let height = 3;
        let descriptors = [
            ResourceDesc::Texture {
                width,
                height,
                format: TextureFormat::Rgba32Float,
                role: TextureRole::ColorStorage,
            },
            ResourceDesc::Depth {
                width,
                height,
                format: DepthFormat::D32Float,
            },
            ResourceDesc::Constants { bytes: 16 },
        ];
        let Configured::Allocated(set) = arena.configure(&descriptors).unwrap() else {
            panic!("actual new owned generation")
        };
        assert!(set.generation() > last_generation);
        last_generation = set.generation();
        assert_eq!(arena.stats().allocations, 3);
        assert_eq!(arena.stats().native_refs, NATIVE_PER_GENERATION);
        let start = generation * NATIVE_PER_GENERATION;
        let mut seen = HashSet::new();
        let texture_ticket = arena.ticket(set, 0).unwrap();
        let depth_ticket = arena.ticket(set, 1).unwrap();
        let cb_ticket = arena.ticket(set, 2).unwrap();
        let held = match arena.view(texture_ticket).unwrap().native {
            NativeView::Texture {
                texture,
                srv,
                rtv: Some(rtv),
                uav: Some(uav),
            } => {
                monitor(texture, start, &mut seen);
                monitor(srv, start + 1, &mut seen);
                monitor(rtv, start + 2, &mut seen);
                monitor(uav, start + 3, &mut seen);
                unsafe {
                    // Genuine private native work on this generation. No
                    // shader compilation/mapping or unrelated context aliases.
                    context.ClearRenderTargetView(rtv, &[0.25, 0.5, 0.75, 1.0]);
                    context.ClearUnorderedAccessViewFloat(uav, &[0.75, 0.5, 0.25, 1.0]);
                    context.PSSetShaderResources(5, Some(&[Some(srv.clone())]));
                }
                srv.clone()
            }
            _ => panic!("actual color+storage resource and views"),
        };
        match arena.view(depth_ticket).unwrap().native {
            NativeView::Depth { texture, srv, dsv } => {
                monitor(texture, start + 4, &mut seen);
                monitor(srv, start + 5, &mut seen);
                monitor(dsv, start + 6, &mut seen);
                unsafe { context.ClearDepthStencilView(dsv, D3D11_CLEAR_DEPTH.0, 0.5, 0) };
            }
            _ => panic!("actual native depth views"),
        }
        match arena.view(cb_ticket).unwrap().native {
            NativeView::Constants { buffer } => {
                monitor(buffer, start + 7, &mut seen);
                let bytes = [0u32; 4];
                unsafe { context.UpdateSubresource(buffer, 0, None, bytes.as_ptr().cast(), 0, 0) };
            }
            _ => panic!("actual native CB"),
        }
        assert_eq!(seen.len(), NATIVE_PER_GENERATION);
        assert!(
            RELEASED[start..start + NATIVE_PER_GENERATION]
                .iter()
                .all(|v| v.load(Ordering::SeqCst) == 0)
        );
        arena.suspend();
        let stats = arena.stats();
        assert!(!stats.active);
        assert_eq!(
            (stats.allocations, stats.native_refs, stats.logical_bytes),
            (0, 0, 0)
        );
        for ticket in [texture_ticket, depth_ticket, cb_ticket] {
            assert!(matches!(arena.view(ticket), Err(ArenaError::StaleTicket)));
        }
        unsafe { context.Flush() };
        let mut bound = [None];
        unsafe { context.PSGetShaderResources(5, Some(&mut bound)) };
        assert_eq!(identity(bound[0].as_ref().unwrap()), identity(&held));
        // A genuine independent host/view reference and its backing survive
        // arena suspension. We don't expect either destruction while held.
        assert_eq!(RELEASED[start].load(Ordering::SeqCst), 0);
        assert_eq!(RELEASED[start + 1].load(Ordering::SeqCst), 0);
        assert_eq!(
            unsafe { context.IAGetPrimitiveTopology() },
            D3D_PRIMITIVE_TOPOLOGY_LINELIST
        );
        no_debug_errors(&queue);
        drop(bound);
        unsafe {
            context.PSSetShaderResources(5, Some(&[None]));
        }
        drop(held);
        await_exact_notifiers(&context, start, start + NATIVE_PER_GENERATION);
        // Old generations must remain exactly settled when later generations
        // reuse allocator addresses. Counter storage is per registered object.
        assert!(
            RELEASED[..start + NATIVE_PER_GENERATION]
                .iter()
                .all(|v| v.load(Ordering::SeqCst) == 1)
        );
        no_debug_errors(&queue);
        unsafe {
            device.GetDeviceRemovedReason().unwrap();
        }
    }
    arena.retire_device();
    assert_eq!(
        (
            arena.stats().allocations,
            arena.stats().native_refs,
            arena.stats().logical_bytes
        ),
        (0, 0, 0)
    );
    assert_eq!(
        RELEASED
            .iter()
            .map(|v| v.load(Ordering::SeqCst))
            .sum::<usize>(),
        GENERATIONS * NATIVE_PER_GENERATION
    );
    no_debug_errors(&queue);
}
