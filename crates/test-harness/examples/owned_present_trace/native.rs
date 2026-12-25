//! Genuine private D3D11/DXGI calls. Pixel checks are outside the immediately
//! adjacent CPU Present-call timestamps. No displayed frame measurement.
use super::trace::{Driver, FIRST, Metadata, OCCLUDED, Outcome, PLANNED, SECOND, Stop, Trace};
use std::{
    io::{self, Write},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{DXGI_STATUS_OCCLUDED, HMODULE, HWND, RECT},
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        UI::WindowsAndMessaging::*,
    },
    core::Interface,
};

const LIMIT: Duration = Duration::from_secs(60);
#[derive(Debug)]
enum Error {
    Native(i32),
    MissingInterface,
    DriverMismatch,
    State,
    Pixel,
    Trace(&'static str),
}
impl std::fmt::Display for Error {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Native(hr) => write!(out, "native HRESULT {hr:#010x}"),
            Self::Trace(e) => out.write_str(e),
            e => write!(out, "{e:?}"),
        }
    }
}
impl From<windows::core::Error> for Error {
    fn from(v: windows::core::Error) -> Self {
        Self::Native(v.code().0)
    }
}
impl From<&'static str> for Error {
    fn from(v: &'static str) -> Self {
        Self::Trace(v)
    }
}
type Result<T> = std::result::Result<T, Error>;
fn some<T>(v: Option<T>) -> Result<T> {
    v.ok_or(Error::MissingInterface)
}
struct Window(HWND);
impl Window {
    fn new() -> Result<Self> {
        let window = Self(unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                windows::core::w!("STATIC"),
                windows::core::w!("GGE owned Present trace"),
                WS_POPUP,
                0,
                0,
                FIRST[0] as i32,
                FIRST[1] as i32,
                None,
                None,
                None,
                None,
            )
        }?);
        window.set_extent(FIRST)?;
        Ok(window)
    }
    fn set_extent(&self, extent: [u32; 2]) -> Result<()> {
        unsafe {
            SetWindowPos(
                self.0,
                None,
                0,
                0,
                extent[0] as i32,
                extent[1] as i32,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
        }
        let mut r = RECT::default();
        unsafe {
            GetClientRect(self.0, &mut r)?;
        }
        if [r.left, r.top, r.right, r.bottom] != [0, 0, extent[0] as i32, extent[1] as i32] {
            return Err(Error::State);
        }
        Ok(())
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}
struct Owned {
    // Drop the actual swapchain before destroying the HWND; no other ownership.
    chain: IDXGISwapChain1,
    window: Window,
    ctx: ID3D11DeviceContext,
    device: ID3D11Device,
    meta: Metadata,
}
impl Owned {
    fn new(driver: Driver, planned_calls: u32) -> Result<Self> {
        if DXGI_STATUS_OCCLUDED.0 != OCCLUDED {
            return Err(Error::State);
        }
        let (mut device, mut ctx) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                match driver {
                    Driver::Warp => D3D_DRIVER_TYPE_WARP,
                    Driver::Hardware => D3D_DRIVER_TYPE_HARDWARE,
                },
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )?;
        }
        let (device, ctx) = (some(device)?, some(ctx)?);
        let adapter = unsafe {
            device
                .cast::<IDXGIDevice>()?
                .GetAdapter()?
                .cast::<IDXGIAdapter1>()?
        };
        let desc = unsafe { adapter.GetDesc1()? };
        let software = desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
        if software != (driver == Driver::Warp) {
            return Err(Error::DriverMismatch);
        }
        let feature_level = match unsafe { device.GetFeatureLevel() } {
            D3D_FEATURE_LEVEL_11_0 => "11_0",
            D3D_FEATURE_LEVEL_11_1 => "11_1",
            _ => return Err(Error::DriverMismatch),
        };
        let factory: IDXGIFactory2 = unsafe { adapter.GetParent()? };
        let window = Window::new()?;
        let chain = unsafe {
            factory.CreateSwapChainForHwnd(
                &device,
                window.0,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: FIRST[0],
                    Height: FIRST[1],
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
            )?
        };
        unsafe {
            // Independent, real state not involving the swapchain backbuffer.
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_LINELIST);
            ctx.RSSetViewports(Some(&[sentinel()]));
        }
        let owner = Self {
            chain,
            window,
            ctx,
            device,
            meta: Metadata {
                driver,
                software,
                feature_level,
                vendor: desc.VendorId,
                device: desc.DeviceId,
                planned_calls,
            },
        };
        if owner.extent()? != FIRST {
            return Err(Error::State);
        }
        owner.verify_state()?;
        Ok(owner)
    }
    fn extent(&self) -> Result<[u32; 2]> {
        let desc = unsafe { self.chain.GetDesc1()? };
        if desc.Format != DXGI_FORMAT_R8G8B8A8_UNORM {
            return Err(Error::State);
        }
        Ok([desc.Width, desc.Height])
    }
    fn verify_state(&self) -> Result<()> {
        // Independent IA topology and RS viewport witness, not whole-pipeline proof.
        unsafe {
            let mut list = [D3D11_VIEWPORT::default(); 16];
            let mut len = 16;
            self.ctx.RSGetViewports(&mut len, Some(list.as_mut_ptr()));
            if self.ctx.IAGetPrimitiveTopology() != D3D_PRIMITIVE_TOPOLOGY_LINELIST
                || len != 1
                || list[0] != sentinel()
            {
                return Err(Error::State);
            }
        }
        Ok(())
    }
    /// Genuine clear and separate staging readback. All temporary COM backbuffer
    /// refs are released before Present or ResizeBuffers; no timed readback.
    fn prepare(&self, extent: [u32; 2], color: [u8; 4]) -> Result<()> {
        let back: ID3D11Texture2D = unsafe { self.chain.GetBuffer(0)? };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            back.GetDesc(&mut desc);
        }
        if [desc.Width, desc.Height] != extent
            || desc.Format != DXGI_FORMAT_R8G8B8A8_UNORM
            || desc.MipLevels != 1
            || desc.ArraySize != 1
            || desc.SampleDesc.Count != 1
        {
            return Err(Error::State);
        }
        let (mut rtv, mut staging) = (None, None);
        unsafe {
            self.device
                .CreateRenderTargetView(&back, None, Some(&mut rtv))?;
            self.ctx
                .ClearRenderTargetView(&some(rtv)?, &color.map(|c| f32::from(c) / 255.));
            self.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                    ..desc
                },
                None,
                Some(&mut staging),
            )?;
        }
        let staging = some(staging)?;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.ctx.CopyResource(&staging, &back);
            self.ctx
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        }
        struct Unmap<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
        impl Drop for Unmap<'_> {
            fn drop(&mut self) {
                unsafe {
                    self.0.Unmap(self.1, 0);
                }
            }
        }
        let _unmap = Unmap(&self.ctx, &staging);
        let pitch = mapped.RowPitch as usize;
        let width = extent[0] as usize * 4;
        if mapped.pData.is_null()
            || pitch < width
            || pitch
                .checked_mul(extent[1] as usize)
                .is_none_or(|v| v > isize::MAX as usize)
        {
            return Err(Error::Pixel);
        }
        for y in 0..extent[1] as usize {
            // SAFETY: mapped owned one-subresource RGBA8 staging texture,
            // checked actual row pitch; read active bytes only, no padding.
            let row = unsafe {
                std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(y * pitch), width)
            };
            if row.as_chunks::<4>().0.iter().any(|pixel| *pixel != color) {
                return Err(Error::Pixel);
            }
        }
        self.verify_state()?;
        Ok(())
    }
    fn resize(&self, trace: &mut Trace, extent: [u32; 2]) -> Result<()> {
        trace.admit_resize(self.extent()?, extent)?;
        self.window.set_extent(extent)?;
        let base = self.chain.cast::<IDXGISwapChain>()?;
        // SAFETY: exact owned live swapchain; valid fixed positive dimensions,
        // unchanged format/count/flags. Preserve raw HRESULT (the projected
        // Result<()> would collapse other positive native status codes).
        let hr = unsafe {
            (base.vtable().ResizeBuffers)(
                base.as_raw(),
                0,
                extent[0],
                extent[1],
                DXGI_FORMAT_UNKNOWN,
                0,
            )
        };
        let observed = self.extent().ok();
        trace.observe_resize(extent, observed, hr.0)?;
        if trace.stop().is_none() {
            self.verify_state()?;
        }
        Ok(())
    }
    fn suspend(&self, trace: &mut Trace) -> Result<()> {
        let before = self.extent()?;
        trace.admit_suspend_zero(before)?;
        self.window.set_extent([0, 0])?;
        if self.extent()? != before {
            return Err(Error::State);
        }
        // Real zero client, no auto-size ResizeBuffers or Present while suspended.
        trace.suspend_zero(before)?;
        self.verify_state()?;
        Ok(())
    }
    fn present(
        &self,
        trace: &mut Trace,
        pixel_witnesses: &mut u32,
        origin: Instant,
        extent: [u32; 2],
    ) -> Result<()> {
        let attempt = trace.attempts();
        let color = [
            [218, 91, 13, 255],
            [31, 74, 199, 255],
            [201, 17, 99, 255],
            [61, 172, 221, 255],
        ][attempt as usize % 4];
        let ticket = trace.reserve_present(extent)?;
        if let Err(error) = self.prepare(extent, color) {
            trace.cancel_before_call(ticket)?;
            return Err(error);
        }
        // Exactly immediate before/after one real native DXGI call: no readback,
        // trace settlement, queue polling or other work inside these samples.
        let start = Instant::now();
        let hr = unsafe { self.chain.Present(0, DXGI_PRESENT(0)) };
        let end = Instant::now();
        let ns = |value: Instant| value.checked_duration_since(origin).map(|d| d.as_nanos());
        let outcome = trace.complete_present(ticket, ns(start), ns(end), hr.0)?;
        // Independent count of associated successful real pixel checks; never
        // increment for a preparation failure or a reservation without a call.
        *pixel_witnesses = pixel_witnesses.checked_add(1).ok_or(Error::State)?;
        if matches!(outcome, Outcome::Accepted | Outcome::Occluded) && trace.stop().is_none() {
            if let Err(error) = unsafe { self.device.GetDeviceRemovedReason() } {
                trace.abort(Stop::HealthFailed);
                return Err(error.into());
            }
            if let Err(error) = self.verify_state() {
                trace.abort(Stop::Integrity);
                return Err(error);
            }
        }
        Ok(())
    }
}
fn sentinel() -> D3D11_VIEWPORT {
    D3D11_VIEWPORT {
        TopLeftX: 2.,
        TopLeftY: 3.,
        Width: 5.,
        Height: 7.,
        MinDepth: 0.25,
        MaxDepth: 0.75,
    }
}

struct Run {
    trace: Trace,
    meta: Metadata,
    pixel_witnesses: u32,
}
impl Run {
    fn csv(&self, out: &mut impl Write) -> io::Result<()> {
        self.trace.write_csv(out, self.meta, self.pixel_witnesses)
    }
    fn success(&self) -> bool {
        self.trace.stop() == Some(Stop::Complete)
    }
}
fn collect(driver: Driver) -> Result<Run> {
    let owned = Owned::new(driver, PLANNED)?;
    let mut trace = Trace::new(FIRST)?;
    let mut pixel_witnesses = 0;
    let origin = Instant::now();
    for (phase, extent) in [FIRST, FIRST, SECOND].into_iter().enumerate() {
        if origin.elapsed() > LIMIT {
            trace.abort(Stop::Deadline);
            break;
        }
        if phase == 2
            && let Err(error) = owned.suspend(&mut trace)
        {
            eprintln!("owned zero-client boundary: {error}");
            trace.abort(Stop::Integrity);
            break;
        }
        if phase != 0 {
            if let Err(error) = owned.resize(&mut trace, extent) {
                eprintln!("owned resize boundary: {error}");
                trace.abort(Stop::Integrity);
                break;
            }
            if trace.stop().is_some() {
                break;
            }
        }
        for _ in 0..4 {
            if origin.elapsed() > LIMIT {
                trace.abort(Stop::Deadline);
                break;
            }
            if let Err(error) = owned.present(&mut trace, &mut pixel_witnesses, origin, extent) {
                eprintln!("owned Present preparation/qualification: {error}");
                trace.abort(Stop::PreparationFailed);
                break;
            }
            if trace.stop().is_some() {
                break;
            }
        }
        if trace.stop().is_some() {
            break;
        }
    }
    if trace.stop().is_none() {
        if origin.elapsed() > LIMIT {
            trace.abort(Stop::Deadline);
        } else {
            trace.abort(Stop::Complete);
        }
    }
    Ok(Run {
        trace,
        meta: owned.meta,
        pixel_witnesses,
    })
}
pub(super) fn run_cli(driver: Driver) -> std::result::Result<(), &'static str> {
    let run = collect(driver).map_err(|error| {
        eprintln!("owned native setup: {error}");
        "native setup failed before Present"
    })?;
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    run.csv(&mut stdout)
        .and_then(|_| stdout.flush())
        .map_err(|_| "failed to emit raw call receipt")?;
    eprintln!(
        "owned hidden Present API attempts: {}/{}; stop={:?}; no display timing/FPS",
        run.trace.attempts(),
        PLANNED,
        run.trace.stop()
    );
    if run.success() {
        Ok(())
    } else {
        Err("incomplete native call trace; inspect raw statuses")
    }
}

#[cfg(test)]
#[path = "native_tests.rs"]
mod tests;
