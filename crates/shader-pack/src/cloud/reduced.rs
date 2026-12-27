//! Distinct owned current-only cloud reconstruction. No temporal history,
//! implicit source inference, measured FPS or game capability.
use super::{MAX_DISTANCE, Ray, Refusal, Sample, color_valid, segment, temporal, weather};

pub const CONSTANT_BYTES: usize = 192;
const SKY_ERROR: f64 = 2e-5;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    current: temporal::CoveredFrame,
}
impl Work {
    pub const fn current(self) -> temporal::CoveredFrame {
        self.current
    }
    pub const fn half_extent(self) -> [u32; 2] {
        let e = self.current.frame.extent;
        [e[0].div_ceil(2), e[1].div_ceil(2)]
    }
    pub fn constants(self) -> Result<[u8; CONSTANT_BYTES], Refusal> {
        let f = self.current.frame;
        let old = f
            .params
            .constants_with_coverage(f.extent, self.current.coverage)?;
        let c = f.camera;
        let rows = [
            [c.right[0], c.right[1], c.right[2], c.tan_half_fov[0]],
            [c.up[0], c.up[1], c.up[2], c.tan_half_fov[1]],
            [c.forward[0], c.forward[1], c.forward[2], 0.],
        ];
        let mut bytes = [0; CONSTANT_BYTES];
        bytes[..weather::CONSTANT_BYTES].copy_from_slice(&old);
        for (dst, v) in bytes[weather::CONSTANT_BYTES..]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(rows.as_flattened())
        {
            *dst = v.to_le_bytes();
        }
        Ok(bytes)
    }
}
/// Use the same exact validated current frame/empty-weather admission as the
/// full route, but never accept or return any preceding frame or history.
pub fn select(enabled: bool, current: temporal::CoveredFrame) -> Result<Option<Work>, Refusal> {
    match temporal::select_covered(enabled, current, None)? {
        temporal::CoveredAction::Original => Ok(None),
        temporal::CoveredAction::Active(plan) => Ok(Some(Work {
            current: plan.current(),
        })),
    }
}
fn camera_ray(work: Work, center: [f64; 2]) -> [f32; 3] {
    let f = work.current.frame;
    let c = f.camera;
    let e = f.extent;
    let x = (center[0] * 2. / f64::from(e[0]) - 1.) * f64::from(c.tan_half_fov[0]);
    let y = (1. - center[1] * 2. / f64::from(e[1])) * f64::from(c.tan_half_fov[1]);
    let v: [f64; 3] = std::array::from_fn(|i| {
        f64::from(c.forward[i]) + x * f64::from(c.right[i]) + y * f64::from(c.up[i])
    });
    let norm = v.into_iter().map(|x| x * x).sum::<f64>().sqrt();
    v.map(|x| (x / norm) as f32)
}
fn sky(work: Work, ray: Ray, center: [f64; 2]) -> bool {
    ray.opaque_distance.to_bits() == MAX_DISTANCE.to_bits()
        && ray.validate().is_ok()
        && ray
            .direction
            .into_iter()
            .zip(camera_ray(work, center))
            .all(|(a, b)| (f64::from(a) - f64::from(b)).abs() <= SKY_ERROR)
}
fn endpoint_near(work: Work, a: [f32; 3], ta: f64, b: [f32; 3], tb: f64) -> bool {
    let scale = f64::from(work.current.frame.params.cloud.noise_scale);
    (ta - tb).abs() <= 0.05f64.max(0.02 * ta.min(tb))
        && a.into_iter()
            .zip(b)
            .map(|(x, y)| ((ta * f64::from(x) - tb * f64::from(y)) * scale).powi(2))
            .sum::<f64>()
            <= 0.0625
}
fn segment_near(work: Work, a: [f32; 3], ea: f64, xa: f64, b: [f32; 3], eb: f64, xb: f64) -> bool {
    endpoint_near(work, a, ea, b, eb) && endpoint_near(work, a, xa, b, xb)
}
fn midpoint_tau(work: Work, ray: Ray, entry: f64, exit: f64) -> Result<f64, Refusal> {
    let p = work.current.frame.params;
    let c = p.controls_with_coverage(work.current.coverage)?;
    let dt = (exit - entry) / f64::from(p.cloud.steps);
    Ok((0..p.cloud.steps)
        .map(|n| {
            let t = entry + (f64::from(n) + 0.5) * dt;
            let point = std::array::from_fn(|i| {
                f64::from(p.cloud.origin[i]) + t * f64::from(ray.direction[i])
            });
            weather::density(p.cloud, c, point) * dt
        })
        .sum())
}
fn at(e: [u32; 2], p: [u32; 2]) -> usize {
    (p[1] * e[0] + p[0]) as usize
}
fn count(e: [u32; 2]) -> usize {
    (e[0] * e[1]) as usize
}

/// Independent f64 reference for one actual coarse scratch cell. Invalid or
/// incomplete cells are zero, even when some individual full rays are sky.
pub fn coarse(work: Work, pixel: [u32; 2], rays: &[Ray]) -> Result<[f64; 4], Refusal> {
    let e = work.current.frame.extent;
    let he = work.half_extent();
    let p = work.current.frame.params;
    if rays.len() != count(e) || pixel[0] >= he[0] || pixel[1] >= he[1] {
        return Err(Refusal::InvalidViews);
    }
    let base = pixel.map(|x| x * 2);
    if base[0] + 1 >= e[0] || base[1] + 1 >= e[1] {
        return Ok([0.; 4]);
    }
    let center = camera_ray(work, base.map(|x| f64::from(x) + 1.));
    let ray = Ray {
        direction: center,
        opaque_distance: MAX_DISTANCE,
    };
    let Some((en, ex)) = segment(p.cloud, ray) else {
        return Ok([0.; 4]);
    };
    for dy in 0..2 {
        for dx in 0..2 {
            let q = [base[0] + dx, base[1] + dy];
            let r = rays[at(e, q)];
            if !sky(work, r, q.map(|x| f64::from(x) + 0.5)) {
                return Ok([0.; 4]);
            }
            let Some((a, b)) = segment(p.cloud, r) else {
                return Ok([0.; 4]);
            };
            if !segment_near(work, center, en, ex, r.direction, a, b) {
                return Ok([0.; 4]);
            }
        }
    }
    Ok([
        midpoint_tau(work, ray, en, ex)?,
        en,
        ex,
        f64::from(p.cloud.steps),
    ])
}
fn reconstruct_tau(
    work: Work,
    pixel: [u32; 2],
    ray: Ray,
    en: f64,
    ex: f64,
    tiles: &[[f64; 4]],
) -> Option<f64> {
    if !sky(work, ray, pixel.map(|x| f64::from(x) + 0.5)) {
        return None;
    }
    let e = work.current.frame.extent;
    let he = work.half_extent();
    let p = work.current.frame.params;
    let grid = pixel.map(|x| (f64::from(x) + 0.5) * 0.5 - 0.5);
    let base = grid.map(|x| x.floor() as i32);
    if (0..2).any(|i| base[i] < 0 || base[i] + 1 >= he[i] as i32) {
        return None;
    }
    let frac = grid.map(|x| x - x.floor());
    let mut taps = [0.; 4];
    for dy in 0..2 {
        for dx in 0..2 {
            let pos = [(base[0] + dx) as u32, (base[1] + dy) as u32];
            if (0..2).any(|i| 2 * pos[i] + 1 >= e[i]) {
                return None;
            }
            let tile = tiles[at(he, pos)];
            if !tile.into_iter().all(f64::is_finite)
                || tile[0] < f64::from(f32::MIN_POSITIVE)
                || tile[0] > f64::from(MAX_DISTANCE)
                || tile[1] < 0.
                || tile[2] <= tile[1]
                || tile[2] > f64::from(MAX_DISTANCE)
                || tile[3] != f64::from(p.cloud.steps)
            {
                return None;
            }
            let d = camera_ray(work, pos.map(|x| f64::from(x * 2) + 1.));
            let (a, b) = segment(
                p.cloud,
                Ray {
                    direction: d,
                    opaque_distance: MAX_DISTANCE,
                },
            )?;
            if tile[1] != a || tile[2] != b || !segment_near(work, ray.direction, en, ex, d, a, b) {
                return None;
            }
            taps[(dy * 2 + dx) as usize] = tile[0];
        }
    }
    let mn = taps.into_iter().fold(f64::INFINITY, f64::min);
    let mx = taps.into_iter().fold(f64::NEG_INFINITY, f64::max);
    if mx - mn > 0.01f64.max(0.20 * mn) {
        return None;
    }
    let x = frac[0];
    let y = frac[1];
    Some(
        ((1. - y) * ((1. - x) * taps[0] + x * taps[1]) + y * ((1. - x) * taps[2] + x * taps[3]))
            .clamp(mn, mx),
    )
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output {
    pub color: [f64; 4],
    /// tau, transmittance, 0=original/no hit, 1=spatial, 2=fresh full,
    /// actual full fallback midpoint count (never a timing statistic).
    pub diagnostic: [f64; 4],
}
fn compose(work: Work, ray: Ray, source: [f32; 4], tau: f64) -> Sample {
    let p = work.current.frame.params.cloud;
    let t = (-tau).exp();
    let opacity = -(-tau).exp_m1();
    let mu = ray
        .direction
        .into_iter()
        .zip(p.sun_direction)
        .map(|(a, b)| f64::from(a) * f64::from(b))
        .sum::<f64>()
        .clamp(-1., 1.);
    let g = f64::from(p.anisotropy);
    let phase = (1. - g * g) / (4. * std::f64::consts::PI * (1. + g * g - 2. * g * mu).powf(1.5));
    let scatter = std::array::from_fn(|i| {
        opacity * (f64::from(p.ambient[i]) + phase * f64::from(p.sun_radiance[i]))
    });
    Sample {
        scatter,
        transmittance: t,
        color: std::array::from_fn(|i| {
            if i == 3 {
                f64::from(source[i])
            } else {
                t * f64::from(source[i]) + scatter[i]
            }
        }),
    }
}
/// Separate f64 per-pixel reconstruction over independently reconstructed
/// coarse cells, with the original full-density integration on every refusal.
pub fn pixel(
    work: Work,
    pixel: [u32; 2],
    ray: Ray,
    source: [f32; 4],
    tiles: &[[f64; 4]],
) -> Result<Output, Refusal> {
    let e = work.current.frame.extent;
    let p = work.current.frame.params;
    if pixel[0] >= e[0] || pixel[1] >= e[1] || tiles.len() != count(work.half_extent()) {
        return Err(Refusal::InvalidViews);
    }
    let mut out = Output {
        color: source.map(f64::from),
        diagnostic: [0., 1., 0., 0.],
    };
    if !color_valid(source) {
        out.color = [0.; 4];
        return Ok(out);
    }
    if ray.validate().is_err() {
        return Ok(out);
    }
    let Some((en, ex)) = segment(p.cloud, ray) else {
        return Ok(out);
    };
    let (tau, mode, steps) = if let Some(tau) = reconstruct_tau(work, pixel, ray, en, ex, tiles) {
        (tau, 1., 0.)
    } else {
        (
            midpoint_tau(work, ray, en, ex)?,
            2.,
            f64::from(p.cloud.steps),
        )
    };
    let sample = compose(work, ray, source, tau);
    out.color = sample.color;
    out.diagnostic = [tau, sample.transmittance, mode, steps];
    Ok(out)
}
