//! Explicit current-only local emissive participating medium in GGE's owned fog lab.
//! A local effective source radiance per optical depth, not an external point light.
use super::{Error, Inputs, MAX_COLOR, Pixel, Work as FogWork, qualify};
use crate::ao::View;
pub const CONSTANT_BYTES: usize = 160;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emitter {
    /// Actual owner-authored centre and radius in the existing fixed-axis world metres.
    pub center: [f32; 3],
    pub radius: f32,
    /// Linear local effective medium source radiance per optical depth (RGB).
    pub radiance: [f32; 3],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    fog: FogWork,
    inputs: Inputs,
    emitter: Emitter,
}
impl Work {
    pub const fn fog(self) -> FogWork {
        self.fog
    }
    pub const fn views(self) -> [View; 6] {
        let i = self.inputs;
        [
            i.original.view,
            i.background.view,
            i.back_depth.view,
            i.front.view,
            i.front_depth.view,
            i.mask.view,
        ]
    }
    pub const fn emitter(self) -> Emitter {
        self.emitter
    }
    pub fn constants(self) -> [u8; CONSTANT_BYTES] {
        let mut bytes = [0; CONSTANT_BYTES];
        bytes[..super::CONSTANT_BYTES].copy_from_slice(&self.fog.constants());
        let v = self.emitter;
        let values = [
            v.center[0],
            v.center[1],
            v.center[2],
            v.radius,
            v.radiance[0],
            v.radiance[1],
            v.radiance[2],
            0.,
        ];
        for (dst, value) in bytes[super::CONSTANT_BYTES..]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(values)
        {
            *dst = value.to_le_bytes();
        }
        bytes
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "finite sealed local source admission without per-frame allocation"
)]
pub enum Action {
    Original,
    /// No local pass or local allocation; the existing global fog remains active.
    Fog(FogWork),
    Local(Work),
}
fn radiance(v: f32) -> bool {
    let b = v.to_bits();
    b & 0x7fff_ffff == 0 || (f32::MIN_POSITIVE.to_bits()..=16f32.to_bits()).contains(&b)
}
/// Pure selection. The old planner is still the actual weather/transition
/// authority, and its OFF path ignores every optional local input. Absent or
/// exactly zero local radiance chooses the literal existing fog route.
pub fn select(
    fog: super::Action,
    emitter: Option<Emitter>,
    inputs: Option<Inputs>,
) -> Result<Action, Error> {
    let super::Action::Apply(fog) = fog else {
        return Ok(Action::Original);
    };
    let Some(emitter) = emitter else {
        return Ok(Action::Fog(fog));
    };
    if !emitter.radiance.into_iter().all(radiance) {
        return Err(Error::InvalidSettings);
    }
    if emitter
        .radiance
        .into_iter()
        .all(|v| v.to_bits() & 0x7fff_ffff == 0)
    {
        return Ok(Action::Fog(fog));
    }
    if !emitter
        .center
        .into_iter()
        .all(|v| (-1024. ..=1024.).contains(&v))
        || !(0.25..=128.).contains(&emitter.radius)
    {
        return Err(Error::InvalidSettings);
    }
    let inputs = inputs.ok_or(Error::MissingInputs)?;
    qualify(fog.frame(), inputs)?;
    Ok(Action::Local(Work {
        fog,
        inputs,
        emitter,
    }))
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
fn optical(work: Work, dir: [f64; 3], a: f64, b: f64) -> f64 {
    let span = b - a;
    if span <= 0. {
        return 0.;
    }
    let fog = work.fog;
    let f = fog.frame();
    let base = f64::from(f.weather.geometry.origin[1]) - f64::from(f.settings.base_height);
    let beta = f64::from(fog.medium().height_falloff);
    let sigma = f64::from(fog.sigma());
    let h0 = base + dir[1] * a;
    let h1 = base + dir[1] * b;
    let lo = h0.min(h1);
    let hi = h0.max(h1);
    if beta == 0. || hi <= 0. {
        return sigma * span;
    }
    let above = if lo < 0. { span * hi / (hi - lo) } else { span };
    let k = beta * dir[1].abs() * above;
    let average = if k == 0. { 1. } else { -(-k).exp_m1() / k };
    sigma * ((span - above) + above * (-beta * lo.max(0.)).exp() * average).clamp(0., span)
}
#[derive(Clone, Copy)]
struct Integrated {
    t: f64,
    s: [f64; 3],
}
fn integrate(work: Work, dir: [f64; 3], a: f64, b: f64, acc: &mut Integrated, n: &mut u32) {
    if b <= a {
        return;
    }
    *n += 1;
    let tau = optical(work, dir, a, b);
    let e = work.emitter;
    let origin = work.fog.frame().weather.geometry.origin;
    let p = std::array::from_fn(|i| {
        f64::from(origin[i]) + dir[i] * (a + b) * 0.5 - f64::from(e.center[i])
    });
    let edge = (1. - dot(p, p) / f64::from(e.radius).powi(2)).clamp(0., 1.);
    let radial = edge * edge * (3. - 2. * edge);
    let weight = acc.t * (-(-tau).exp_m1()) * radial;
    for (s, v) in acc.s.iter_mut().zip(e.radiance) {
        *s += f64::from(v) * weight;
    }
    acc.t *= (-tau).exp();
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub added: [f64; 3],
    /// Actual second-pass segment count, clipped entry/exit metres, front coverage.
    pub diagnostic: [f64; 4],
}
/// Independent f64 local contribution using the old owner's independently
/// qualified opaque/sky/front path, not old optical transmittance inference.
/// Compare native old baseline color separately; no GPU timing claim.
pub fn evaluate(work: Work, px: [u32; 2], pixel: Pixel) -> Result<Sample, Error> {
    let old = super::evaluate(work.fog, px, pixel)?;
    let mut result = Sample {
        added: [0.; 3],
        diagnostic: [0.; 4],
    };
    if old.diagnostic[2] != 1. {
        return Ok(result);
    }
    let f = work.fog.frame();
    let g = f.weather.geometry;
    let direction = super::ray(g.projection, g.extent, px).map(f64::from);
    let e = work.emitter;
    let delta = std::array::from_fn(|i| f64::from(e.center[i]) - f64::from(g.origin[i]));
    let along = dot(delta, direction);
    let perpendicular = std::array::from_fn(|i| delta[i] - along * direction[i]);
    let disc = f64::from(e.radius).powi(2) - dot(perpendicular, perpendicular);
    if disc <= 0. {
        return Ok(result);
    }
    let coverage = old.diagnostic[1];
    let far = if coverage == 1. {
        old.optical[1]
    } else {
        old.optical[0]
    };
    let near = old.optical[1];
    let entry = (along - disc.sqrt()).max(0.);
    let exit = (along + disc.sqrt()).min(far);
    if exit <= entry {
        return Ok(result);
    }
    let mut acc = Integrated {
        t: (-optical(work, direction, 0., entry)).exp(),
        s: [0.; 3],
    };
    let mut front = [0.; 3];
    let mut captured = coverage == 0. || near <= entry;
    let mut n = 0;
    let step = (exit - entry) / 16.;
    for k in 0..16 {
        let a = entry + f64::from(k) * step;
        let b = if k == 15 {
            exit
        } else {
            entry + f64::from(k + 1) * step
        };
        if !captured && near <= b {
            integrate(work, direction, a, near, &mut acc, &mut n);
            front = acc.s;
            captured = true;
            integrate(work, direction, near, b, &mut acc, &mut n);
        } else {
            integrate(work, direction, a, b, &mut acc, &mut n);
        }
    }
    if !captured {
        front = acc.s;
    }
    result.added = std::array::from_fn(|i| {
        let v = if coverage == 0. {
            acc.s[i]
        } else if coverage == 1. {
            front[i]
        } else {
            acc.s[i] + (front[i] - acc.s[i]) * coverage
        };
        v.clamp(0., f64::from(e.radiance[i]))
    });
    result.diagnostic = [f64::from(n), entry, exit, coverage];
    Ok(result)
}
/// Reference additive composition over the actual old native RGB. No support
/// leaves the actual reference pixel unchanged; alpha is metadata only.
pub fn compose(old: [f32; 4], local: Sample) -> [f64; 4] {
    std::array::from_fn(|i| {
        if i == 3 || local.added[i] == 0. {
            f64::from(old[i])
        } else {
            (f64::from(old[i]) + local.added[i]).min(f64::from(MAX_COLOR))
        }
    })
}
