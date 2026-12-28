mod cloud_lab;
mod debug;
mod ipc_ao;
mod ipc_exposure;
mod ipc_peer;
mod preview;
mod scene;
mod surface;
mod swapchain;
#[cfg(test)]
#[path = "../tests/ao_checked_graph/compiler.rs"]
mod test_compiler;

use crate::Options;
use crate::fixture::{FRAMES, HEIGHT, PATCH_H, PATCH_W, WIDTH, row_offset};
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
                Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC},
                DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice,
            },
        },
    },
    core::{Interface, Result as WinResult},
};

fn checked<T>(operation: &str, result: WinResult<T>) -> Result<T, String> {
    result.map_err(|e| format!("{operation}: {e}"))
}

fn output<T>(value: Option<T>, operation: &str) -> Result<T, String> {
    value.ok_or_else(|| format!("{operation}: successful call returned no COM object"))
}

fn descriptor(width: u32, height: u32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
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
    }
}

fn texture(device: &ID3D11Device, desc: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D, String> {
    let mut out = None;
    // SAFETY: single mip, no initial-data pointers, descriptor and COM out slot live through call.
    checked("CreateTexture2D", unsafe {
        device.CreateTexture2D(desc, None, Some(&mut out))
    })?;
    output(out, "CreateTexture2D")
}

fn view(
    device: &ID3D11Device,
    texture: &ID3D11Texture2D,
) -> Result<ID3D11RenderTargetView, String> {
    let mut out = None;
    // SAFETY: the owned render texture is single-sample, typed RGBA8 and RTV-bindable on this device.
    checked("CreateRenderTargetView", unsafe {
        device.CreateRenderTargetView(texture, None, Some(&mut out))
    })?;
    output(out, "CreateRenderTargetView")
}

struct ReadMap<'a> {
    context: &'a ID3D11DeviceContext,
    staging: &'a ID3D11Texture2D,
    data: D3D11_MAPPED_SUBRESOURCE,
}

impl<'a> ReadMap<'a> {
    fn new(context: &'a ID3D11DeviceContext, staging: &'a ID3D11Texture2D) -> Result<Self, String> {
        let mut data = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: this is our CPU_READ staging texture with one subresource; no other active map.
        // The blocking Map is deliberate evidence collection, never part of a game render path.
        checked("Map(READ)", unsafe {
            context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut data))
        })?;
        Ok(Self {
            context,
            staging,
            data,
        })
    }

    fn rows(
        &self,
        size: (u32, u32),
        check: impl FnMut(u32, &[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        self.rows_for_format(size, DXGI_FORMAT_R8G8B8A8_UNORM, check)
    }

    fn rows_for_format(
        &self,
        size: (u32, u32),
        format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
        mut check: impl FnMut(u32, &[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        use windows::Win32::Graphics::Dxgi::Common::{
            DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_R32_UINT, DXGI_FORMAT_R32G32B32A32_FLOAT,
        };
        // Byte width and driver-verified format stay coupled. These are the only fully initialized layouts used.
        let bytes_per_pixel = match format {
            DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_R32_UINT => 4,
            DXGI_FORMAT_R32G32B32A32_FLOAT => 16,
            _ => return Err("unsupported validation format".into()),
        };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: staging is a live texture; the out descriptor is correctly typed and writable.
        unsafe { self.staging.GetDesc(&mut desc) };
        if (desc.Width, desc.Height) != size
            || size.0 == 0
            || size.1 == 0
            || desc.Format != format
            || desc.SampleDesc.Count != 1
        {
            return Err("unexpected mapped texture extent, format, or sample count".into());
        }
        let bytes = (size.0 as usize)
            .checked_mul(bytes_per_pixel)
            .ok_or("row byte count overflow")?;
        if self.data.pData.is_null() {
            return Err("Map returned null pData".into());
        }
        for y in 0..size.1 {
            let offset = row_offset(self.data.RowPitch as usize, y, size.1, bytes)?;
            // SAFETY: GetDesc confirmed the actual texture layout, CopyResource initialized
            // all pixels, and Map remains active. Never form a slice containing driver padding.
            let row = unsafe {
                std::slice::from_raw_parts(self.data.pData.cast::<u8>().add(offset), bytes)
            };
            check(y, row)?;
        }
        Ok(())
    }
}

impl Drop for ReadMap<'_> {
    fn drop(&mut self) {
        // SAFETY: constructed only after successful Map. No borrowed row escapes validate.
        unsafe { self.context.Unmap(self.staging, 0) }
    }
}

fn create_device(
    options: &Options,
) -> Result<
    (
        ID3D11Device,
        ID3D11DeviceContext,
        windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL,
    ),
    String,
> {
    let driver = if options.warp {
        D3D_DRIVER_TYPE_WARP
    } else {
        D3D_DRIVER_TYPE_HARDWARE
    };
    let label = if options.warp { "warp" } else { "hardware" };
    let flags = if options.debug {
        D3D11_CREATE_DEVICE_DEBUG
    } else {
        D3D11_CREATE_DEVICE_FLAG(0)
    };
    let (mut device, mut context, mut level) = (None, None, D3D_FEATURE_LEVEL_11_0);
    // SAFETY: no foreign device or window. Out slots/feature-level slice are valid during creation.
    checked(
        &format!(
            "D3D11CreateDevice(driver={label}, debug_layer={})",
            options.debug
        ),
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                driver,
                HMODULE::default(),
                flags,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut level),
                Some(&mut context),
            )
        },
    )?;
    let device = output(device, "D3D11CreateDevice(device)")?;
    let context = output(context, "D3D11CreateDevice(immediate context)")?;
    Ok((device, context, level))
}

pub(super) fn run(options: Options) -> Result<(), String> {
    if options.owned_ldr_smoke || options.owned_ldr_present_peer.is_some() {
        return swapchain::run_ldr_smoke(options);
    }
    if options.cloud_lab {
        return cloud_lab::run(options);
    }
    if options.ipc_owned {
        return ipc_peer::run(options);
    }
    if options.ipc_owned_ao {
        return ipc_ao::run(options);
    }
    if options.ipc_owned_exposure {
        return ipc_exposure::run(options);
    }
    let destination = options
        .export_scene
        .as_deref()
        .map(crate::export_scene::Destination::new)
        .transpose()?;
    let (device, context, level) = create_device(&options)?;
    let label = if options.warp { "warp" } else { "hardware" };
    let audit = options
        .debug
        .then(|| debug::Audit::new(&device))
        .transpose()?;
    let dxgi: IDXGIDevice = checked("QueryInterface(IDXGIDevice)", device.cast())?;
    // SAFETY: this live DXGI device owns its adapter; windows-rs manages returned COM refs.
    let adapter: IDXGIAdapter1 = checked("GetAdapter", unsafe { dxgi.GetAdapter() })?
        .cast()
        .map_err(|e| format!("QueryInterface(IDXGIAdapter1): {e}"))?;
    // SAFETY: adapter is still owned and windows-rs allocates the correctly typed out descriptor.
    let info = checked("GetDesc1", unsafe { adapter.GetDesc1() })?;
    let name = String::from_utf16_lossy(info.Description.split(|&v| v == 0).next().unwrap_or(&[]));
    let software_adapter = info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;

    let full = descriptor(WIDTH, HEIGHT);
    let render = texture(&device, &full)?;
    let patch = texture(&device, &descriptor(PATCH_W, PATCH_H))?;
    let staging = texture(
        &device,
        &D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..full
        },
    )?;
    let rtv = view(&device, &render)?;
    let ink = view(&device, &patch)?;
    for (index, frame) in FRAMES.into_iter().enumerate() {
        let to_unorm = |bytes: [u8; 4]| bytes.map(|b| f32::from(b) / 255.0);
        // SAFETY: single-threaded immediate context. All objects belong to our device. Copies use
        // distinct, unmapped, compatible subresources. Both fixed marker rectangles fit in render.
        unsafe {
            context.ClearRenderTargetView(&rtv, &to_unorm(frame.base));
            context.ClearRenderTargetView(&ink, &to_unorm(frame.ink));
            context.CopySubresourceRegion(&render, 0, frame.left, frame.top, 0, &patch, 0, None);
            context.CopyResource(&staging, &render);
        }
        ReadMap::new(&context, &staging)?
            .rows((WIDTH, HEIGHT), |y, row| frame.validate_row(y, row))
            .map_err(|e| format!("frame {index}: {e}"))?;
    }
    let swap_receipt = if options.offscreen_only {
        None
    } else {
        Some(swapchain::exercise(&device, &context, &adapter)?)
    };
    let scene_frames = scene::exercise(&device, &context)?;
    let surface_frames = surface::exercise(&device, &context)?;
    let (wet_frames, captures) = surface::lit::exercise(&device, &context, destination.is_some())?;
    let queue_status = if let Some(audit) = audit {
        let before = audit.verify()?;
        format!("clean pre_scope_storage_denied={before}")
    } else {
        "not_requested".to_owned()
    };
    // SAFETY: final query on the still-live device; report failure, not success, on removal.
    checked("GetDeviceRemovedReason", unsafe {
        device.GetDeviceRemovedReason()
    })?;
    println!(
        "PASS offscreen-rgba8 driver={label} adapter={name:?} software_adapter={software_adapter} feature_level={:#x} debug_layer={} d3d11_debug_queue={queue_status} size={WIDTH}x{HEIGHT} frames={} verified_pixels={}",
        level.0,
        options.debug,
        FRAMES.len(),
        WIDTH as usize * HEIGHT as usize * FRAMES.len()
    );
    if let Some(r) = swap_receipt {
        println!(
            "PASS hidden-swapchain driver={label} initial=37x19 suspended_at=0x0 resumed=83x41 frames=2 verified_pixels={} presents={}/{} d3d11_debug_queue={queue_status}",
            r.pixels, r.first_present, r.second_present
        );
    }
    for r in scene_frames {
        println!(
            "PASS scene-depth driver={label} source=synthetic frame={} generation={} size=64x64 camera_x={} previous_frame={} rgba_and_d32_pixels={} clear={} near={} far={} pixel_38_32_rgba={:?} pixel_38_32_depth={:.6} depth=0..1-less near_clip=0.5 far_clip=10 motion=unavailable normals=unavailable",
            r.step.id,
            r.step.generation,
            r.step.eye_x,
            r.step
                .previous
                .map_or_else(|| "none".into(), |(id, _)| id.to_string()),
            r.counts.iter().sum::<u32>(),
            r.counts[0],
            r.counts[1],
            r.counts[2],
            r.witness_rgba,
            r.witness_depth
        );
    }
    for r in surface_frames {
        println!(
            "PASS synthetic-surface driver={label} frame={} previous={} generation={} normal_and_motion_pixels={} background={} no_history={} outside={} disoccluded={} valid={} tilt_normal=[{:.6},{:.6},{:.6}] panel_du_dv=[{:.6},{:.6}] panel_valid={} panel_reason={}",
            r.id,
            r.previous_id
                .map_or_else(|| "none".into(), |id| id.to_string()),
            r.generation,
            r.histogram.iter().sum::<u32>(),
            r.histogram[0],
            r.histogram[1],
            r.histogram[2],
            r.histogram[3],
            r.histogram[4],
            r.tilt[0],
            r.tilt[1],
            r.tilt[2],
            r.panel[0],
            r.panel[1],
            r.panel[2],
            r.panel[3]
        );
    }
    for r in wet_frames {
        r.print(label);
    }
    if let Some(target) = destination {
        target.write(&captures)?;
        println!(
            "PASS synthetic-scene-export frames=3 size=64x64 format=PNG-RGBA8-sRGB orientation=top-left alpha=straight"
        );
    }
    Ok(())
}
