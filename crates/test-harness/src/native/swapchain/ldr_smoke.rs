//! Explicit standalone known final-LDR source. No game/desktop capture, IPC,
//! runtime compiler, external file output or presentation-rate measurement.
mod present_peer;

use super::{Window, chain_for_extent, present};
use crate::{
    Options,
    native::{ReadMap, checked, create_device, descriptor, output, texture},
};
use gge_gfx_d3d11::{
    host_events::Subject,
    owned_color_bridge::{
        Choice, ColorFrame, ColorMeaning, LdrGain, LdrGainSetup, OwnedColorBridge,
    },
};
use gge_shader_pack::{sha256_hex, verify_ldr_gain_owned_bundle};
use std::{
    io::Write,
    num::NonZeroU64,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Graphics::{
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        UI::WindowsAndMessaging::*,
    },
    core::{HRESULT, IUnknown, Interface, PCWSTR, w},
};

const REQUESTED: (u32, u32) = (384, 216);
const COLORS: [[u8; 4]; 12] = [
    [0, 0, 0, 255],
    [1, 5, 10, 1],
    [10, 11, 12, 17],
    [13, 15, 20, 87],
    [32, 64, 127, 128],
    [190, 254, 255, 255],
    [255, 255, 255, 7],
    [14, 7, 21, 254],
    [200, 180, 144, 42],
    [8, 9, 10, 76],
    [251, 120, 31, 200],
    [111, 127, 128, 100],
];

#[derive(Clone, Copy)]
enum Phase {
    Before,
    Gain,
    After,
}
impl Phase {
    fn name(self) -> &'static str {
        match self {
            Self::Before => "off_before",
            Self::Gain => "gain",
            Self::After => "off_after",
        }
    }
    fn title(self) -> PCWSTR {
        match self {
            Self::Before => w!("GGE owned LDR smoke - OFF / original"),
            Self::Gain => w!("GGE owned LDR smoke - display-linear gain"),
            Self::After => w!("GGE owned LDR smoke - OFF / restored"),
        }
    }
    fn active(self) -> bool {
        matches!(self, Self::Gain)
    }
    fn choice(self) -> Choice {
        if self.active() {
            Choice::LdrGain
        } else {
            Choice::Off
        }
    }
}

fn chart(size: (u32, u32)) -> Result<Vec<u8>, String> {
    let (width, height) = size;
    if !(64..=1024).contains(&width) || !(64..=1024).contains(&height) {
        return Err("owned LDR smoke client extent outside 64..1024".into());
    }
    let mut bytes = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            bytes.extend_from_slice(&COLORS[((y * 3 / height) * 4 + x * 4 / width) as usize]);
        }
    }
    Ok(bytes)
}

fn readback(
    context: &ID3D11DeviceContext,
    staging: &ID3D11Texture2D,
    source: &ID3D11Texture2D,
    size: (u32, u32),
) -> Result<Vec<u8>, String> {
    // Owner diagnostics only. Known distinct ordinary RGBA8 full copy, then
    // exact raw mapped rows (never driver padding or a screen capture).
    unsafe {
        context.CopyResource(staging, source);
    }
    let mut bytes = Vec::with_capacity((size.0 * size.1 * 4) as usize);
    ReadMap::new(context, staging)?.rows(size, |_, row| {
        bytes.extend_from_slice(row);
        Ok(())
    })?;
    if bytes.len() != (size.0 * size.1 * 4) as usize {
        return Err("incomplete owned LDR readback".into());
    }
    Ok(bytes)
}
fn identity(texture: &ID3D11Texture2D) -> Result<IUnknown, String> {
    checked("QueryInterface(owned texture IUnknown)", texture.cast())
}
fn f64_gain(code: u8, gain: f32) -> u8 {
    let encoded = f64::from(code) / 255.0;
    let linear = if encoded <= 0.04045 {
        encoded / 12.92
    } else {
        ((encoded + 0.055) / 1.055).powf(2.4)
    };
    let scaled = (linear * f64::from(gain)).clamp(0.0, 1.0);
    let encoded = if scaled <= 0.0031308 {
        12.92 * scaled
    } else {
        1.055 * scaled.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round() as u8
}
fn validate_pixels(
    original: &[u8],
    selected: &[u8],
    phase: Phase,
    gain: f32,
) -> Result<usize, String> {
    if original.len() != selected.len() || original.is_empty() || !original.len().is_multiple_of(4)
    {
        return Err("different owned LDR pixel extent".into());
    }
    if !phase.active() {
        return if original == selected {
            Ok(0)
        } else {
            Err("OFF did not return exact original bytes".into())
        };
    }
    let mut changed = 0;
    for (i, (a, b)) in original
        .as_chunks::<4>()
        .0
        .iter()
        .zip(selected.as_chunks::<4>().0)
        .enumerate()
    {
        if a[3] != b[3] {
            return Err(format!("LDR alpha mismatch at pixel {i}"));
        }
        for c in 0..3 {
            let expected = f64_gain(a[c], gain);
            if b[c].abs_diff(expected) > 1
                || ((expected == 0 || expected == 255) && b[c] != expected)
            {
                return Err(format!("LDR RGB mismatch at pixel {i} channel {c}"));
            }
        }
        changed += usize::from(a != b);
    }
    if changed == 0 {
        return Err(
            "gain quantizes to unchanged owned chart; choose a value farther from 1".into(),
        );
    }
    Ok(changed)
}

fn window_ready(window: &Window, size: (u32, u32), visible: bool) -> Result<(), String> {
    if !unsafe { IsWindow(Some(window.handle)) }.as_bool()
        || (visible && !unsafe { IsWindowVisible(window.handle) }.as_bool())
        || window.extent()? != size
    {
        return Err("owned LDR smoke window closed, hidden or resized; stopped".into());
    }
    Ok(())
}
fn hold_phase(window: &Window, size: (u32, u32)) -> Result<(), String> {
    // Bounded dwell, only our own window's posted messages. A close request
    // exits the generation before the chain/window are released. No global
    // keyboard input, focus activation, background capture or repeated draws.
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, Some(window.handle), 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_CLOSE
                || msg.message == WM_QUIT
                || (msg.message == WM_SYSCOMMAND && (msg.wParam.0 & 0xFFF0) == SC_CLOSE as usize)
                || (msg.message == WM_NCLBUTTONDOWN && msg.wParam.0 == HTCLOSE as usize)
            {
                return Err("owned LDR smoke cancelled".into());
            }
            // No timer callbacks, key translation, arbitrary posted commands
            // or caption drag/menu modal loop inside the bounded dwell. Only
            // service this owned window's ordinary repaint.
            if msg.message == WM_PAINT {
                unsafe {
                    DispatchMessageW(&msg);
                }
            }
            if Instant::now() >= until {
                break;
            }
        }
        window_ready(window, size, true)?;
        let remaining = until.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}

struct PhaseReceipt {
    selected_sha256: String,
    backbuffer_sha256: String,
    changed_pixels: usize,
    hr: HRESULT,
    status: &'static str,
}

#[cfg(test)]
pub(super) fn exercise_present_peer() {
    present_peer::exercise();
}

pub(super) fn run(options: Options) -> Result<(), String> {
    if let Some(frames) = options.owned_ldr_present_peer {
        return present_peer::run(&options, frames);
    }
    let gain = LdrGain::new(options.ldr_gain.unwrap_or(1.5))
        .map_err(|e| format!("invalid owned gain: {e:?}"))?;
    if gain.is_identity() {
        return Err("owned LDR smoke requires a nonidentity gain".into());
    }
    // The operator explicitly trusts this development bundle. Verify fixed
    // layout/hash before native creation; this is not publisher authentication.
    let program = verify_ldr_gain_owned_bundle(
        options
            .ldr_bundle
            .as_deref()
            .ok_or("missing owned LDR bundle")?,
    )
    .map_err(|_| "trusted owned LDR bundle verification failed".to_owned())?;
    let program_sha = sha256_hex(program.pixel());
    let (device, context, level) = create_device(&options)?;
    let dxgi: IDXGIDevice = checked("QueryInterface(IDXGIDevice)", device.cast())?;
    let adapter: IDXGIAdapter1 = checked("GetAdapter", unsafe { dxgi.GetAdapter() })?
        .cast()
        .map_err(|e| format!("QueryInterface(IDXGIAdapter1): {e}"))?;
    let info = checked("GetDesc1", unsafe { adapter.GetDesc1() })?;
    let software = info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
    if software != options.warp {
        return Err("actual adapter differs from explicit hardware/WARP selection".into());
    }
    let adapter_name =
        String::from_utf16_lossy(info.Description.split(|&v| v == 0).next().unwrap_or(&[]));
    let factory: IDXGIFactory2 =
        checked("GetParent(IDXGIFactory2)", unsafe { adapter.GetParent() })?;
    let window = Window::new_owned(REQUESTED, options.ldr_visible)?;
    let size = window.extent()?;
    let original = chart(size)?;
    let swap = chain_for_extent(&factory, &device, &window, size)?;
    let source = texture(
        &device,
        &D3D11_TEXTURE2D_DESC {
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..descriptor(size.0, size.1)
        },
    )?;
    let mut srv = None;
    checked("CreateShaderResourceView(owned LDR)", unsafe {
        device.CreateShaderResourceView(&source, None, Some(&mut srv))
    })?;
    let srv = output(srv, "CreateShaderResourceView(owned LDR)")?;
    let staging = texture(
        &device,
        &D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..descriptor(size.0, size.1)
        },
    )?;
    // This owner produces the whole known chart itself. It is the same fully
    // initialized unchanging source for every current serial in the generation.
    unsafe {
        context.UpdateSubresource(&source, 0, None, original.as_ptr().cast(), size.0 * 4, 0);
    }
    let actual_original = readback(&context, &staging, &source, size)?;
    if actual_original != original {
        return Err("actual owned chart differs from CPU source".into());
    }
    let source_sha = sha256_hex(&actual_original);
    let mut bridge = OwnedColorBridge::new(Subject::OwnedSyntheticHost)
        .map_err(|e| format!("owned LDR setup: {e:?}"))?;
    let native_end = unsafe { bridge.with_gain_generation(
        Subject::OwnedSyntheticHost, &device, &context, [size.0,size.1],
        LdrGainSetup { gain, program: Some(&program) }, |generation| -> Result<(), String> {
            let token = generation.token();
            let stats = generation.private_stats().ok_or("missing owned gain target")?;
            if stats.allocations != 1 || stats.logical_bytes != u64::from(size.0) * u64::from(size.1) * 4 {
                return Err("wrong owned gain output allocation".into());
            }
            if options.ldr_visible {
                // Explicit bounded own-window visibility, never focus/foreground activation.
                let _ = ShowWindow(window.handle, SW_SHOWNOACTIVATE);
            }
            for (index, phase) in [Phase::Before, Phase::Gain, Phase::After].into_iter().enumerate() {
                window_ready(&window, size, options.ldr_visible)?;
                if options.ldr_visible { checked("SetWindowTextW(owned phase)", SetWindowTextW(window.handle, phase.title()))?; }
                let submission = (index as u64) + 1;
                let prior_draws = generation.issued_draws();
                let receipt = generation.submit(ColorFrame {
                    generation: token,
                    submission: NonZeroU64::new(submission).expect("fixed nonzero serial"),
                    subject: Subject::OwnedSyntheticHost,
                    meaning: ColorMeaning::OwnedFinalDisplayEncodedSrgb,
                    texture: &source,
                    srv: &srv,
                }, phase.choice(), |receipt| -> Result<PhaseReceipt,String> {
                    let logical = receipt.logical();
                    if logical.epoch().device_generation != token.generation() || logical.submission() != submission || logical.bypass() == phase.active() || receipt.exports().len() != 1 {
                        return Err("wrong owned LDR graph receipt".into());
                    }
                    let selected = receipt.exports().next().ok_or("missing owned LDR export")?;
                    if (identity(selected.texture())? == identity(&source)?) == phase.active() {
                        return Err("wrong owned LDR selected texture identity".into());
                    }
                    let selected_bytes = readback(&context, &staging, selected.texture(), size)?;
                    let changed_pixels = validate_pixels(&actual_original, &selected_bytes, phase, gain.value())?;
                    let back: ID3D11Texture2D = checked("GetBuffer(0)", swap.GetBuffer(0))?;
                    let mut desc = D3D11_TEXTURE2D_DESC::default();
                    back.GetDesc(&mut desc);
                    if (desc.Width, desc.Height) != size || desc.Format != DXGI_FORMAT_R8G8B8A8_UNORM || desc.SampleDesc.Count != 1
                        || identity(&back)? == identity(selected.texture())? || identity(&back)? == identity(&source)? {
                        return Err("wrong owned LDR backbuffer layout or alias".into());
                    }
                    context.CopyResource(&back, selected.texture());
                    let back_bytes = readback(&context, &staging, &back, size)?;
                    if back_bytes != selected_bytes { return Err("owned LDR backbuffer bytes differ from selected frame".into()); }
                    drop(back);
                    // Separate actual owner submission; bridge checks actual
                    // device health after this consumer returns.
                    context.Flush();
                    let (hr,status) = present(&swap)?;
                    Ok(PhaseReceipt { selected_sha256: sha256_hex(&selected_bytes), backbuffer_sha256: sha256_hex(&back_bytes), changed_pixels, hr, status })
                }).map_err(|e| format!("owned LDR phase {}: {e:?}", phase.name()))?;
                let draws = generation.issued_draws() - prior_draws;
                if draws != u64::from(phase.active()) || generation.issued_dispatches() != 0 || readback(&context,&staging,&source,size)? != actual_original {
                    return Err("owned LDR work count or original preservation mismatch".into());
                }
                let mut stdout = std::io::stdout().lock();
                writeln!(stdout,"OWNED_LDR_SMOKE phase={} generation={} submission={} requested_gain_bits={:08x} effective_gain_bits={:08x} size={}x{} driver={} adapter={:?} software_adapter={} feature_level={:#x} present_hresult=0x{:08X} present_status={} source_sha256={} selected_sha256={} backbuffer_sha256={} shader_sha256={} pixels={} changed_pixels={} alpha_exact=true original_exact=true draws={} dispatches=0 game=0", phase.name(),token.generation(),submission,gain.value().to_bits(),if phase.active() { gain.value().to_bits() } else { 1.0f32.to_bits() },size.0,size.1,if options.warp { "warp" } else { "hardware" },adapter_name,software,level.0,receipt.hr.0 as u32,receipt.status,source_sha,receipt.selected_sha256,receipt.backbuffer_sha256,program_sha,actual_original.len()/4,receipt.changed_pixels,draws).map_err(|e| format!("owned LDR receipt: {e}"))?;
                stdout.flush().map_err(|e| format!("owned LDR receipt: {e}"))?;
                drop(stdout);
                if options.ldr_visible { hold_phase(&window, size)?; }
            }
            if generation.issued_draws() != 1 { return Err("expected one owned LDR draw".into()); }
            Ok(())
        },
    ) }.map_err(|e| format!("owned LDR generation setup: {e:?}"))?;
    native_end.value?;
    let retired = native_end
        .retired_arena
        .ok_or("missing owned LDR retirement")?;
    if native_end.rejected_or_faulted
        || retired.allocations != 0
        || retired.native_refs != 0
        || retired.logical_bytes != 0
    {
        return Err("owned LDR generation not cleanly retired".into());
    }
    bridge.shutdown();
    checked("GetDeviceRemovedReason", unsafe {
        device.GetDeviceRemovedReason()
    })?;
    println!(
        "OWNED_LDR_SMOKE_OK owner_receipts=3 native_present_calls=3 draws=1 dispatches=0 visible_requested={} source=owned_synthetic game=0 displayed_frames=unmeasured fps=unmeasured",
        options.ldr_visible
    );
    Ok(())
}
