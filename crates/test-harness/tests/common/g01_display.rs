//! Shared private G01 fixture helpers from the original AO connected test.
//! Exact real DXBC/HUD shader verification, native readback and f64 color oracle.
use super::*;
pub(super) const HIST: Shape = Shape {
    width: 256,
    height: 1,
    samples: 1,
    format: Format::R32Uint,
    domain: Domain::LuminanceHistogram,
};
pub(super) const METER: Shape = Shape {
    width: 1,
    height: 1,
    samples: 1,
    format: Format::Rgba32Float,
    domain: Domain::ExposureMeter,
};
pub(super) const SDR: Shape = Shape {
    format: Format::Rgba8Unorm,
    domain: Domain::DisplayEncodedSrgb,
    ..HDR
};
pub(super) const PRE: Shape = Shape {
    domain: Domain::G01SceneDisplay,
    ..SDR
};
pub(super) const HUD: Shape = Shape {
    domain: Domain::G01HudDisplay,
    ..SDR
};
pub(super) const EMETA: &[u8] =
    include_bytes!("../../../../shaders/post/exposure-sm5/manifest.json");
pub(super) const HIST_CS: &[u8] =
    include_bytes!("../../../../shaders/post/exposure-sm5/exposure_histogram_cs.dxbc");
pub(super) const RESET: &[u8] =
    include_bytes!("../../../../shaders/post/exposure-sm5/exposure_reset_cs.dxbc");
pub(super) const ADAPT: &[u8] =
    include_bytes!("../../../../shaders/post/exposure-sm5/exposure_adapt_cs.dxbc");
pub(super) const PREVIEW: &[u8] =
    include_bytes!("../../../../shaders/post/exposure-sm5/exposure_preview_ps.dxbc");
const HUD_HLSL: &str = include_str!("../../../../shaders/post/owned_hud_composite_ps.hlsl");
pub(super) fn hud_shader(d: &ID3D11Device) -> ID3D11PixelShader {
    let bytes = compile_native(HUD_HLSL, s!("PSOwnedHudComposite"), s!("ps_5_0"));
    let (r, desc) = reflection(&bytes);
    assert_eq!(
        (
            desc.Version,
            desc.BoundResources,
            desc.ConstantBuffers,
            desc.OutputParameters
        ),
        (0x50, 4, 0, 1)
    );
    let names = [
        "SceneDisplay",
        "HudDisplay",
        "ResolvedExposure",
        "CurrentHdr",
    ];
    let mut mask = 0;
    for i in 0..4 {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            r.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        assert_eq!(
            (b.Type, b.Dimension, b.ReturnType, b.BindCount),
            (
                D3D_SIT_TEXTURE,
                D3D_SRV_DIMENSION_TEXTURE2D,
                D3D_RETURN_TYPE_FLOAT,
                1
            )
        );
        let slot = b.BindPoint as usize;
        assert!(slot < 4 && mask & (1 << slot) == 0);
        assert_eq!(unsafe { b.Name.to_string().unwrap() }, names[slot]);
        mask |= 1 << slot;
    }
    assert_eq!(mask, 15);
    let mut o = D3D11_SIGNATURE_PARAMETER_DESC::default();
    unsafe {
        r.GetOutputParameterDesc(0, &mut o).unwrap();
    }
    assert_eq!(
        (o.SystemValueType, o.SemanticIndex, o.Mask),
        (D3D_NAME_TARGET, 0, 15)
    );
    let mut ps = None;
    unsafe {
        d.CreatePixelShader(&bytes, None::<&ID3D11ClassLinkage>, Some(&mut ps))
            .unwrap();
    }
    ps.unwrap()
}
pub(super) fn hud_input(d: &ID3D11Device, pixels: &[[u8; 4]]) -> Input {
    assert_eq!(pixels.len(), PIXELS);
    let mut texture = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: W,
                Height: H,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            },
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: pixels.as_ptr().cast(),
                SysMemPitch: W * 4,
                SysMemSlicePitch: 0,
            }),
            Some(&mut texture),
        )
        .unwrap();
    }
    let texture = texture.unwrap();
    let mut srv = None;
    unsafe {
        d.CreateShaderResourceView(&texture, None, Some(&mut srv))
            .unwrap();
    }
    Input {
        texture,
        srv: srv.unwrap(),
    }
}
pub(super) fn hud_pixels(variant: bool) -> Vec<[u8; 4]> {
    (0..PIXELS)
        .map(|i| {
            [
                if variant { 232 } else { 25 },
                if variant { 42 } else { 210 },
                167,
                [0, 255, 96, 180][i % 4],
            ]
        })
        .collect()
}
pub(super) fn read_bytes(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    t: &ID3D11Texture2D,
    bpp: usize,
) -> Vec<u8> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        t.GetDesc(&mut desc);
    }
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    let mut stage = None;
    unsafe {
        d.CreateTexture2D(&desc, None, Some(&mut stage)).unwrap();
    }
    let stage = stage.unwrap();
    let row = desc.Width as usize * bpp;
    let mut data = vec![0; row * desc.Height as usize];
    unsafe {
        c.CopyResource(&stage, t);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        assert!(!m.pData.is_null() && m.RowPitch as usize >= row);
        for y in 0..desc.Height as usize {
            std::ptr::copy_nonoverlapping(
                m.pData.cast::<u8>().add(y * m.RowPitch as usize),
                data.as_mut_ptr().add(y * row),
                row,
            );
        }
        c.Unmap(&stage, 0);
    }
    data
}
pub(super) fn read_hist(d: &ID3D11Device, c: &ID3D11DeviceContext, b: &ID3D11Buffer) -> [u32; 256] {
    let mut stage = None;
    unsafe {
        d.CreateBuffer(
            &D3D11_BUFFER_DESC {
                ByteWidth: 1024,
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut stage),
        )
        .unwrap();
    }
    let stage = stage.unwrap();
    let mut bins = [0u32; 256];
    unsafe {
        c.CopyResource(&stage, b);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        assert!(!m.pData.is_null());
        std::ptr::copy_nonoverlapping(m.pData.cast::<u32>(), bins.as_mut_ptr(), 256);
        c.Unmap(&stage, 0);
    }
    bins
}
pub(super) fn hist_reference(pixels: &[[f32; 4]]) -> [u32; 256] {
    let mut bins = [0; 256];
    for p in pixels {
        assert!(p[3] > 0. && p[3] <= 1.);
        let y = f64::from(p[0]) * 0.2126 + f64::from(p[1]) * 0.7152 + f64::from(p[2]) * 0.0722;
        let b = ((y.max(2f64.powi(-12)).log2().clamp(-12., 12.) + 12.) * 256. / 24.)
            .floor()
            .min(255.) as usize;
        bins[b] += 1;
    }
    bins
}
pub(super) fn meter_reference(bins: [u32; 256], prior: Option<f64>) -> [f64; 4] {
    let total = bins.iter().sum::<u32>();
    assert_eq!(total, PIXELS as u32);
    let cut = total / 20;
    let hi = total - cut;
    let mut seen = 0;
    let mut sum = 0.;
    for (i, count) in bins.into_iter().enumerate() {
        let end = seen + count;
        let from = seen.max(cut);
        let to = end.min(hi);
        if to > from {
            sum += f64::from(to - from) * (-12. + (i as f64 + 0.5) * 24. / 256.);
        }
        seen = end;
    }
    let mean = sum / f64::from(hi - cut);
    let target = (f64::from(0.18f32).log2() - mean).clamp(-6., 6.);
    let ev = prior
        .map(|old| {
            let h = if target > old { 1. } else { 0.25 };
            old + (target - old) * (1. - 2f64.powf(-0.25 / h))
        })
        .unwrap_or(target);
    [ev, target, mean, f64::from(total)]
}
fn encode(v: f64) -> u8 {
    let v = v.clamp(0., 1.);
    let q = if v <= 0.0031308 {
        12.92 * v
    } else {
        1.055 * v.powf(1. / 2.4) - 0.055
    };
    (q * 255.).round_ties_even() as u8
}
fn decode(v: u8) -> f64 {
    let v = f64::from(v) / 255.;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}
pub(super) fn preview_reference(p: [f32; 4], ev: f64) -> [u8; 4] {
    let rgb = p[..3].iter().map(|x| f64::from(*x)).collect::<Vec<_>>();
    let peak = rgb.iter().copied().fold(0., f64::max);
    let gain = 2f64.powf(ev);
    let scaled = (peak * gain).min(4.);
    let target = if scaled <= 0.25 {
        scaled
    } else if scaled >= 4. {
        1.
    } else {
        1. - 0.75 * ((4. - scaled) / 3.75).powi(5)
    };
    let mut out = [0u8; 4];
    for k in 0..3 {
        out[k] = encode(if scaled <= 0.25 {
            rgb[k] * gain
        } else {
            rgb[k] / peak * target
        });
    }
    // Alpha in PSExposedSDR is explicitly rounded to an 8-bit code in
    // binary32: round(v.a * 255.0) / 255.0. The exact product of a binary32
    // value and 255 fits in f64; round that product to binary32 before the
    // nearest-even integer conversion. For example, .3f32 is slightly above
    // 0.3 but the shader product is exactly 76.5, which rounds to 76, not 77.
    let scaled_alpha = (f64::from(p[3]) * 255.) as f32;
    out[3] = scaled_alpha.round_ties_even() as u8;
    out
}

#[test]
fn preview_alpha_obeys_binary32_nearest_even_at_adjacent_ties() {
    // Real UNORM endpoints plus explicit neighboring binary32 input values
    // on either side of the rounded multiply ties. Both the lower and upper
    // even code cases distinguish this contract from a f64-only conversion.
    for (bits, expected) in [
        (0x0000_0000, 0),
        (0x3e99_9999, 76),
        (0x3e99_999a, 76),
        (0x3e99_999b, 77),
        (0x3eff_ffff, 127),
        (0x3f00_0000, 128),
        (0x3f00_0001, 128),
        (0x3f66_6665, 229),
        (0x3f66_6666, 230),
        (0x3f66_6667, 230),
        (0x3f80_0000, 255),
    ] {
        let a = f32::from_bits(bits);
        assert_eq!(preview_reference([0.5, 0.5, 0.5, a], 0.)[3], expected);
    }
    let lower_even = f32::from_bits(0x3e99_999a);
    let upper_even = f32::from_bits(0x3f66_6666);
    assert_eq!((f64::from(lower_even) * 255.) as f32, 76.5);
    assert_eq!((f64::from(upper_even) * 255.) as f32, 229.5);
    assert_eq!((f64::from(lower_even) * 255.).round_ties_even(), 77.);
    assert_eq!((f64::from(upper_even) * 255.).round_ties_even(), 229.);
}
pub(super) fn hud_reference(scene: [u8; 4], hud: [u8; 4]) -> [u8; 4] {
    if hud[3] == 0 {
        return scene;
    }
    if hud[3] == 255 || scene[3] == 0 {
        return hud;
    }
    let h = f64::from(hud[3]) / 255.;
    let keep = f64::from(scene[3]) / 255. * (1. - h);
    let alpha = h + keep;
    let mut out = [0u8; 4];
    for k in 0..3 {
        out[k] = encode((decode(hud[k]) * h + decode(scene[k]) * keep) / alpha);
    }
    out[3] = (alpha * 255.).round_ties_even() as u8;
    out
}
