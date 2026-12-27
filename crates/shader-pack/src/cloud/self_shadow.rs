//! Distinct owned current-only bounded volumetric self-shadow proxy.
//! No scene occluder, temporal history, inferred weather or measured timing.
use super::{Ray, Refusal, Sample, Settings, color_valid, segment, temporal, weather};
use crate::preview::{View, ViewFormat};

pub const CONSTANT_BYTES: usize = 160;
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LightQuality {
    #[default]
    Low,
    High,
}
impl LightQuality {
    pub const fn steps(self) -> u32 {
        match self {
            Self::Low => 2,
            Self::High => 4,
        }
    }
}
/// Identity of the actual distinct same-frame scene-linear and metric-ray sources.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Inputs {
    pub generation: u64,
    pub submission: u64,
    pub source: View,
    pub rays: View,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    current: temporal::CoveredFrame,
    inputs: Inputs,
    light: LightQuality,
}
impl Work {
    pub const fn current(self) -> temporal::CoveredFrame {
        self.current
    }
    pub const fn inputs(self) -> Inputs {
        self.inputs
    }
    pub fn constants(self) -> Result<[u8; CONSTANT_BYTES], Refusal> {
        let f = self.current.frame;
        let old = f
            .params
            .constants_with_coverage(f.extent, self.current.coverage)?;
        let mut bytes = [0; CONSTANT_BYTES];
        bytes[..weather::CONSTANT_BYTES].copy_from_slice(&old);
        bytes[weather::CONSTANT_BYTES..weather::CONSTANT_BYTES + 4]
            .copy_from_slice(&self.light.steps().to_le_bytes());
        Ok(bytes)
    }
}
/// Preserve the original OFF/empty weather bypass before optional source evidence.
pub fn select(
    enabled: bool,
    current: temporal::CoveredFrame,
    light: LightQuality,
    inputs: Option<Inputs>,
) -> Result<Option<Work>, Refusal> {
    let temporal::CoveredAction::Active(plan) = temporal::select_covered(enabled, current, None)?
    else {
        return Ok(None);
    };
    let current = plan.current();
    let f = current.frame;
    let inputs = inputs.ok_or(Refusal::InvalidViews)?;
    if inputs.generation != f.generation
        || inputs.submission != f.sequence
        || [inputs.source, inputs.rays].into_iter().any(|v| {
            v.extent != f.extent
                || v.format != ViewFormat::Rgba32Float
                || v.samples != 1
                || v.mip_level != 0
                || v.array_slice != 0
        })
    {
        return Err(Refusal::InvalidViews);
    }
    if inputs.source.resource == inputs.rays.resource {
        return Err(Refusal::AliasedViews);
    }
    Ok(Some(Work {
        current,
        inputs,
        light,
    }))
}
fn light_segment(p: Settings, point: [f64; 3]) -> Option<(f64, f64)> {
    let mut lo = 0f64;
    let mut hi = 400000f64;
    for (i, o) in point.into_iter().enumerate() {
        let d = f64::from(p.sun_direction[i]);
        let a = f64::from(p.box_min[i]);
        let b = f64::from(p.box_max[i]);
        if d.abs() < f64::from(f32::MIN_POSITIVE) {
            if o < a || o > b {
                return None;
            }
        } else {
            let x = (a - o) / d;
            let y = (b - o) / d;
            lo = lo.max(x.min(y));
            hi = hi.min(x.max(y));
        }
        if hi <= lo {
            return None;
        }
    }
    Some((lo, hi))
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output {
    pub sample: Sample,
    /// Second-pass primary midpoint count, secondary midpoint count, direct loss,
    /// independently integrated opacity (not inferred from old native T).
    pub diagnostic: [f64; 4],
}
/// Independent f64 optical path integration; secondary rays sample the same
/// actual advected weather field. The native route inherits raw T/alpha/no-loss
/// from the actual original first pass; this f64 result is its mathematical
/// comparison, not reconstructed old binary32 opacity or GPU time.
pub fn pixel(work: Work, ray: Ray, source: [f32; 4]) -> Result<Output, Refusal> {
    let f = work.current.frame;
    let p = f.params.cloud;
    let controls = f.params.controls_with_coverage(work.current.coverage)?;
    let mut out = Output {
        sample: Sample {
            scatter: [0.; 3],
            transmittance: 1.,
            color: source.map(f64::from),
        },
        diagnostic: [0.; 4],
    };
    if !color_valid(source) {
        out.sample.color = [0.; 4];
        return Ok(out);
    }
    if ray.validate().is_err() {
        return Ok(out);
    }
    let Some((en, ex)) = segment(p, ray) else {
        return Ok(out);
    };
    let dt = (ex - en) / f64::from(p.steps);
    let mut tau = 0.;
    let mut loss = 0.;
    let mut secondary = 0u32;
    let direct = p.sun_radiance.into_iter().any(|v| v > 0.);
    for n in 0..p.steps {
        let t = en + (f64::from(n) + 0.5) * dt;
        let point =
            std::array::from_fn(|i| f64::from(p.origin[i]) + t * f64::from(ray.direction[i]));
        let optical = weather::density(p, controls, point) * dt;
        let prefix = f64::exp(-tau);
        if direct
            && optical > 0.
            && prefix > 0.
            && let Some((a, b)) = light_segment(p, point)
        {
            let dl = (b - a) / f64::from(work.light.steps());
            let mut light = 0.;
            for k in 0..work.light.steps() {
                let t = a + (f64::from(k) + 0.5) * dl;
                let q = std::array::from_fn(|i| point[i] + t * f64::from(p.sun_direction[i]));
                light += weather::density(p, controls, q) * dl;
                secondary += 1;
            }
            loss += prefix * -(-optical).exp_m1() * -(-light).exp_m1();
        }
        tau += optical;
    }
    let transmittance = (-tau).exp();
    let opacity = -(-tau).exp_m1();
    let loss = loss.clamp(0., opacity);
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
        opacity * f64::from(p.ambient[i]) + (opacity - loss) * phase * f64::from(p.sun_radiance[i])
    });
    out.sample = Sample {
        scatter,
        transmittance,
        color: std::array::from_fn(|i| {
            if i == 3 {
                f64::from(source[i])
            } else {
                transmittance * f64::from(source[i]) + scatter[i]
            }
        }),
    };
    out.diagnostic = [f64::from(p.steps), f64::from(secondary), loss, opacity];
    Ok(out)
}
