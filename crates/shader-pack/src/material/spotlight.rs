//! Explicit current authored local spotlight absent from the eight-source v1 material base.
//! Its provided per-receiver visibility is light-specific owner evidence, not a shadow renderer.
use super::{
    Action as BaseAction, CONSTANT_BYTES, Error, Frame, Inputs as BaseInputs, Pixel,
    Planner as BasePlanner, Proven, Role, Sample, Work as BaseWork, qualify, unique, view_ok,
};
use crate::ao::Format;
use std::num::NonZeroU64;

pub const CONSTANT_BYTES_SPOTLIGHT: usize = 128;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spotlight {
    /// Owner-defined source identity shared by the absence and visibility evidence.
    pub key: NonZeroU64,
    /// Position relative to this current fixed-axis camera, world metres.
    pub position: [f32; 3],
    pub range: f32,
    pub forward: [f32; 3],
    pub outer_cos: f32,
    /// Unitless bounded linear incident scale, not a calibrated luminous intensity.
    pub intensity: [f32; 3],
    pub inner_cos: f32,
}
fn zero(v: f32) -> bool {
    v.to_bits() & 0x7fff_ffff == 0
}
fn intensity_valid(v: f32) -> bool {
    zero(v) || (f32::MIN_POSITIVE.to_bits()..=8f32.to_bits()).contains(&v.to_bits())
}
impl Spotlight {
    pub fn validate(self) -> Result<(), Error> {
        if !self.intensity.into_iter().all(intensity_valid)
            || !self
                .position
                .into_iter()
                .all(|v| (-1024. ..=1024.).contains(&v))
            || !(1. ..=64.).contains(&self.range)
            || !super::unit(self.forward)
            || !(0.5..=0.98).contains(&self.outer_cos)
            || !(self.outer_cos + 0.01..=0.9999).contains(&self.inner_cos)
        {
            return Err(Error::InvalidSettings);
        }
        Ok(())
    }
}
/// Explicit owner statement about the entire current original (including its
/// residual) AND both distinct known separated component inputs. None
/// contains the exact keyed local source. The named source is not inferred
/// from RGB, and this proof cannot substitute for the ordinary old role.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourceAbsence {
    pub key: NonZeroU64,
    pub original: Proven,
    pub old_direct: Proven,
    pub old_ambient: Proven,
}
/// Explicit current receiver visibility of the same keyed owner-authored
/// light, based on the actual owner's own known geometry. x coverage, yz
/// raw zero, w exact 1. No hidden shadow map or scene-light inference.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpotVisibility {
    /// Exact authored current source, not merely a reusable light ID.
    pub source: Spotlight,
    pub receiver: Proven,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inputs {
    pub base: BaseInputs,
    pub absence: Option<SourceAbsence>,
    pub visibility: Option<SpotVisibility>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    base: BaseWork,
    spot: Spotlight,
    resources: [NonZeroU64; 9],
}
impl Work {
    pub const fn frame(self) -> Frame {
        self.base.frame()
    }
    pub const fn inputs(self) -> [NonZeroU64; 9] {
        self.resources
    }
    pub const fn spotlight(self) -> Spotlight {
        self.spot
    }
    pub const fn strength(self) -> f32 {
        self.base.strength()
    }
    pub fn constants(self) -> [u8; CONSTANT_BYTES_SPOTLIGHT] {
        let mut bytes = [0; CONSTANT_BYTES_SPOTLIGHT];
        bytes[..CONSTANT_BYTES].copy_from_slice(&self.base.constants());
        let s = self.spot;
        let values = [
            s.position[0],
            s.position[1],
            s.position[2],
            s.range,
            s.forward[0],
            s.forward[1],
            s.forward[2],
            s.outer_cos,
            s.intensity[0],
            s.intensity[1],
            s.intensity[2],
            s.inner_cos,
        ];
        for (dst, value) in bytes[CONSTANT_BYTES..]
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
pub enum Action {
    Original,
    /// Literal existing route, no optional visibility or 128-byte upload.
    Base(BaseWork),
    Apply(Work),
}
fn same_source(a: Spotlight, b: Spotlight) -> bool {
    a.key == b.key
        && a.position.map(f32::to_bits) == b.position.map(f32::to_bits)
        && a.range.to_bits() == b.range.to_bits()
        && a.forward.map(f32::to_bits) == b.forward.map(f32::to_bits)
        && a.outer_cos.to_bits() == b.outer_cos.to_bits()
        && a.intensity.map(f32::to_bits) == b.intensity.map(f32::to_bits)
        && a.inner_cos.to_bits() == b.inner_cos.to_bits()
}
fn make_work(base: BaseWork, spot: Spotlight, inputs: Inputs) -> Result<Work, Error> {
    let f = base.frame();
    qualify(f, inputs.base)?;
    let absence = inputs.absence.ok_or(Error::MissingInputs)?;
    let vis = inputs.visibility.ok_or(Error::MissingInputs)?;
    let equal = |a: Proven, b: Proven, r| a.stamp == b.stamp && a.view == b.view && a.role == r;
    if absence.key != spot.key
        || !same_source(vis.source, spot)
        || !equal(
            absence.original,
            inputs.base.original,
            Role::SpotlightFreeOriginal,
        )
        || !equal(
            absence.old_direct,
            inputs.base.old_direct,
            Role::SpotlightFreeDirect,
        )
        || !equal(
            absence.old_ambient,
            inputs.base.old_ambient,
            Role::SpotlightFreeAmbient,
        )
        || vis.receiver.stamp != f.geometry.stamp
        || vis.receiver.role != Role::SpotlightVisibility
    {
        return Err(Error::StaleEvidence);
    }
    if !view_ok(vis.receiver.view, Format::Float4, f.geometry.extent) {
        return Err(Error::InvalidViews);
    }
    let i = inputs.base;
    let views = [
        i.original,
        i.depth,
        i.normal,
        i.material,
        i.albedo,
        i.old_direct,
        i.old_ambient,
        i.skin,
        vis.receiver,
    ]
    .map(|p| p.view);
    if !unique(&views) {
        return Err(Error::Aliased);
    }
    Ok(Work {
        base,
        spot,
        resources: views.map(|v| v.resource),
    })
}
#[derive(Default)]
pub struct Planner {
    base: BasePlanner,
    pending: Option<Action>,
    committed: Option<Action>,
}
impl Planner {
    pub fn committed(&self) -> Option<Action> {
        self.committed
    }
    pub fn plan(
        &mut self,
        enabled: bool,
        frame: Frame,
        inputs: Option<Inputs>,
        spot: Option<Spotlight>,
    ) -> Result<Action, Error> {
        let action = self.base.plan(enabled, frame, inputs.map(|i| i.base));
        if action == Err(Error::Stale) {
            return Err(Error::Stale);
        }
        self.pending = None;
        self.committed = None;
        let BaseAction::Apply(base) = action? else {
            return Ok(Action::Original);
        };
        let selected = (|| {
            let Some(spot) = spot else {
                return Ok(Action::Base(base));
            };
            if !spot.intensity.into_iter().all(intensity_valid) {
                return Err(Error::InvalidSettings);
            }
            if spot.intensity.into_iter().all(zero) {
                return Ok(Action::Base(base));
            }
            spot.validate()?;
            make_work(base, spot, inputs.ok_or(Error::MissingInputs)?).map(Action::Apply)
        })();
        if selected.is_err() {
            self.base.pending = None;
        }
        let selected = selected?;
        self.pending = Some(selected);
        Ok(selected)
    }
    pub fn commit(&mut self, action: Action) -> Result<(), Error> {
        if self.pending != Some(action) {
            return Err(Error::Uncommitted);
        }
        let base = match action {
            Action::Original => return Err(Error::Uncommitted),
            Action::Base(w) => w,
            Action::Apply(w) => w.base,
        };
        self.base.commit(base)?;
        self.pending = None;
        self.committed = Some(action);
        Ok(())
    }
}
fn nonnegative(v: f32, cap: f32) -> bool {
    v.is_finite() && (v.to_bits() >> 31 == 0 || zero(v)) && v <= cap
}
fn visibility(v: [f32; 4]) -> bool {
    (zero(v[0]) || (f32::MIN_POSITIVE.to_bits()..=1f32.to_bits()).contains(&v[0].to_bits()))
        && zero(v[1])
        && zero(v[2])
        && v[3].to_bits() == 1f32.to_bits()
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
fn normalize(a: [f64; 3]) -> Option<[f64; 3]> {
    let d = dot(a, a).sqrt();
    (d.is_finite() && d > 1e-9).then(|| a.map(|x| x / d))
}
fn cubic(x: f64) -> f64 {
    let t = x.clamp(0., 1.);
    (t * t * (3. - 2. * t)).clamp(0., 1.)
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reference {
    pub sample: Sample,
    pub direct_addition: [f64; 3],
    pub cone_weight: f64,
    pub near_weight: f64,
}
/// Independent f64 local direct reference over actual old native outputs.
/// It is not a claim that independently re-evaluating the old BRDF is bit-identical.
pub fn evaluate(
    work: Work,
    px: [u32; 2],
    p: Pixel,
    vis: [f32; 4],
    old: [[f32; 4]; 4],
) -> Result<Reference, Error> {
    let base = super::evaluate(work.base, px, p)?;
    let mut result = Reference {
        sample: Sample {
            color: old[0].map(f64::from),
            direct: old[1].map(f64::from),
            ambient: old[2].map(f64::from),
            diagnostic: old[3].map(f64::from),
        },
        direct_addition: [0.; 3],
        cone_weight: 0.,
        near_weight: 0.,
    };
    let m = p.material;
    let one = 1f32.to_bits();
    let cls = if m[0].to_bits() == one && zero(m[2]) {
        1.
    } else if m[0].to_bits() == 2f32.to_bits() && m[2].to_bits() == one {
        2.
    } else {
        return Ok(result);
    };
    if m[3].to_bits() != one
        || !(0.2..=1.).contains(&m[1])
        || !p.skin.into_iter().all(zero)
        || base.diagnostic[3] != 1.
        || old[3][0].to_bits() != f32::to_bits(cls)
        || old[3][3].to_bits() != one
        || !old[3][1].is_finite()
        || old[3][1].abs() > 1.
        || !(0.05..=1.).contains(&old[3][2])
        || !old[0][..3].iter().all(|&x| nonnegative(x, 64.))
        || !nonnegative(old[0][3], 1.)
        || !old[1][..3]
            .iter()
            .chain(&old[2][..3])
            .all(|&x| nonnegative(x, 64.))
        || !zero(old[1][3])
        || !zero(old[2][3])
        || old[0][3].to_bits() != p.base[3].to_bits()
        || !visibility(vis)
        || zero(vis[0])
    {
        return Ok(result);
    }
    let f = work.frame();
    let pr = f.geometry.projection;
    let e = f.geometry.extent;
    let z = f64::from(pr.near)
        / (1. - f64::from(p.depth) * (1. - f64::from(pr.near) / f64::from(pr.far)));
    let pos = [
        ((f64::from(px[0]) + 0.5) / f64::from(e[0]) * 2. - 1.) * f64::from(pr.tan_half_fov[0]) * z,
        (1. - (f64::from(px[1]) + 0.5) / f64::from(e[1]) * 2.) * f64::from(pr.tan_half_fov[1]) * z,
        z,
    ];
    let Some(v) = normalize(pos.map(|x| -x)) else {
        return Ok(result);
    };
    let n = super::vec3(p.normal).map(f64::from);
    let nv = dot(n, v).min(1.);
    let old_nl = dot(n, f.light.to_light.map(f64::from)).clamp(-1., 1.);
    if nv < 0.05
        || (nv - f64::from(old[3][2])).abs() > 0.0001
        || (old_nl - f64::from(old[3][1])).abs() > 0.0001
    {
        return Ok(result);
    }
    let spot = work.spot;
    let q = std::array::from_fn(|i| pos[i] - f64::from(spot.position[i]));
    let d2 = dot(q, q);
    if !d2.is_finite() || d2 <= 0.0625 || d2 >= f64::from(spot.range).powi(2) {
        return Ok(result);
    }
    let d = d2.sqrt();
    let l = q.map(|x| -x / d);
    let nl = dot(n, l).min(1.);
    let mu = dot(l.map(|x| -x), spot.forward.map(f64::from));
    if nl <= 0. || mu <= f64::from(spot.outer_cos) {
        return Ok(result);
    }
    let cone = cubic(
        (mu - f64::from(spot.outer_cos)) / (f64::from(spot.inner_cos) - f64::from(spot.outer_cos)),
    );
    let near = cubic((d - 0.25) / 0.25);
    let attenuation =
        cone * near * (1. - d2 / f64::from(spot.range).powi(2)).powi(2) * f64::from(vis[0]) / d2;
    let Some(h) = normalize(std::array::from_fn(|i| v[i] + l[i])) else {
        return Ok(result);
    };
    let nh = dot(n, h).clamp(0., 1.);
    let vh = dot(v, h).clamp(0., 1.);
    let a2 = f64::from(m[1]).powi(4);
    let pi = std::f64::consts::PI;
    let dist = a2 / (pi * (1. + nh * nh * (a2 - 1.)).powi(2));
    let smith = |cos: f64| 2. * cos / (cos + (a2 + (1. - a2) * cos * cos).sqrt());
    let g = smith(nv) * smith(nl);
    result.cone_weight = cone;
    result.near_weight = near;
    for (i, addition) in result.direct_addition.iter_mut().enumerate() {
        let inc = (f64::from(spot.intensity[i]) * attenuation).min(8.);
        let albedo = f64::from(p.albedo[i]);
        let metal = f64::from(m[2]);
        let f0 = 0.04 + (albedo - 0.04) * metal;
        let fresnel = f0 + (1. - f0) * (1. - vh).powi(5);
        let diffuse = (1. - metal) * (1. - fresnel) * albedo / pi * nl;
        let spec = dist * g * fresnel / (4. * nv);
        let added = ((diffuse + spec) * inc).min(64.);
        *addition = added;
        let next = (f64::from(old[1][i]) + added).min(64.) as f32;
        if next > old[1][i] && added >= f64::from(f32::MIN_POSITIVE) {
            result.sample.direct[i] = f64::from(next);
            let represented = f64::from(next - old[1][i]);
            result.sample.color[i] =
                (f64::from(old[0][i]) + f64::from(work.strength()) * represented).min(64.);
        }
    }
    Ok(result)
}
