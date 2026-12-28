//! Owned G10 bounded material lighting reference. Only explicit qualified
//! lab material classes, native geometry, known direct/ambient components and light.
use crate::ao::{Format, Projection, Stamp, View};
pub mod spotlight;
pub const CONSTANT_BYTES: usize = 80;
pub const MAX_COLOR: f32 = 64.;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub to_light: [f32; 3],
    pub direct: [f32; 3],
    pub ambient: [f32; 3],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub geometry: crate::ao::Frame,
    pub strength: f32,
    pub light: Light,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Stale,
    InvalidSettings,
    MissingInputs,
    StaleEvidence,
    InvalidViews,
    Aliased,
    Uncommitted,
}
fn nz(x: f32) -> f32 {
    if x < f32::MIN_POSITIVE { 0. } else { x }
}
fn normal_or_zero(x: f32) -> bool {
    x == 0. || x >= f32::MIN_POSITIVE
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}
fn unit(v: [f32; 3]) -> bool {
    v.into_iter().all(|x| (-1. ..=1.).contains(&x)) && (dot(v, v) - 1.).abs() <= 1e-4
}
impl Frame {
    pub fn validate(self) -> Result<(), Error> {
        if self.geometry.validate().is_err()
            || !(0. ..=1.).contains(&self.strength)
            || !unit(self.light.to_light)
            || self
                .light
                .direct
                .into_iter()
                .any(|x| !(0. ..=8.).contains(&x) || !normal_or_zero(x))
            || self
                .light
                .ambient
                .into_iter()
                .any(|x| !(0. ..=4.).contains(&x) || !normal_or_zero(x))
        {
            return Err(Error::InvalidSettings);
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Original,
    Depth,
    Normal,
    Material,
    Albedo,
    OldDirect,
    OldAmbient,
    Skin,
    ClearCoat,
    SkinRegion,
    SpotlightFreeOriginal,
    SpotlightFreeDirect,
    SpotlightFreeAmbient,
    SpotlightVisibility,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Proven {
    pub stamp: Stamp,
    pub role: Role,
    pub view: View,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Inputs {
    pub original: Proven,
    pub depth: Proven,
    pub normal: Proven,
    pub material: Proven,
    pub albedo: Proven,
    pub old_direct: Proven,
    pub old_ambient: Proven,
    pub skin: Proven,
}
fn extent(e: [u32; 2]) -> bool {
    !e.contains(&0)
        && e.iter().all(|&x| x <= 4096)
        && e[0]
            .checked_mul(e[1])
            .is_some_and(|p| p <= crate::ao::MAX_PIXELS)
}
fn view_ok(v: View, f: Format, e: [u32; 2]) -> bool {
    v.format == f && v.extent == e && v.samples == 1 && v.mip == 0 && v.slice == 0
}
fn unique(v: &[View]) -> bool {
    v.iter()
        .enumerate()
        .all(|(i, a)| v[..i].iter().all(|b| a.resource != b.resource))
}
pub fn validate_views(e: [u32; 2], v: &[View]) -> Result<(), Error> {
    use Format::{DepthR32Float as D, Float4 as F};
    let types = [F, D, F, F, F, F, F, F, F, F, F, F];
    if !extent(e) || v.len() != types.len() || v.iter().zip(types).any(|(&v, f)| !view_ok(v, f, e))
    {
        return Err(Error::InvalidViews);
    }
    if !unique(v) {
        return Err(Error::Aliased);
    }
    Ok(())
}
fn qualify(f: Frame, i: Inputs) -> Result<(), Error> {
    let g = f.geometry;
    use Format::{DepthR32Float as D, Float4 as F};
    let check = |p: Proven, r: Role, fmt| {
        if p.stamp != g.stamp || p.role != r {
            return Err(Error::StaleEvidence);
        }
        if !view_ok(p.view, fmt, g.extent) {
            return Err(Error::InvalidViews);
        }
        Ok(p.view)
    };
    let views = [
        check(i.original, Role::Original, F)?,
        check(i.depth, Role::Depth, D)?,
        check(i.normal, Role::Normal, F)?,
        check(i.material, Role::Material, F)?,
        check(i.albedo, Role::Albedo, F)?,
        check(i.old_direct, Role::OldDirect, F)?,
        check(i.old_ambient, Role::OldAmbient, F)?,
        check(i.skin, Role::Skin, F)?,
    ];
    if !unique(&views) {
        return Err(Error::Aliased);
    }
    Ok(())
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    frame: Frame,
    strength: f32,
}
impl Work {
    pub const fn frame(self) -> Frame {
        self.frame
    }
    pub const fn strength(self) -> f32 {
        self.strength
    }
    pub fn constants(self) -> [u8; CONSTANT_BYTES] {
        let f = self.frame;
        let g = f.geometry;
        let p = g.projection;
        let l = f.light;
        let words = [
            p.near.to_bits(),
            p.far.to_bits(),
            p.tan_half_fov[0].to_bits(),
            p.tan_half_fov[1].to_bits(),
            l.to_light[0].to_bits(),
            l.to_light[1].to_bits(),
            l.to_light[2].to_bits(),
            self.strength.to_bits(),
            l.direct[0].to_bits(),
            l.direct[1].to_bits(),
            l.direct[2].to_bits(),
            0,
            l.ambient[0].to_bits(),
            l.ambient[1].to_bits(),
            l.ambient[2].to_bits(),
            0,
            g.extent[0],
            g.extent[1],
            0,
            0,
        ];
        let mut b = [0; CONSTANT_BYTES];
        for (dst, w) in b.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *dst = w.to_le_bytes();
        }
        b
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "bounded owned planning state without allocation"
)]
pub enum Action {
    Original,
    Apply(Work),
}
#[derive(Default)]
pub struct Planner {
    last_attempt: Option<Frame>,
    pending: Option<Work>,
    committed: Option<Work>,
}
impl Planner {
    pub fn committed(&self) -> Option<Work> {
        self.committed
    }
    pub fn plan(
        &mut self,
        enabled: bool,
        f: Frame,
        inputs: Option<Inputs>,
    ) -> Result<Action, Error> {
        let g = f.geometry;
        if self.last_attempt.is_some_and(|p| {
            let p = p.geometry;
            g.stamp.submission <= p.stamp.submission
                || g.stamp.generation < p.stamp.generation
                || g.stamp.generation == p.stamp.generation
                    && (g.stamp.frame < p.stamp.frame
                        || g.clock_ns < p.clock_ns
                        || g.stamp.frame == p.stamp.frame && g.clock_ns != p.clock_ns)
        }) {
            return Err(Error::Stale);
        }
        self.last_attempt = Some(f);
        self.pending = None;
        self.committed = None;
        if !enabled {
            return Ok(Action::Original);
        }
        f.validate()?;
        let strength = nz(f.strength);
        if strength == 0. {
            return Ok(Action::Original);
        }
        qualify(f, inputs.ok_or(Error::MissingInputs)?)?;
        let w = Work { frame: f, strength };
        self.pending = Some(w);
        Ok(Action::Apply(w))
    }
    pub fn commit(&mut self, w: Work) -> Result<(), Error> {
        if self.pending != Some(w) {
            return Err(Error::Uncommitted);
        }
        self.pending = None;
        self.committed = Some(w);
        Ok(())
    }
}
/// Separate current source proof for lacquer. The original eight material
/// sources are still required and the coating cannot alias any of them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CoatInputs {
    pub base: Inputs,
    pub coat: Proven,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoatWork {
    base: Work,
    coat: Proven,
}
impl CoatWork {
    pub const fn frame(self) -> Frame {
        self.base.frame()
    }
    pub const fn strength(self) -> f32 {
        self.base.strength()
    }
    pub fn constants(self) -> [u8; CONSTANT_BYTES] {
        self.base.constants()
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "bounded owned planning state without allocation"
)]
pub enum CoatAction {
    Original,
    Apply(CoatWork),
}
/// A different owner timeline and pending receipt type, sharing the existing
/// monotonic attempt rules without allowing an original Work to be retagged.
#[derive(Default)]
pub struct CoatPlanner {
    base: Planner,
    pending: Option<CoatWork>,
    committed: Option<CoatWork>,
}
impl CoatPlanner {
    pub const fn committed(&self) -> Option<CoatWork> {
        self.committed
    }
    pub fn plan(
        &mut self,
        enabled: bool,
        f: Frame,
        inputs: Option<CoatInputs>,
    ) -> Result<CoatAction, Error> {
        let action = self.base.plan(enabled, f, inputs.map(|i| i.base));
        if action == Err(Error::Stale) {
            return Err(Error::Stale);
        }
        self.pending = None;
        self.committed = None;
        let Action::Apply(base) = action? else {
            return Ok(CoatAction::Original);
        };
        let i = inputs.expect("base active requires current input proof");
        let p = i.coat;
        let g = f.geometry;
        let error = if p.stamp != g.stamp || p.role != Role::ClearCoat {
            Some(Error::StaleEvidence)
        } else if !view_ok(p.view, Format::Float4, g.extent) {
            Some(Error::InvalidViews)
        } else if [
            i.base.original,
            i.base.depth,
            i.base.normal,
            i.base.material,
            i.base.albedo,
            i.base.old_direct,
            i.base.old_ambient,
            i.base.skin,
        ]
        .iter()
        .any(|a| a.view.resource == p.view.resource)
        {
            Some(Error::Aliased)
        } else {
            None
        };
        if let Some(error) = error {
            self.base.pending = None;
            return Err(error);
        }
        let work = CoatWork { base, coat: p };
        self.pending = Some(work);
        Ok(CoatAction::Apply(work))
    }
    pub fn commit(&mut self, work: CoatWork) -> Result<(), Error> {
        if self.pending != Some(work) {
            return Err(Error::Uncommitted);
        }
        self.base.commit(work.base)?;
        self.pending = None;
        self.committed = Some(work);
        Ok(())
    }
}

/// Distinct current spatial skin diffusion. The explicit region is never
/// inferred from original color, material texture or geometry.
pub const SKIN_DIFFUSION_BYTES: usize = 96;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SkinDiffusionInputs {
    pub base: Inputs,
    pub region: Option<Proven>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinDiffusionWork {
    base: Work,
    radius: f32,
    resources: [std::num::NonZeroU64; 9],
}
impl SkinDiffusionWork {
    pub const fn frame(self) -> Frame {
        self.base.frame()
    }
    pub const fn inputs(self) -> [std::num::NonZeroU64; 9] {
        self.resources
    }
    pub fn constants(self) -> [u8; SKIN_DIFFUSION_BYTES] {
        let mut bytes = [0; SKIN_DIFFUSION_BYTES];
        bytes[..CONSTANT_BYTES].copy_from_slice(&self.base.constants());
        bytes[CONSTANT_BYTES..CONSTANT_BYTES + 4]
            .copy_from_slice(&self.radius.to_bits().to_le_bytes());
        bytes
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SkinDiffusionAction {
    Original,
    /// Explicit unchanged v1 route; no optional region or 96-byte upload.
    Base(Work),
    Apply(SkinDiffusionWork),
}
#[derive(Default)]
pub struct SkinDiffusionPlanner {
    base: Planner,
    pending: Option<SkinDiffusionAction>,
    committed: Option<SkinDiffusionAction>,
}
impl SkinDiffusionPlanner {
    pub fn committed(&self) -> Option<SkinDiffusionAction> {
        self.committed
    }
    pub fn plan(
        &mut self,
        enabled: bool,
        frame: Frame,
        inputs: Option<SkinDiffusionInputs>,
        radius_m: f32,
    ) -> Result<SkinDiffusionAction, Error> {
        let action = self.base.plan(enabled, frame, inputs.map(|i| i.base));
        if action == Err(Error::Stale) {
            return Err(Error::Stale);
        }
        self.pending = None;
        self.committed = None;
        let Action::Apply(base) = action? else {
            return Ok(SkinDiffusionAction::Original);
        };
        let action = if radius_m.to_bits() & 0x7fff_ffff == 0 {
            SkinDiffusionAction::Base(base)
        } else {
            if !(0.005..=0.5).contains(&radius_m) {
                self.base.pending = None;
                return Err(Error::InvalidSettings);
            }
            let input = inputs.expect("active base owns qualified source views");
            let Some(region) = input.region else {
                self.base.pending = None;
                return Err(Error::MissingInputs);
            };
            let g = frame.geometry;
            let source = [
                input.base.original,
                input.base.depth,
                input.base.normal,
                input.base.material,
                input.base.albedo,
                input.base.old_direct,
                input.base.old_ambient,
                input.base.skin,
            ];
            let error = if region.stamp != g.stamp || region.role != Role::SkinRegion {
                Some(Error::StaleEvidence)
            } else if !view_ok(region.view, Format::Float4, g.extent) {
                Some(Error::InvalidViews)
            } else if source
                .iter()
                .any(|a| a.view.resource == region.view.resource)
            {
                Some(Error::Aliased)
            } else {
                None
            };
            if let Some(error) = error {
                self.base.pending = None;
                return Err(error);
            }
            let resources = [
                source[0], source[1], source[2], source[3], source[4], source[5], source[6],
                source[7], region,
            ]
            .map(|p| p.view.resource);
            SkinDiffusionAction::Apply(SkinDiffusionWork {
                base,
                radius: radius_m,
                resources,
            })
        };
        self.pending = Some(action);
        Ok(action)
    }
    pub fn commit(&mut self, action: SkinDiffusionAction) -> Result<(), Error> {
        if self.pending != Some(action) {
            return Err(Error::Uncommitted);
        }
        let base = match action {
            SkinDiffusionAction::Original => return Err(Error::Uncommitted),
            SkinDiffusionAction::Base(w) => w,
            SkinDiffusionAction::Apply(w) => w.base,
        };
        self.base.commit(base)?;
        self.pending = None;
        self.committed = Some(action);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pixel {
    pub base: [f32; 4],
    pub depth: f32,
    pub normal: [f32; 4],
    pub material: [f32; 4],
    pub albedo: [f32; 4],
    pub old_direct: [f32; 4],
    pub old_ambient: [f32; 4],
    pub skin: [f32; 4],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub color: [f64; 4],
    pub direct: [f64; 4],
    pub ambient: [f64; 4],
    pub diagnostic: [f64; 4],
}
fn rgb(v: [f32; 4], cap: f32) -> bool {
    v[..3].iter().all(|x| (0. ..=cap).contains(x))
}
fn component(v: [f32; 4], cap: f32) -> bool {
    rgb(v, cap) && v[3] == 0. && v[..3].iter().copied().all(normal_or_zero)
}
fn zero(v: [f32; 4]) -> bool {
    v.into_iter().all(|x| x == 0.)
}
fn depth(d: f32) -> bool {
    (0. ..1.).contains(&d)
}
fn vec3(v: [f32; 4]) -> [f32; 3] {
    [v[0], v[1], v[2]]
}
fn normal(n: [f32; 4]) -> bool {
    n[3] == 1. && unit(vec3(n))
}
fn norm3(v: [f64; 3]) -> Option<[f64; 3]> {
    let length = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    (length > 1e-9 && length.is_finite()).then(|| v.map(|x| x / length))
}
fn dot64(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}
fn metric_z(d: f32, p: Projection) -> f32 {
    p.near / (1. - d * (1. - p.near / p.far))
}
fn view(px: [u32; 2], e: [u32; 2], z: f32, p: Projection) -> [f32; 3] {
    let v = [
        -(((px[0] as f32 + 0.5) / e[0] as f32) * 2. - 1.) * p.tan_half_fov[0] * z,
        -(((px[1] as f32 + 0.5) / e[1] as f32) * -2. + 1.) * p.tan_half_fov[1] * z,
        -z,
    ];
    let norm = dot(v, v).sqrt();
    v.map(|x| x / norm)
}
/// Exact raw nonnegative normal component sum fits base (Sterbenz).
fn sum_fits(a: f32, b: f32, base: f32) -> bool {
    let (hi, lo) = (a.max(b), a.min(b));
    let mag = |x: f32| x.to_bits() & 0x7fff_ffff;
    if mag(hi) > mag(base) {
        return false;
    }
    if lo == 0. || hi < base * 0.5 {
        return true;
    }
    mag(lo) <= mag(base - hi)
}
fn class(m: [f32; 4], skin: [f32; 4]) -> Option<u32> {
    if m[3] != 1. || !(0.2..=1.).contains(&m[1]) {
        return None;
    }
    if m[0] == 1. && m[2] == 0. && zero(skin) {
        Some(1)
    } else if m[0] == 2. && m[2] == 1. && zero(skin) {
        Some(2)
    } else if m[0] == 3.
        && m[2] == 0.
        && rgb(skin, 1.)
        && skin
            .into_iter()
            .all(|x| (0. ..=1.).contains(&x) && normal_or_zero(x))
    {
        Some(3)
    } else {
        None
    }
}
/// Independent f64 single-scatter Cook–Torrance GGX/Smith/Schlick response
/// with explicit dielectric/metal partition and bounded thin-skin proxy.
pub fn evaluate(w: Work, px: [u32; 2], p: Pixel) -> Result<Sample, Error> {
    evaluate_inner(w, px, p, None)
}
/// Independent f64 owned clear-coat layer. An all-raw-zero inactive coat
/// exactly uses the original evaluator; other invalid masks fail closed.
pub fn evaluate_coat(w: CoatWork, px: [u32; 2], p: Pixel, coat: [f32; 4]) -> Result<Sample, Error> {
    evaluate_inner(w.base, px, p, Some(coat))
}
fn coat_parameters(coat: [f32; 4], class: u32) -> Option<(f64, f64)> {
    let bits = coat.map(f32::to_bits);
    let zero = |b: u32| b & 0x7fff_ffff == 0;
    if bits.into_iter().all(zero) {
        return Some((0., 0.));
    }
    if class == 3
        || !(f32::MIN_POSITIVE.to_bits()..=1f32.to_bits()).contains(&bits[0])
        || !(0.2..=1.).contains(&coat[1])
        || !zero(bits[2])
        || bits[3] != 1f32.to_bits()
    {
        return None;
    }
    Some((f64::from(coat[0]), f64::from(coat[1])))
}
fn evaluate_inner(
    w: Work,
    px: [u32; 2],
    p: Pixel,
    coat: Option<[f32; 4]>,
) -> Result<Sample, Error> {
    let f = w.frame;
    let g = f.geometry;
    let e = g.extent;
    if px[0] >= e[0] || px[1] >= e[1] {
        return Err(Error::InvalidViews);
    }
    let original = p.base.map(f64::from);
    let unchanged = |color| Sample {
        color,
        direct: [0.; 4],
        ambient: [0.; 4],
        diagnostic: [0.; 4],
    };
    if !rgb(p.base, MAX_COLOR) || !(0. ..=1.).contains(&p.base[3]) {
        return Ok(unchanged([0.; 4]));
    }
    let mut out = unchanged(original);
    let Some(class) = class(p.material, p.skin) else {
        return Ok(out);
    };
    let (coat_weight, coat_roughness) = if let Some(coat) = coat {
        let Some(params) = coat_parameters(coat, class) else {
            return Ok(out);
        };
        params
    } else {
        (0., 0.)
    };
    if !depth(p.depth)
        || !normal(p.normal)
        || !component(p.albedo, 1.)
        || !component(p.old_direct, MAX_COLOR)
        || !component(p.old_ambient, MAX_COLOR)
        || (0..3).any(|k| !sum_fits(p.old_direct[k], p.old_ambient[k], p.base[k]))
    {
        return Ok(out);
    }
    let n = vec3(p.normal);
    let v = view(px, e, metric_z(p.depth, g.projection), g.projection);
    let nv32 = dot(n, v).min(1.);
    if nv32 < 0.05 {
        return Ok(out);
    }
    let n = n.map(f64::from);
    let v = v.map(f64::from);
    let l = f.light.to_light.map(f64::from);
    let nv = f64::from(nv32);
    let nl = dot64(n, l).clamp(-1., 1.);
    let rough = f64::from(p.material[1]);
    let metallic = f64::from(p.material[2]);
    let alpha = rough * rough;
    let a2 = alpha * alpha;
    let pi = std::f64::consts::PI;
    let half = norm3(std::array::from_fn(|k| v[k] + l[k]));
    let (d, g_term, vh, nh) = if nl > 0.
        && let Some(h) = half
    {
        let nh = dot64(n, h).clamp(0., 1.);
        let vh = dot64(v, h).clamp(0., 1.);
        let denom = nh * nh * (a2 - 1.) + 1.;
        let d = a2 / (pi * denom * denom);
        let smith = |x: f64| 2. * x / (x + (a2 + (1. - a2) * x * x).sqrt());
        (d, smith(nv) * smith(nl), vh, nh)
    } else {
        (0., 0., 1., 0.)
    };
    let skin = if class == 3 { f64::from(p.skin[3]) } else { 0. };
    let transmission = |cos: f64| 1. - (0.04 + 0.96 * (1. - cos).powi(5));
    let t_view = transmission(nv);
    let coat_direct = if coat_weight > 0. && nl > 0. && half.is_some() {
        let a2 = coat_roughness.powi(4);
        let smith = |x: f64| 2. * x / (x + (a2 + (1. - a2) * x * x).sqrt());
        let d = a2 / (pi * (1. + (a2 - 1.) * nh * nh).powi(2));
        d * smith(nv) * smith(nl) * (1. - transmission(vh)) / (4. * nv)
    } else {
        0.
    };
    for (k, &base) in original.iter().enumerate().take(3) {
        let albedo = f64::from(p.albedo[k]);
        let f0 = 0.04 + (albedo - 0.04) * metallic;
        let fresnel = f0 + (1. - f0) * (1. - vh).powi(5);
        let kd = (1. - metallic) * (1. - fresnel);
        // Thin-sheet skin profile is an explicit transmission coefficient proxy.
        // Partition the diffuse budget; the thin scattering share is split
        // 50/50 across the two hemispheres, never counted twice.
        let tint = f64::from(p.skin[k]);
        let diffuse = if class == 3 {
            kd * albedo / pi * ((1. - skin) * nl.max(0.) + 0.5 * skin * tint * nl.abs())
        } else {
            kd * albedo / pi * nl.max(0.)
        };
        let spec = if nl > 0. {
            d * g_term * fresnel / (4. * nv)
        } else {
            0.
        };
        let direct = if coat_weight > 0. {
            let weighted_lobe = if nl > 0. && half.is_some() {
                (diffuse + spec) * (1. - coat_weight + coat_weight * t_view * transmission(nl))
                    + coat_weight * coat_direct
            } else {
                0.
            };
            (weighted_lobe * f64::from(f.light.direct[k])).clamp(0., f64::from(MAX_COLOR))
        } else {
            ((diffuse + spec) * f64::from(f.light.direct[k])).clamp(0., f64::from(MAX_COLOR))
        };
        let ambient = if coat_weight > 0. {
            // Integral 2*mu*(1-mu)^5 over [0,1] = 1/21. No extra
            // radiance for metal or fabricated environment reflection.
            let t_average = 1. - (0.04 + 0.96 / 21.);
            ((1. - metallic) * (1. - f0) * albedo / pi
                * f64::from(f.light.ambient[k])
                * (1. - coat_weight + coat_weight * t_view * t_average))
                .clamp(0., f64::from(MAX_COLOR))
        } else {
            ((1. - metallic) * (1. - f0) * albedo / pi
                * ((1. - skin) + 0.5 * skin * tint)
                * f64::from(f.light.ambient[k]))
            .clamp(0., f64::from(MAX_COLOR))
        };
        out.direct[k] = direct;
        out.ambient[k] = ambient;
        let delta = f64::from(w.strength)
            * (direct + ambient - f64::from(p.old_direct[k]) - f64::from(p.old_ambient[k]));
        if delta.abs() >= f64::from(f32::MIN_POSITIVE) {
            out.color[k] = (base + delta).clamp(0., f64::from(MAX_COLOR));
        }
    }
    out.diagnostic = [f64::from(class), nl, nv, 1.];
    Ok(out)
}
