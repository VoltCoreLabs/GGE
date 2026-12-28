//! Distinct bounded owned sun-disk boundary radiance. Explicit owner-known
//! sunless original+boundary, not inferred from color or inferred irradiance.
use super::*;

pub const CONSTANT_BYTES: usize = 144;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SunlessRole {
    /// Entire original visible sky lane, including any unclassified residual.
    OriginalVisibleSkyAndResidual,
    /// Explicit unscattered boundary contribution, without any disk.
    BoundaryContribution,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SunlessProof {
    pub stamp: Stamp,
    pub role: SunlessRole,
    pub view: View,
}
/// The legitimate current owner explicitly attests both source semantics.
/// Same old actual atmosphere inputs, plus separately typed sunless proofs;
/// merely retagging an already completed sky is not this contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SunlessInputs {
    pub atmosphere: AtmosphereInputs,
    pub original: SunlessProof,
    pub boundary: SunlessProof,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Explicit independent incident boundary disk radiance, not old irradiance.
    pub radiance: [f32; 3],
    pub angular_radius_rad: f32,
    pub edge_feather_rad: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    atmosphere: AtmosphereWork,
    views: [View; 7],
    settings: Settings,
    chord: [f32; 2],
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "finite owned explicit current plan"
)]
pub enum Action {
    Original,
    Atmosphere(AtmosphereWork),
    Disk(Work),
}
fn chord_thresholds(s: Settings) -> Result<[f32; 2], Error> {
    let r = s.angular_radius_rad;
    let f = s.edge_feather_rad;
    if !(0.002..=0.02).contains(&r)
        || !(0.00025..=r * 0.5).contains(&f)
        || !r.is_normal()
        || !f.is_normal()
    {
        return Err(Error::InvalidSettings);
    }
    let r = f64::from(r);
    let f = f64::from(f);
    let chord = [r - f, r + f].map(|a| (4. * (a * 0.5).sin().powi(2)) as f32);
    if !valid_chord(chord) {
        return Err(Error::InvalidSettings);
    }
    Ok(chord)
}
pub(super) fn valid_chord(c: [f32; 2]) -> bool {
    c[0].is_normal()
        && c[1].is_normal()
        && c[0] >= 0.00000099
        && c[1] <= 0.0009
        && c[1] - c[0] >= 0.000001
}
/// OFF/unknown old action and zero radiance preserve the literal original or
/// old atmosphere selection before optional sunless evidence or disk support.
pub fn select(
    action: AtmosphereAction,
    settings: Settings,
    inputs: Option<SunlessInputs>,
) -> Result<Action, Error> {
    let AtmosphereAction::Apply(atmosphere) = action else {
        return Ok(Action::Original);
    };
    if !settings
        .radiance
        .into_iter()
        .all(|v| positive_bounded(v, 64.))
    {
        return Err(Error::InvalidSettings);
    }
    if settings.radiance.into_iter().all(raw_zero) {
        return Ok(Action::Atmosphere(atmosphere));
    }
    let chord = chord_thresholds(settings)?;
    let inputs = inputs.ok_or(Error::MissingInputs)?;
    let old = inputs.atmosphere;
    let f = atmosphere.frame();
    qualify(f, old.base, Role::BoundarySky)?;
    if old.ray != atmosphere.ray
        || old.base.sky != atmosphere.boundary
        || old.ray.stamp != f.geometry.stamp
        || old.ray.role != Role::SkyRay
        || inputs.original.role != SunlessRole::OriginalVisibleSkyAndResidual
        || inputs.boundary.role != SunlessRole::BoundaryContribution
        || inputs.original.stamp != old.base.base.stamp
        || inputs.boundary.stamp != old.base.sky.stamp
        || inputs.original.view != old.base.base.view
        || inputs.boundary.view != old.base.sky.view
    {
        return Err(Error::StaleEvidence);
    }
    if !view_ok(old.ray.view, Format::Float4, f.geometry.extent) {
        return Err(Error::InvalidViews);
    }
    let views = [
        old.base.base.view,
        old.base.direct.view,
        old.base.ambient.view,
        old.base.sky.view,
        old.base.mask.view,
        old.base.depth.view,
        old.ray.view,
    ];
    if !unique(&views) {
        return Err(Error::Aliased);
    }
    Ok(Action::Disk(Work {
        atmosphere,
        views,
        settings,
        chord,
    }))
}
impl Work {
    pub const fn atmosphere(self) -> AtmosphereWork {
        self.atmosphere
    }
    pub const fn views(self) -> [View; 7] {
        self.views
    }
    pub const fn chord(self) -> [f32; 2] {
        self.chord
    }
    pub const fn settings(self) -> Settings {
        self.settings
    }
    pub fn constants(self) -> Result<[u8; CONSTANT_BYTES], Error> {
        let mut bytes = [0; CONSTANT_BYTES];
        bytes[..ATMOSPHERE_CONSTANT_BYTES].copy_from_slice(&self.atmosphere.constants()?);
        for (i, v) in self.settings.radiance.into_iter().enumerate() {
            bytes[112 + i * 4..116 + i * 4].copy_from_slice(&v.to_bits().to_le_bytes());
        }
        for (i, v) in self.chord.into_iter().enumerate() {
            bytes[128 + i * 4..132 + i * 4].copy_from_slice(&v.to_bits().to_le_bytes());
        }
        Ok(bytes)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output {
    pub color: [f64; 4],
    pub disk_mask: f64,
    pub visibility: f64,
    pub transmittance: [f64; 3],
    pub radiance_add: [f64; 3],
}
fn raw_bound(v: f32, cap: f32) -> bool {
    let b = v.to_bits();
    let m = b & 0x7fff_ffff;
    (b & 0x8000_0000 == 0 || m == 0) && m <= cap.to_bits()
}
fn color(v: [f32; 4]) -> bool {
    v[..3].iter().all(|&x| raw_bound(x, 64.)) && raw_bound(v[3], 1.)
}
fn normalize(v: [f32; 3]) -> [f64; 3] {
    let v = v.map(f64::from);
    let len = v.into_iter().map(|x| x * x).sum::<f64>().sqrt();
    v.map(|x| x / len)
}
/// Independent f64 disk support and old finite optical column. Uses the real
/// old native reference color/diagnostic, not a reconstruction that can round
/// differently or be retagged as a current source.
pub fn pixel(work: Work, p: Pixel, ray: [f32; 4], old: [f32; 4], diag: [f32; 4]) -> Output {
    let mut out = Output {
        color: old.map(f64::from),
        disk_mask: 0.,
        visibility: 0.,
        transmittance: [0.; 3],
        radiance_add: [0.; 3],
    };
    let changed = (0..3).any(|k| old[k].to_bits() != p.base[k].to_bits());
    if !color(p.base)
        || !color(old)
        || old[3].to_bits() != p.base[3].to_bits()
        || diag.map(f32::to_bits)
            != [
                1f32.to_bits(),
                2f32.to_bits(),
                if changed { 1f32.to_bits() } else { 0 },
                0,
            ]
        || !raw_zero(p.mask[0])
        || p.mask[1].to_bits() != 1f32.to_bits()
        || p.mask[2].to_bits() != 1f32.to_bits()
        || !raw_zero(p.mask[3])
        || p.depth.to_bits() != 1f32.to_bits()
        || !p.direct.into_iter().all(raw_zero)
        || !p.ambient.into_iter().all(raw_zero)
        || !p.sky[..3].iter().all(|&v| positive_bounded(v, 64.))
        || !raw_zero(p.sky[3])
        || (0..3).any(|k| (p.sky[k].to_bits() & 0x7fff_ffff) > (p.base[k].to_bits() & 0x7fff_ffff))
        || !unit([ray[0], ray[1], ray[2]])
        || !raw_bound(ray[1], 1.)
        || !positive_bounded(ray[3], 1.)
        || raw_zero(ray[3])
    {
        return out;
    }
    let a = work.atmosphere.settings();
    if a.to_sun[1] <= 0. {
        return out;
    }
    let nr = normalize([ray[0], ray[1], ray[2]]);
    let ns = normalize(a.to_sun);
    let chord2 = nr
        .into_iter()
        .zip(ns)
        .map(|(r, s)| (r - s).powi(2))
        .sum::<f64>();
    let [inner, outer] = work.chord.map(f64::from);
    if chord2 >= outer {
        return out;
    }
    let t = ((outer - chord2) / (outer - inner)).clamp(0., 1.);
    let mask = t * t * (3. - 2. * t);
    let v = (f64::from(a.to_sun[1]) / 0.04).clamp(0., 1.);
    let visibility = v * v * (3. - 2. * v);
    let mu = f64::from(ray[1]).clamp(0., 1.);
    let mass = 1. / (mu * mu + 0.0225 * (1. - mu * mu)).sqrt();
    let lighting = work.atmosphere.lighting();
    out.disk_mask = mask;
    out.visibility = visibility;
    for k in 0..3 {
        let tau = [0.062, 0.12, 0.29][k] * f64::from(a.rayleigh_density)
            + 0.08 * f64::from(a.mie_density);
        let t = (-tau * mass).exp();
        let delta = f64::from(ray[3])
            * mask
            * visibility
            * t
            * f64::from(work.settings.radiance[k])
            * f64::from(lighting.sky[k]);
        out.transmittance[k] = t;
        out.radiance_add[k] = delta;
        if delta >= f64::from(f32::MIN_POSITIVE) {
            let next = (f64::from(old[k]) + delta).min(64.);
            if next > f64::from(old[k]) {
                out.color[k] = next;
            }
        }
    }
    out
}
