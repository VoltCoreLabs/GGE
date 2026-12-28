//! Explicit current-only bounded isotropic cloud redistribution proxy.
//! No second density integration, physical energy claim or inferred scene input.
use super::{MAX_DISTANCE, Ray, Refusal, self_shadow, temporal};

pub const CONSTANT_BYTES: usize = 176;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    single: self_shadow::Work,
    light: self_shadow::LightQuality,
    fraction: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "bounded explicit current work without allocation"
)]
pub enum Action {
    Original,
    SingleShadow(self_shadow::Work),
    Multiple(Work),
}
fn nonnegative(v: f32) -> bool {
    let b = v.to_bits();
    let m = b & 0x7fff_ffff;
    (b & 0x8000_0000 == 0 || m == 0) && m < 0x7f80_0000
}
fn bound(v: f32, upper: f32) -> bool {
    nonnegative(v) && (v.to_bits() & 0x7fff_ffff) <= upper.to_bits()
}
fn normal_or_zero(v: f32, upper: f32) -> bool {
    let m = v.to_bits() & 0x7fff_ffff;
    bound(v, upper) && (m == 0 || m >= f32::MIN_POSITIVE.to_bits())
}
/// Zero fraction explicitly selects the literal old self-shadow; OFF/empty
/// returns Original before optional evidence and extra controls.
pub fn select(
    enabled: bool,
    current: temporal::CoveredFrame,
    light: self_shadow::LightQuality,
    fraction: f32,
    inputs: Option<self_shadow::Inputs>,
) -> Result<Action, Refusal> {
    let Some(single) = self_shadow::select(enabled, current, light, inputs)? else {
        return Ok(Action::Original);
    };
    if !normal_or_zero(fraction, 0.5) {
        return Err(Refusal::InvalidSettings);
    }
    if fraction.to_bits() & 0x7fff_ffff == 0 {
        return Ok(Action::SingleShadow(single));
    }
    Ok(Action::Multiple(Work {
        single,
        light,
        fraction,
    }))
}
impl Work {
    pub const fn single(self) -> self_shadow::Work {
        self.single
    }
    pub const fn fraction(self) -> f32 {
        self.fraction
    }
    pub fn constants(self) -> Result<[u8; CONSTANT_BYTES], Refusal> {
        let mut bytes = [0; CONSTANT_BYTES];
        bytes[..self_shadow::CONSTANT_BYTES].copy_from_slice(&self.single.constants()?);
        bytes[160..164].copy_from_slice(&self.fraction.to_bits().to_le_bytes());
        Ok(bytes)
    }
}
/// Actual current outputs of the two literal native writers. Not imports,
/// guessed opacity, previous history, or independent environment samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeReference {
    pub unshadowed_color: [f32; 4],
    pub unshadowed_scatter_t: [f32; 4],
    pub geometry: [f32; 4],
    pub single_color: [f32; 4],
    pub single_scatter_t: [f32; 4],
    /// Actual primary/secondary counts, lost direct weight and separately
    /// integrated opacity from the second native pass.
    pub diagnostic: [f32; 4],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output {
    pub color: [f64; 4],
    pub scatter_t: [f64; 4],
    pub candidate: [f64; 3],
}
fn ordered_pair(first: [f32; 4], second: [f32; 4]) -> bool {
    (0..3).all(|k| {
        nonnegative(first[k])
            && nonnegative(second[k])
            && (first[k].to_bits() & 0x7fff_ffff) >= (second[k].to_bits() & 0x7fff_ffff)
    })
}
/// Independent f64 isotropic proxy using the actual measured loss/opacity.
/// Native additions are capped to the two actual old outputs; no reconstruction
/// of old opacity from T or claim of exact radiative transport/conservation.
pub fn pixel(work: Work, ray: Ray, source: [f32; 4], r: NativeReference) -> Output {
    let mut out = Output {
        color: r.single_color.map(f64::from),
        scatter_t: r.single_scatter_t.map(f64::from),
        candidate: [0.; 3],
    };
    let geo = r.geometry;
    if !source[..3].iter().all(|&x| bound(x, 10000.))
        || !bound(source[3], 1.)
        || ray.validate().is_err()
        || !bound(ray.opaque_distance, MAX_DISTANCE)
        || !geo[..3].iter().all(|&x| bound(x, MAX_DISTANCE))
        || geo[3].to_bits() != ray.opaque_distance.to_bits()
        || geo[2] <= geo[1]
        || geo[2] > ray.opaque_distance
        || ((geo[0].to_bits() & 0x7fff_ffff) != 0 && (geo[0] < geo[1] || geo[0] > geo[2]))
        || !ordered_pair(r.unshadowed_scatter_t, r.single_scatter_t)
        || !ordered_pair(r.unshadowed_color, r.single_color)
        || r.unshadowed_color[3].to_bits() != source[3].to_bits()
        || r.single_color[3].to_bits() != source[3].to_bits()
        || !bound(r.unshadowed_scatter_t[3], 1.)
        || r.unshadowed_scatter_t[3].to_bits() != r.single_scatter_t[3].to_bits()
    {
        return out;
    }
    let settings = work.single.current().frame.params.cloud;
    let [primary, secondary, loss, opacity] = r.diagnostic;
    let light = work.light.steps();
    if primary.to_bits() != (settings.steps as f32).to_bits()
        || !bound(secondary, (settings.steps * light) as f32)
        || secondary <= 0.
        || secondary.to_bits() != ((secondary as u32) as f32).to_bits()
        || !(secondary as u32).is_multiple_of(light)
        || !bound(loss, 1.)
        || !bound(opacity, 1.)
        || loss.to_bits() & 0x7fff_ffff == 0
        || (loss.to_bits() & 0x7fff_ffff) > (opacity.to_bits() & 0x7fff_ffff)
        || !settings.sun_radiance.into_iter().all(|v| bound(v, 1000.))
    {
        return out;
    }
    let factor = f64::from(loss) * f64::from(opacity) * f64::from(work.fraction)
        / (4. * std::f64::consts::PI);
    for k in 0..3 {
        let candidate = factor * f64::from(settings.sun_radiance[k]);
        out.candidate[k] = candidate;
        let old_scatter = f64::from(r.single_scatter_t[k]);
        let old_color = f64::from(r.single_color[k]);
        let unshadowed = f64::from(r.unshadowed_scatter_t[k]);
        let room = unshadowed - old_scatter;
        if candidate <= 0. || room <= 0. {
            continue;
        }
        // Independent double-precision fill and bounded actual representable
        // change. Native binary32 may round the active contribution differently.
        let next = f64::from((old_scatter + candidate.min(room)).min(unshadowed) as f32);
        let delta = next - old_scatter;
        if delta <= 0. {
            continue;
        }
        out.scatter_t[k] = next;
        let next_color = (old_color + delta).min(f64::from(r.unshadowed_color[k]));
        if next_color > old_color {
            out.color[k] = next_color;
        }
    }
    out
}
