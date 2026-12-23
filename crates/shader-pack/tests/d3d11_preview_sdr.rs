//! Real post draw on a private D3D11 device; optional external root GGE_SDR_SHADERS.
//! Includes one actual packaged lighting→radiance texture→preview chain, not a game screenshot.
#![cfg(all(windows, target_arch = "x86_64"))]
mod sdr_support;
use gge_shader_pack::{
    preview::{self, Action, Evidence, FrameKey, ProducerStage},
    verify_bundle, verify_lit_water_bundle, verify_preview_sdr_bundle,
    verify_surface_motion_bundle,
};
use sdr_support::*;
use std::{
    env,
    num::NonZeroU64,
    path::{Path, PathBuf},
};
use windows::{
    Win32::Graphics::{
        Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
        Direct3D11::*,
        Dxgi::Common::*,
    },
    core::s,
};

const MAGENTA: [u8; 4] = [255, 0, 255, 255];
fn frame() -> FrameKey {
    FrameKey {
        device_generation: NonZeroU64::MIN,
        frame_id: NonZeroU64::new(9).unwrap(),
    }
}
fn proof(t: &ID3D11Texture2D, stage: ProducerStage) -> Evidence {
    Evidence {
        frame: frame(),
        proven_view: Gpu::view(t),
        stage,
    }
}
struct Post {
    v: ID3D11VertexShader,
    p: ID3D11PixelShader,
}
impl Post {
    fn apply(
        &self,
        g: &Gpu,
        on: bool,
        e: Option<Evidence>,
        src: &ID3D11Texture2D,
        dst: &ID3D11Texture2D,
    ) -> R<(Action, ID3D11Texture2D)> {
        let mode = preview::select(on, frame(), e, Gpu::view(src), Gpu::view(dst))
            .map_err(|why| format!("preview refused: {why:?}"))?;
        if mode != Action::DrawNeutralSdr {
            return Ok((mode, src.clone()));
        }
        let srv = g.srv(src)?;
        let rtv = g.rtv(dst)?;
        // SAFETY: this validation process owns its context, live distinct matching resources, and
        // typed default views. Do not copy this ClearState policy to a host/game adapter.
        unsafe { g.ctx.ClearState() };
        g.viewport()?;
        unsafe {
            g.ctx.VSSetShader(&self.v, None);
            g.ctx.PSSetShader(&self.p, None);
            g.ctx.PSSetShaderResources(0, Some(&[Some(srv)]));
            g.ctx
                .OMSetRenderTargets(Some(&[Some(rtv)]), None::<&ID3D11DepthStencilView>);
            g.ctx.Draw(3, 0);
            g.ctx
                .OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            g.ctx.PSSetShaderResources(0, Some(&[None]));
        }
        Ok((mode, dst.clone()))
    }
}

// Independent double-precision reference and explicit display anchors for the closed fixed curve.
fn expected(p: [f32; 4]) -> [u8; 4] {
    if !p.iter().all(|v| v.is_finite())
        || p[..3].iter().any(|v| *v < 0.)
        || !(0.0..=1.0).contains(&p[3])
    {
        return MAGENTA;
    }
    let v = p.map(f64::from);
    let mx = v[..3].iter().copied().fold(0., f64::max);
    let scale = if mx <= 0.25 {
        1.
    } else if mx >= 4. {
        1. / mx
    } else {
        let u = (mx - 0.25) / 3.75;
        (0.25 + 0.75 * (1. - (1. - u).powi(5))) / mx
    };
    let encode = |v: f64| -> u8 {
        let n = v * scale;
        let signal = if n <= 0.0031308 {
            12.92 * n
        } else {
            1.055 * n.powf(1. / 2.4) - 0.055
        };
        (signal * 255.).round_ties_even() as u8
    };
    [
        encode(v[0]),
        encode(v[1]),
        encode(v[2]),
        (p[3] * 255.).round_ties_even() as u8,
    ]
}
fn chart() -> [[f32; 4]; PIXELS] {
    let mut px = [[0.; 4]; PIXELS];
    for (i, v) in [
        0., 0.001, 0.0030, 0.0031308, 0.0033, 0.018, 0.18, 0.25, 0.5, 1., 2., 4., 8., 0.2499,
        0.2501, 3.999,
    ]
    .into_iter()
    .enumerate()
    {
        px[i] = [v, v, v, (i as f32 * 13.) / 255.];
    }
    px[16..].copy_from_slice(&[
        [4., 2., 1., 0.],
        [0.2, 0.03, 0.1, 1. / 255.],
        [1.5, 0.1, 0., 128. / 255.],
        [0.02, 8., 0.01, 1.],
        [32., 16., 1., 0.5],
        [0., 0., 0., 1.],
        [f32::NAN, 0., 0., 0.],
        [-0.1, 0., 0., 1.],
    ]);
    px
}
fn validate_output(g: &Gpu, t: &ID3D11Texture2D, px: &[[f32; 4]]) -> R<()> {
    let bytes = g.read(t)?;
    assert_eq!(bytes.len(), px.len() * 4);
    for (i, (&input, a)) in px.iter().zip(bytes.as_chunks::<4>().0).enumerate() {
        let b = expected(input);
        if a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 1) || a[3] != b[3] {
            return Err(format!(
                "pixel {i}, {input:?}: {a:?}, expected {b:?} (RGB ≤1 code, alpha exact)"
            )
            .into());
        }
        if input.iter().any(|f| !f.is_finite() || *f < 0.) && *a != MAGENTA {
            return Err("invalid fragment modified cleared target".into());
        }
    }
    Ok(())
}
fn clear(g: &Gpu, t: &ID3D11Texture2D) -> R<()> {
    let v = g.rtv(t)?; /* SAFETY: live test-owned, typed RGBA8 view. */
    unsafe { g.ctx.ClearRenderTargetView(&v, &[1., 0., 1., 1.]) };
    Ok(())
}

// Actual existing light+material PS generates MRT2; the same texture becomes the post SRV.
// One full-view test triangle only. This is not Core's full scene/occlusion test.
fn light_target(g: &Gpu, root: &Path) -> R<ID3D11Texture2D> {
    let surface = verify_surface_motion_bundle(&root.join("scene/surface-sm5"))?;
    let lit = verify_lit_water_bundle(&root.join("scene/lit-water-sm5"))?;
    let (vs, ps) = g.stage(&surface.surface_vs, &lit.lit_no_history_ps)?;
    let positions = [[-1., -1., 0.5], [-1., 3., 0.5], [3., -1., 0.5]];
    let mut verts = Vec::new();
    for p in positions {
        verts.extend_from_slice(&p);
        verts.extend_from_slice(&[0., 1., 0., 0., 0., 0., 0.]);
    }
    let vb = g.buf(D3D11_BIND_VERTEX_BUFFER, &bytes(&verts))?;
    let mut matrices = [0f32; 36];
    for offset in [0, 16] {
        for i in [0, 5, 10, 15] {
            matrices[offset + i] = 1.;
        }
    }
    let b0 = g.buf(D3D11_BIND_CONSTANT_BUFFER, &bytes(&matrices))?;
    let b1 = g.buf(
        D3D11_BIND_CONSTANT_BUFFER,
        &bytes(&[0., 1., 0., 4., 0.25, 0.5, 0.75, 1., 0.125, 0.25, 0.5, 0.]),
    )?;
    let elems =
        [(s!("POSITION"), 0), (s!("NORMAL"), 12)].map(|(name, offset)| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            Format: DXGI_FORMAT_R32G32B32_FLOAT,
            AlignedByteOffset: offset,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            ..Default::default()
        });
    let mut layout = None;
    // SAFETY: static semantic names, verified vertex program and live DXBC storage.
    unsafe {
        g.device
            .CreateInputLayout(&elems, &surface.surface_vs, Some(&mut layout))?
    };
    let layout = take(layout, "layout")?;
    let rt = D3D11_BIND_RENDER_TARGET.0 as u32;
    let surfaces = [
        g.tex(HDR, rt, None)?,
        g.tex(HDR, rt, None)?,
        g.tex(HDR, rt | D3D11_BIND_SHADER_RESOURCE.0 as u32, None)?,
        g.tex(DXGI_FORMAT_R32_UINT, rt, None)?,
    ];
    let rtvs = surfaces
        .iter()
        .map(|t| g.rtv(t).map(Some))
        .collect::<R<Vec<_>>>()?;
    let depth = g.tex(
        DXGI_FORMAT_D32_FLOAT,
        D3D11_BIND_DEPTH_STENCIL.0 as u32,
        None,
    )?;
    let mut dv = None;
    // SAFETY: same private device and extent; default D3D depth state is writable LESS.
    unsafe {
        g.device
            .CreateDepthStencilView(&depth, None, Some(&mut dv))?;
        g.ctx.ClearState()
    };
    let dv = take(dv, "depth view")?;
    g.viewport()?;
    unsafe {
        for v in rtvs.iter().flatten() {
            g.ctx.ClearRenderTargetView(v, &[0., 0., 0., 0.]);
        }
        g.ctx.ClearDepthStencilView(&dv, D3D11_CLEAR_DEPTH.0, 1., 0);
        g.ctx.IASetInputLayout(&layout);
        g.ctx
            .IASetVertexBuffers(0, 1, Some([Some(vb)].as_ptr()), Some(&40u32), Some(&0u32));
        g.ctx.VSSetShader(&vs, None);
        g.ctx.PSSetShader(&ps, None);
        g.ctx.VSSetConstantBuffers(0, Some(&[Some(b0)]));
        g.ctx.PSSetConstantBuffers(1, Some(&[Some(b1)]));
        g.ctx.OMSetRenderTargets(Some(&rtvs), &dv);
        g.ctx.Draw(3, 0);
        g.ctx
            .OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
        g.ctx.ClearState();
    }
    Ok(surfaces[2].clone())
}

fn exercise(driver: D3D_DRIVER_TYPE) -> R<()> {
    let root = env::var_os("GGE_SDR_SHADERS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders"));
    if !root.is_absolute() {
        return Err("GGE_SDR_SHADERS must identify an absolute shader root".into());
    }
    let copy = verify_bundle(&root.join("post/reference-sm5"))?;
    let preview = verify_preview_sdr_bundle(&root.join("post/preview-sdr-sm5"))?;
    let g = Gpu::new(driver)?;
    let (v, p) = g.stage(&copy.fullscreen_vs, &preview)?;
    let pass = Post { v, p };
    let rt = D3D11_BIND_RENDER_TARGET.0 as u32;
    let sr = D3D11_BIND_SHADER_RESOURCE.0 as u32;
    let dst = g.tex(SDR, rt, None)?;
    clear(&g, &dst)?;
    let px = chart();
    let original = bytes(px.as_flattened());
    let hdr = g.tex(HDR, sr, Some(&original))?;
    let encoded_bytes: Vec<_> = (0..PIXELS)
        .flat_map(|i| [i as u8 * 3, 181, 99, 13])
        .collect();
    let encoded = g.tex(SDR, sr, Some(&encoded_bytes))?;
    let (off, original_hdr) = pass.apply(&g, false, None, &hdr, &dst)?;
    assert_eq!(off, Action::MasterOffOriginal);
    assert_eq!(Gpu::view(&hdr), Gpu::view(&original_hdr));
    assert_eq!(g.read(&original_hdr)?, original);
    let (orig, e) = pass.apply(
        &g,
        true,
        Some(proof(&encoded, ProducerStage::OwnedAlreadyEncodedSrgb)),
        &encoded,
        &dst,
    )?;
    assert_eq!(orig, Action::AlreadyEncodedOriginal);
    assert_eq!(Gpu::view(&encoded), Gpu::view(&e));
    assert_eq!(g.read(&e)?, encoded_bytes);
    assert!(pass.apply(&g, true, None, &hdr, &dst).is_err());
    assert!(
        pass.apply(
            &g,
            true,
            Some(proof(&hdr, ProducerStage::PostUiOrUnknown)),
            &hdr,
            &dst
        )
        .is_err()
    );
    let mut stale = proof(&hdr, ProducerStage::OwnedPreUiSceneLinearRec709);
    stale.frame.frame_id = NonZeroU64::MIN;
    assert!(pass.apply(&g, true, Some(stale), &hdr, &dst).is_err());
    assert_eq!(
        g.read(&dst)?,
        MAGENTA.repeat(PIXELS),
        "off, display or refused path touched output"
    );
    let (mode, out) = pass.apply(
        &g,
        true,
        Some(proof(&hdr, ProducerStage::OwnedPreUiSceneLinearRec709)),
        &hdr,
        &dst,
    )?;
    assert_eq!(mode, Action::DrawNeutralSdr);
    validate_output(&g, &out, &px)?;
    assert_eq!(g.read(&hdr)?, original);
    // All 256 representable UNORM8 alpha values must survive the shader exactly on both drivers.
    for start in (0u16..=255).step_by(PIXELS) {
        let samples: Vec<[f32; 4]> = (0..PIXELS)
            .map(|i| [0.18, 0.02, 0.5, ((start + i as u16).min(255)) as f32 / 255.])
            .collect();
        let texture = g.tex(HDR, sr, Some(&bytes(samples.as_flattened())))?;
        let (_, read) = pass.apply(
            &g,
            true,
            Some(proof(&texture, ProducerStage::OwnedPreUiSceneLinearRec709)),
            &texture,
            &dst,
        )?;
        let result = g.read(&read)?;
        for (i, p) in result.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(
                p[3],
                (start + i as u16).min(255) as u8,
                "alpha code {}",
                start + i as u16
            );
        }
    }
    let radiance = light_target(&g, &root)?;
    const RGB: [f32; 4] = [1.03125, 2.125, 3.375, 1.];
    let evidence = g.read(&radiance)?;
    assert_eq!(
        evidence,
        bytes(&RGB).repeat(PIXELS),
        "actual HDR upstream producer mismatch"
    );
    clear(&g, &dst)?;
    let (_, out) = pass.apply(
        &g,
        true,
        Some(proof(&radiance, ProducerStage::OwnedPreUiSceneLinearRec709)),
        &radiance,
        &dst,
    )?;
    validate_output(&g, &out, &[RGB; PIXELS])?;
    assert_eq!(g.read(&radiance)?, evidence);
    // SAFETY: still-live, process-owned device.
    unsafe { g.device.GetDeviceRemovedReason()? };
    println!(
        "PASS driver={} adapter={:?} FL={:#x} native_lit_HDR={RGB:?} SDR={:?} matched={PIXELS} chart={} alpha_codes=256/256 alpha_half=128 off/display_byte_identity=yes rejected_before_draw=3",
        if driver == D3D_DRIVER_TYPE_WARP {
            "WARP"
        } else {
            "hardware"
        },
        g.name,
        g.fl,
        expected(RGB),
        px.len()
    );
    Ok(())
}

#[test]
fn actual_owned_preview_warp() -> R<()> {
    exercise(D3D_DRIVER_TYPE_WARP)
}
#[test]
#[ignore = "optional qualification on a physical D3D11 adapter, no software fallback"]
fn actual_owned_preview_hardware() -> R<()> {
    exercise(D3D_DRIVER_TYPE_HARDWARE)
}
#[test]
fn published_neutral_anchors_and_hue_direction() {
    for (x, code) in [
        (0., 0),
        (0.001, 3),
        (0.0031308, 10),
        (0.018, 36),
        (0.18, 118),
        (0.25, 137),
        (0.5, 182),
        (1., 225),
        (2., 251),
        (4., 255),
        (8., 255),
    ] {
        assert_eq!(expected([x, x, x, 1.]), [code, code, code, 255]);
    }
    let h = expected([4., 2., 1., 0.]);
    assert_eq!(h, [255, 188, 137, 0]);
}
