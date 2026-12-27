//! Current explicit optical F0 and angle-dependent convex SSR presentation.
//! Never reflected-light history, an inferred material or a game/PBR claim.
use super::{Frame, Refusal, dot, idx, len, normal, scale, sub, v3};

#[derive(Clone, Copy)]
pub struct Image<'a> {
    pub base: &'a [[f32; 4]],
    pub material: &'a [[f32; 4]],
    pub reflection: &'a [[f32; 4]],
    pub depth: &'a [f32],
    pub normals: &'a [[f32; 4]],
    pub optical_f0: &'a [[f32; 4]],
    pub hit: &'a [[f32; 4]],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output {
    pub color: [f64; 4],
    pub no_v: Option<f64>,
    pub weight: [f64; 3],
}
fn raw_bound(x: f32, upper: f32) -> bool {
    let b = x.to_bits();
    let m = b & 0x7fff_ffff;
    (b & 0x8000_0000 == 0 || m == 0) && m <= upper.to_bits()
}
fn normal_or_zero(x: f32, upper: f32) -> bool {
    let m = x.to_bits() & 0x7fff_ffff;
    raw_bound(x, upper) && (m == 0 || m >= f32::MIN_POSITIVE.to_bits())
}
fn color(v: [f32; 4]) -> bool {
    v[..3].iter().all(|&x| raw_bound(x, 64.)) && raw_bound(v[3], 1.)
}
fn depth(v: f32) -> bool {
    raw_bound(v, 1.) && (v.to_bits() & 0x7fff_ffff) < 1f32.to_bits()
}
fn f0(v: [f32; 4]) -> bool {
    v[..3].iter().all(|&x| normal_or_zero(x, 1.))
        && v[3].to_bits() == 1f32.to_bits()
        && v[..3].iter().any(|x| x.to_bits() & 0x7fff_ffff != 0)
}
fn mat(v: [f32; 4]) -> bool {
    raw_bound(v[0], 1.)
        && normal_or_zero(v[1], 1.)
        && v[2].to_bits() == 1f32.to_bits()
        && v[3].to_bits() & 0x7fff_ffff == 0
        && v[1] >= f32::MIN_POSITIVE
        && v[0] < 0.9
}
/// Independent f64 receiver angle and Schlick/convex blend. Discrete metric
/// hit admission follows the exact old ordered binary32 trace depth evidence.
pub fn composite(frame: Frame, pixel: [u32; 2], image: Image<'_>) -> Result<Output, Refusal> {
    frame.validate()?;
    let g = frame.geometry;
    let e = g.extent;
    let p = g.projection;
    let count = (e[0] * e[1]) as usize;
    if pixel[0] >= e[0]
        || pixel[1] >= e[1]
        || [
            image.base.len(),
            image.material.len(),
            image.reflection.len(),
            image.depth.len(),
            image.normals.len(),
            image.optical_f0.len(),
            image.hit.len(),
        ]
        .into_iter()
        .any(|n| n != count)
    {
        return Err(Refusal::InvalidViews);
    }
    let i = idx(e, pixel);
    let c = image.base[i];
    let r = image.reflection[i];
    let m = image.material[i];
    let n = image.normals[i];
    let f = image.optical_f0[i];
    let h = image.hit[i];
    let mut out = Output {
        color: c.map(f64::from),
        no_v: None,
        weight: [0.; 3],
    };
    if !color(c) {
        out.color = [0.; 4];
        return Ok(out);
    }
    if frame.settings.strength < f32::MIN_POSITIVE
        || !mat(m)
        || !color(r)
        || r[3] < f32::MIN_POSITIVE
        || !f0(f)
        || !depth(image.depth[i])
        || !normal(n)
    {
        return Ok(out);
    }
    if h[3].to_bits() != 1f32.to_bits()
        || !raw_bound(h[2], p.far)
        || h[2] <= 0.
        || (0..2).any(|k| {
            !raw_bound(h[k], (e[k] - 1) as f32) || h[k].to_bits() != (h[k] as u32 as f32).to_bits()
        })
    {
        return Ok(out);
    }
    let target = [h[0] as u32, h[1] as u32];
    if target == pixel {
        return Ok(out);
    }
    let j = idx(e, target);
    let hd = image.depth[j];
    let hn = image.normals[j];
    if !depth(hd) || !normal(hn) || !color(image.base[j]) {
        return Ok(out);
    }
    let ratio = p.near / p.far;
    let hz = p.near / (1. - hd * (1. - ratio));
    if h[2].to_bits() != hz.to_bits() {
        return Ok(out);
    }
    let Some(pos) = crate::ao::reconstruct(p, e, pixel, image.depth[i])? else {
        return Ok(out);
    };
    let incident = scale(pos, 1. / len(pos));
    let facing = dot(v3(n), incident);
    if !(-1.0001..-0.05).contains(&facing) {
        return Ok(out);
    }
    let reflected = sub(incident, scale(v3(n), 2. * facing));
    if dot(v3(hn), reflected) >= -0.05 {
        return Ok(out);
    }
    let no_v = (-facing).min(1.);
    out.no_v = Some(no_v);
    for k in 0..3 {
        let f0 = f64::from(f[k]);
        let fresnel = f0 + (1. - f0) * (1. - no_v).powi(5);
        let w = f64::from(m[1]) * f64::from(r[3]) * fresnel.clamp(0., 1.);
        out.weight[k] = w;
        if w >= f64::from(f32::MIN_POSITIVE) && c[k].to_bits() != r[k].to_bits() {
            out.color[k] = (f64::from(c[k]) * (1. - w) + f64::from(r[k]) * w)
                .clamp(f64::from(c[k].min(r[k])), f64::from(c[k].max(r[k])));
        }
    }
    Ok(out)
}
