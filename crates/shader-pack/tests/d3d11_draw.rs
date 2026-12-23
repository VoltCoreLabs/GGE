//! Standalone Legacy/D3D11 reference draw. No game, window, shader compiler or SDK at runtime.
//!
//! Windows CI (including a host without FXC): run only this test target:
//! cargo test -p gge-shader-pack --test d3d11_draw -- --nocapture
//! WARP is mandatory. Physical hardware is a separate, opt-in qualification via --ignored.
//! A previously built test executable can run directly on a machine with just D3D11.
//! Point GGE_TEST_BUNDLE at the shipped directory (two DXBCs and manifest.json);
//! if set, a missing or invalid directory fails rather than falling back to the source tree.
//! Readback is deliberately blocking; none of this is a runtime performance measurement.
#![cfg(all(windows, target_arch = "x86_64"))]

use gge_shader_pack::verify_bundle;
use std::{
    env,
    error::Error,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{
                D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
                D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
                D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            },
            Direct3D11::*,
            Dxgi::{
                Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC},
                DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice,
            },
        },
    },
    core::Interface,
};

type Outcome<T> = Result<T, Box<dyn Error>>;
const W: usize = 5;
const H: usize = 3;
const ROW: usize = W * 4;
// Padding contains a color unlike either the source rows or the cleared destination.
const UPLOAD_PITCH: usize = ROW + 8;
type Surface = [[[u8; 4]; W]; H];
const INPUT: Surface = [
    [
        [0, 31, 255, 0],
        [255, 64, 7, 1],
        [1, 127, 254, 128],
        [67, 3, 211, 255],
        [211, 210, 47, 19],
    ],
    [
        [33, 11, 0, 254],
        [16, 190, 255, 127],
        [255, 1, 2, 0],
        [67, 87, 29, 245],
        [130, 255, 13, 64],
    ],
    [
        [225, 27, 83, 195],
        [124, 131, 156, 129],
        [246, 10, 42, 128],
        [47, 245, 35, 3],
        [11, 101, 197, 255],
    ],
];
const CLEAR: Surface = [[[255, 0, 255, 255]; W]; H];

fn desc() -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: W as u32,
        Height: H as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        ..Default::default()
    }
}

fn got<T>(o: Option<T>, operation: &'static str) -> Outcome<T> {
    o.ok_or_else(|| format!("{operation}: no COM output").into())
}

struct MapGuard<'a> {
    ctx: &'a ID3D11DeviceContext,
    staging: &'a ID3D11Texture2D,
}
impl Drop for MapGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: this guard exists only after a successful Map on our sole subresource.
        unsafe { self.ctx.Unmap(self.staging, 0) }
    }
}

fn compare(
    ctx: &ID3D11DeviceContext,
    staging: &ID3D11Texture2D,
    source: &ID3D11Texture2D,
    expected: &Surface,
) -> Outcome<usize> {
    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: source and staging are distinct matching RGBA8 surfaces on our private device;
    // blocking map is only for test readback, not a game-frame or profiling technique.
    unsafe {
        ctx.CopyResource(staging, source);
        ctx.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
    }
    let _guard = MapGuard { ctx, staging };
    let pitch = m.RowPitch as usize;
    if pitch < ROW || m.pData.is_null() {
        return Err("invalid successful read map".into());
    }
    for (y, expected_row) in expected.iter().enumerate() {
        // SAFETY: the source staging resource is W x H RGBA8; y<H; x64 admits u32 pitch*2.
        // Our guard keeps this valid; no padding or bytes after the last row are read.
        let row = unsafe { std::slice::from_raw_parts(m.pData.cast::<u8>().add(y * pitch), ROW) };
        for (x, (got, want)) in row.as_chunks::<4>().0.iter().zip(expected_row).enumerate() {
            if got != want {
                return Err(format!(
                    "pixel ({x},{y}), got {got:?}, expected {want:?}; RowPitch {pitch}"
                )
                .into());
            }
        }
    }
    Ok(pitch)
}

fn draw(driver: D3D_DRIVER_TYPE, label: &str) -> Outcome<()> {
    // Use the verified shipped bytes. No HLSL path, FXC, D3DCompile, or SDK discovery.
    let bundle = env::var_os("GGE_TEST_BUNDLE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/post/reference-sm5")
        });
    let pack = verify_bundle(&bundle)?;
    let (mut dp, mut cp, mut level) = (None, None, D3D_FEATURE_LEVEL_11_0);
    // SAFETY: independent single-threaded device, owned out slots, feature-level slice valid.
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut dp),
            Some(&mut level),
            Some(&mut cp),
        )?;
    }
    let dev = got(dp, "device")?;
    let ctx = got(cp, "context")?;
    let dxgi: IDXGIDevice = dev.cast()?;
    // SAFETY: live device, typed COM references and returned value descriptors.
    let adapter: IDXGIAdapter1 = unsafe { dxgi.GetAdapter()? }.cast()?;
    let info = unsafe { adapter.GetDesc1()? };
    let software = info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
    if driver == D3D_DRIVER_TYPE_HARDWARE && software {
        return Err("software adapter cannot qualify hardware".into());
    }
    let name = String::from_utf16_lossy(info.Description.split(|&v| v == 0).next().unwrap_or(&[]));

    let mut upload = [0xcc; UPLOAD_PITCH * H];
    for (y, row) in INPUT.iter().enumerate() {
        for (x, pixel) in row.iter().enumerate() {
            let i = y * UPLOAD_PITCH + x * 4;
            upload[i..i + 4].copy_from_slice(pixel);
        }
    }
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: upload.as_ptr().cast(),
        SysMemPitch: UPLOAD_PITCH as u32,
        SysMemSlicePitch: 0,
    };
    let src_desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..desc()
    };
    let dst_desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        ..desc()
    };
    let read_desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..desc()
    };
    let (mut src, mut dst, mut staging, mut vs, mut ps) = (None, None, None, None, None);
    // SAFETY: proper descriptor for each separate subresource, full resident source backing
    // including padding (lives through CreateTexture2D), verified stage-matching shader slices.
    unsafe {
        dev.CreateTexture2D(&src_desc, Some(&init), Some(&mut src))?;
        dev.CreateTexture2D(&dst_desc, None, Some(&mut dst))?;
        dev.CreateTexture2D(&read_desc, None, Some(&mut staging))?;
        dev.CreateVertexShader(&pack.fullscreen_vs, None, Some(&mut vs))?;
        dev.CreatePixelShader(&pack.copy_ps, None, Some(&mut ps))?;
    }
    let (src, dst, staging, vs, ps) = (
        got(src, "source")?,
        got(dst, "target")?,
        got(staging, "staging")?,
        got(vs, "vertex shader")?,
        got(ps, "pixel shader")?,
    );
    let (mut srv, mut rtv, mut raster) = (None, None, None);
    let rs = D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_SOLID,
        CullMode: D3D11_CULL_NONE,
        DepthClipEnable: true.into(),
        ..Default::default()
    };
    // SAFETY: default views match typed resource binds; raster descriptor has valid enum values.
    unsafe {
        dev.CreateShaderResourceView(&src, None, Some(&mut srv))?;
        dev.CreateRenderTargetView(&dst, None, Some(&mut rtv))?;
        dev.CreateRasterizerState(&rs, Some(&mut raster))?;
    }
    let srv = got(srv, "SRV")?;
    let rtv = got(rtv, "RTV")?;
    let raster = got(raster, "rasterizer")?;
    let viewport = D3D11_VIEWPORT {
        Width: W as f32,
        Height: H as f32,
        MaxDepth: 1.,
        ..Default::default()
    };
    // SAFETY: target belongs to our device. This distinct sentinel is verified before drawing.
    unsafe {
        ctx.ClearRenderTargetView(&rtv, &[1., 0., 1., 1.]);
    }
    compare(&ctx, &staging, &dst, &CLEAR)?;
    // SAFETY: bound resources are distinct and live through draw. Fresh context: no DS view,
    // input layout/buffers, scissor, geometry/tessellation/compute stage, blending or MSAA.
    // Unbind output and SRV before copying the render target to staging.
    unsafe {
        ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx.VSSetShader(&vs, None);
        ctx.PSSetShader(&ps, None);
        ctx.PSSetShaderResources(0, Some(&[Some(srv)]));
        ctx.RSSetState(&raster);
        ctx.RSSetViewports(Some(&[viewport]));
        ctx.OMSetRenderTargets(Some(&[Some(rtv)]), None::<&ID3D11DepthStencilView>);
        ctx.Draw(3, 0);
        ctx.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
        ctx.PSSetShaderResources(0, Some(&[None]));
    }
    let pitch = compare(&ctx, &staging, &dst, &INPUT)?;
    // SAFETY: final query on the still-live private device.
    unsafe {
        dev.GetDeviceRemovedReason()?;
    }
    println!(
        "PASS driver={label} adapter={name:?} software={software} fl={:#x} fixture={W}x{H} RGBA8_UNORM verified_pixels={} upload_pitch={UPLOAD_PITCH} read_pitch={pitch}",
        level.0,
        W * H
    );
    Ok(())
}

#[test]
fn shipped_sm5_draw_exactly_copies_asymmetric_rgba8_warp() -> Outcome<()> {
    draw(D3D_DRIVER_TYPE_WARP, "WARP")
}

#[test]
#[ignore = "optional qualification on a physical Windows D3D11 adapter; no WARP fallback"]
fn shipped_sm5_draw_exactly_copies_asymmetric_rgba8_hardware() -> Outcome<()> {
    draw(D3D_DRIVER_TYPE_HARDWARE, "hardware")
}
