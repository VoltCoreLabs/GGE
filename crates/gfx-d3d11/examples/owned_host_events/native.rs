use gge_gfx_d3d11::host_events::{Event, Extent, HostObserver, Notice, Resize, Subject};
use std::cell::RefCell;
use windows::{
    Win32::{
        Foundation::{DXGI_STATUS_OCCLUDED, HMODULE, HWND, S_OK},
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        UI::WindowsAndMessaging::*,
    },
    core::{Interface, w},
};

const OWN: Subject = Subject::OwnedSyntheticHost;
const A: Extent = Extent {
    width: 37,
    height: 19,
};
const B: Extent = Extent {
    width: 61,
    height: 29,
};
const ZERO_FLAGS: DXGI_SWAP_CHAIN_FLAG = DXGI_SWAP_CHAIN_FLAG(0);
struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        /* SAFETY: local window of the current thread. */
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
struct ReadMap<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
impl Drop for ReadMap<'_> {
    fn drop(&mut self) {
        /* SAFETY: paired with the successful read map in pixels. */
        unsafe {
            self.0.Unmap(self.1, 0);
        }
    }
}

#[derive(Debug)]
pub struct Run {
    pub statuses: [&'static str; 2],
    pub callbacks: usize,
    pub bytes: usize,
}

fn pixels(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    target: &ID3D11Texture2D,
    size: Extent,
) -> Vec<u8> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: live owned target and valid descriptor.
    unsafe {
        target.GetDesc(&mut desc);
    }
    assert_eq!(
        (desc.Width, desc.Height, desc.Format, desc.SampleDesc.Count),
        (size.width, size.height, DXGI_FORMAT_R8G8B8A8_UNORM, 1)
    );
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as _;
    desc.MiscFlags = 0;
    let mut stage = None;
    // SAFETY: matching staging descriptor; both resources owned by the same device.
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut stage)) }.expect("create read staging");
    let stage = stage.unwrap();
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: staging is distinct, unmapped, and Map synchronizes completion for this test.
    unsafe {
        ctx.CopyResource(&stage, target);
        ctx.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
    }
    .expect("map");
    let _unmap = ReadMap(ctx, &stage);
    let useful = size.width as usize * 4;
    let pitch = mapped.RowPitch as usize;
    assert!(!mapped.pData.is_null() && pitch >= useful);
    let mut out = Vec::with_capacity(useful * size.height as usize);
    for y in 0..size.height as usize {
        // SAFETY: D3D11 guarantees at least the declared row bytes for every mapped texture row;
        // the descriptor matches size; the map stays live for all copies. Ignore all padding.
        let row =
            unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(y * pitch), useful) };
        out.extend_from_slice(row);
    }
    out
}

fn pattern(size: Extent, frame: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(size.width as usize * size.height as usize * 4);
    for y in 0..size.height {
        for x in 0..size.width {
            out.extend_from_slice(&[
                (x * 17 + y * 3 + u32::from(frame)) as u8,
                (y * 11 + x * 7) as u8,
                (x ^ y ^ u32::from(frame)) as u8,
                (x + y + u32::from(frame)) as u8,
            ]);
        }
    }
    out
}

fn frame(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    chain: &IDXGISwapChain1,
    size: Extent,
    serial: u8,
    observe: impl FnOnce(),
) -> (&'static str, usize) {
    let target: ID3D11Texture2D = unsafe { chain.GetBuffer(0) }.expect("own backbuffer");
    let expected = pattern(size, serial);
    // SAFETY: whole default non-MSAA backbuffer, exact initialized tightly packed RGBA8 rows.
    unsafe {
        ctx.UpdateSubresource(
            &target,
            0,
            None,
            expected.as_ptr().cast(),
            size.width * 4,
            0,
        );
    }
    let before = pixels(device, ctx, &target, size);
    assert_eq!(before, expected, "native contents before notification");
    observe();
    let after = pixels(device, ctx, &target, size);
    assert_eq!(after, before, "metadata observer changed the backbuffer");
    drop(target);
    // SAFETY: this program created and exclusively presents this nonvisible window. We accept
    // a separately labeled occlusion status; neither status proves a visible scan-out.
    let native = unsafe { chain.Present(0, DXGI_PRESENT(0)) };
    let status = if native == S_OK {
        "S_OK"
    } else if native == DXGI_STATUS_OCCLUDED {
        "OCCLUDED"
    } else {
        panic!("unexpected native Present {native:?}")
    };
    (status, after.len())
}

/// Run on the caller's thread. Baseline does no diagnostics; the observed run receives
/// no device/context/resource/HWND in callbacks. Both have real independent native calls.
pub fn run(hardware: bool, observed: bool) -> Run {
    let mut dev = None;
    let mut immediate = None;
    let kind = if hardware {
        D3D_DRIVER_TYPE_HARDWARE
    } else {
        D3D_DRIVER_TYPE_WARP
    };
    // SAFETY: own temporary D3D11 FL11 device and owner-thread-only context.
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            kind,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut immediate),
        )
    }
    .expect("native FL11 device");
    let device = dev.unwrap();
    let ctx = immediate.unwrap();
    let dxgi: IDXGIDevice = device.cast().unwrap();
    // SAFETY: obtain the actual factory of the same device.
    let adapter = unsafe { dxgi.GetAdapter() }.unwrap();
    let factory: IDXGIFactory2 = unsafe { adapter.GetParent() }.unwrap();
    // SAFETY: own hidden STATIC window, no parent, menu, custom data or activation.
    let window = Window(
        unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("GGE H0 owned host"),
                WS_POPUP,
                0,
                0,
                A.width as _,
                A.height as _,
                None,
                None,
                None,
                None,
            )
        }
        .expect("create hidden window"),
    );
    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: A.width,
        Height: A.height,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        ..Default::default()
    };
    // SAFETY: valid local window, same-API resources; window lifetime covers the chain's.
    let swap = unsafe {
        factory.CreateSwapChainForHwnd(&device, window.0, &desc, None, None::<&IDXGIOutput>)
    }
    .expect("create native owned chain");
    let log = RefCell::new(Vec::new());
    let mut diagnostic =
        observed.then(|| HostObserver::new(OWN, A, |event| log.borrow_mut().push(event)).unwrap());
    let old = diagnostic.as_ref().and_then(HostObserver::current);
    let (a, bytes1) = frame(&device, &ctx, &swap, A, 7, || {
        if let Some(obs) = &mut diagnostic {
            assert_eq!(obs.before_present(OWN, old.unwrap()), Notice::Delivered);
        }
    });
    let pre_resize: ID3D11Texture2D =
        unsafe { swap.GetBuffer(0) }.expect("hold own backbuffer for real refusal");
    // SAFETY: retained own backbuffer deliberately causes documented INVALID_CALL; no hidden retry.
    let failed =
        unsafe { swap.ResizeBuffers(0, B.width, B.height, DXGI_FORMAT_UNKNOWN, ZERO_FLAGS) };
    assert_eq!(
        failed.expect_err("retained backbuffer must refuse").code(),
        DXGI_ERROR_INVALID_CALL
    );
    if let Some(obs) = &mut diagnostic {
        assert_eq!(
            obs.after_resize(OWN, old.unwrap(), Resize::FailedOrNotCalled),
            Notice::NoResize
        );
        assert_eq!(obs.current(), old);
    }
    drop(pre_resize);
    // SAFETY: release all views of the original buffers before the legitimate resize.
    unsafe { swap.ResizeBuffers(0, B.width, B.height, DXGI_FORMAT_UNKNOWN, ZERO_FLAGS) }
        .expect("resize actual buffers");
    let actual = unsafe { swap.GetDesc1() }.unwrap();
    let next = Extent {
        width: actual.Width,
        height: actual.Height,
    };
    assert_eq!(next, B);
    if let Some(obs) = &mut diagnostic {
        assert_eq!(
            obs.after_resize(OWN, old.unwrap(), Resize::Completed(next)),
            Notice::Delivered
        );
        assert_eq!(obs.before_present(OWN, old.unwrap()), Notice::WrongSurface);
    }
    let current = diagnostic.as_ref().and_then(HostObserver::current);
    let (b, bytes2) = frame(&device, &ctx, &swap, next, 53, || {
        if let Some(obs) = &mut diagnostic {
            assert_eq!(obs.before_present(OWN, current.unwrap()), Notice::Delivered);
        }
    });
    if let Some(obs) = &mut diagnostic {
        assert_eq!(
            obs.before_present(Subject::Unverified, current.unwrap()),
            Notice::UnverifiedSource
        );
        assert_eq!(obs.before_present(OWN, current.unwrap()), Notice::Disabled);
    }
    let log = log.into_inner();
    if observed {
        let first = old.unwrap();
        let second = current.unwrap();
        assert_eq!(first.extent(), A);
        assert_eq!(second.extent(), B);
        assert_eq!(second.generation(), first.generation() + 1);
        assert_eq!(
            log,
            [
                Event::BeforePresent {
                    sequence: 1,
                    surface: first
                },
                Event::BuffersResized {
                    sequence: 2,
                    previous: first,
                    current: second
                },
                Event::BeforePresent {
                    sequence: 3,
                    surface: second
                }
            ]
        );
    } else {
        assert!(log.is_empty());
    }
    Run {
        statuses: [a, b],
        callbacks: log.len(),
        bytes: bytes1 + bytes2,
    }
}
