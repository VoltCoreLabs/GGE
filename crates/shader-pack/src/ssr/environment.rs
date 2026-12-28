//! Explicit authored directional environment for owned current SSR. It is
//! not a scene probe, game input, temporal history or inferred radiance.
use super::{
    Action as SsrAction, Refusal, Work as SsrWork, dot, fresnel, idx, len, normal, scale, sub, v3,
};

pub const CONSTANT_BYTES: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Incident linear RGB radiance, +X/-X/+Y/-Y/+Z/-Z in fixed owned world axes.
    pub axes: [[f32; 3]; 6],
    pub strength: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    ssr: SsrWork,
    settings: Settings,
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "bounded owned explicit work selection"
)]
pub enum Action {
    Original,
    Fresnel(SsrWork),
    Environment(Work),
}
fn raw_bound(v: f32, upper: f32) -> bool {
    let b = v.to_bits();
    let m = b & 0x7fff_ffff;
    (b & 0x8000_0000 == 0 || m == 0) && m <= upper.to_bits()
}
fn normal_or_zero(v: f32, upper: f32) -> bool {
    let m = v.to_bits() & 0x7fff_ffff;
    raw_bound(v, upper) && (m == 0 || m >= f32::MIN_POSITIVE.to_bits())
}
fn color(v: [f32; 4]) -> bool {
    v[..3].iter().all(|&x| raw_bound(x, 64.)) && raw_bound(v[3], 1.)
}
fn material(v: [f32; 4]) -> bool {
    raw_bound(v[0], 1.)
        && v[0] < 0.9
        && normal_or_zero(v[1], 1.)
        && v[1] >= f32::MIN_POSITIVE
        && v[2].to_bits() == 1f32.to_bits()
        && v[3].to_bits() & 0x7fff_ffff == 0
}
fn optical(v: [f32; 4]) -> bool {
    v[..3].iter().all(|&x| normal_or_zero(x, 1.))
        && v[3].to_bits() == 1f32.to_bits()
        && v[..3].iter().any(|x| x.to_bits() & 0x7fff_ffff != 0)
}
pub fn select(ssr: SsrAction, settings: Settings) -> Result<Action, Refusal> {
    let SsrAction::Trace(ssr) = ssr else {
        return Ok(Action::Original);
    };
    if !normal_or_zero(settings.strength, 1.) {
        return Err(Refusal::InvalidSettings);
    }
    if settings.strength.to_bits() & 0x7fff_ffff == 0 {
        return Ok(Action::Fresnel(ssr));
    }
    if !settings
        .axes
        .iter()
        .flatten()
        .all(|&v| normal_or_zero(v, 64.))
    {
        return Err(Refusal::InvalidSettings);
    }
    if ssr.current().settings.strength < f32::MIN_POSITIVE {
        return Ok(Action::Original);
    }
    Ok(Action::Environment(Work { ssr, settings }))
}
impl Work {
    pub const fn ssr(self) -> SsrWork {
        self.ssr
    }
    pub const fn settings(self) -> Settings {
        self.settings
    }
    pub fn constants(self) -> Result<[u8; CONSTANT_BYTES], Refusal> {
        let mut bytes = [0; CONSTANT_BYTES];
        bytes[..super::TRACE_BYTES].copy_from_slice(&self.ssr.current().trace_constants()?);
        for (i, axis) in self.settings.axes.into_iter().enumerate() {
            for (k, v) in axis.into_iter().enumerate() {
                let offset = 48 + 16 * i + 4 * k;
                bytes[offset..offset + 4].copy_from_slice(&v.to_bits().to_le_bytes());
            }
        }
        bytes[144..148].copy_from_slice(&self.settings.strength.to_bits().to_le_bytes());
        Ok(bytes)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output {
    pub color: [f64; 4],
    pub weight: [f64; 3],
    pub radiance: [f64; 3],
    pub miss: bool,
    pub headroom: f64,
}
/// Independent f64 directional interpolation and bounded remaining-budget
/// differential over the actual old native reference; not history.
pub fn composite(
    work: Work,
    pixel: [u32; 2],
    image: fresnel::Image<'_>,
    reference: &[[f32; 4]],
) -> Result<Output, Refusal> {
    let frame = work.ssr.current();
    frame.validate()?;
    let e = frame.geometry.extent;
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
            reference.len(),
        ]
        .into_iter()
        .any(|v| v != count)
    {
        return Err(Refusal::InvalidViews);
    }
    let i = idx(e, pixel);
    let [base, old, m, n, f, r, h] = [
        image.base[i],
        reference[i],
        image.material[i],
        image.normals[i],
        image.optical_f0[i],
        image.reflection[i],
        image.hit[i],
    ];
    let mut out = Output {
        color: old.map(f64::from),
        weight: [0.; 3],
        radiance: [0.; 3],
        miss: false,
        headroom: 0.,
    };
    let d = image.depth[i];
    if !color(base)
        || !color(old)
        || old[3].to_bits() != base[3].to_bits()
        || !material(m)
        || !optical(f)
        || !raw_bound(d, 1.)
        || d.to_bits() & 0x7fff_ffff >= 1f32.to_bits()
        || !normal(n)
    {
        return Ok(out);
    }
    let Some(pos) = crate::ao::reconstruct(frame.geometry.projection, e, pixel, d)? else {
        return Ok(out);
    };
    let incident = scale(pos, 1. / len(pos));
    let facing = dot(v3(n), incident);
    if !(-1.0001..-0.05).contains(&facing) {
        return Ok(out);
    }
    let reflected = sub(incident, scale(v3(n), 2. * facing));
    let miss = r.into_iter().chain(h).all(|v| v.to_bits() == 0);
    let screen = if miss {
        if old.map(f32::to_bits) != base.map(f32::to_bits) {
            return Ok(out);
        }
        base
    } else {
        if fresnel::composite(frame, pixel, image)?.no_v.is_none() {
            return Ok(out);
        }
        r
    };
    let confidence = if miss { 0. } else { r[3] };
    // Exact binary32 ceiling gate, independent f64 remaining weight/math.
    let sharp = 1. - m[0];
    let ceiling = sharp * sharp * frame.settings.strength;
    if confidence >= ceiling {
        return Ok(out);
    }
    let headroom = f64::from(ceiling - confidence) * f64::from(work.settings.strength);
    if headroom < f64::from(f32::MIN_POSITIVE) {
        return Ok(out);
    }
    let sum = dot(reflected, reflected);
    if !(0.99..=1.01).contains(&sum) {
        return Ok(out);
    }
    let axes = work.settings.axes;
    let rough = f64::from(m[0]).powi(2);
    let no_v = (-facing).min(1.);
    out.miss = miss;
    out.headroom = headroom;
    for k in 0..3 {
        let directional = (0..3)
            .map(|a| {
                let face = 2 * a + usize::from(reflected[a] < 0.);
                reflected[a].powi(2) * f64::from(axes[face][k]) / sum
            })
            .sum::<f64>();
        let mean = axes.iter().map(|a| f64::from(a[k])).sum::<f64>() / 6.;
        let env = ((1. - rough) * directional + rough * mean).clamp(0., 64.);
        let f0 = f64::from(f[k]);
        let schlick = f0 + (1. - f0) * (1. - no_v).powi(5);
        let weight = f64::from(m[1]) * headroom * schlick.clamp(0., 1.);
        out.radiance[k] = env;
        out.weight[k] = weight;
        if weight >= f64::from(f32::MIN_POSITIVE) {
            let b = f64::from(base[k]);
            let o = f64::from(old[k]);
            let s = f64::from(screen[k]);
            out.color[k] = (o + (env - b) * weight).clamp(
                o.min(b).min(s).min(env).max(0.),
                o.max(b).max(s).max(env).min(64.),
            );
        }
    }
    Ok(out)
}
