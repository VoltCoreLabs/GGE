pub(crate) fn hist_reference(pixels: &[[f32; 4]]) -> [u32; 256] {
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
pub(crate) fn meter_reference(
    bins: [u32; 256],
    prior: Option<f64>,
    expected_pixels: usize,
) -> [f64; 4] {
    let total = bins.iter().sum::<u32>();
    assert_eq!(total, expected_pixels as u32);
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
pub(crate) fn encode(v: f64) -> u8 {
    let v = v.clamp(0., 1.);
    let q = if v <= 0.0031308 {
        12.92 * v
    } else {
        1.055 * v.powf(1. / 2.4) - 0.055
    };
    (q * 255.).round_ties_even() as u8
}
pub(crate) fn preview_reference(p: [f32; 4], ev: f64) -> [u8; 4] {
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
