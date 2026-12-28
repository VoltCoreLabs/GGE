//! Explicit owned local density with the same effective per-ray source as old fog.
//! No new light, visibility, game source or temporal inference.
use super::{Error, Inputs, MAX_COLOR, Pixel, Work as FogWork, qualify};
use crate::ao::View;
pub const CONSTANT_BYTES: usize = 160;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Density {
    /// Actual owner-authored centre and radius in the existing fixed-axis world metres.
    pub center: [f32; 3],
    pub radius: f32,
    /// Peak additional extinction per world metre, normal nonnegative or exact zero.
    pub peak: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    fog: FogWork,
    inputs: Inputs,
    density: Density,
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
    pub const fn density(self) -> Density {
        self.density
    }
    pub fn constants(self) -> [u8; CONSTANT_BYTES] {
        let mut bytes = [0; CONSTANT_BYTES];
        bytes[..super::CONSTANT_BYTES].copy_from_slice(&self.fog.constants());
        let v = self.density;
        let values = [
            v.center[0],
            v.center[1],
            v.center[2],
            v.radius,
            v.peak,
            0.,
            0.,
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
    reason = "finite sealed local density admission without per-frame allocation"
)]
pub enum Action {
    Original,
    /// No local pass or local allocation; the existing global fog remains active.
    Fog(FogWork),
    Local(Work),
}
fn peak(v: f32) -> bool {
    let b = v.to_bits();
    b & 0x7fff_ffff == 0 || (f32::MIN_POSITIVE.to_bits()..=0.15f32.to_bits()).contains(&b)
}
/// Pure selection. The old planner is still the actual weather/transition
/// authority, and its OFF path ignores every optional local input. Absent or
/// exactly zero local density chooses the literal existing fog route.
pub fn select(
    fog: super::Action,
    density: Option<Density>,
    inputs: Option<Inputs>,
) -> Result<Action, Error> {
    let super::Action::Apply(fog) = fog else {
        return Ok(Action::Original);
    };
    let Some(density) = density else {
        return Ok(Action::Fog(fog));
    };
    if !peak(density.peak) {
        return Err(Error::InvalidSettings);
    }
    if density.peak.to_bits() & 0x7fff_ffff == 0 {
        return Ok(Action::Fog(fog));
    }
    if !density
        .center
        .into_iter()
        .all(|v| (-1024. ..=1024.).contains(&v))
        || !(0.25..=128.).contains(&density.radius)
    {
        return Err(Error::InvalidSettings);
    }
    let inputs = inputs.ok_or(Error::MissingInputs)?;
    qualify(fog.frame(), inputs)?;
    Ok(Action::Local(Work {
        fog,
        inputs,
        density,
    }))
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
/// Independent analytic polynomial antiderivative, not the native GL3 rule.
/// Path length is clipped to the actual known layer endpoint.
fn tau(density: Density, origin: [f32; 3], ray: [f64; 3], path: f64) -> f64 {
    let v = std::array::from_fn(|i| f64::from(density.center[i]) - f64::from(origin[i]));
    let norm2 = dot(ray, ray);
    let tc = dot(v, ray) / norm2;
    let perp = std::array::from_fn(|i| v[i] - tc * ray[i]);
    let radius2 = f64::from(density.radius).powi(2);
    let chord2 = (radius2 - dot(perp, perp)) / norm2;
    if chord2 <= 0. {
        return 0.;
    }
    let h = chord2.sqrt();
    let a = (-h).max(-tc);
    let b = h.min(path - tc);
    if b <= a {
        return 0.;
    }
    // Integrate (h²-s²)² in normalized chord coordinates. This is
    // independent of the positive quadrature used by the native shader.
    let primitive = |x: f64| x - 2. * x.powi(3) / 3. + x.powi(5) / 5.;
    let scale = (chord2 * norm2 / radius2).powi(2);
    let integrated = (h * scale * (primitive(b / h) - primitive(a / h))).max(0.);
    (f64::from(density.peak) * norm2.sqrt() * integrated)
        .clamp(0., f64::from(density.peak) * norm2.sqrt() * (b - a))
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub delta: [f64; 3],
    /// Local optical depth back/front (zero for unused lane), old coverage and support.
    pub diagnostic: [f64; 4],
}
/// Reuse actual old native transmittances, not 1-T or a recomposed old pixel.
/// The independent old fog reference is still checked separately by the native fixture.
pub fn evaluate(
    work: Work,
    px: [u32; 2],
    p: Pixel,
    old_optical: [f32; 4],
    old_diagnostic: [f32; 4],
) -> Result<Sample, Error> {
    let old = super::evaluate(work.fog, px, p)?;
    let none = Sample {
        delta: [0.; 3],
        diagnostic: [0.; 4],
    };
    let [far, near, tb_native, tf_native] = old_optical;
    let [samples, coverage, valid, reserved] = old_diagnostic;
    let zero = |v: f32| v.to_bits() & 0x7fff_ffff == 0;
    let nonnegative = |v: f32| v.is_finite() && (v.to_bits() >> 31 == 0 || zero(v));
    let steps = u32::from_le_bytes(
        work.fog.constants()[120..124]
            .try_into()
            .expect("fixed fog ABI"),
    );
    if old.diagnostic[2] != 1.
        || valid.to_bits() != 1f32.to_bits()
        || !zero(reserved)
        || !old_optical
            .into_iter()
            .chain(old_diagnostic)
            .all(nonnegative)
        || coverage > 1.
        || (!zero(coverage) && coverage.to_bits() < f32::MIN_POSITIVE.to_bits())
        || (samples != steps as f32 && samples != (steps + 1) as f32)
        || far <= 0.
        || far > work.fog.frame().settings.max_distance
        || near > far
        || tb_native > tf_native
        || tf_native > 1.
        || if zero(coverage) {
            !zero(near) || tf_native.to_bits() != 1f32.to_bits() || !zero(p.front[3])
        } else {
            near <= 0. || p.front[3].to_bits() != coverage.to_bits()
        }
    {
        return Ok(none);
    }
    let f = work.fog.frame();
    let geom = f.weather.geometry;
    let ray = super::ray(geom.projection, geom.extent, px).map(f64::from);
    let cover = f64::from(old_diagnostic[1]);
    let tb = if cover == 1. {
        0.
    } else {
        tau(work.density, geom.origin, ray, f64::from(old_optical[0]))
    };
    let tf = if cover == 0. {
        0.
    } else {
        tau(work.density, geom.origin, ray, f64::from(old_optical[1]))
    };
    if tb == 0. && tf == 0. {
        return Ok(none);
    }
    let mu = dot(ray, f.light.to_sun.map(f64::from)).clamp(-1., 1.);
    let g = f64::from(f.settings.anisotropy);
    let phase = (1. - g * g) / (4. * std::f64::consts::PI * (1. + g * g - 2. * g * mu).powf(1.5));
    let sun = work.fog.adjusted_sun();
    let ambient = work.fog.adjusted_ambient();
    let tint = work.fog.medium().tint;
    let wb = f64::from(old_optical[2]) * (-(-tb).exp_m1());
    let wf = f64::from(old_optical[3]) * (-(-tf).exp_m1());
    let delta = std::array::from_fn(|i| {
        let light = (f64::from(tint[i]) * (f64::from(ambient[i]) + f64::from(sun[i]) * phase))
            .clamp(0., 64.);
        let db = (light - f64::from(p.background[i])) * wb;
        let df = (light - f64::from(p.front[i])) * wf;
        if cover == 0. {
            db
        } else if cover == 1. {
            df
        } else {
            db + (df - db) * cover
        }
    });
    Ok(Sample {
        delta,
        diagnostic: [tb, tf, cover, 1.],
    })
}
pub fn compose(old: [f32; 4], sample: Sample) -> [f64; 4] {
    let mut result = old.map(f64::from);
    for (dst, delta) in result[..3].iter_mut().zip(sample.delta) {
        if delta != 0. {
            *dst = (*dst + delta).clamp(0., f64::from(MAX_COLOR));
        }
    }
    result
}
