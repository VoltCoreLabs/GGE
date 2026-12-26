//! Unchanged independent f64 oracle, reused by the real no-HUD owned peer.
use gge_test_harness::owned_exposure::{H, W};
pub(super) fn oracle(value: f32, previous: Option<f64>) -> (usize, [f64; 4], u8) {
    let v = f64::from(value);
    let bin = (((v.log2() + 12.) * (256. / 24.)).floor() as usize).min(255);
    let mean = -12. + (bin as f64 + 0.5) * (24. / 256.);
    let target = (0.18f64.log2() - mean).clamp(-6., 6.);
    let ev = previous
        .map(|old| {
            let half = if target > old { 1. } else { 0.25 };
            old + (target - old) * (1. - 2f64.powf(-0.25 / half))
        })
        .unwrap_or(target);
    let x = v * 2f64.powf(ev);
    let peak = if x <= 0.25 {
        x
    } else if x >= 4. {
        1.
    } else {
        1. - 0.75 * ((4. - x) / 3.75).powi(5)
    };
    let srgb = if peak <= 0.0031308 {
        12.92 * peak
    } else {
        1.055 * peak.powf(1. / 2.4) - 0.055
    };
    (
        bin,
        [ev, target, mean, f64::from(W * H)],
        (srgb * 255.).round() as u8,
    )
}
