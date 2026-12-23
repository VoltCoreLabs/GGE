//! Own-device genuine HDR histogram, temporal state and SDR composite; no game/window/perf claims.
#![cfg(all(windows, target_arch = "x86_64"))]
#[path = "exposure_support/diagnostic.rs"]
mod diagnostic;
#[path = "exposure_support/pipeline.rs"]
mod pipeline;
mod sdr_support;
use diagnostic::*;
use gge_shader_pack::{
    exposure::Mode, preview::ProducerStage, verify_bundle, verify_exposure_bundle,
};
use pipeline::*;
use sdr_support::*;
use std::path::{Path, PathBuf};
use windows::Win32::Graphics::{
    Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
    Direct3D11::*,
};
fn exercise(driver: D3D_DRIVER_TYPE) -> R<()> {
    let root = std::env::var_os("GGE_EXPOSURE_SHADERS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders"));
    if !root.is_absolute() {
        return Err("GGE_EXPOSURE_SHADERS must be absolute".into());
    }
    let pack = verify_exposure_bundle(&root.join("post/exposure-sm5"))?;
    let copy = verify_bundle(&root.join("post/reference-sm5"))?;
    let g = Gpu::new(driver)?;
    let mut auto = Auto::new(&g, pack, &copy.fullscreen_vs)?;
    let hdr = Bind::from(
        &g,
        g.tex(
            HDR,
            (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            None,
        )?,
    )?;
    let out = Output::new(&g)?;
    let clear = || {
        /* SAFETY: owned diagnostic SDR target, no host state. */
        unsafe { g.ctx.ClearRenderTargetView(&out.rtv, &[1., 0., 1., 1.]) }
    };
    let mut receipts = Vec::new();
    let mut previous = None;
    // Re-render this SAME native linear-HDR RT with the checked #22 lighting PS, never CPU-upload
    // the changing room/day pixels. The submission ID can advance without advancing camera time.
    let timeline = [
        (1, 1, 0, 0.02, false),
        (2, 2, 250, 5., false),
        (3, 3, 500, 5., false),
        (4, 3, 500, 0.02, false),
        (5, 4, 750, 0.02, false),
        (6, 5, 1000, 0.02, false),
        (7, 6, 1250, 5., true),
        (8, 7, 1500, 10000., true),
        (9, 8, 1750, 0.000001, true),
    ];
    for (serial, frame, ms, intensity, cut) in timeline {
        light::light_target(
            &g,
            &root,
            &hdr.texture,
            [0., 1., 0., intensity, 1., 1., 1., 0., 0., 0., 0., 0.],
        )?;
        clear();
        let mut req = request(serial, frame, ms * 1_000_000, Gpu::view(&hdr.texture));
        req.tick.camera_cut = cut;
        let mode = auto.submit(&g, &hdr, &out, req)?.ok_or("unexpected skip")?;
        let expected_mode = if serial == 1 || cut {
            Mode::Reset
        } else {
            Mode::Adapt {
                delta_seconds: if serial == 4 { 0. } else { 0.25 },
            }
        };
        if mode != expected_mode {
            return Err(format!("frame {frame}: {mode:?}, expected {expected_mode:?}").into());
        }
        let input = vec![[intensity, intensity, intensity, 1.]; PIXELS];
        let (expect, _) = oracle(&input, req.settings, previous, expected_mode);
        receipts.push(Receipt::capture(&g, &auto, &out, input, expect)?);
        previous = Some(expect);
    }
    // Diagnostic copies were only queued. The CPU never fed a measured EV into a later dispatch.
    let states = receipts
        .iter()
        .map(|r| r.check(&g))
        .collect::<R<Vec<_>>>()?;
    assert_eq!(
        states[3][0], states[2][0],
        "same synthetic tick integrated exposure twice"
    );
    assert!(states[1][0] < states[0][0] && states[4][0] > states[3][0]);
    assert_eq!((states[7][0], states[8][0]), (-6., 6.));
    assert_eq!(states[6][0], states[6][1]);
    let mut last = request(9, 8, 1_750_000_000, Gpu::view(&hdr.texture));
    let before = auto.submitted;
    assert!(
        auto.submit(&g, &hdr, &out, last).is_err(),
        "replayed submission"
    );
    last.tick.submission = std::num::NonZeroU64::new(10).unwrap();
    // A cut must not accept a different time for this same camera frame or a regressed tick.
    let mut bad_cut = last;
    bad_cut.tick.camera_cut = true;
    bad_cut.tick.clock_ns += 1;
    assert!(auto.submit(&g, &hdr, &out, bad_cut).is_err());
    bad_cut.tick.frame.frame_id = std::num::NonZeroU64::new(9).unwrap();
    bad_cut.evidence.as_mut().unwrap().frame = bad_cut.tick.frame;
    bad_cut.tick.clock_ns = 1_749_999_999;
    assert!(auto.submit(&g, &hdr, &out, bad_cut).is_err());
    assert_eq!(auto.submitted, before);
    last.evidence = None;
    assert!(auto.submit(&g, &hdr, &out, last).is_err());
    last.enabled = false;
    assert!(auto.submit(&g, &hdr, &out, last)?.is_none());
    assert_eq!(auto.submitted, before);

    // Check actual histogram shape/counter clearing and percentile trimming with mixed bins,
    // a saturated highlight, zero luminance, transparent, negative and nonfinite samples.
    let mut mixed = vec![[0.31, 0.31, 0.31, 1.]; PIXELS];
    mixed[0] = [0., 0., 0., 1.];
    mixed[1] = [0.025, 0.1, 0.7, 1.];
    mixed[2] = [f32::MAX, f32::MAX, f32::MAX, 1.];
    mixed[3] = [1., 1., 1., 0.];
    mixed[4] = [f32::NAN, 0., 0., 1.];
    mixed[5] = [-0.2, 0., 0., 1.];
    mixed[6] = [1.9, 0.7, 0.3, 1.];
    mixed[7] = [f32::MAX, f32::MAX / 8., f32::MAX / 16., 0.5];
    let chart = Bind::from(
        &g,
        g.tex(
            HDR,
            D3D11_BIND_SHADER_RESOURCE.0 as u32,
            Some(&bytes(mixed.as_flattened())),
        )?,
    )?;
    let req = request(11, 9, 2_000_000_000, Gpu::view(&chart.texture));
    clear();
    assert_eq!(auto.submit(&g, &chart, &out, req)?, Some(Mode::Reset));
    let (exp, bins) = oracle(&mixed, req.settings, None, Mode::Reset);
    assert_eq!(exp[3], 21.);
    assert_eq!(hist_values(&g, &auto.histogram)?, bins);
    Receipt::capture(&g, &auto, &out, mixed, exp)?.check(&g)?;

    // All-transparent current image means no measurement and no composed SDR pixel; never
    // keep the previous exposure as if validated. Then recover from the same real HDR source.
    let hv = g.rtv(&hdr.texture)?;
    unsafe { g.ctx.ClearRenderTargetView(&hv, &[0., 0., 0., 0.]) };
    clear();
    let mut req = request(12, 10, 2_250_000_000, Gpu::view(&hdr.texture));
    assert_eq!(auto.submit(&g, &hdr, &out, req)?, Some(Mode::Reset));
    assert_eq!(state_values(&g, auto.state())?, [0.; 4]);
    assert_eq!(hist_values(&g, &auto.histogram)?, [0; 256]);
    assert_eq!(g.read(&out.texture)?, [255, 0, 255, 255].repeat(PIXELS));
    light::light_target(
        &g,
        &root,
        &hdr.texture,
        [0., 1., 0., 2.2, 1., 1., 1., 0., 0., 0., 0., 0.],
    )?;
    req = request(13, 11, 2_500_000_000, Gpu::view(&hdr.texture));
    clear();
    let mode = auto.submit(&g, &hdr, &out, req)?.unwrap();
    assert_eq!(
        mode,
        Mode::Adapt {
            delta_seconds: 0.25
        }
    );
    let valid = vec![[2.2, 2.2, 2.2, 1.]; PIXELS];
    let (exp, _) = oracle(&valid, req.settings, Some([0.; 4]), mode);
    let recovered = Receipt::capture(&g, &auto, &out, valid, exp)?.check(&g)?;
    assert_eq!(recovered[0], recovered[1]);
    // Wrong evidence or disabled never touches any resource or silently uses LDR.
    clear();
    let mut bad = request(14, 12, 2_750_000_000, Gpu::view(&hdr.texture));
    bad.evidence.as_mut().unwrap().stage = ProducerStage::PostUiOrUnknown;
    assert!(auto.submit(&g, &hdr, &out, bad).is_err());
    assert_eq!(g.read(&out.texture)?, [255, 0, 255, 255].repeat(PIXELS));
    // Three 16×16 groups across and two down; tails in both axes. Multiple groups increment the
    // same bins. The final row and column differ so ignoring a tail cannot accidentally pass.
    let (width, height) = (33u32, 19u32);
    let mut wide = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let v = if x == width - 1 {
                0.95
            } else if y == height - 1 {
                0.013
            } else if (x + y) % 3 == 0 {
                0.38
            } else {
                6.1
            };
            wide.push([v, v, v, 1.]);
        }
    }
    let tex_desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: HDR,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let upload = D3D11_SUBRESOURCE_DATA {
        pSysMem: wide.as_ptr().cast(),
        SysMemPitch: width * 16,
        ..Default::default()
    };
    let mut wide_tex = None;
    // SAFETY: immutable typed RGBA32F rows, backing storage lives through synchronous creation.
    unsafe {
        g.device
            .CreateTexture2D(&tex_desc, Some(&upload), Some(&mut wide_tex))?
    };
    let wide_tex = take(wide_tex, "multigroup source")?;
    let wide_view = Gpu::view(&wide_tex);
    let q = request(15, 13, 3_000_000_000, wide_view);
    let work =
        gge_shader_pack::exposure::plan(true, q.tick, wide_view, q.evidence, q.settings, None)
            .map_err(|e| format!("multigroup plan: {e:?}"))?
            .ok_or("multigroup skip")?;
    assert_eq!(work.groups, [3, 2]);
    auto.dispatch_meter(&g, &g.srv(&wide_tex)?, work.groups);
    let (_, expected) = oracle(&wide, q.settings, None, Mode::Reset);
    assert_eq!(expected.iter().sum::<u32>(), 627);
    assert_eq!(hist_values(&g, &auto.histogram)?, expected);
    unsafe { g.device.GetDeviceRemovedReason()? };
    println!(
        "PASS driver={} adapter={:?} FL={:#x} real_hdr_frames={} chart_histogram=256/256 multigroup=627/627(33x19,6groups) alpha/NaN excluded; EV dark/day/day/same_tick/dark={:.4}/{:.4}/{:.4}/{:.4}/{:.4}, clamp=-6/+6; zero_valid_skipped=true recovered=true",
        if driver == D3D_DRIVER_TYPE_WARP {
            "WARP"
        } else {
            "hardware"
        },
        g.name,
        g.fl,
        states.len(),
        states[0][0],
        states[1][0],
        states[2][0],
        states[3][0],
        states[4][0]
    );
    Ok(())
}
#[test]
fn actual_owned_auto_exposure_warp() -> R<()> {
    exercise(D3D_DRIVER_TYPE_WARP)
}
#[test]
#[ignore = "optional qualification on a physical D3D11 adapter, no software fallback"]
fn actual_owned_auto_exposure_hardware() -> R<()> {
    exercise(D3D_DRIVER_TYPE_HARDWARE)
}
