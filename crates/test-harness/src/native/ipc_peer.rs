//! Explicit owned offscreen D3D11 submission peer. No game/window injection/launch or external
//! surface. The actual baseline clear/copy frame is submitted even when an unsupported effect
//! is requested; the authoritative config ACK never claims effect application or GPU completion.
use super::{checked, create_device, descriptor, texture, view};
use crate::Options;
use crate::fixture::{FRAMES, HEIGHT, PATCH_H, PATCH_W, WIDTH};
use gge_ipc::runtime::RuntimeOwner;
use gge_ipc::transport::{ConsoleStop, OwnedServer};
use std::time::Duration;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11Texture2D,
};

struct OwnedFrame {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    render: ID3D11Texture2D,
    patch: ID3D11Texture2D,
    render_view: ID3D11RenderTargetView,
    patch_view: ID3D11RenderTargetView,
    index: usize,
}
impl OwnedFrame {
    fn new(options: &Options) -> Result<Self, String> {
        let (device, context, _level) = create_device(options)?;
        let render = texture(&device, &descriptor(WIDTH, HEIGHT))?;
        let patch = texture(&device, &descriptor(PATCH_W, PATCH_H))?;
        let render_view = view(&device, &render)?;
        let patch_view = view(&device, &patch)?;
        Ok(Self {
            device,
            context,
            render,
            patch,
            render_view,
            patch_view,
            index: 0,
        })
    }
    fn submit(&mut self) -> Result<(), String> {
        let frame = FRAMES[self.index];
        let to_unorm = |bytes: [u8; 4]| bytes.map(|v| f32::from(v) / 255.0);
        // SAFETY: single owned immediate context and fixed matching private offscreen resources,
        // no readback or host/game state. Flush submits queued GPU commands, not GPU completion.
        unsafe {
            self.context
                .ClearRenderTargetView(&self.render_view, &to_unorm(frame.base));
            self.context
                .ClearRenderTargetView(&self.patch_view, &to_unorm(frame.ink));
            self.context.CopySubresourceRegion(
                &self.render,
                0,
                frame.left,
                frame.top,
                0,
                &self.patch,
                0,
                None,
            );
            self.context.Flush();
        }
        // SAFETY: live device owned by the same thread. Removed device is failure, not a frame ACK.
        checked("IPC owned GetDeviceRemovedReason", unsafe {
            self.device.GetDeviceRemovedReason()
        })?;
        self.index = (self.index + 1) % FRAMES.len();
        Ok(())
    }
}
fn run_owned(
    options: Options,
    stop_requested: impl Fn() -> bool,
    ready: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let mut rendering = OwnedFrame::new(&options)?;
    let (mut owner, handle) = RuntimeOwner::new().map_err(|e| format!("IPC owner: {e}"))?;
    // First actual baseline submission before advertising the owned peer as ready. Requested
    // intent is adopted by RuntimeOwner at successful submission; effects are unavailable.
    owner
        .submit_frame(|_| rendering.submit())
        .map_err(|e| format!("IPC first owned frame: {e:?}"))?;
    let server = OwnedServer::start(handle).map_err(|e| format!("IPC server: {e}"))?;
    ready()?;
    println!(
        "GGE IPC owned laboratory ready: driver={} scope=owned_harness effects_applied=false; Ctrl+C to stop",
        if options.warp { "warp" } else { "hardware" }
    );
    let result = loop {
        if stop_requested() {
            break Ok(());
        }
        if !server.is_running() {
            break Err("owned IPC worker stopped".into());
        }
        if let Err(error) = owner.submit_frame(|_| rendering.submit()) {
            break Err(format!("IPC owned frame: {error:?}"));
        }
        // Pace CPU after an actual submitted frame. No synthetic timer/frame count and no
        // claimed FPS, GPU completion or VRAM. All IPC I/O is handled by the worker.
        std::thread::sleep(Duration::from_millis(16));
    };
    let stopped = server.stop().map_err(|e| format!("IPC stop: {e}"));
    result?;
    stopped?;
    println!(
        "GGE IPC owned laboratory stopped: submitted_frames={}",
        owner.submitted_frames()
    );
    Ok(())
}
pub(super) fn run(options: Options) -> Result<(), String> {
    let console = ConsoleStop::install().map_err(|e| format!("IPC console: {e}"))?;
    run_owned(options, || console.requested(), || Ok(()))
}

#[cfg(test)]
mod tests;
