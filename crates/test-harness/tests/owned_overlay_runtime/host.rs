//! Private native HWND / presentation helpers. No production renderer modifications.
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

// Deliberate local fixture messages to the actual top-level HOST, never
// the 10x10 focus sink and never OS/global mouse injection. Decode the
// observed signed client LPARAM exactly as an owned message adapter would.
fn local_pointer(window: &Window, kind: u32, point: [i16; 2]) -> (HWND, u32, [i32; 2]) {
    let packed = u32::from(point[0] as u16) | (u32::from(point[1] as u16) << 16);
    unsafe {
        PostMessageW(
            Some(window.0),
            kind,
            WPARAM(usize::from(kind == WM_LBUTTONDOWN || kind == WM_MOUSEMOVE)),
            LPARAM(packed as isize),
        )
        .expect("post only to explicitly owned host mouse fixture");
        let mut message = MSG::default();
        assert!(PeekMessageW(&mut message, Some(window.0), kind, kind, PM_REMOVE).as_bool());
        assert_eq!(
            (message.hwnd, message.message, message.wParam.0),
            (
                window.0,
                kind,
                usize::from(kind == WM_LBUTTONDOWN || kind == WM_MOUSEMOVE)
            )
        );
        let raw = message.lParam.0 as u32;
        let observed = [
            i32::from(raw as u16 as i16),
            i32::from((raw >> 16) as u16 as i16),
        ];
        assert_eq!(observed, point.map(i32::from));
        (message.hwnd, message.message, observed)
    }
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

/// The test drives only this pair of own windows. The runtime peer lives on a
/// different thread/device, with no alias to this immediate context.
pub(super) struct Host {
    renderer: OverlayRenderer,
    focus: OwnedFocus,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    chain: IDXGISwapChain1,
    original: Surface,
    composed: Surface,
    native_state: State,
    layout: Layout,
    epoch: HostEpoch,
    sink: Window,
    prior: Window,
    window: Window,
}
impl Host {
    pub(super) fn new() -> (Self, Overlay) {
        unsafe {
            assert!(
                !SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
                    .is_invalid()
            );
        }
        let window = Window::host();
        let prior = window.child(0);
        let sink = window.child(20);
        window.foreground(&prior);
        let layout = window.layout();
        let epoch = HostEpoch::new(1).unwrap();
        let (device, context, chain) = device(&window, layout);
        let adapter: IDXGIAdapter1 = unsafe { device.cast::<IDXGIDevice>().unwrap().GetAdapter() }
            .unwrap()
            .cast()
            .unwrap();
        assert_ne!(
            unsafe { adapter.GetDesc1().unwrap() }.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32,
            0
        );
        let focus = unsafe { OwnedFocus::attach(window.0, sink.0, epoch) }.unwrap();
        let renderer = unsafe { OverlayRenderer::new(&device, epoch, layout) }.unwrap();
        let original = surface(&device, layout);
        let composed = surface(&device, layout);
        // Independent, real old resources held by native context bindings, never
        // the composed target or the actual original.
        let old_output = surface(&device, layout);
        let old_read = surface(&device, layout);
        unsafe {
            context.ClearRenderTargetView(&old_output.rtv, &[0.25, 0.5, 0.75, 1.]);
            context.ClearRenderTargetView(&old_read.rtv, &[0.75, 0.25, 0.5, 1.]);
            context.OMSetRenderTargets(
                Some(&[Some(old_output.rtv.clone())]),
                None::<&ID3D11DepthStencilView>,
            );
            context.PSSetShaderResources(
                0,
                Some(&[Some(old_read.srv.clone()), Some(old_read.srv.clone())]),
            );
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_LINELIST);
            context.OMSetBlendState(
                None::<&ID3D11BlendState>,
                Some(&[0.125, 0.25, 0.5, 0.75]),
                0x13572468,
            );
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 1.,
                TopLeftY: 2.,
                Width: 16.,
                Height: 12.,
                MinDepth: 0.25,
                MaxDepth: 0.75,
            }]));
            context.RSSetScissorRects(Some(&[RECT {
                left: 1,
                top: 2,
                right: 12,
                bottom: 11,
            }]));
        }
        let native_state = state(&context);
        assert!(native_state.rtvs[0] != 0 && native_state.srvs[0] != 0);
        let binding = Binding::new(
            KeyCode::new(TOGGLE).unwrap(),
            KeyCode::new(CLOSE).unwrap(),
            KeyCode::new(NEXT).unwrap(),
            KeyCode::new(PREVIOUS).unwrap(),
            KeyCode::new(ACTIVATE).unwrap(),
        )
        .unwrap();
        let mut policy = Overlay::new(binding);
        assert_eq!(
            policy.bind_host(epoch, layout, true),
            Some(LifecycleActions::default())
        );
        (
            Self {
                renderer,
                focus,
                device,
                context,
                chain,
                original,
                composed,
                native_state,
                layout,
                epoch,
                sink,
                prior,
                window,
            },
            policy,
        )
    }
    pub(super) fn epoch(&self) -> HostEpoch {
        self.epoch
    }
    pub(super) fn acquire(&mut self, policy: &mut Overlay) -> CaptureToken {
        acquire(
            &self.window,
            policy,
            &mut self.focus,
            self.epoch,
            &self.sink,
        )
    }
    pub(super) fn activate(&self, policy: &mut Overlay) -> Activation {
        let decision = tap(&self.window, policy, self.epoch, ACTIVATE);
        assert_eq!(decision.route, Route::Overlay);
        assert_eq!(decision.actions, LifecycleActions::default());
        decision.activation.expect("actual local activation")
    }

    fn pointer_hit(
        &self,
        policy: &Overlay,
        plan: &RenderPlan,
        kind: u32,
        base: [i32; 2],
    ) -> (u32, Option<PointerHit>) {
        // Fresh owner-observed actual GetClientRect + GetDpiForWindow on
        // every event; scale the test's authored base coordinate only.
        let at_post = self.window.layout();
        let scale = ((u32::from(at_post.dpi.get()) + 48) / 96).clamp(1, 3) as i32;
        let point = base.map(|axis| i16::try_from(axis * scale).unwrap());
        let (window, observed_kind, observed_point) = local_pointer(&self.window, kind, point);
        let actual = self.window.layout();
        let hit =
            self.renderer
                .hit_test_owned(&self.focus, policy, plan, window, actual, observed_point);
        (observed_kind, hit)
    }
    pub(super) fn pointer_primary(
        &self,
        policy: &mut Overlay,
        plan: &RenderPlan,
        base: [i32; 2],
        down: bool,
    ) -> InputDecision {
        let kind = if down { WM_LBUTTONDOWN } else { WM_LBUTTONUP };
        let (observed, hit) = self.pointer_hit(policy, plan, kind, base);
        let event = match observed {
            WM_LBUTTONDOWN => KeyEvent::Down { repeated: false },
            WM_LBUTTONUP => KeyEvent::Up,
            _ => panic!("unexpected local primary event"),
        };
        policy.pointer_primary(self.epoch, event, hit)
    }
    pub(super) fn pointer_motion(
        &self,
        policy: &mut Overlay,
        plan: &RenderPlan,
        base: [i32; 2],
    ) -> Route {
        let (observed, hit) = self.pointer_hit(policy, plan, WM_MOUSEMOVE, base);
        assert_eq!(observed, WM_MOUSEMOVE);
        policy.pointer_motion_at(self.epoch, hit)
    }
    pub(super) fn pointer_leave(&self, policy: &mut Overlay) {
        // Winuser.h WM_MOUSELEAVE (client area), not WM_NCMOUSELEAVE.
        const WM_MOUSELEAVE_CLIENT: u32 = 0x02A3;
        let (window, kind, _) = local_pointer(&self.window, WM_MOUSELEAVE_CLIENT, [0, 0]);
        assert_eq!((window, kind), (self.window.0, WM_MOUSELEAVE_CLIENT));
        policy.pointer_cancel(self.epoch);
    }
    pub(super) fn pointer_click(
        &self,
        policy: &mut Overlay,
        plan: &RenderPlan,
        base: [i32; 2],
    ) -> InputDecision {
        let down = self.pointer_primary(policy, plan, base, true);
        let up = self.pointer_primary(policy, plan, base, false);
        assert_eq!(down.route, Route::Overlay);
        assert_eq!(up.route, down.route);
        assert!(down.activation.is_none());
        assert_eq!(down.actions, LifecycleActions::default());
        up
    }
    pub(super) fn focus_aba(&self, policy: &mut Overlay) {
        assert_eq!(
            tap(&self.window, policy, self.epoch, NEXT).route,
            Route::Overlay
        );
        assert_eq!(
            tap(&self.window, policy, self.epoch, PREVIOUS).route,
            Route::Overlay
        );
    }
    pub(super) fn released(&mut self, actions: LifecycleActions, token: CaptureToken) {
        let action = actions.capture.expect("actual policy focus release");
        assert_eq!(
            action,
            CaptureAction::Release {
                token,
                restore_focus: true
            }
        );
        assert_eq!(
            self.focus.apply(action),
            FocusResult::Released {
                token,
                restored_focus: true
            }
        );
        assert_eq!(unsafe { GetFocus() }, self.prior.0);
    }
    pub(super) fn draw(
        &mut self,
        policy: &mut Overlay,
        number: u64,
    ) -> (Option<RenderPlan>, Vec<u8>) {
        // An actual initialized original is retained, independently copied to
        // the composition target before the overlay's short native render loan.
        let original = initialize(&self.context, &self.original, &self.composed, self.layout);
        let plan = policy.plan_frame(self.epoch, frame(number));
        let outcome = unsafe {
            self.renderer.render(
                &self.context,
                &self.focus,
                policy,
                plan.as_ref(),
                &self.composed.rtv,
            )
        }
        .unwrap();
        // None remains bypass; Some is a single serial render → real native
        // Present → pure finish sequence. No unrelated native getters in it.
        match (plan.as_ref(), outcome) {
            (None, RenderOutcome::Bypassed) => {
                present(&self.context, &self.chain, &self.original);
            }
            (Some(p), RenderOutcome::Submitted(submission)) => {
                assert_eq!(p.ticket, submission.ticket);
                present(&self.context, &self.chain, &self.composed);
                assert!(policy.finish_frame(
                    submission.ticket,
                    FrameCompletion::Presented {
                        cpu_duration_ns: submission.cpu_duration_ns
                    }
                ));
            }
            other => panic!("native overlay admission {other:?}"),
        }
        assert_eq!(state(&self.context), self.native_state);
        assert_eq!(
            readback(&self.device, &self.context, &self.original.texture),
            original
        );
        let composed = readback(&self.device, &self.context, &self.composed.texture);
        if plan.is_some() {
            assert_panel(&composed, &original, self.layout);
        } else {
            assert_eq!(composed, original);
        }
        // Read the full three-cell suffix of MASTER REQ: (12 common cells at
        // 12 base pixels each, starting at x20). The old x20..130 crop was
        // entirely common prefix and y68..75 captured only half of each glyph.
        // Read actual composed native pixels, not a CPU rendering substitute.
        let scale = ((u32::from(self.layout.dpi.get()) + 48) / 96).clamp(1, 3) as usize;
        let row_bytes = self.layout.width.get() as usize * 4;
        let mut label = Vec::new();
        for y in 68 * scale..82 * scale {
            label.extend_from_slice(
                &composed[y * row_bytes + 164 * scale * 4..y * row_bytes + 200 * scale * 4],
            );
        }
        (plan, label)
    }

    /// Independent exact bitmap oracle for the three Master suffixes. Check
    /// every scaled stroke and space in the actual native readback, retaining
    /// the pairwise distinctness assertions in the owner/IPC integration test.
    pub(super) fn assert_master_label(&self, label: &[u8], expected: &[u8; 3]) {
        let scale = ((u32::from(self.layout.dpi.get()) + 48) / 96).clamp(1, 3) as usize;
        let width = 36 * scale;
        assert_eq!(label.len(), width * 14 * scale * 4);
        let glyph = |ch| match ch {
            b'N' => [17u8, 25, 21, 19, 17, 17, 17],
            b'/' => [1, 2, 2, 4, 8, 8, 16],
            b'A' => [14, 17, 17, 31, 17, 17, 17],
            b'O' => [14, 17, 17, 17, 17, 17, 14],
            b'F' => [31, 16, 16, 30, 16, 16, 16],
            b' ' => [0; 7],
            _ => panic!("unexpected Master suffix"),
        };
        let stroke = [235, 242, 248, BASE[3]];
        // Two base columns separating each glyph are always background. The
        // actual fixed focus fill is straight-alpha composited over BASE;
        // permit one RGB quantization unit, but require every blank equal it.
        let background = &label[10 * scale * 4..(10 * scale + 1) * 4];
        assert_eq!(background[3], BASE[3]);
        for (&actual, target) in background[..3].iter().zip([38u8, 69, 90]) {
            assert!(actual.abs_diff(target) <= 1, "actual focused Master fill");
        }
        for y in 0..14 * scale {
            for x in 0..width {
                let (cell, col) = (x / (12 * scale), x % (12 * scale) / (2 * scale));
                let row = y / (2 * scale);
                let ink = col < 5 && glyph(expected[cell])[row] & (1 << (4 - col)) != 0;
                let i = (y * width + x) * 4;
                assert_eq!(
                    &label[i..i + 4],
                    if ink { &stroke } else { background },
                    "actual Master suffix {:?} pixel ({x},{y})",
                    expected
                );
            }
        }
    }
}
