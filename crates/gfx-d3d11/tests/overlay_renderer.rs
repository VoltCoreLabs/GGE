#![cfg(all(windows, target_arch = "x86_64"))]

use gge_core::overlay::*;
use gge_gfx_d3d11::overlay_renderer::*;
use std::num::NonZeroU64;
use windows::{
    Win32::{
        Foundation::{HMODULE, HWND, LPARAM, RECT, S_OK, WPARAM},
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
                SetThreadDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{GetFocus, SetFocus},
            WindowsAndMessaging::*,
        },
    },
    core::{IUnknown, Interface, w},
};

const BASE: [u8; 4] = [32, 64, 96, 123];
const TOGGLE: u8 = 0x70;
const CLOSE: u8 = 0x1b;
const NEXT: u8 = 9;
const PREVIOUS: u8 = 0x26;
const ACTIVATE: u8 = 13;

fn frame(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}

// Only windows created by this integration process. The production adapter
// never calls SetForegroundWindow or posts synthetic input.
struct Window(HWND);
impl Window {
    fn host() -> Self {
        Self(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("GGE owned native overlay fixture"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                12,
                12,
                1120,
                760,
                None,
                None,
                None,
                None,
            )
            .expect("actual owned HWND")
        })
    }

    fn child(&self, x: i32) -> Self {
        Self(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BUTTON"),
                w!("Owned focus endpoint"),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                x,
                0,
                10,
                10,
                Some(self.0),
                None,
                None,
                None,
            )
            .expect("actual owned child HWND")
        })
    }

    fn foreground(&self, child: &Window) {
        unsafe {
            let _ = ShowWindow(self.0, SW_SHOW);
            let _ = SetForegroundWindow(self.0);
        }
        // Observe actual delayed activation for at most two seconds; no retry
        // that steals another application's focus, and no headless fallback.
        for _ in 0..200 {
            pump();
            if unsafe { GetForegroundWindow() } == self.0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // Required native proof, not a headless/synthetic-focus fallback.
        unsafe {
            assert_eq!(
                GetForegroundWindow(),
                self.0,
                "owned desktop foreground unavailable"
            );
            let _ = SetFocus(Some(child.0));
            assert_eq!(GetFocus(), child.0);
        }
    }

    fn layout(&self) -> Layout {
        unsafe {
            let mut r = RECT::default();
            GetClientRect(self.0, &mut r).unwrap();
            Layout::new(
                u32::try_from(r.right - r.left).unwrap(),
                u32::try_from(r.bottom - r.top).unwrap(),
                u16::try_from(GetDpiForWindow(self.0)).unwrap(),
            )
            .expect("actual client extent/DPI")
        }
    }

    fn resize(&self) -> Layout {
        unsafe {
            SetWindowPos(
                self.0,
                None,
                0,
                0,
                1160,
                800,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .unwrap();
        }
        pump();
        self.layout()
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(Some(self.0)).as_bool() {
                DestroyWindow(self.0).expect("destroy own fixture window");
            }
        }
    }
}

fn pump() {
    unsafe {
        let mut message = MSG::default();
        for _ in 0..1024 {
            if !PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                return;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        panic!("owned fixture message pump failed to settle");
    }
}

fn local_key(
    window: &Window,
    policy: &mut Overlay,
    epoch: HostEpoch,
    raw: u8,
    event: KeyEvent,
) -> InputDecision {
    let (kind, flags) = match event {
        KeyEvent::Down { repeated } => (WM_KEYDOWN, 1 | (usize::from(repeated) << 30)),
        KeyEvent::Up => (WM_KEYUP, 1 | (3 << 30)),
    };
    unsafe {
        PostMessageW(
            Some(window.0),
            kind,
            WPARAM(usize::from(raw)),
            LPARAM(flags as isize),
        )
        .expect("post only to explicitly owned test HWND");
        let mut message = MSG::default();
        assert!(PeekMessageW(&mut message, Some(window.0), kind, kind, PM_REMOVE).as_bool());
        assert_eq!(
            (message.hwnd, message.message, message.wParam.0),
            (window.0, kind, usize::from(raw))
        );
        let observed = if message.message == WM_KEYUP {
            KeyEvent::Up
        } else {
            KeyEvent::Down {
                repeated: message.lParam.0 & (1 << 30) != 0,
            }
        };
        assert_eq!(observed, event);
        policy.key(epoch, KeyCode::new(raw).unwrap(), observed)
    }
}

// Local synthetic WM_* messages only, delivered through the owned HWND queue.
// No global pointer movement, hook or SetCapture. wParam reflects the fixture's
// held left/right button bits (MK_LBUTTON=1, MK_RBUTTON=2).
const LEFT: usize = 1;
const RIGHT: usize = 2;
fn local_pointer(
    window: &Window,
    policy: &mut Overlay,
    epoch: HostEpoch,
    kind: u32,
    buttons: usize,
) -> Route {
    let point = LPARAM((5 << 16) | 4); // positive owned client x=4, y=5
    unsafe {
        PostMessageW(Some(window.0), kind, WPARAM(buttons), point)
            .expect("post pointer event only to explicitly owned test HWND");
        let mut message = MSG::default();
        for _ in 0..64 {
            if !PeekMessageW(&mut message, Some(window.0), kind, kind, PM_REMOVE).as_bool() {
                break;
            }
            // Ignore incidental OS mouse messages to this owned disposable HWND;
            // exercise the exact fixture event, not user/global input.
            if (
                message.hwnd,
                message.message,
                message.wParam.0,
                message.lParam.0,
            ) != (window.0, kind, buttons, point.0)
            {
                continue;
            }
            return match message.message {
                WM_MOUSEMOVE => policy.pointer_motion(epoch),
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP => {
                    let button = if matches!(message.message, WM_LBUTTONDOWN | WM_LBUTTONUP) {
                        PointerButton::Primary
                    } else {
                        PointerButton::Secondary
                    };
                    let event = if matches!(message.message, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
                        KeyEvent::Down { repeated: false }
                    } else {
                        KeyEvent::Up
                    };
                    policy.pointer_button(epoch, button, event)
                }
                _ => panic!("unsupported fixture pointer message"),
            };
        }
    }
    panic!("exact local pointer message was not observed");
}

fn tap(window: &Window, policy: &mut Overlay, epoch: HostEpoch, raw: u8) -> InputDecision {
    let down = local_key(
        window,
        policy,
        epoch,
        raw,
        KeyEvent::Down { repeated: false },
    );
    let up = local_key(window, policy, epoch, raw, KeyEvent::Up);
    assert_eq!(
        up.route, down.route,
        "owned down/up must keep initial route"
    );
    down
}

fn acquire(
    host: &Window,
    policy: &mut Overlay,
    focus: &mut OwnedFocus,
    epoch: HostEpoch,
    sink: &Window,
) -> CaptureToken {
    let decision = tap(host, policy, epoch, TOGGLE);
    assert_eq!(decision.route, Route::Overlay);
    let Some(CaptureAction::Acquire(token)) = decision.actions.capture else {
        panic!("toggle did not request acquisition");
    };
    assert!(
        policy.plan_frame(epoch, frame(1)).is_none(),
        "unconfirmed must not draw"
    );
    assert_eq!(
        focus.apply(CaptureAction::Acquire(token)),
        FocusResult::Acquired(token)
    );
    assert_eq!(unsafe { GetFocus() }, sink.0);
    assert_eq!(
        policy.capture_confirmed(token, true),
        LifecycleActions::default()
    );
    token
}

fn device(window: &Window, layout: Layout) -> (ID3D11Device, ID3D11DeviceContext, IDXGISwapChain1) {
    let (mut d, mut c) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut d),
            None,
            Some(&mut c),
        )
        .expect("actual FL11.0 WARP device");
    }
    let d = d.unwrap();
    let dxgi: IDXGIDevice = d.cast().unwrap();
    let adapter = unsafe { dxgi.GetAdapter() }.unwrap();
    let factory: IDXGIFactory2 = unsafe { adapter.GetParent() }.unwrap();
    let swap = unsafe {
        factory
            .CreateSwapChainForHwnd(
                &d,
                window.0,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: layout.width.get(),
                    Height: layout.height.get(),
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
                },
                None,
                None::<&IDXGIOutput>,
            )
            .expect("actual owned WARP swapchain")
    };
    (d, c.unwrap(), swap)
}

struct Surface {
    texture: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    srv: ID3D11ShaderResourceView,
}
fn surface(device: &ID3D11Device, layout: Layout) -> Surface {
    let (mut texture, mut rtv, mut srv) = (None, None, None);
    unsafe {
        device
            .CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: layout.width.get(),
                    Height: layout.height.get(),
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut texture),
            )
            .unwrap();
        let texture = texture.unwrap();
        device
            .CreateRenderTargetView(&texture, None, Some(&mut rtv))
            .unwrap();
        device
            .CreateShaderResourceView(&texture, None, Some(&mut srv))
            .unwrap();
        Surface {
            texture,
            rtv: rtv.unwrap(),
            srv: srv.unwrap(),
        }
    }
}

fn readback(d: &ID3D11Device, c: &ID3D11DeviceContext, t: &ID3D11Texture2D) -> Vec<u8> {
    // Fixture-only readback. The renderer does not map or read host pixels.
    unsafe {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        t.GetDesc(&mut desc);
        desc.BindFlags = 0;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        d.CreateTexture2D(&desc, None, Some(&mut staging)).unwrap();
        let staging = staging.unwrap();
        c.CopyResource(&staging, t);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .unwrap();
        let row_bytes = (desc.Width * 4) as usize;
        assert!(!mapped.pData.is_null() && mapped.RowPitch as usize >= row_bytes);
        let mut bytes = vec![0; row_bytes * desc.Height as usize];
        for row in 0..desc.Height as usize {
            std::ptr::copy_nonoverlapping(
                mapped
                    .pData
                    .cast::<u8>()
                    .add(row * mapped.RowPitch as usize),
                bytes.as_mut_ptr().add(row * row_bytes),
                row_bytes,
            );
        }
        c.Unmap(&staging, 0);
        bytes
    }
}

fn original_bytes(layout: Layout) -> Vec<u8> {
    BASE.repeat((layout.width.get() * layout.height.get()) as usize)
}

fn initialize(
    context: &ID3D11DeviceContext,
    original: &Surface,
    composed: &Surface,
    layout: Layout,
) -> Vec<u8> {
    let bytes = original_bytes(layout);
    unsafe {
        context.UpdateSubresource(
            &original.texture,
            0,
            None,
            bytes.as_ptr().cast(),
            layout.width.get() * 4,
            0,
        );
        context.CopyResource(&composed.texture, &original.texture);
    }
    bytes
}

#[derive(Debug, PartialEq)]
struct State {
    rtvs: [usize; 8],
    srvs: [usize; 2],
    blend: usize,
    factor: [u32; 4],
    mask: u32,
    raster: usize,
    topology: D3D_PRIMITIVE_TOPOLOGY,
    viewports: Vec<[u32; 6]>,
    scissors: Vec<RECT>,
}
fn identity<T: Interface>(value: Option<&T>) -> usize {
    value.map_or(0, |v| v.cast::<IUnknown>().unwrap().as_raw() as usize)
}
fn state(c: &ID3D11DeviceContext) -> State {
    unsafe {
        let (mut rtvs, mut srvs) = (
            std::array::from_fn::<_, 8, _>(|_| None),
            std::array::from_fn::<_, 2, _>(|_| None),
        );
        c.OMGetRenderTargets(Some(&mut rtvs), None);
        c.PSGetShaderResources(0, Some(&mut srvs));
        let (mut blend, mut factor, mut mask) = (None, [0.0; 4], 0);
        c.OMGetBlendState(Some(&mut blend), Some(&mut factor), Some(&mut mask));
        let raster = c.RSGetState().ok();
        let mut n = 0;
        c.RSGetViewports(&mut n, None);
        assert!(n <= 16);
        let mut viewports = vec![D3D11_VIEWPORT::default(); n as usize];
        if n != 0 {
            c.RSGetViewports(&mut n, Some(viewports.as_mut_ptr()));
        }
        let mut count = 0;
        c.RSGetScissorRects(&mut count, None);
        assert!(count <= 16);
        let mut scissors = vec![RECT::default(); count as usize];
        if count != 0 {
            c.RSGetScissorRects(&mut count, Some(scissors.as_mut_ptr()));
        }
        State {
            scissors,
            rtvs: rtvs.each_ref().map(|v| identity(v.as_ref())),
            srvs: srvs.each_ref().map(|v| identity(v.as_ref())),
            blend: identity(blend.as_ref()),
            factor: factor.map(f32::to_bits),
            mask,
            raster: identity(raster.as_ref()),
            topology: c.IAGetPrimitiveTopology(),
            viewports: viewports
                .iter()
                .map(|v| {
                    [
                        v.TopLeftX, v.TopLeftY, v.Width, v.Height, v.MinDepth, v.MaxDepth,
                    ]
                    .map(f32::to_bits)
                })
                .collect(),
        }
    }
}

fn present(context: &ID3D11DeviceContext, chain: &IDXGISwapChain1, selected: &Surface) {
    unsafe {
        let target: ID3D11Texture2D = chain.GetBuffer(0).expect("actual backbuffer");
        context.CopyResource(&target, &selected.texture);
        drop(target);
        // S_OK required; OCCLUDED is NOT a presented receipt.
        assert_eq!(
            chain.Present(0, DXGI_PRESENT(0)),
            S_OK,
            "actual visible owned Present failed"
        );
        context
            .GetDevice()
            .unwrap()
            .GetDeviceRemovedReason()
            .unwrap();
    }
}

fn assert_panel(bytes: &[u8], original: &[u8], layout: Layout) {
    let scale = ((u32::from(layout.dpi.get()) + 48) / 96).clamp(1, 3) as usize;
    let width = layout.width.get() as usize;
    let pixel = |x: usize, y: usize| (y * width + x) * 4;
    let accent = pixel(10 * scale, 8 * scale);
    assert_eq!(&bytes[accent..accent + 4], &[60, 210, 255, BASE[3]]);
    assert_eq!(&bytes[pixel(1, 1)..pixel(1, 1) + 4], &BASE);
    assert_ne!(
        bytes, original,
        "actual native overlay must change composed pixels"
    );
    // All pixels outside actual ROI, and original alpha everywhere, remain exact.
    for (index, p) in bytes.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(p[3], BASE[3]);
        if index % width >= 360 * scale || index / width >= 228 * scale {
            assert_eq!(p, &original[index * 4..index * 4 + 4]);
        }
    }
}

#[test]
fn actual_owned_hwnd_input_capture_warp_present_resize_and_restore() {
    // Fresh isolated test process/thread; use real physical client coordinates,
    // not DPI-virtualized extents. No changes to the OS/user DPI setting.
    unsafe {
        let previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        assert!(!previous.0.is_null(), "native DPI context unavailable");
    }
    let host = Window::host();
    let prior = host.child(0);
    let sink = host.child(12);
    host.foreground(&prior);
    let layout = host.layout();
    let epoch = HostEpoch::new(1).unwrap();
    let binding = Binding::new(
        KeyCode::new(TOGGLE).unwrap(),
        KeyCode::new(CLOSE).unwrap(),
        KeyCode::new(NEXT).unwrap(),
        KeyCode::new(PREVIOUS).unwrap(),
        KeyCode::new(ACTIVATE).unwrap(),
    )
    .unwrap();
    let mut policy = Overlay::new(binding);
    let mut focus = unsafe { OwnedFocus::attach(host.0, sink.0, epoch) }.unwrap();
    assert!(focus.foreground());
    assert_eq!(
        policy.bind_host(epoch, layout, true),
        Some(LifecycleActions::default())
    );
    let (device, context, chain) = device(&host, layout);
    let mut renderer = unsafe { OverlayRenderer::new(&device, epoch, layout) }.unwrap();
    let original = surface(&device, layout);
    let composed = surface(&device, layout);
    let old_output = surface(&device, layout);
    let old_read = surface(&device, layout);
    let baseline = initialize(&context, &original, &composed, layout);
    let (mut old_raster, mut old_blend) = (None, None);
    unsafe {
        device
            .CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_WIREFRAME,
                    CullMode: D3D11_CULL_FRONT,
                    ScissorEnable: true.into(),
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut old_raster),
            )
            .unwrap();
        device
            .CreateBlendState(
                &D3D11_BLEND_DESC {
                    RenderTarget: [D3D11_RENDER_TARGET_BLEND_DESC {
                        SrcBlend: D3D11_BLEND_ONE,
                        DestBlend: D3D11_BLEND_ZERO,
                        BlendOp: D3D11_BLEND_OP_ADD,
                        SrcBlendAlpha: D3D11_BLEND_ONE,
                        DestBlendAlpha: D3D11_BLEND_ZERO,
                        BlendOpAlpha: D3D11_BLEND_OP_ADD,
                        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
                        ..Default::default()
                    }; 8],
                    ..Default::default()
                },
                Some(&mut old_blend),
            )
            .unwrap();
        context.RSSetState(old_raster.as_ref().unwrap());
        context.RSSetScissorRects(Some(&[RECT {
            left: 2,
            top: 3,
            right: 11,
            bottom: 17,
        }]));
        context.OMSetRenderTargets(
            Some(&[Some(old_output.rtv.clone())]),
            None::<&ID3D11DepthStencilView>,
        );
        context.PSSetShaderResources(
            0,
            Some(&[Some(old_read.srv.clone()), Some(old_read.srv.clone())]),
        );
        context.OMSetBlendState(
            old_blend.as_ref().unwrap(),
            Some(&[0.1, 0.3, 0.5, 0.7]),
            0x5a5a1234,
        );
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_LINESTRIP);
        context.RSSetViewports(Some(&[D3D11_VIEWPORT {
            TopLeftX: 3.0,
            TopLeftY: 7.0,
            Width: 12.0,
            Height: 19.0,
            MinDepth: 0.2,
            MaxDepth: 0.9,
        }]));
    }
    let sentinel = state(&context);
    assert_ne!(sentinel.rtvs[0], 0);
    assert_ne!(sentinel.srvs[0], 0);
    assert_ne!(sentinel.srvs[1], 0);
    assert_ne!(sentinel.raster, 0);
    assert_ne!(sentinel.blend, 0);

    // OFF has no draw plan and must preserve both actual native textures/state.
    assert!(policy.plan_frame(epoch, frame(1)).is_none());
    assert_eq!(
        unsafe { renderer.render(&context, &focus, &policy, None, &composed.rtv) },
        Ok(RenderOutcome::Bypassed)
    );
    present(&context, &chain, &original);
    assert_eq!(readback(&device, &context, &original.texture), baseline);
    assert_eq!(readback(&device, &context, &composed.texture), baseline);
    assert_eq!(state(&context), sentinel);

    assert_eq!(
        local_pointer(&prior, &mut policy, epoch, WM_LBUTTONDOWN, LEFT),
        Route::Host
    );
    let held = local_key(
        &host,
        &mut policy,
        epoch,
        NEXT,
        KeyEvent::Down { repeated: false },
    );
    assert_eq!(held.route, Route::Host);
    let first = acquire(&host, &mut policy, &mut focus, epoch, &sink);
    let held_up = local_key(&sink, &mut policy, epoch, NEXT, KeyEvent::Up);
    assert_eq!(held_up.route, Route::Host);
    // Initial host drag still belongs to the host across opening. A newly
    // started overlay drag remains separately paired across closing.
    assert_eq!(
        local_pointer(&sink, &mut policy, epoch, WM_MOUSEMOVE, LEFT),
        Route::Host
    );
    assert_eq!(
        local_pointer(&sink, &mut policy, epoch, WM_RBUTTONDOWN, LEFT | RIGHT),
        Route::Overlay
    );
    assert_eq!(
        local_pointer(&sink, &mut policy, epoch, WM_LBUTTONUP, RIGHT),
        Route::Host
    );
    assert_eq!(
        local_pointer(&sink, &mut policy, epoch, WM_MOUSEMOVE, RIGHT),
        Route::Overlay
    );
    let superseded = policy.plan_frame(epoch, frame(2)).unwrap();
    let plan = policy.plan_frame(epoch, frame(3)).unwrap();
    assert_eq!(superseded.ticket.capture(), plan.ticket.capture());
    assert_eq!(superseded.layout, plan.layout);
    let mut tampered_focus = plan;
    tampered_focus.focus = Focus::Preset;
    let mut tampered_runtime = plan;
    tampered_runtime.runtime = RuntimeView::Observed(RuntimeSnapshot {
        epoch: RuntimeEpoch::new([1; 16]).unwrap(),
        revision: 1,
        frame: None,
        master_requested: true,
    });
    // These are deliberately invalid supplied documents, not synthetic authoritative
    // runtime telemetry. The actual policy has never observed a runtime peer.
    for rejected in [superseded, tampered_focus, tampered_runtime] {
        assert!(!policy.is_current_render_plan(&rejected));
        assert_eq!(
            unsafe { renderer.render(&context, &focus, &policy, Some(&rejected), &composed.rtv) },
            Err(OverlayRenderError::StalePlan)
        );
        assert_eq!(state(&context), sentinel);
        assert_eq!(readback(&device, &context, &composed.texture), baseline);
        assert_eq!(readback(&device, &context, &original.texture), baseline);
    }
    assert!(policy.is_current_render_plan(&plan));
    assert_eq!(plan.focus, Focus::Master);
    assert_eq!(plan.runtime, RuntimeView::Unavailable);
    let RenderOutcome::Submitted(submission) =
        (unsafe { renderer.render(&context, &focus, &policy, Some(&plan), &composed.rtv) })
            .unwrap()
    else {
        panic!("native draw missing");
    };
    assert_eq!(submission.ticket, plan.ticket);
    assert_eq!(state(&context), sentinel);
    assert_panel(
        &readback(&device, &context, &composed.texture),
        &baseline,
        layout,
    );
    assert_eq!(readback(&device, &context, &original.texture), baseline);
    present(&context, &chain, &composed);
    assert!(policy.finish_frame(
        submission.ticket,
        FrameCompletion::Presented {
            cpu_duration_ns: submission.cpu_duration_ns
        }
    ));
    assert_eq!(
        unsafe { renderer.render(&context, &focus, &policy, Some(&plan), &composed.rtv) },
        Err(OverlayRenderError::StaleFrame)
    );
    assert_eq!(state(&context), sentinel);

    let old_focus = policy.plan_frame(epoch, frame(4)).unwrap();
    assert_eq!(
        old_focus.owned_overlay_cpu.map(|cpu| cpu.duration_ns),
        submission.cpu_duration_ns
    );
    let before_focus_change = readback(&device, &context, &composed.texture);
    let decision = tap(&sink, &mut policy, epoch, NEXT);
    assert_eq!(decision.route, Route::Overlay);
    assert!(!policy.is_current_render_plan(&old_focus));
    assert_eq!(
        unsafe { renderer.render(&context, &focus, &policy, Some(&old_focus), &composed.rtv) },
        Err(OverlayRenderError::StalePlan)
    );
    assert_eq!(state(&context), sentinel);
    assert_eq!(
        readback(&device, &context, &composed.texture),
        before_focus_change
    );
    let next = policy.plan_frame(epoch, frame(5)).unwrap();
    assert_eq!(next.focus, Focus::Preset);
    // F4 was refused and never completed: a superseding plan must not
    // display the earlier F3 duration as though it measured F4.
    assert!(next.owned_overlay_cpu.is_none());
    let stale = next;

    let new_layout = host.resize();
    assert_ne!(new_layout, layout);
    assert!(policy.layout_changed(epoch, new_layout));
    renderer.configure_layout(new_layout).unwrap();
    // Checked retirement/reallocation itself must leave the owned native
    // state intact, before the host's independent swapchain resize.
    assert_eq!(state(&context), sentinel);
    unsafe {
        chain
            .ResizeBuffers(
                0,
                new_layout.width.get(),
                new_layout.height.get(),
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
            .unwrap();
    }
    assert_eq!(
        unsafe { renderer.render(&context, &focus, &policy, Some(&stale), &composed.rtv) },
        Err(OverlayRenderError::StaleLayout)
    );
    assert_eq!(state(&context), sentinel);
    let original = surface(&device, new_layout);
    let composed = surface(&device, new_layout);
    let baseline = initialize(&context, &original, &composed, new_layout);
    let resized = policy.plan_frame(epoch, frame(6)).unwrap();
    let RenderOutcome::Submitted(resized_submission) =
        (unsafe { renderer.render(&context, &focus, &policy, Some(&resized), &composed.rtv) })
            .unwrap()
    else {
        panic!("resized draw missing");
    };
    assert_eq!(resized_submission.ticket, resized.ticket);
    assert_panel(
        &readback(&device, &context, &composed.texture),
        &baseline,
        new_layout,
    );
    assert_eq!(readback(&device, &context, &original.texture), baseline);
    assert_eq!(state(&context), sentinel);
    present(&context, &chain, &composed);
    assert!(policy.finish_frame(
        resized_submission.ticket,
        FrameCompletion::Presented {
            cpu_duration_ns: resized_submission.cpu_duration_ns
        }
    ));

    let close = tap(&sink, &mut policy, epoch, CLOSE)
        .actions
        .capture
        .unwrap();
    assert_eq!(
        close,
        CaptureAction::Release {
            token: first,
            restore_focus: true
        }
    );
    assert_eq!(
        focus.apply(close),
        FocusResult::Released {
            token: first,
            restored_focus: true
        }
    );
    assert_eq!(unsafe { GetFocus() }, prior.0);
    assert_eq!(
        local_pointer(&prior, &mut policy, epoch, WM_MOUSEMOVE, RIGHT),
        Route::Overlay
    );
    assert_eq!(
        local_pointer(&prior, &mut policy, epoch, WM_RBUTTONUP, 0),
        Route::Overlay
    );
    assert_eq!(
        local_pointer(&prior, &mut policy, epoch, WM_MOUSEMOVE, 0),
        Route::Host
    );
    assert_eq!(
        focus.apply(CaptureAction::Acquire(first)),
        FocusResult::Stale
    );
    assert!(policy.plan_frame(epoch, frame(7)).is_none());
    let last_composition = readback(&device, &context, &composed.texture);
    assert_eq!(
        unsafe { renderer.render(&context, &focus, &policy, None, &composed.rtv) },
        Ok(RenderOutcome::Bypassed)
    );
    present(&context, &chain, &original);
    assert_eq!(readback(&device, &context, &original.texture), baseline);
    assert_eq!(
        readback(&device, &context, &composed.texture),
        last_composition
    );
    assert_eq!(state(&context), sentinel);

    let second = acquire(&host, &mut policy, &mut focus, epoch, &sink);
    assert!(second.serial() > first.serial());
    assert_eq!(
        focus.apply(CaptureAction::Acquire(first)),
        FocusResult::Stale
    );
    // Genuine same-host child focus loss, independently observed by the adapter.
    // The logical drag latch is reset, not released via global OS mouse injection.
    assert_eq!(
        local_pointer(&sink, &mut policy, epoch, WM_LBUTTONDOWN, LEFT),
        Route::Overlay
    );
    let same_host_pending = policy.plan_frame(epoch, frame(8)).unwrap();
    unsafe {
        SetFocus(Some(prior.0)).expect("fixture focus moved to another owned child");
        assert_eq!(GetFocus(), prior.0);
    }
    assert!(focus.foreground());
    assert!(!focus.authorizes(second));
    assert!(policy.is_current_render_plan(&same_host_pending));
    assert_eq!(
        unsafe {
            renderer.render(
                &context,
                &focus,
                &policy,
                Some(&same_host_pending),
                &composed.rtv,
            )
        },
        Err(OverlayRenderError::NotFocused)
    );
    assert_eq!(focus.reconcile(), Some(second));
    assert_eq!(focus.reconcile(), None);
    let same_host_loss = policy.capture_lost(second).unwrap();
    assert_eq!(same_host_loss.reset_owned_input, Some(epoch));
    assert_eq!(
        same_host_loss.capture,
        Some(CaptureAction::Release {
            token: second,
            restore_focus: false
        })
    );
    // Native reconcile already consumed the lease: delayed release must not
    // restore or retarget actual prior child focus.
    assert_eq!(
        focus.apply(same_host_loss.capture.unwrap()),
        FocusResult::Stale
    );
    assert_eq!(unsafe { GetFocus() }, prior.0);
    assert_eq!(
        local_pointer(&prior, &mut policy, epoch, WM_MOUSEMOVE, LEFT),
        Route::Host
    );
    assert_eq!(
        local_pointer(&prior, &mut policy, epoch, WM_LBUTTONUP, 0),
        Route::Host
    );
    assert_eq!(
        unsafe {
            renderer.render(
                &context,
                &focus,
                &policy,
                Some(&same_host_pending),
                &composed.rtv,
            )
        },
        Err(OverlayRenderError::StalePlan)
    );
    assert!(policy.plan_frame(epoch, frame(9)).is_none());
    assert_eq!(state(&context), sentinel);
    assert_eq!(
        readback(&device, &context, &composed.texture),
        last_composition
    );

    let third = acquire(&host, &mut policy, &mut focus, epoch, &sink);
    assert!(third.serial() > second.serial());
    assert_eq!(
        focus.apply(CaptureAction::Acquire(second)),
        FocusResult::Stale
    );
    let pending = policy.plan_frame(epoch, frame(10)).unwrap();
    let other = Window::host();
    let other_child = other.child(0);
    other.foreground(&other_child);
    assert!(!focus.foreground() && !focus.authorizes(third));
    // The policy has not yet been notified: independent actual native focus
    // observation must still refuse this otherwise-current plan.
    assert!(policy.is_current_render_plan(&pending));
    assert_eq!(
        unsafe { renderer.render(&context, &focus, &policy, Some(&pending), &composed.rtv) },
        Err(OverlayRenderError::NotFocused)
    );
    assert_eq!(state(&context), sentinel);
    let lost = policy.focus_changed(epoch, false).unwrap();
    assert_eq!(lost.reset_owned_input, Some(epoch));
    assert_eq!(
        lost.capture,
        Some(CaptureAction::Release {
            token: third,
            restore_focus: false
        })
    );
    assert_eq!(
        focus.apply(lost.capture.unwrap()),
        FocusResult::Released {
            token: third,
            restored_focus: false
        }
    );
    assert_eq!(unsafe { GetForegroundWindow() }, other.0);
    assert_eq!(unsafe { GetFocus() }, other_child.0);
    assert_eq!(
        unsafe { renderer.render(&context, &focus, &policy, Some(&pending), &composed.rtv) },
        Err(OverlayRenderError::StalePlan)
    );
    assert!(policy.plan_frame(epoch, frame(11)).is_none());
    assert_eq!(state(&context), sentinel);
    assert_eq!(readback(&device, &context, &original.texture), baseline);
    assert_eq!(
        readback(&device, &context, &composed.texture),
        last_composition
    );
    // Q04 repeated actual foreground loss on only these two live owned
    // windows. Never synthesize Alt+Tab or global input, and never take
    // foreground back from an unrelated application. This single fixture
    // serializes the whole sequence on the same thread/desktop.
    const CYCLES: u64 = 30;
    const HELD_KEY: u8 = 0x41;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(150);
    let mut next_frame = 12u64;
    let mut last_token = third;
    let mut expected_composed = last_composition;
    let (
        mut switches,
        mut restored_closes,
        mut reconciled,
        mut released,
        mut off_presents,
        mut on_presents,
    ) = (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    for cycle in 0..CYCLES {
        assert!(
            std::time::Instant::now() < deadline,
            "bounded owned foreground stress"
        );
        assert_eq!(
            unsafe { GetForegroundWindow() },
            other.0,
            "do not steal another application's foreground"
        );
        assert_eq!(unsafe { GetFocus() }, other_child.0);
        host.foreground(&prior);
        switches += 1;
        assert!(focus.foreground());
        assert_eq!(
            policy.focus_changed(epoch, true),
            Some(LifecycleActions::default())
        );
        assert!(policy.plan_frame(epoch, frame(next_frame)).is_none());
        assert_eq!(
            unsafe { renderer.render(&context, &focus, &policy, None, &composed.rtv) },
            Ok(RenderOutcome::Bypassed)
        );
        if cycle > 0 {
            // Previous cycle intentionally ended with held overlay input.
            // Genuine focus loss reset only our own routes; the later
            // local release on the regained host is not captured.
            assert_eq!(
                local_key(&prior, &mut policy, epoch, HELD_KEY, KeyEvent::Up).route,
                Route::Host
            );
            assert_eq!(
                local_pointer(&prior, &mut policy, epoch, WM_MOUSEMOVE, LEFT),
                Route::Host
            );
            assert_eq!(
                local_pointer(&prior, &mut policy, epoch, WM_LBUTTONUP, 0),
                Route::Host
            );
        }
        let sample = cycle % 5 == 0 || cycle == CYCLES - 1;
        if sample {
            assert_eq!(unsafe { GetForegroundWindow() }, host.0);
            present(&context, &chain, &original);
            off_presents += 1;
            assert_eq!(readback(&device, &context, &original.texture), baseline);
            assert_eq!(
                readback(&device, &context, &composed.texture),
                expected_composed
            );
            assert_eq!(state(&context), sentinel);
        }
        let mut token = acquire(&host, &mut policy, &mut focus, epoch, &sink);
        assert!(token.serial() > last_token.serial());
        assert_eq!(
            focus.apply(CaptureAction::Acquire(last_token)),
            FocusResult::Stale
        );
        assert_eq!(unsafe { GetFocus() }, sink.0);
        if cycle % 10 == 0 {
            // Explicit foreground Close restores the exact own prior child,
            // then a fresh acquisition remains strictly monotonic.
            let close = policy.close(token).unwrap();
            assert_eq!(
                close.capture,
                Some(CaptureAction::Release {
                    token,
                    restore_focus: true
                })
            );
            assert_eq!(
                focus.apply(close.capture.unwrap()),
                FocusResult::Released {
                    token,
                    restored_focus: true
                }
            );
            assert_eq!(unsafe { GetFocus() }, prior.0);
            assert!(policy.plan_frame(epoch, frame(next_frame)).is_none());
            restored_closes += 1;
            let old = token;
            token = acquire(&host, &mut policy, &mut focus, epoch, &sink);
            assert!(token.serial() > old.serial());
            assert_eq!(focus.apply(CaptureAction::Acquire(old)), FocusResult::Stale);
        }
        last_token = token;
        if sample {
            // Real same-generation reconstruction into independent composed
            // backing from unchanged original, then real visible own Present.
            unsafe {
                context.CopyResource(&composed.texture, &original.texture);
            }
            let visible = policy.plan_frame(epoch, frame(next_frame)).unwrap();
            next_frame += 1;
            assert_eq!(visible.ticket.capture(), token);
            assert_eq!(visible.runtime, RuntimeView::Unavailable);
            let RenderOutcome::Submitted(submission) = (unsafe {
                renderer.render(&context, &focus, &policy, Some(&visible), &composed.rtv)
            })
            .unwrap() else {
                panic!("actual repeated overlay draw missing")
            };
            assert_eq!(submission.ticket, visible.ticket);
            expected_composed = readback(&device, &context, &composed.texture);
            assert_panel(&expected_composed, &baseline, new_layout);
            assert_eq!(readback(&device, &context, &original.texture), baseline);
            assert_eq!(state(&context), sentinel);
            assert_eq!(unsafe { GetForegroundWindow() }, host.0);
            present(&context, &chain, &composed);
            on_presents += 1;
            assert!(policy.finish_frame(
                submission.ticket,
                FrameCompletion::Presented {
                    cpu_duration_ns: submission.cpu_duration_ns
                }
            ));
        }
        assert_eq!(
            local_key(
                &sink,
                &mut policy,
                epoch,
                HELD_KEY,
                KeyEvent::Down { repeated: false }
            )
            .route,
            Route::Overlay
        );
        assert_eq!(
            local_key(
                &sink,
                &mut policy,
                epoch,
                HELD_KEY,
                KeyEvent::Down { repeated: true }
            )
            .route,
            Route::Overlay
        );
        assert_eq!(
            local_pointer(&sink, &mut policy, epoch, WM_LBUTTONDOWN, LEFT),
            Route::Overlay
        );
        assert_eq!(
            local_pointer(&sink, &mut policy, epoch, WM_MOUSEMOVE, LEFT),
            Route::Overlay
        );
        let pending = policy.plan_frame(epoch, frame(next_frame)).unwrap();
        next_frame += 1;
        assert_eq!(pending.ticket.capture(), token);
        assert_eq!(
            unsafe { GetForegroundWindow() },
            host.0,
            "actual host still owns foreground"
        );
        assert_eq!(unsafe { GetFocus() }, sink.0);
        other.foreground(&other_child);
        switches += 1;
        assert!(!focus.foreground() && !focus.authorizes(token));
        assert!(policy.is_current_render_plan(&pending));
        assert_eq!(
            unsafe { renderer.render(&context, &focus, &policy, Some(&pending), &composed.rtv) },
            Err(OverlayRenderError::NotFocused)
        );
        // Alternate both real release paths: direct owner focus event and
        // independent native reconciliation of the exact lost lease.
        if cycle % 2 == 0 {
            assert_eq!(focus.reconcile(), Some(token));
            assert_eq!(focus.reconcile(), None);
            let lost = policy.capture_lost(token).unwrap();
            assert_eq!(lost.reset_owned_input, Some(epoch));
            assert_eq!(
                lost.capture,
                Some(CaptureAction::Release {
                    token,
                    restore_focus: false
                })
            );
            assert_eq!(focus.apply(lost.capture.unwrap()), FocusResult::Stale);
            let foreground = policy.focus_changed(epoch, false).unwrap();
            assert!(foreground.capture.is_none());
            assert_eq!(foreground.reset_owned_input, Some(epoch));
            reconciled += 1;
        } else {
            let lost = policy.focus_changed(epoch, false).unwrap();
            assert_eq!(lost.reset_owned_input, Some(epoch));
            assert_eq!(
                lost.capture,
                Some(CaptureAction::Release {
                    token,
                    restore_focus: false
                })
            );
            assert_eq!(
                focus.apply(lost.capture.unwrap()),
                FocusResult::Released {
                    token,
                    restored_focus: false
                }
            );
            assert_eq!(focus.reconcile(), None);
            released += 1;
        }
        assert_eq!(unsafe { GetForegroundWindow() }, other.0);
        assert_eq!(unsafe { GetFocus() }, other_child.0);
        assert_eq!(
            focus.apply(CaptureAction::Acquire(token)),
            FocusResult::Stale
        );
        assert_eq!(
            focus.apply(CaptureAction::Release {
                token,
                restore_focus: true
            }),
            FocusResult::Stale
        );
        assert!(policy.capture_lost(token).is_none());
        assert!(!policy.is_current_render_plan(&pending));
        assert!(!policy.finish_frame(pending.ticket, FrameCompletion::Skipped));
        assert_eq!(
            unsafe { renderer.render(&context, &focus, &policy, Some(&pending), &composed.rtv) },
            Err(OverlayRenderError::StalePlan)
        );
        assert!(policy.plan_frame(epoch, frame(next_frame)).is_none());
        assert_eq!(
            unsafe { renderer.render(&context, &focus, &policy, None, &composed.rtv) },
            Ok(RenderOutcome::Bypassed)
        );
        assert_eq!(
            local_pointer(&host, &mut policy, epoch, WM_MOUSEMOVE, LEFT),
            Route::Unowned
        );
        assert_eq!(unsafe { GetFocus() }, other_child.0);
        assert_eq!(readback(&device, &context, &original.texture), baseline);
        assert_eq!(
            readback(&device, &context, &composed.texture),
            expected_composed
        );
        assert_eq!(state(&context), sentinel);
    }
    assert!(
        std::time::Instant::now() < deadline,
        "bounded owned focus sequence completed too late"
    );
    assert_eq!(
        (
            switches,
            restored_closes,
            reconciled,
            released,
            off_presents,
            on_presents
        ),
        (60, 3, 15, 15, 7, 7)
    );
    drop(focus);
    assert_eq!(unsafe { GetForegroundWindow() }, other.0);
    assert_eq!(unsafe { GetFocus() }, other_child.0);
    // Verified fixture receipt reaches ordinary CI, no raw HWND, timings,
    // input contents or claim of global Alt+Tab or physical display FPS.
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    writeln!(out,"Q04_OWNED_FOCUS_STRESS foreground_switches={switches} restored_owned_closes={restored_closes} native_reconciled={reconciled} owner_released={released} actual_owned_off_present={off_presents} actual_owned_on_present={on_presents} global_input=0").unwrap();
    out.flush().unwrap();
}
