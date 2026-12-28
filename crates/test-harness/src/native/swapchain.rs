mod ldr_smoke;

use super::{ReadMap, checked, descriptor, texture, view};
use std::marker::PhantomData;
use std::rc::Rc;
use windows::{
    Win32::{
        Foundation::{DXGI_STATUS_OCCLUDED, HINSTANCE, HWND, LPARAM, LRESULT, RECT, S_OK, WPARAM},
        Graphics::{
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{HRESULT, IUnknown, Interface, w},
};

const FIRST: (u32, u32) = (37, 19);
const SECOND: (u32, u32) = (83, 41);

struct Window {
    handle: HWND,
    // Creation/destruction and all DXGI operations stay on the one owner thread.
    _same_thread: PhantomData<Rc<()>>,
}

impl Window {
    fn new() -> Result<Self, String> {
        Self::new_owned(FIRST, false)
    }

    fn new_owned(size: (u32, u32), visible: bool) -> Result<Self, String> {
        let ex = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let style = if visible {
            WS_POPUP | WS_CAPTION | WS_SYSMENU
        } else {
            WS_POPUP
        };
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: i32::try_from(size.0).map_err(|_| "unrepresentable window width")?,
            bottom: i32::try_from(size.1).map_err(|_| "unrepresentable window height")?,
        };
        if visible {
            // Fixed nonresize caption, no parent/menu; obtain the actual client
            // extent afterwards rather than assuming the DPI geometry.
            checked("AdjustWindowRectEx", unsafe {
                AdjustWindowRectEx(&mut rect, style, false, ex)
            })?;
        }
        // SAFETY: STATIC is a system class; own top-level window, no parent,
        // custom creation data, activation or WS_VISIBLE. Visible smoke is
        // shown separately only after bundle and native baseline qualification.
        let handle = checked(
            if visible {
                "CreateWindowExW(visible STATIC)"
            } else {
                "CreateWindowExW(hidden STATIC)"
            },
            unsafe {
                CreateWindowExW(
                    ex,
                    w!("STATIC"),
                    if visible {
                        w!("GGE owned final-LDR smoke")
                    } else {
                        w!("GGE owned DXGI fixture")
                    },
                    style,
                    0,
                    0,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    None,
                    None,
                    None,
                    None,
                )
            },
        )?;
        Ok(Self {
            handle,
            _same_thread: PhantomData,
        })
    }

    /// Only the explicit cloud preview uses its own ordinary window class.
    /// Unlike STATIC controls, the default top-level WndProc can receive
    /// actual client clicks and the standard nonclient close hit-test.
    fn new_cloud(size: (u32, u32), visible: bool, instance: HINSTANCE) -> Result<Self, String> {
        let ex = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let style = if visible {
            WS_POPUP | WS_CAPTION | WS_SYSMENU
        } else {
            WS_POPUP
        };
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: i32::try_from(size.0).map_err(|_| "cloud window width")?,
            bottom: i32::try_from(size.1).map_err(|_| "cloud window height")?,
        };
        if visible {
            checked("cloud AdjustWindowRectEx", unsafe {
                AdjustWindowRectEx(&mut rect, style, false, ex)
            })?;
        }
        let handle = checked("CreateWindowExW(owned cloud)", unsafe {
            CreateWindowExW(
                ex,
                w!("GgeOwnedCloudTourWindowV1"),
                w!("GGE owned cloud tour"),
                style,
                0,
                0,
                rect.right - rect.left,
                rect.bottom - rect.top,
                None,
                None,
                Some(instance),
                None,
            )
        })?;
        Ok(Self {
            handle,
            _same_thread: PhantomData,
        })
    }

    fn extent(&self) -> Result<(u32, u32), String> {
        let mut rect = RECT::default();
        // SAFETY: owned HWND and a valid RECT output. GetClientRect returns origin (0,0).
        checked("GetClientRect", unsafe {
            GetClientRect(self.handle, &mut rect)
        })?;
        Ok((
            u32::try_from(rect.right).map_err(|_| "negative client width")?,
            u32::try_from(rect.bottom).map_err(|_| "negative client height")?,
        ))
    }

    fn resize(&self, size: (u32, u32)) -> Result<(), String> {
        let width = i32::try_from(size.0).map_err(|_| "unrepresentable window width")?;
        let height = i32::try_from(size.1).map_err(|_| "unrepresentable window height")?;
        // SAFETY: size change on the calling thread's own hidden undecorated HWND.
        // SetWindowPos sends sizing messages synchronously; do not activate, show or reorder it.
        checked("SetWindowPos", unsafe {
            SetWindowPos(
                self.handle,
                None,
                0,
                0,
                width,
                height,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        })?;
        if self.extent()? != size {
            return Err("requested and observed client extents differ".into());
        }
        Ok(())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: owner-thread-only handle. All swapchain COM refs drop before this owner.
        let _ = unsafe { DestroyWindow(self.handle) };
    }
}

fn chain(
    factory: &IDXGIFactory2,
    device: &ID3D11Device,
    window: &Window,
) -> Result<IDXGISwapChain1, String> {
    chain_for_extent(factory, device, window, FIRST)
}

fn chain_for_extent(
    factory: &IDXGIFactory2,
    device: &ID3D11Device,
    window: &Window,
    expected: (u32, u32),
) -> Result<IDXGISwapChain1, String> {
    let (width, height) = window.extent()?;
    if (width, height) != expected || width == 0 || height == 0 {
        return Err("wrong initial window extent".into());
    }
    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: width,
        Height: height,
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
    // SAFETY: compatible factory/device and our valid hidden HWND; the descriptor describes
    // two single-sample, windowed flip-model buffers. Nothing targets the user's/game window.
    checked("CreateSwapChainForHwnd", unsafe {
        factory.CreateSwapChainForHwnd(device, window.handle, &desc, None, None::<&IDXGIOutput>)
    })
}

struct Binding<'a>(&'a ID3D11DeviceContext);
impl Drop for Binding<'_> {
    fn drop(&mut self) {
        // SAFETY: clear all output bindings on our private immediate context, including on error.
        unsafe {
            self.0
                .OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>)
        }
    }
}

fn frame(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    swap: &IDXGISwapChain1,
    size: (u32, u32),
    color: [u8; 4],
) -> Result<&'static str, String> {
    {
        // SAFETY: buffer zero exists on this live two-buffer swapchain. COM/view/bind/map
        // references live in this block only; ResizeBuffers must never see a retained buffer.
        let back: ID3D11Texture2D = checked("GetBuffer(0)", unsafe { swap.GetBuffer(0) })?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: backbuffer and correctly typed out descriptor remain alive.
        unsafe { back.GetDesc(&mut desc) };
        if (desc.Width, desc.Height) != size || desc.Format != DXGI_FORMAT_R8G8B8A8_UNORM {
            return Err("GetBuffer returned the wrong dimensions or format".into());
        }
        let rtv = view(device, &back)?;
        let staging = texture(
            device,
            &D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..descriptor(size.0, size.1)
            },
        )?;
        // SAFETY: render target belongs to this context's device. Binding guard releases
        // the D3D11 OM reference even if copy validation returns early.
        unsafe {
            context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None::<&ID3D11DepthStencilView>)
        };
        let _binding = Binding(context);
        // SAFETY: valid view, compatible distinct resources with matching observed descriptor;
        // the staging resource is not mapped until after the copy.
        unsafe {
            context.ClearRenderTargetView(&rtv, &color.map(|c| f32::from(c) / 255.0));
            context.CopyResource(&staging, &back);
        }
        ReadMap::new(context, &staging)?.rows(size, |y, row| {
            if let Some(x) = row.as_chunks::<4>().0.iter().position(|p| *p != color) {
                return Err(format!("wrong backbuffer pixel at ({x},{y})"));
            }
            Ok(())
        })?;
    }
    present(swap).map(|(_, status)| status)
}

fn present(swap: &IDXGISwapChain1) -> Result<(HRESULT, &'static str), String> {
    // SAFETY: our own windowed chain; interval 0, no flags, no fullscreen changes.
    let hr = unsafe { swap.Present(0, DXGI_PRESENT(0)) };
    if hr == S_OK {
        Ok((hr, "accepted"))
    } else if hr == DXGI_STATUS_OCCLUDED {
        Ok((hr, "occluded"))
    } else {
        Err(format!("unexpected Present HRESULT 0x{:08X}", hr.0 as u32))
    }
}

// Never pass zero dimensions to ResizeBuffers: DXGI interprets them as auto-size.
// Zero client area means suspended; do not render or present until restored.
fn apply_extent(swap: &IDXGISwapChain1, size: (u32, u32)) -> Result<bool, String> {
    if size.0 == 0 || size.1 == 0 {
        return Ok(false);
    }
    // SAFETY: no backbuffer/view/context binding retained across frame(). Keep buffer count
    // and format, and preserve the original zero flags for this chain.
    checked("ResizeBuffers", unsafe {
        swap.ResizeBuffers(
            0,
            size.0,
            size.1,
            DXGI_FORMAT_UNKNOWN,
            DXGI_SWAP_CHAIN_FLAG(0),
        )
    })?;
    Ok(true)
}

// A private process class, not a subclass, global hook or external window
// procedure. No background brush destroys the presented current client image.
const CLOUD_CANCEL: u32 = WM_APP + 0x31;
unsafe extern "system" fn cloud_window_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }
    if msg == WM_CLOSE {
        // Synchronous close is delivered to our own bounded owner loop;
        // retain the HWND until all native chain references are dropped.
        let _ = unsafe { PostMessageW(Some(hwnd), CLOUD_CANCEL, WPARAM(0), LPARAM(0)) };
        return LRESULT(0);
    }
    // SAFETY: this is our own registered window's ordinary callback.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
struct CloudWindowClass {
    instance: HINSTANCE,
}
impl CloudWindowClass {
    fn new() -> Result<Self, String> {
        let module = checked("cloud window own module", unsafe { GetModuleHandleW(None) })?;
        let instance = HINSTANCE(module.0);
        let cursor = checked("cloud window cursor", unsafe {
            LoadCursorW(None, IDC_ARROW)
        })?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(cloud_window_proc),
            hInstance: instance,
            hCursor: cursor,
            lpszClassName: w!("GgeOwnedCloudTourWindowV1"),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            return Err("failed to register private cloud preview window class".into());
        }
        Ok(Self { instance })
    }
}
impl Drop for CloudWindowClass {
    fn drop(&mut self) {
        // All owned HWNDs/chain references precede this class in drop order.
        let _ = unsafe { UnregisterClassW(w!("GgeOwnedCloudTourWindowV1"), Some(self.instance)) };
    }
}

fn qualify_cloud_backbuffer(
    back: &ID3D11Texture2D,
    device: &IUnknown,
    size: (u32, u32),
) -> Result<(), String> {
    let mut d = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        back.GetDesc(&mut d);
    }
    let actual: ID3D11Device = checked("cloud preview backbuffer device", unsafe {
        back.GetDevice()
    })?;
    let actual: IUnknown = checked("cloud preview backbuffer identity", actual.cast())?;
    if actual != *device
        || (d.Width, d.Height) != size
        || d.Format != DXGI_FORMAT_R8G8B8A8_UNORM
        || d.MipLevels != 1
        || d.ArraySize != 1
        || d.SampleDesc.Count != 1
        || d.SampleDesc.Quality != 0
    {
        return Err("unqualified owned cloud backbuffer".into());
    }
    Ok(())
}

/// D3D11 rotates the buffers behind the logical backbuffer-zero object on
/// this flip-model chain. The one admitted RTV refers to that object for the
/// entire fixed generation; there is no resize or replacement in this owner.
struct CloudPreviewTarget {
    // Declaration order releases the view before the backing resource.
    rtv: ID3D11RenderTargetView,
    back: ID3D11Texture2D,
    successful_creations: u32,
}
impl CloudPreviewTarget {
    fn new(
        device: &ID3D11Device,
        owner: &IUnknown,
        swap: &IDXGISwapChain1,
        size: (u32, u32),
    ) -> Result<Self, String> {
        checked("cloud preview setup device health", unsafe {
            device.GetDeviceRemovedReason()
        })?;
        let back: ID3D11Texture2D = checked("cloud preview setup GetBuffer(0)", unsafe {
            swap.GetBuffer(0)
        })?;
        qualify_cloud_backbuffer(&back, owner, size)?;
        let mut successful_creations = 0u32;
        // The only view creation for this surface generation. Count only the
        // actual successful native CreateRenderTargetView through view().
        let rtv = view(device, &back)?;
        successful_creations += 1;
        let mut desc = D3D11_RENDER_TARGET_VIEW_DESC::default();
        let backing = unsafe {
            rtv.GetDesc(&mut desc);
            checked("cloud preview setup RTV backing", rtv.GetResource())?
        };
        let backing_identity: IUnknown = checked("cloud preview RTV identity", backing.cast())?;
        let back_identity: IUnknown = checked("cloud preview setup buffer identity", back.cast())?;
        if backing_identity != back_identity
            || desc.Format != DXGI_FORMAT_R8G8B8A8_UNORM
            || desc.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE2D
            || unsafe { desc.Anonymous.Texture2D }.MipSlice != 0
        {
            return Err("unqualified cached owned cloud RTV".into());
        }
        checked("cloud preview target device health", unsafe {
            device.GetDeviceRemovedReason()
        })?;
        Ok(Self {
            rtv,
            back,
            successful_creations,
        })
    }

    fn qualify_current(
        &self,
        current: &ID3D11Texture2D,
        device: &IUnknown,
        size: (u32, u32),
    ) -> Result<(), String> {
        qualify_cloud_backbuffer(current, device, size)?;
        let cached: IUnknown = checked("cloud preview cached buffer identity", self.back.cast())?;
        let actual: IUnknown = checked("cloud preview current buffer identity", current.cast())?;
        if cached != actual {
            return Err("owned cloud backbuffer-zero identity changed".into());
        }
        Ok(())
    }
}

/// Exclusive fixed-size owned window/flip chain for the optional cloud
/// preview. Neither a game nor a desktop surface, and no global input hook.
pub(super) struct CloudPreviewSurface {
    // The generation's cached view/backing must drop before the chain, then
    // the chain before its owned HWND, then the window before its class.
    target: CloudPreviewTarget,
    swap: IDXGISwapChain1,
    window: Window,
    _class: CloudWindowClass,
    device: IUnknown,
    size: (u32, u32),
    visible: bool,
}
impl CloudPreviewSurface {
    pub(super) fn new(
        device: &ID3D11Device,
        extent: [u32; 2],
        visible: bool,
    ) -> Result<Self, String> {
        let dxgi: IDXGIDevice = checked("cloud preview IDXGIDevice", device.cast())?;
        let adapter: IDXGIAdapter1 =
            checked("cloud preview GetAdapter", unsafe { dxgi.GetAdapter() })?
                .cast()
                .map_err(|e| format!("cloud preview adapter: {e}"))?;
        let factory: IDXGIFactory2 = checked("cloud preview actual factory", unsafe {
            adapter.GetParent()
        })?;
        let size = (extent[0], extent[1]);
        let class = CloudWindowClass::new()?;
        let window = Window::new_cloud(size, visible, class.instance)?;
        let swap = chain_for_extent(&factory, device, &window, size)?;
        let identity: IUnknown = checked("cloud preview device identity", device.cast())?;
        let target = CloudPreviewTarget::new(device, &identity, &swap, size)?;
        let result = Self {
            target,
            swap,
            window,
            _class: class,
            device: identity,
            size,
            visible,
        };
        result.title(true, false)?;
        Ok(result)
    }
    pub(super) fn show(&self) -> Result<(), String> {
        if self.visible {
            // Explicit optional own window only; do not activate or focus.
            let _ = unsafe { ShowWindow(self.window.handle, SW_SHOWNOACTIVATE) };
            if !unsafe { IsWindowVisible(self.window.handle) }.as_bool() {
                return Err("owned cloud preview did not become visible".into());
            }
        }
        Ok(())
    }
    pub(super) fn title(&self, enabled: bool, active: bool) -> Result<(), String> {
        if !self.visible {
            return Ok(());
        }
        let title = if !enabled {
            w!("GGE clouds OFF | L:on R:off")
        } else if active {
            w!("GGE clouds ON | L:on R:off")
        } else {
            w!("GGE clear ON | L:on R:off")
        };
        checked("owned cloud preview title", unsafe {
            SetWindowTextW(self.window.handle, title)
        })
    }
    /// Service only the bounded posted message batch for this exact HWND.
    /// No foreground activation, global keyboard state, menu/drag modal loop
    /// or arbitrary command dispatch. Own client clicks are explicit controls.
    pub(super) fn poll(&self, enabled: &mut bool) -> Result<bool, String> {
        if !unsafe { IsWindow(Some(self.window.handle)) }.as_bool() {
            return Ok(false);
        }
        let mut msg = MSG::default();
        for _ in 0..64 {
            if !unsafe { PeekMessageW(&mut msg, Some(self.window.handle), 0, 0, PM_REMOVE) }
                .as_bool()
            {
                break;
            }
            if msg.message == WM_CLOSE
                || msg.message == WM_QUIT
                || msg.message == CLOUD_CANCEL
                || (msg.message == WM_SYSCOMMAND && (msg.wParam.0 & 0xFFF0) == SC_CLOSE as usize)
                || (msg.message == WM_NCLBUTTONDOWN && msg.wParam.0 == HTCLOSE as usize)
            {
                return Ok(false);
            }
            match msg.message {
                WM_LBUTTONDOWN | WM_LBUTTONUP => *enabled = true,
                WM_RBUTTONDOWN | WM_RBUTTONUP => *enabled = false,
                WM_PAINT => unsafe {
                    DispatchMessageW(&msg);
                },
                _ => {}
            }
        }
        Ok(self.window.extent()? == self.size
            && (!self.visible || unsafe { IsWindowVisible(self.window.handle) }.as_bool()))
    }
    /// Separate Manager-only caption; the original mouse tour is unchanged.
    pub(super) fn title_manager(&self, requested: bool, active: bool) -> Result<(), String> {
        if !self.visible {
            return Ok(());
        }
        let title = match (requested, active) {
            (false, false) => w!("GGE clouds OFF | Manager"),
            (true, false) => w!("GGE Original (coverage/weather) | Manager"),
            (true, true) => w!("GGE clouds ON | Manager"),
            (false, true) => return Err("unrequested actual cloud Manager route".into()),
        };
        checked("owned cloud Manager preview title", unsafe {
            SetWindowTextW(self.window.handle, title)
        })
    }

    /// The Manager peer alone owns the requested configuration. Ignore
    /// clicks, service only this HWND, and refuse a possibly unprocessed
    /// close/cancel when the bounded message batch is exhausted.
    pub(super) fn poll_manager(&self) -> Result<bool, String> {
        if !unsafe { IsWindow(Some(self.window.handle)) }.as_bool() {
            return Ok(false);
        }
        let mut msg = MSG::default();
        for _ in 0..64 {
            if !unsafe { PeekMessageW(&mut msg, Some(self.window.handle), 0, 0, PM_REMOVE) }
                .as_bool()
            {
                return Ok(self.window.extent()? == self.size
                    && (!self.visible
                        || unsafe { IsWindowVisible(self.window.handle) }.as_bool()));
            }
            if msg.message == WM_CLOSE
                || msg.message == WM_QUIT
                || msg.message == CLOUD_CANCEL
                || (msg.message == WM_SYSCOMMAND && (msg.wParam.0 & 0xFFF0) == SC_CLOSE as usize)
                || (msg.message == WM_NCLBUTTONDOWN && msg.wParam.0 == HTCLOSE as usize)
            {
                return Ok(false);
            }
            if msg.message == WM_PAINT {
                unsafe { DispatchMessageW(&msg) };
            }
        }
        Err("owned cloud Manager message batch exhausted".into())
    }

    pub(super) const fn rtv_creations(&self) -> u32 {
        self.target.successful_creations
    }

    /// The scoped GetBuffer witness must still match the generation's cached
    /// D3D11 logical backbuffer zero, including after Present. The qualified
    /// callback validates the actual RTV backing and rebinds/restores its
    /// native state. Drop the witness and callback borrows before Present;
    /// only the surface's fixed cached pair survives until teardown. The
    /// callback must not retain native COM references.
    pub(super) fn submit(
        &self,
        device: &ID3D11Device,
        draw: impl FnOnce(&ID3D11Texture2D, &ID3D11RenderTargetView) -> Result<(), String>,
    ) -> Result<&'static str, String> {
        let identity: IUnknown = checked("cloud preview submit device", device.cast())?;
        if identity != self.device || self.window.extent()? != self.size {
            return Err("cloud preview surface owner/extent mismatch".into());
        }
        checked("cloud preview submit device health", unsafe {
            device.GetDeviceRemovedReason()
        })?;
        {
            let back: ID3D11Texture2D = checked("cloud preview GetBuffer(0)", unsafe {
                self.swap.GetBuffer(0)
            })?;
            self.target
                .qualify_current(&back, &self.device, self.size)?;
            draw(&back, &self.target.rtv)?;
        }
        let (_, status) = present(&self.swap)?;
        checked("cloud preview post-Present device health", unsafe {
            device.GetDeviceRemovedReason()
        })?;
        Ok(status)
    }
}

pub(super) fn run_ldr_smoke(options: crate::Options) -> Result<(), String> {
    ldr_smoke::run(options)
}

#[cfg(test)]
pub(super) fn exercise_ldr_present_peer() {
    ldr_smoke::exercise_present_peer();
}

pub(super) struct Receipt {
    pub(super) pixels: u32,
    pub(super) first_present: &'static str,
    pub(super) second_present: &'static str,
}

pub(super) fn exercise(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    adapter: &IDXGIAdapter1,
) -> Result<Receipt, String> {
    // SAFETY: use the actual factory of the device's adapter (no mix with an unrelated factory).
    let factory: IDXGIFactory2 =
        checked("GetParent(IDXGIFactory2)", unsafe { adapter.GetParent() })?;
    let window = Window::new()?;
    let swap = chain(&factory, device, &window)?;
    let first_present = frame(device, context, &swap, FIRST, [218, 91, 13, 255])?;
    window.resize((0, 0))?;
    if apply_extent(&swap, window.extent()?)? {
        return Err("zero-area swapchain resize was not suspended".into());
    }
    // SAFETY: read back the still-live chain; suspended state must have kept its old buffers.
    let paused = checked("GetDesc1(after suspend)", unsafe { swap.GetDesc1() })?;
    if (paused.Width, paused.Height) != FIRST {
        return Err("suspended state changed DXGI extent".into());
    }
    window.resize(SECOND)?;
    if !apply_extent(&swap, window.extent()?)? {
        return Err("restored positive extent was skipped".into());
    }
    let second_present = frame(device, context, &swap, SECOND, [31, 74, 199, 255])?;
    Ok(Receipt {
        pixels: FIRST.0 * FIRST.1 + SECOND.0 * SECOND.1,
        first_present,
        second_present,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, native::create_device};
    use windows::core::Interface;

    #[test]
    fn retained_backbuffer_blocks_resize_only_until_its_last_reference_drops() {
        let options = Options {
            warp: true,
            ..Default::default()
        };
        let (device, _context, _) = create_device(&options).unwrap();
        let dxgi: IDXGIDevice = device.cast().unwrap();
        // SAFETY: all COM objects and the hidden HWND below belong to this isolated test device.
        let adapter = unsafe { dxgi.GetAdapter() }.unwrap();
        let factory: IDXGIFactory2 = unsafe { adapter.GetParent() }.unwrap();
        let window = Window::new().unwrap();
        let swap = chain(&factory, &device, &window).unwrap();
        let held: ID3D11Texture2D = unsafe { swap.GetBuffer(0) }.unwrap();
        window.resize(SECOND).unwrap();
        // SAFETY: deliberate documented failure on our own swapchain: DXGI returns INVALID_CALL
        // while one direct buffer reference remains. It must leave the old buffers intact.
        let result = unsafe {
            swap.ResizeBuffers(
                0,
                SECOND.0,
                SECOND.1,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
        };
        assert_eq!(result.unwrap_err().code(), DXGI_ERROR_INVALID_CALL);
        let before = unsafe { swap.GetDesc1() }.unwrap();
        assert_eq!((before.Width, before.Height), FIRST);
        drop(held);
        assert!(apply_extent(&swap, SECOND).unwrap());
        let after = unsafe { swap.GetDesc1() }.unwrap();
        assert_eq!((after.Width, after.Height), SECOND);
    }
}
