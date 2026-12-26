use super::{BIAS, FAR, H, NEAR, RADIUS, TAN, W};
// Independently evaluate f64 metric geometry and radiometry; discrete sample
// rounding uses actual binary32 ordered footprint as specified by SM5 ABI.
pub(super) fn point(i: usize, z: f64) -> [f64; 3] {
    let x = (i % W as usize) as f64;
    let y = (i / W as usize) as f64;
    [
        ((x + 0.5) / f64::from(W) * 2. - 1.) * f64::from(TAN[0]) * z,
        (1. - (y + 0.5) / f64::from(H) * 2.) * f64::from(TAN[1]) * z,
        z,
    ]
}
pub(super) fn z64(d: f32) -> f64 {
    f64::from(NEAR) / (1. - f64::from(d) * (1. - f64::from(NEAR) / f64::from(FAR)))
}
fn z32(d: f32) -> f32 {
    NEAR / (1. - d * (1. - NEAR / FAR))
}
pub(super) fn expected(i: usize, depth: &[f32], strength: f32) -> ([f64; 4], [f64; 4]) {
    expected_kernel(i, depth, None, [8, 2], strength)
}
pub(super) fn expected_kernel(
    i: usize,
    depth: &[f32],
    normals: Option<&[[f32; 4]]>,
    kernel: [u32; 2],
    strength: f32,
) -> ([f64; 4], [f64; 4]) {
    let d = depth[i];
    if d == 1. || normals.is_some_and(|n| n[i][3] != 1.) {
        return ([1., 0., 0., 0.], [0.; 4]);
    }
    let center = point(i, z64(d));
    let f = [
        RADIUS * W as f32 / (2. * TAN[0] * z32(d)),
        RADIUS * H as f32 / (2. * TAN[1] * z32(d)),
    ];
    let q = 0.707_106_77f32;
    let dir = [
        [1., 0.],
        [0., 1.],
        [-1., 0.],
        [0., -1.],
        [q, q],
        [-q, q],
        [-q, -q],
        [q, -q],
    ];
    let mut support = 0;
    let mut sum = 0.;
    for xy in dir.into_iter().take(kernel[0] as usize) {
        for ring in 1..=kernel[1] {
            let frac = ring as f32 / (kernel[1] + 1) as f32;
            let off = [
                (f[0] * xy[0] * frac).round_ties_even() as i32,
                (f[1] * xy[1] * frac).round_ties_even() as i32,
            ];
            if off == [0, 0] {
                continue;
            }
            let x = i as i32 % W as i32 + off[0];
            let y = i as i32 / W as i32 + off[1];
            if x < 0 || y < 0 || x >= W as i32 || y >= H as i32 {
                continue;
            }
            let j = (y * W as i32 + x) as usize;
            if depth[j] == 1. || normals.is_some_and(|n| n[j][3] != 1.) {
                continue;
            }
            let p = point(j, z64(depth[j]));
            let delta = std::array::from_fn::<_, 3, _>(|k| p[k] - center[k]);
            let len2 = delta.iter().map(|v| v * v).sum::<f64>();
            let radius = f64::from(RADIUS);
            if len2 <= 1e-8 || len2 >= radius * radius || delta[2].abs() > radius * 0.75 {
                continue;
            }
            let len = len2.sqrt();
            let bias = f64::from(BIAS);
            let cosine = normals.map_or(-delta[2], |n| {
                (0..3).map(|k| f64::from(n[i][k]) * delta[k]).sum::<f64>()
            }) / len;
            let angular = ((cosine - bias) / (1. - bias)).clamp(0., 1.);
            let radial = (1. - len / radius).clamp(0., 1.);
            sum += angular * radial * radial;
            support += 1;
        }
    }
    let visibility = (1.
        - 0.65 * (3. * f64::from(strength) * sum / f64::from(kernel[0] * kernel[1])).clamp(0., 1.))
    .clamp(0.35, 1.);
    (
        [visibility, f64::from(support), 1., 0.],
        [center[0], center[1], center[2], 1.],
    )
}
pub(super) fn close(actual: [f32; 4], expected: [f64; 4], tolerance: f64) {
    for (a, b) in actual.into_iter().zip(expected) {
        assert!(
            (f64::from(a) - b).abs() <= tolerance,
            "{actual:?} expected {expected:?}"
        );
    }
}
