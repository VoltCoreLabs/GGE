//! Explicit own native window and independent WARP composition. All events
//! are scalar local messages; the WndProc never calls policy, IPC or D3D11.
use super::bridge::Bridge;
use gge_core::overlay::*;
use gge_gfx_d3d11::overlay_renderer::{FocusResult, OverlayRenderer, OwnedFocus, RenderOutcome};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    num::NonZeroU64,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, RECT, S_OK, WPARAM},
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
                SetThreadDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{GetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent},
            WindowsAndMessaging::*,
        },
    },
    core::{Interface, PCWSTR, w},
};

const TOGGLE: u8 = 0x79; // F10
const READ: u8 = 0x78; // F9
const CLOSE: u8 = 0x1b;
const NEXT: u8 = 0x28;
const PREVIOUS: u8 = 0x26;
const ACTIVATE: u8 = 0x0d;
const EVENTS_LIMIT: usize = 128;
// Winuser.h WM_MOUSELEAVE (0x02A3); the pinned bindings expose this
// message under a separate controls feature, unnecessary for this scalar.
const OWN_MOUSE_LEAVE: u32 = 0x02a3;

#[derive(Clone, Copy)]
struct Event {
    hwnd: HWND,
    msg: u32,
    w: usize,
    l: isize,
}
thread_local! {
    static EVENTS: RefCell<VecDeque<Event>> = RefCell::new(VecDeque::with_capacity(EVENTS_LIMIT));
    static OVERFLOW: Cell<bool> = const { Cell::new(false) };
}
fn enqueue(event: Event) {
    EVENTS.with(|queue| {
        if let Ok(mut queue) = queue.try_borrow_mut()
            && queue.len() < EVENTS_LIMIT
        {
            queue.push_back(event);
        } else {
            OVERFLOW.with(|flag| flag.set(true));
        }
    });
}
fn next_event() -> Option<Event> {
    EVENTS.with(|queue| queue.borrow_mut().pop_front())
}
unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // All windows of this private class are controlled by the local preview.
    // No unsafe reentrant policy/renderer/IPC access in message dispatch.
    let handled = matches!(
        message,
        WM_CLOSE
            | WM_KEYDOWN
            | WM_KEYUP
            | WM_MOUSEMOVE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_MBUTTONDOWN
            | WM_MBUTTONUP
            | WM_XBUTTONDOWN
            | WM_XBUTTONUP
            | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
            | OWN_MOUSE_LEAVE
    );
    if handled
        || matches!(
            message,
            WM_PAINT
                | WM_SETFOCUS
                | WM_KILLFOCUS
                | WM_ACTIVATE
                | WM_ACTIVATEAPP
                | WM_SIZE
                | WM_DPICHANGED
                | WM_CANCELMODE
                | WM_CAPTURECHANGED
                | WM_NCDESTROY
                | WM_SYSKEYDOWN
                | WM_SYSKEYUP
        )
    {
        enqueue(Event {
            hwnd,
            msg: message,
            w: wparam.0,
            l: lparam.0,
        });
    }
    if matches!(message, WM_XBUTTONDOWN | WM_XBUTTONUP) {
        LRESULT(1)
    } else if handled {
        LRESULT(0)
    } else if message == WM_ERASEBKGND {
        LRESULT(1)
    } else {
        // SAFETY: ordinary local HWND default handling (paint validation,
        // native activation, nonclient chrome and OS system keys).
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }
}

fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
struct Dpi(DPI_AWARENESS_CONTEXT);
impl Dpi {
    fn new() -> Result<Self, String> {
        let old =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if old.is_invalid() {
            Err("own native DPI awareness unavailable".into())
        } else {
            Ok(Self(old))
        }
    }
}
impl Drop for Dpi {
    fn drop(&mut self) {
        unsafe {
            let _ = SetThreadDpiAwarenessContext(self.0);
        }
    }
}
struct Class(HINSTANCE);
const CLASS: PCWSTR = w!("GGE_Owned_Overlay_Preview_V1");
impl Class {
    fn new() -> Result<Self, String> {
        let module = unsafe { GetModuleHandleW(None) }.map_err(error)?;
        let instance = HINSTANCE(module.0);
        let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.map_err(error)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance,
            hCursor: cursor,
            lpszClassName: CLASS,
            ..Default::default()
        };
        // SAFETY: class data retained for this call and static name/procedure.
        if unsafe { RegisterClassW(&class) } == 0 {
            return Err("own window class unavailable".into());
        }
        Ok(Self(instance))
    }
}
impl Drop for Class {
    fn drop(&mut self) {
        unsafe {
            let _ = UnregisterClassW(CLASS, Some(self.0));
        }
    }
}
struct Window(HWND);
impl Window {
    fn host(class: &Class) -> Result<Self, String> {
        // SAFETY: our own registered window class, fixed local client only.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLASS,
                w!("GGE standalone owned overlay / WARP - F10 open, F9 observe"),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
                32,
                32,
                1120,
                760,
                None,
                None,
                Some(class.0),
                None,
            )
        }
        .map(Self)
        .map_err(error)
    }
    fn sink(class: &Class, parent: HWND, layout: Layout) -> Result<Self, String> {
        // Dedicated focus child away from the top-left overlay ROI. It is
        // never a pointer coordinate authority and gets no external focus.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLASS,
                w!(""),
                WS_CHILD | WS_VISIBLE,
                (layout.width.get() - 2) as i32,
                (layout.height.get() - 2) as i32,
                1,
                1,
                Some(parent),
                None,
                Some(class.0),
                None,
            )
        }
        .map(Self)
        .map_err(error)
    }
    fn layout(&self) -> Option<Layout> {
        let mut r = RECT::default();
        unsafe {
            GetClientRect(self.0, &mut r).ok()?;
        }
        Layout::new(
            u32::try_from(r.right.checked_sub(r.left)?).ok()?,
            u32::try_from(r.bottom.checked_sub(r.top)?).ok()?,
            u16::try_from(unsafe { GetDpiForWindow(self.0) }).ok()?,
        )
    }
    fn live(&self) -> bool {
        unsafe { IsWindow(Some(self.0)).as_bool() }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        if self.live() {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
}

struct Surface {
    texture: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
}
fn surface(device: &ID3D11Device, layout: Layout) -> Result<Surface, String> {
    let (mut texture, mut rtv) = (None, None);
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
                    BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut texture),
            )
            .map_err(error)?;
        let texture = texture.ok_or("own texture unavailable")?;
        device
            .CreateRenderTargetView(&texture, None, Some(&mut rtv))
            .map_err(error)?;
        Ok(Surface {
            texture,
            rtv: rtv.ok_or("own RTV unavailable")?,
        })
    }
}
fn device(
    window: &Window,
    layout: Layout,
) -> Result<(ID3D11Device, ID3D11DeviceContext, IDXGISwapChain1), String> {
    let (mut device, mut context) = (None, None);
    // SAFETY: new local FL11.0 software device/own immediate context only.
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(error)?;
        let device = device.ok_or("own WARP device unavailable")?;
        let dxgi: IDXGIDevice = device.cast().map_err(error)?;
        let adapter: IDXGIAdapter1 = dxgi.GetAdapter().map_err(error)?.cast().map_err(error)?;
        if adapter.GetDesc1().map_err(error)?.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 {
            return Err("explicit WARP adapter not confirmed".into());
        }
        let factory: IDXGIFactory2 = adapter.GetParent().map_err(error)?;
        let chain = factory
            .CreateSwapChainForHwnd(
                &device,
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
            .map_err(error)?;
        // No Alt+Enter/fullscreen or host/device integration.
        factory
            .MakeWindowAssociation(window.0, DXGI_MWA_NO_ALT_ENTER)
            .map_err(error)?;
        Ok((device, context.ok_or("own context unavailable")?, chain))
    }
}

fn coords(raw: isize) -> [i32; 2] {
    let packed = raw as u32;
    [
        i32::from(packed as u16 as i16),
        i32::from((packed >> 16) as u16 as i16),
    ]
}
fn key(value: u8) -> KeyCode {
    KeyCode::new(value).expect("fixed nonzero local key")
}

struct Host {
    renderer: OverlayRenderer,
    focus: OwnedFocus,
    original: Surface,
    composed: Surface,
    chain: IDXGISwapChain1,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    // Focus and all graphics resources are dropped before the owned windows.
    sink: Window,
    window: Window,
    _class: Class,
    _dpi: Dpi,
    layout: Layout,
    epoch: HostEpoch,
    capture: Option<CaptureToken>,
    foreground: bool,
    last_plan: Option<RenderPlan>,
    frame: u64,
    read_held: bool,
    tracking: bool,
    primary_down: bool,
    title: &'static str,
}

impl Host {
    fn new() -> Result<(Self, Overlay), String> {
        EVENTS.with(|queue| queue.borrow_mut().clear());
        OVERFLOW.with(|flag| flag.set(false));
        let dpi = Dpi::new()?;
        let class = Class::new()?;
        let window = Window::host(&class)?;
        let layout = window.layout().ok_or("own initial layout unavailable")?;
        if layout.width.get() > 2048
            || layout.height.get() > 2048
            || layout.width.get() < 360
            || layout.height.get() < 228
        {
            return Err("owned fixed client extent unsupported".into());
        }
        let sink = Window::sink(&class, window.0, layout)?;
        let epoch = HostEpoch::new(1).expect("single own host epoch");
        let (device, context, chain) = device(&window, layout)?;
        let original = surface(&device, layout)?;
        let composed = surface(&device, layout)?;
        // SAFETY: both private resources are distinct and never bound as
        // scene/foreign resources. The original is initialized only here.
        unsafe {
            context.ClearRenderTargetView(&original.rtv, &[0.10, 0.19, 0.28, 1.0]);
            context.CopyResource(&composed.texture, &original.texture);
            device.GetDeviceRemovedReason().map_err(error)?;
        }
        let focus = unsafe { OwnedFocus::attach(window.0, sink.0, epoch) }.map_err(error)?;
        let renderer = unsafe { OverlayRenderer::new(&device, epoch, layout) }.map_err(error)?;
        let binding = Binding::new(
            key(TOGGLE),
            key(CLOSE),
            key(NEXT),
            key(PREVIOUS),
            key(ACTIVATE),
        )
        .expect("distinct local bindings");
        let mut policy = Overlay::new_master_only(binding);
        // Actual native activation, never SetForegroundWindow or global input.
        unsafe {
            let _ = ShowWindow(window.0, SW_SHOW);
        }
        let foreground = focus.foreground() && window.layout() == Some(layout);
        policy
            .bind_host(epoch, layout, foreground)
            .ok_or("own host refused")?;
        Ok((
            Self {
                renderer,
                focus,
                original,
                composed,
                chain,
                context,
                device,
                sink,
                window,
                _class: class,
                _dpi: dpi,
                layout,
                epoch,
                capture: None,
                foreground,
                last_plan: None,
                frame: 0,
                read_held: false,
                tracking: false,
                primary_down: false,
                title: "",
            },
            policy,
        ))
    }

    fn lifecycle(&mut self, policy: &mut Overlay, bridge: &mut Bridge, actions: LifecycleActions) {
        if actions.reset_owned_input == Some(self.epoch) {
            self.last_plan = None;
            self.read_held = false;
            self.primary_down = false;
        }
        let Some(action) = actions.capture else {
            return;
        };
        match action {
            CaptureAction::Acquire(token) => {
                let acquired = self.focus.apply(action) == FocusResult::Acquired(token);
                if acquired {
                    self.capture = Some(token);
                    self.last_plan = None;
                    bridge.retire_view();
                }
                let completion = policy.capture_confirmed(token, acquired);
                if let Some(release) = completion.capture {
                    let _ = self.focus.apply(release);
                    if self.capture == Some(token) {
                        self.capture = None;
                    }
                    bridge.retire_view();
                    self.last_plan = None;
                }
            }
            CaptureAction::Release { token, .. } => {
                let _ = self.focus.apply(action);
                if self.capture == Some(token) {
                    self.capture = None;
                    self.last_plan = None;
                    bridge.retire_view();
                }
            }
        }
    }
    fn lose_capture(&mut self, policy: &mut Overlay, bridge: &mut Bridge) {
        if let Some(token) = self.capture {
            if let Some(actions) = policy.capture_lost(token) {
                self.lifecycle(policy, bridge, actions);
            }
            self.capture = None;
        }
        self.last_plan = None;
        self.read_held = false;
        self.primary_down = false;
        bridge.retire_view();
    }
    fn cancel_input(&mut self, policy: &mut Overlay, bridge: &mut Bridge) {
        if let Some(token) = self.auth_capture()
            && let Some(actions) = policy.cancel_master_input(token)
        {
            self.lifecycle(policy, bridge, actions);
        } else {
            self.lose_capture(policy, bridge);
        }
    }
    fn reconcile(&mut self, policy: &mut Overlay, bridge: &mut Bridge) -> Result<bool, String> {
        if !self.window.live() || !self.sink.live() {
            return Err("own native window retired".into());
        }
        let mut changed = false;
        let foreground = self.focus.foreground() && self.window.layout() == Some(self.layout);
        if self.focus.reconcile().is_some() {
            self.lose_capture(policy, bridge);
            changed = true;
        }
        if foreground != self.foreground {
            self.foreground = foreground;
            if let Some(actions) = policy.focus_changed(self.epoch, foreground) {
                self.lifecycle(policy, bridge, actions);
            }
            if !foreground {
                self.lose_capture(policy, bridge);
            }
            changed = true;
        }
        Ok(changed)
    }
    fn auth_capture(&self) -> Option<CaptureToken> {
        self.capture.filter(|token| {
            self.focus.authorizes(*token) && self.window.layout() == Some(self.layout)
        })
    }
    fn decision(
        &mut self,
        policy: &mut Overlay,
        bridge: &mut Bridge,
        decision: InputDecision,
    ) -> Result<(), String> {
        self.lifecycle(policy, bridge, decision.actions);
        if let Some(activation) = decision.activation
            && self.auth_capture().is_some()
        {
            bridge.activate(policy, activation)?;
        }
        Ok(())
    }
    fn hit(&self, policy: &Overlay, point: [i32; 2]) -> Option<PointerHit> {
        let plan = self.last_plan.as_ref()?;
        let actual = self.window.layout()?;
        self.renderer
            .hit_test_owned(&self.focus, policy, plan, self.window.0, actual, point)
    }
    fn track(&mut self) -> bool {
        if self.tracking {
            return true;
        }
        let mut event = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.window.0,
            dwHoverTime: 0,
        };
        // SAFETY: our exact owned host only; does not take global capture.
        self.tracking = unsafe { TrackMouseEvent(&mut event) }.is_ok();
        self.tracking
    }

    /// Returns true on a native request to close the standalone window.
    fn event(
        &mut self,
        policy: &mut Overlay,
        bridge: &mut Bridge,
        event: Event,
    ) -> Result<bool, String> {
        let host = event.hwnd == self.window.0;
        let sink = event.hwnd == self.sink.0;
        if !host && !sink {
            return Ok(false);
        }
        if event.msg == WM_CLOSE || event.msg == WM_NCDESTROY {
            return Ok(true);
        }
        // A real loss/extent-change edge retires the old capture even if
        // a later queued native event already restored the same state.
        let activation_lost = host
            && ((event.msg == WM_ACTIVATEAPP && event.w == 0)
                || (event.msg == WM_ACTIVATE && event.w & 0xffff == 0));
        let changed_extent = host
            && ((event.msg == WM_SIZE
                && coords(event.l)
                    != [
                        self.layout.width.get() as i32,
                        self.layout.height.get() as i32,
                    ])
                || (event.msg == WM_DPICHANGED && event.w as u16 != self.layout.dpi.get()));
        if (sink && event.msg == WM_KILLFOCUS) || activation_lost || changed_extent {
            self.lose_capture(policy, bridge);
        }
        self.reconcile(policy, bridge)?;
        if matches!(
            event.msg,
            WM_CANCELMODE | WM_CAPTURECHANGED | WM_SYSKEYDOWN | WM_SYSKEYUP
        ) {
            policy.pointer_cancel(self.epoch);
            self.cancel_input(policy, bridge);
            return Ok(false);
        }
        if host && event.msg == OWN_MOUSE_LEAVE {
            self.tracking = false;
            policy.pointer_cancel(self.epoch);
            if self.primary_down || bridge.busy() {
                self.cancel_input(policy, bridge);
            }
            self.primary_down = false;
            return Ok(false);
        }
        if !self.foreground || self.window.layout() != Some(self.layout) {
            return Ok(false);
        }
        if matches!(event.msg, WM_KEYDOWN | WM_KEYUP) {
            let focus = unsafe { GetFocus() };
            if focus != event.hwnd || (self.capture.is_some() && self.auth_capture().is_none()) {
                if self.capture.is_some() {
                    self.lose_capture(policy, bridge);
                }
                return Ok(false);
            }
            let Some(code) = u8::try_from(event.w).ok().and_then(KeyCode::new) else {
                return Ok(false);
            };
            let raw = event.w as u8;
            let key_event = if event.msg == WM_KEYUP {
                KeyEvent::Up
            } else {
                KeyEvent::Down {
                    repeated: event.l & (1 << 30) != 0,
                }
            };
            let fresh_read =
                raw == READ && key_event == (KeyEvent::Down { repeated: false }) && !self.read_held;
            if raw == READ {
                self.read_held = key_event != KeyEvent::Up;
            }
            let decision = policy.key(self.epoch, code, key_event);
            self.decision(policy, bridge, decision)?;
            if fresh_read
                && decision.route == Route::Overlay
                && let Some(token) = self.auth_capture()
            {
                bridge.read(policy, token)?;
            }
        } else if host {
            match event.msg {
                WM_MOUSEMOVE => {
                    let hit = self
                        .track()
                        .then(|| self.hit(policy, coords(event.l)))
                        .flatten();
                    if event.w & !1 != 0 {
                        policy.pointer_cancel(self.epoch);
                    }
                    let _ = policy.pointer_motion_at(self.epoch, hit);
                }
                WM_LBUTTONDOWN | WM_LBUTTONUP => {
                    let down = event.msg == WM_LBUTTONDOWN;
                    let tracked = self.track();
                    let no_chord = event.w & !1 == 0;
                    let hit = (tracked && no_chord && self.auth_capture().is_some())
                        .then(|| self.hit(policy, coords(event.l)))
                        .flatten();
                    let key_event = if down {
                        KeyEvent::Down {
                            repeated: self.primary_down,
                        }
                    } else {
                        KeyEvent::Up
                    };
                    self.primary_down = down;
                    let decision = policy.pointer_primary(self.epoch, key_event, hit);
                    self.decision(policy, bridge, decision)?;
                }
                WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN
                | WM_XBUTTONUP => {
                    let button = match event.msg {
                        WM_RBUTTONDOWN | WM_RBUTTONUP => PointerButton::Secondary,
                        WM_MBUTTONDOWN | WM_MBUTTONUP => PointerButton::Middle,
                        _ if event.w >> 16 == 1 => PointerButton::Extra1,
                        _ if event.w >> 16 == 2 => PointerButton::Extra2,
                        _ => {
                            policy.pointer_cancel(self.epoch);
                            return Ok(false);
                        }
                    };
                    let key_event =
                        if matches!(event.msg, WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP) {
                            KeyEvent::Up
                        } else {
                            KeyEvent::Down { repeated: false }
                        };
                    let _ = policy.pointer_button(self.epoch, button, key_event);
                }
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => policy.pointer_cancel(self.epoch),
                _ => {}
            }
        }
        Ok(false)
    }

    fn caption(&mut self, bridge: &Bridge) -> Result<(), String> {
        let status = if self.window.layout() != Some(self.layout) {
            "Client/DPI changed; standalone view suspended"
        } else if self.capture.is_none() {
            "F10 opens local overlay; F9 reads explicit peer"
        } else {
            bridge.caption()
        };
        if status != self.title {
            let title: Vec<u16> = format!("GGE standalone owned overlay / WARP - {status}")
                .encode_utf16()
                .chain([0])
                .collect();
            // SAFETY: exact own HWND; closed static status, bounded NUL-terminated text.
            unsafe { SetWindowTextW(self.window.0, PCWSTR(title.as_ptr())) }.map_err(error)?;
            self.title = status;
        }
        Ok(())
    }
    fn draw(&mut self, policy: &mut Overlay) -> Result<(), String> {
        self.last_plan = None;
        if self.window.layout() != Some(self.layout) {
            return Ok(());
        }
        self.frame = self.frame.checked_add(1).ok_or("owned frame exhausted")?;
        let frame = NonZeroU64::new(self.frame).ok_or("invalid owned frame")?;
        let plan = policy.plan_frame(self.epoch, frame);
        let selected = match plan.as_ref() {
            None => {
                // True overlay OFF path: original is preserved.
                if unsafe {
                    self.renderer.render(
                        &self.context,
                        &self.focus,
                        policy,
                        None,
                        &self.composed.rtv,
                    )
                }
                .map_err(error)?
                    != RenderOutcome::Bypassed
                {
                    return Err("wrong local bypass".into());
                }
                &self.original.texture
            }
            Some(plan) => {
                // SAFETY: distinct initialized own texture, no interleaved
                // context use or output binding before the guarded pass.
                unsafe {
                    self.context
                        .CopyResource(&self.composed.texture, &self.original.texture);
                }
                let outcome = unsafe {
                    self.renderer.render(
                        &self.context,
                        &self.focus,
                        policy,
                        Some(plan),
                        &self.composed.rtv,
                    )
                };
                match outcome {
                    Ok(RenderOutcome::Submitted(submission))
                        if submission.ticket == plan.ticket =>
                    {
                        let presented = self.present(&self.composed.texture);
                        let accepted = matches!(&presented, Ok(true))
                            && self.auth_capture() == Some(plan.ticket.capture());
                        let completion = if accepted {
                            FrameCompletion::Presented {
                                cpu_duration_ns: submission.cpu_duration_ns,
                            }
                        } else {
                            FrameCompletion::Skipped
                        };
                        if !policy.finish_frame(submission.ticket, completion) {
                            return Err("own frame settlement refused".into());
                        }
                        presented?;
                        if accepted {
                            self.last_plan = Some(*plan);
                        }
                        return Ok(());
                    }
                    Ok(_) => {
                        let _ = policy.finish_frame(plan.ticket, FrameCompletion::Skipped);
                        return Err("wrong local overlay submission".into());
                    }
                    Err(e) => {
                        let _ = policy.finish_frame(plan.ticket, FrameCompletion::Skipped);
                        return Err(error(e));
                    }
                }
            }
        };
        self.present(selected)?;
        Ok(())
    }
    fn present(&self, texture: &ID3D11Texture2D) -> Result<bool, String> {
        // SAFETY: only actual own fixed swapchain and same-device initialized
        // source. No readback, query, game surface or foreign native state.
        unsafe {
            let target: ID3D11Texture2D = self.chain.GetBuffer(0).map_err(error)?;
            self.context.CopyResource(&target, texture);
            drop(target);
            let result = self.chain.Present(0, DXGI_PRESENT(0));
            self.device.GetDeviceRemovedReason().map_err(error)?;
            if result.is_err() {
                return Err(error(result));
            }
            Ok(result == S_OK)
        }
    }
}

pub(super) fn run() -> Result<(), String> {
    let (mut host, mut policy) = Host::new()?;
    // Declared after native host so even error-path Drop joins the worker
    // before native focus/context/device/HWND teardown.
    let mut bridge = Bridge::new()?;
    let mut changed = true;
    'window: loop {
        if OVERFLOW.with(|flag| flag.get()) {
            return Err("owned native event queue overflow".into());
        }
        for _ in 0..EVENTS_LIMIT {
            let mut message = MSG::default();
            if !unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                break;
            }
            if message.message == WM_QUIT {
                break 'window;
            }
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            if OVERFLOW.with(|flag| flag.get()) {
                return Err("owned native event queue overflow".into());
            }
            while let Some(event) = next_event() {
                changed = true;
                if host.event(&mut policy, &mut bridge, event)? {
                    break 'window;
                }
            }
        }
        // Synchronous focus handoffs can also have queued local messages.
        while let Some(event) = next_event() {
            changed = true;
            if host.event(&mut policy, &mut bridge, event)? {
                break 'window;
            }
        }
        changed |= host.reconcile(&mut policy, &mut bridge)?;
        let (settled, actions) = bridge.poll(&mut policy, host.epoch, host.auth_capture())?;
        if let Some(actions) = actions {
            host.lifecycle(&mut policy, &mut bridge, actions);
        }
        changed |= settled;
        changed |= host.reconcile(&mut policy, &mut bridge)?;
        if changed {
            host.caption(&bridge)?;
            host.draw(&mut policy)?;
            changed = false;
        }
        // Only local message/result servicing, not periodic endpoint reads or
        // periodic rendering. A new frame requires an actual event/result.
        std::thread::sleep(Duration::from_millis(10));
    }
    if let Some(actions) = policy.remove_host(host.epoch) {
        host.lifecycle(&mut policy, &mut bridge, actions);
    }
    bridge.stop();
    Ok(())
}
