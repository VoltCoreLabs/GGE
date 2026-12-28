//! Owned bounded screen-space diffuse bounce and qualified visible-sky aperture lab.
//! No game source, inferred albedo, unseen radiance or previous-pass feedback.
use crate::{
    ao::{Format, Frame as Geometry, Projection, Refusal, Stamp, View},
    ssr::{History, HistoryControls, MotionSchedule},
};
pub const GATHER_BYTES: usize = 48;
pub const RESOLVE_BYTES: usize = 64;
pub const HISTORY_WEIGHT: f32 = 0.625;
pub const MAX_LIGHT: f32 = 64.;
pub const OCCLUSION_TAPS: u32 = 3;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Quality {
    Low,
    Balanced,
    High,
}
impl Quality {
    pub const fn kernel(self) -> [u32; 2] {
        match self {
            Self::Low => [4, 2],
            Self::Balanced => [8, 2],
            Self::High => [8, 4],
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub radius_m: f32,
    pub thickness_m: f32,
    pub bounce: f32,
    pub sky: f32,
    pub quality: Quality,
}
impl Settings {
    /// SM5 may flush positive subnormals. Canonicalize those controls before any
    /// optional work or history admission; keep the minimum positive normal active.
    pub fn effective(self) -> Self {
        let strength = |x: f32| if x < f32::MIN_POSITIVE { 0. } else { x };
        Self {
            bounce: strength(self.bounce),
            sky: strength(self.sky),
            ..self
        }
    }
    pub fn lane_mask(self) -> u32 {
        u32::from(self.bounce >= f32::MIN_POSITIVE)
            | (u32::from(self.sky >= f32::MIN_POSITIVE) << 1)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub geometry: Geometry,
    pub settings: Settings,
}
fn wire<const W: usize, const B: usize>(words: [u32; W]) -> [u8; B] {
    assert_eq!(W * 4, B);
    let mut b = [0; B];
    for (dst, w) in b.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *dst = w.to_le_bytes();
    }
    b
}
impl Frame {
    pub fn validate(self) -> Result<(), Refusal> {
        self.geometry.validate()?;
        let s = self.settings;
        if !(0.5..=5.).contains(&s.radius_m)
            || !(0.025..=0.25).contains(&s.thickness_m)
            || !(0. ..=1.).contains(&s.bounce)
            || !(0. ..=1.).contains(&s.sky)
        {
            return Err(Refusal::InvalidSettings);
        }
        Ok(())
    }
    pub fn gather_constants(self) -> Result<[u8; GATHER_BYTES], Refusal> {
        self.validate()?;
        let g = self.geometry;
        let p = g.projection;
        let s = self.settings.effective();
        let [d, r] = s.quality.kernel();
        Ok(wire([
            p.near.to_bits(),
            p.far.to_bits(),
            p.tan_half_fov[0].to_bits(),
            p.tan_half_fov[1].to_bits(),
            s.radius_m.to_bits(),
            s.thickness_m.to_bits(),
            s.bounce.to_bits(),
            s.sky.to_bits(),
            g.extent[0],
            g.extent[1],
            d,
            r,
        ]))
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Depth,
    WorldNormal,
    DirectRadiance,
    DiffuseAlbedo,
    ExplicitSky,
    LinearBase,
    Motion,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Proven {
    pub stamp: Stamp,
    pub role: Role,
    pub view: View,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Inputs {
    pub depth: Proven,
    pub normal: Proven,
    pub direct: Proven,
    pub albedo: Proven,
    pub sky: Proven,
    pub base: Proven,
    pub motion: Option<Proven>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    current: Frame,
    prior: Option<Frame>,
    history: History,
}
impl Work {
    pub const fn current(self) -> Frame {
        self.current
    }
    pub const fn prior(self) -> Option<Frame> {
        self.prior
    }
    pub const fn history(self) -> History {
        self.history
    }
    pub fn resolve_constants(self) -> [u8; RESOLVE_BYTES] {
        resolve_wire(self.current, self.prior)
    }
}
fn resolve_wire(current: Frame, prior: Option<Frame>) -> [u8; RESOLVE_BYTES] {
    let g = current.geometry;
    let old = prior.unwrap_or(current).geometry;
    let p = g.projection;
    wire([
        p.near.to_bits(),
        p.far.to_bits(),
        p.tan_half_fov[0].to_bits(),
        p.tan_half_fov[1].to_bits(),
        g.origin[0].to_bits(),
        g.origin[1].to_bits(),
        g.origin[2].to_bits(),
        if prior.is_some() {
            HISTORY_WEIGHT.to_bits()
        } else {
            0
        },
        old.origin[0].to_bits(),
        old.origin[1].to_bits(),
        old.origin[2].to_bits(),
        0,
        g.extent[0],
        g.extent[1],
        u32::from(prior.is_some()),
        current.settings.lane_mask(),
    ])
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "bounded owned frame plan without allocation"
)]
pub enum Action {
    Original,
    Gather(Work),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pass {
    Gather,
    FreshResolve,
    HistoryResolve,
    Composite,
}
fn view_ok(v: View, format: Format, e: [u32; 2]) -> bool {
    v.format == format && v.extent == e && v.samples == 1 && v.mip == 0 && v.slice == 0
}
fn unique(v: &[View]) -> bool {
    v.iter()
        .enumerate()
        .all(|(i, a)| v[..i].iter().all(|b| a.resource != b.resource))
}
pub fn validate_views(e: [u32; 2], p: Pass, v: &[View]) -> Result<(), Refusal> {
    use Format::{DepthR32Float as D, Float4 as F};
    let types: &[Format] = match p {
        Pass::Gather => &[D, F, F, F, F, F, F, F],
        Pass::FreshResolve => &[F, F, D, F, F, F, F, F],
        Pass::HistoryResolve => &[F, F, D, F, F, F, F, F, D, F, F, F, F, F],
        Pass::Composite => &[F, F, F, F],
    };
    if e.contains(&0)
        || e.iter().any(|&v| v > 4096)
        || e[0]
            .checked_mul(e[1])
            .is_none_or(|n| n > crate::ao::MAX_PIXELS)
        || v.len() != types.len()
        || v.iter().zip(types).any(|(&v, &f)| !view_ok(v, f, e))
    {
        return Err(Refusal::InvalidViews);
    }
    if !unique(v) {
        return Err(Refusal::AliasedViews);
    }
    Ok(())
}
pub fn select(
    enabled: bool,
    c: Frame,
    inputs: Option<Inputs>,
    prior: Option<Frame>,
) -> Result<Action, Refusal> {
    if !active_frame(enabled, c)? {
        return Ok(Action::Original);
    }
    let i = inputs.ok_or(Refusal::MissingInputs)?;
    let g = c.geometry;
    let proof = |p: Proven, r: Role, f: Format| {
        if p.stamp != g.stamp || p.role != r {
            return Err(Refusal::StaleEvidence);
        }
        if !view_ok(p.view, f, g.extent) {
            return Err(Refusal::InvalidViews);
        }
        Ok(p.view)
    };
    let d = Format::DepthR32Float;
    let v = Format::Float4;
    let required = [
        proof(i.depth, Role::Depth, d)?,
        proof(i.normal, Role::WorldNormal, v)?,
        proof(i.direct, Role::DirectRadiance, v)?,
        proof(i.albedo, Role::DiffuseAlbedo, v)?,
        proof(i.sky, Role::ExplicitSky, v)?,
        proof(i.base, Role::LinearBase, v)?,
    ];
    if !unique(&required) {
        return Err(Refusal::AliasedViews);
    }
    let motion = i
        .motion
        .and_then(|m| proof(m, Role::Motion, v).ok())
        .is_some_and(|m| required.iter().all(|p| p.resource != m.resource));
    let reason = history_choice(c, prior, motion);
    Ok(Action::Gather(Work {
        current: c,
        prior: if reason == History::Reproject {
            prior
        } else {
            None
        },
        history: reason,
    }))
}
fn active_frame(enabled: bool, c: Frame) -> Result<bool, Refusal> {
    if !enabled {
        return Ok(false);
    }
    c.validate()?;
    Ok(c.settings.lane_mask() != 0)
}

fn history_choice(c: Frame, prior: Option<Frame>, motion: bool) -> History {
    let g = c.geometry;
    if g.camera_cut {
        History::Cut
    } else if let Some(old) = prior {
        let p = old.geometry;
        if old.validate().is_err()
            || p.stamp.generation != g.stamp.generation
            || p.extent != g.extent
        {
            History::Generation
        } else if p.stamp.submission.get().checked_add(1) != Some(g.stamp.submission.get())
            || p.stamp.frame > g.stamp.frame
        {
            History::Sequence
        } else if g
            .clock_ns
            .checked_sub(p.clock_ns)
            .is_none_or(|dt| dt > 250_000_000)
            || (p.stamp.frame == g.stamp.frame && g.clock_ns != p.clock_ns)
        {
            History::Clock
        } else if g.projection != p.projection
            || len(sub(g.origin.map(f64::from), p.origin.map(f64::from))) > 1.5
        {
            History::Camera
        } else if c.settings.effective() != old.settings.effective() {
            History::Settings
        } else if !motion {
            History::Motion
        } else {
            History::Reproject
        }
    } else {
        History::NoPrior
    }
}

/// Plan only scalar temporal controls for an intended owned frame. The caller
/// must supply only metadata of the last actually accepted owner frame as
/// `prior` (or None after invalidation). Scheduling motion is not its proof.
/// A native owner must qualify actual current producers, exact history tickets
/// and resource identities through its checked graph. No Work is returned.
pub fn plan_history(
    enabled: bool,
    c: Frame,
    prior: Option<Frame>,
    motion: MotionSchedule,
) -> Result<Option<HistoryControls>, Refusal> {
    if !active_frame(enabled, c)? {
        return Ok(None);
    }
    let history = history_choice(c, prior, motion == MotionSchedule::Scheduled);
    let admitted_prior = if history == History::Reproject {
        prior
    } else {
        None
    };
    Ok(Some(HistoryControls::new(
        history,
        resolve_wire(c, admitted_prior),
    )))
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| a[k] * b[k]).sum()
}
fn len(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| a[k] - b[k])
}
fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| a[k] + b[k])
}
fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    a.map(|x| x * s)
}
fn v3(v: [f32; 4]) -> [f64; 3] {
    [v[0], v[1], v[2]].map(f64::from)
}
fn dot32(a: [f32; 4], b: [f32; 4]) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}
fn normal(v: [f32; 4]) -> bool {
    v[3] == 1. && v[..3].iter().all(|x| (-1. ..=1.).contains(x)) && (dot32(v, v) - 1.).abs() <= 1e-4
}
fn rad(v: [f32; 4]) -> bool {
    v[3] == 1. && v[..3].iter().all(|x| (0. ..=MAX_LIGHT).contains(x))
}
fn albedo(v: [f32; 4]) -> bool {
    v[3] == 1. && v[..3].iter().all(|x| (0. ..=1.).contains(x))
}
fn base(v: [f32; 4]) -> bool {
    (0. ..=1.).contains(&v[3]) && v[..3].iter().all(|x| (0. ..=MAX_LIGHT).contains(x))
}
fn valid_layer(v: [f32; 4]) -> bool {
    v[..3].iter().all(|x| (0. ..=MAX_LIGHT).contains(x))
        && (0. ..=32.).contains(&v[3])
        && v[3] == v[3].floor()
        && (v[3] > 0. || v[..3] == [0.; 3])
}
fn lit(v: [f32; 4]) -> bool {
    valid_layer(v) && v[3] > 0. && v[..3].iter().any(|&x| x >= f32::MIN_POSITIVE)
}
fn idx(e: [u32; 2], p: [u32; 2]) -> usize {
    (p[1] * e[0] + p[0]) as usize
}
fn coord(e: [u32; 2], p: Projection, v: [f64; 3]) -> Option<[u32; 2]> {
    if !v.into_iter().all(f64::is_finite) || v[2] < f64::from(p.near) || v[2] >= f64::from(p.far) {
        return None;
    }
    let uv = [
        v[0] / (v[2] * f64::from(p.tan_half_fov[0])) * 0.5 + 0.5,
        v[1] / (v[2] * f64::from(p.tan_half_fov[1])) * -0.5 + 0.5,
    ];
    if !uv.into_iter().all(|u| (0. ..1.).contains(&u)) {
        return None;
    }
    Some(std::array::from_fn(|k| {
        (uv[k] * f64::from(e[k])).floor() as u32
    }))
}
#[derive(Clone, Copy)]
pub struct Surface<'a> {
    pub depth: &'a [f32],
    pub normals: &'a [[f32; 4]],
    pub direct: &'a [[f32; 4]],
    pub albedo: &'a [[f32; 4]],
    pub sky: &'a [[f32; 4]],
    pub base: &'a [[f32; 4]],
}
impl Surface<'_> {
    fn valid(self, e: [u32; 2]) -> bool {
        [
            self.depth.len(),
            self.normals.len(),
            self.direct.len(),
            self.albedo.len(),
            self.sky.len(),
            self.base.len(),
        ]
        .into_iter()
        .all(|n| n == e[0] as usize * e[1] as usize)
    }
}
fn point(p: Projection, e: [u32; 2], px: [u32; 2], s: Surface<'_>) -> Option<[f64; 3]> {
    crate::ao::reconstruct(p, e, px, s.depth[idx(e, px)])
        .ok()
        .flatten()
}
fn at_z(p: Projection, e: [u32; 2], px: [u32; 2], z: f64) -> [f64; 3] {
    [
        (2. * (f64::from(px[0]) + 0.5) / f64::from(e[0]) - 1.) * f64::from(p.tan_half_fov[0]) * z,
        (1. - 2. * (f64::from(px[1]) + 0.5) / f64::from(e[1])) * f64::from(p.tan_half_fov[1]) * z,
        z,
    ]
}
fn visible(
    p: Projection,
    e: [u32; 2],
    a: [f64; 3],
    b: [f64; 3],
    s: Surface<'_>,
    thickness: f64,
) -> bool {
    for j in 1..=OCCLUSION_TAPS {
        let q = add(a, scale(sub(b, a), f64::from(j) / 4.));
        let Some(px) = coord(e, p, q) else {
            return false;
        };
        let i = idx(e, px);
        if s.depth[i] == 1. && rad(s.sky[i]) {
            continue;
        }
        let Some(z) = point(p, e, px, s).map(|v| v[2]) else {
            return false;
        };
        if q[2] > z + thickness {
            return false;
        }
    }
    true
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gathered {
    pub bounce: [f64; 4],
    pub sky: [f64; 4],
    pub blocked: u32,
}
fn neutral() -> Gathered {
    Gathered {
        bounce: [0.; 4],
        sky: [0.; 4],
        blocked: 0,
    }
}
const DIR: [[f32; 2]; 8] = [
    [1., 0.],
    [0., 1.],
    [-1., 0.],
    [0., -1.],
    [
        std::f32::consts::FRAC_1_SQRT_2,
        std::f32::consts::FRAC_1_SQRT_2,
    ],
    [
        -std::f32::consts::FRAC_1_SQRT_2,
        std::f32::consts::FRAC_1_SQRT_2,
    ],
    [
        -std::f32::consts::FRAC_1_SQRT_2,
        -std::f32::consts::FRAC_1_SQRT_2,
    ],
    [
        std::f32::consts::FRAC_1_SQRT_2,
        -std::f32::consts::FRAC_1_SQRT_2,
    ],
];
/// Independent f64 metric quadrature; fixed denominator and explicit authored sky mask.
/// The three interior screen-segment depth samples are conservative visibility evidence,
/// not an assertion of full world visibility or ray traced global illumination.
pub fn gather(f: Frame, px: [u32; 2], s: Surface<'_>) -> Result<Gathered, Refusal> {
    f.validate()?;
    let g = f.geometry;
    let p = g.projection;
    let e = g.extent;
    let cfg = f.settings.effective();
    if px[0] >= e[0] || px[1] >= e[1] || !s.valid(e) {
        return Err(Refusal::InvalidViews);
    }
    let i = idx(e, px);
    let n = s.normals[i];
    let alb = s.albedo[i];
    let mut out = neutral();
    if !normal(n) || !albedo(alb) {
        return Ok(out);
    }
    let Some(center) = point(p, e, px, s) else {
        return Ok(out);
    };
    let n = v3(n);
    if dot(n, center) >= -0.001 {
        return Ok(out);
    }
    let radius = f64::from(cfg.radius_m);
    let thickness = f64::from(cfg.thickness_m);
    let [dirs, rings] = cfg.quality.kernel();
    let denom = f64::from(dirs * rings);
    let origin = add(center, scale(n, 0.06));
    // Exact ordered binary32 footprint for discrete taps, independent f64 integration.
    let z = p.near / (1. - s.depth[i] * (1. - p.near / p.far));
    let foot = std::array::from_fn::<_, 2, _>(|k| {
        (cfg.radius_m * e[k] as f32) / (2. * p.tan_half_fov[k] * z)
    });
    for d in DIR.iter().take(dirs as usize) {
        for ring in 1..=rings {
            let frac = ring as f32 / (rings + 1) as f32;
            let delta = std::array::from_fn::<_, 2, _>(|k| {
                ((foot[k] * d[k]) * frac).round_ties_even() as i32
            });
            if delta == [0, 0] {
                continue;
            }
            let q = std::array::from_fn::<_, 2, _>(|k| px[k] as i32 + delta[k]);
            if (0..2).any(|k| q[k] < 0 || q[k] >= e[k] as i32) {
                continue;
            }
            let q = q.map(|v| v as u32);
            let j = idx(e, q);
            let sky = s.depth[j] == 1. && rad(s.sky[j]);
            if sky && cfg.sky == 0. || !sky && cfg.bounce == 0. {
                continue;
            }
            let target = if sky {
                at_z(p, e, q, center[2] + radius * 0.6)
            } else {
                if !normal(s.normals[j]) || !rad(s.direct[j]) {
                    continue;
                }
                let Some(point) = point(p, e, q, s) else {
                    continue;
                };
                point
            };
            if target[2] >= f64::from(p.far) {
                continue;
            }
            let delta = sub(target, center);
            let l = len(delta);
            if l <= 0.08 || l >= radius {
                continue;
            }
            let direction = scale(delta, 1. / l);
            let receiver = dot(n, direction).max(0.);
            let emitter = if sky {
                direction[1].max(0.)
            } else {
                dot(v3(s.normals[j]), scale(direction, -1.)).max(0.)
            };
            if receiver <= 0. || emitter <= 0. {
                continue;
            }
            // Endpoint is the authored sampled surface/aperture. Three strict interior probes.
            if !visible(p, e, origin, target, s, thickness) {
                out.blocked += 1;
                continue;
            }
            let weight = receiver * emitter * (1. - l / radius).powi(2) / denom;
            let (layer, radiance, strength) = if sky {
                (&mut out.sky, s.sky[j], cfg.sky)
            } else {
                (&mut out.bounce, s.direct[j], cfg.bounce)
            };
            for k in 0..3 {
                layer[k] +=
                    f64::from(radiance[k]) * f64::from(alb[k]) * f64::from(strength) * weight;
            }
            layer[3] += 1.;
        }
    }
    Ok(out)
}
fn metric32(d: f32, p: Projection) -> Option<f32> {
    (0. ..1.)
        .contains(&d)
        .then(|| p.near / (1. - d * (1. - p.near / p.far)))
}
fn point32(p: Projection, e: [u32; 2], px: [u32; 2], s: Surface<'_>) -> Option<[f32; 3]> {
    let z = metric32(s.depth[idx(e, px)], p)?;
    let ndc = [
        ((px[0] as f32 + 0.5) / e[0] as f32) * 2. - 1.,
        ((px[1] as f32 + 0.5) / e[1] as f32) * -2. + 1.,
    ];
    Some([
        ndc[0] * p.tan_half_fov[0] * z,
        ndc[1] * p.tan_half_fov[1] * z,
        z,
    ])
}
fn uv32(p: Projection, v: [f32; 3]) -> Option<[f32; 2]> {
    if v[2] < p.near || v[2] >= p.far || !v.into_iter().all(f32::is_finite) {
        return None;
    }
    let uv = [
        v[0] / (v[2] * p.tan_half_fov[0]) * 0.5 + 0.5,
        v[1] / (v[2] * p.tan_half_fov[1]) * -0.5 + 0.5,
    ];
    uv.into_iter().all(|v| (0. ..1.).contains(&v)).then_some(uv)
}
fn texel32(e: [u32; 2], uv: [f32; 2]) -> Option<[u32; 2]> {
    if !uv.into_iter().all(|v| (0. ..1.).contains(&v)) {
        return None;
    }
    let p = std::array::from_fn(|k| (uv[k] * e[k] as f32) as u32);
    (p[0] < e[0] && p[1] < e[1]).then_some(p)
}
fn same_depth(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.04_f32.max(a.abs() * 0.02)
}
fn same_normal(a: [f32; 4], b: [f32; 4]) -> bool {
    normal(a) && normal(b) && dot32(a, b) >= 0.92
}
#[derive(Clone, Copy)]
pub struct Layers<'a> {
    pub bounce: &'a [[f32; 4]],
    pub sky: &'a [[f32; 4]],
    pub surface: Surface<'a>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    pub bounce: [f64; 4],
    pub sky: [f64; 4],
    pub diagnostic: [f64; 4],
}
/// Independent f64 radiometric resolve; stored binary32 gates for actual motion/depth
/// and exact discrete prior texel. Bounce and sky histories each require current support.
pub fn resolve(
    w: Work,
    px: [u32; 2],
    cur: Layers<'_>,
    motion: Option<&[[f32; 4]]>,
    old: Option<Layers<'_>>,
) -> Result<Resolved, Refusal> {
    let c = w.current.geometry;
    let p = c.projection;
    let e = c.extent;
    let n = e[0] as usize * e[1] as usize;
    let valid = |l: Layers<'_>| l.surface.valid(e) && l.bounce.len() == n && l.sky.len() == n;
    if px[0] >= e[0]
        || px[1] >= e[1]
        || !valid(cur)
        || old.is_some_and(|o| !valid(o))
        || motion.is_some_and(|m| m.len() != n)
    {
        return Err(Refusal::InvalidViews);
    }
    let i = idx(e, px);
    let normal_c = cur.surface.normals[i];
    let a = cur.surface.albedo[i];
    let facing =
        |n: [f32; 4], q: [f32; 3]| ((n[0] * q[0] + n[1] * q[1]) + n[2] * q[2]) < -0.001_f32;
    let receiver = normal(normal_c)
        && albedo(a)
        && point32(p, e, px, cur.surface).is_some_and(|q| facing(normal_c, q));
    let clean = |v: [f32; 4], enabled: bool| {
        if enabled && receiver && valid_layer(v) {
            v
        } else {
            [0.; 4]
        }
    };
    let fresh = [
        clean(
            cur.bounce[i],
            w.current.settings.bounce >= f32::MIN_POSITIVE,
        ),
        clean(cur.sky[i], w.current.settings.sky >= f32::MIN_POSITIVE),
    ];
    let no = |reason: f64| {
        Ok(Resolved {
            bounce: fresh[0].map(f64::from),
            sky: fresh[1].map(f64::from),
            diagnostic: [
                -1.,
                -1.,
                if lit(fresh[0]) { reason } else { 0. },
                if lit(fresh[1]) { reason } else { 0. },
            ],
        })
    };
    if !fresh.into_iter().any(lit) {
        return no(0.);
    }
    let Some(prior) = w.prior else {
        return no(0.);
    };
    let old = old.ok_or(Refusal::InvalidHistory)?;
    let mv = motion.ok_or(Refusal::InvalidHistory)?[i];
    if mv[2] != 1.
        || mv[3] != 4.
        || !mv.into_iter().all(f32::is_finite)
        || mv[0].abs() > 1.
        || mv[1].abs() > 1.
    {
        return no(1.);
    }
    let center = point32(p, e, px, cur.surface).ok_or(Refusal::InvalidHistory)?;
    let relative = std::array::from_fn(|k| (center[k] + c.origin[k]) - prior.geometry.origin[k]);
    let Some(uv) = uv32(p, relative) else {
        return no(1.);
    };
    let m = std::array::from_fn(|k| ((px[k] as f32 + 0.5) / e[k] as f32) + mv[k]);
    if (0..2).any(|k| (uv[k] - m[k]).abs() * e[k] as f32 > 0.125_f32) {
        return no(1.);
    }
    let Some(op) = texel32(e, m) else {
        return no(1.);
    };
    if texel32(e, uv) != Some(op) {
        return no(1.);
    }
    let j = idx(e, op);
    let Some(oldp) = point32(p, e, op, old.surface) else {
        return no(2.);
    };
    if !same_depth(relative[2], oldp[2])
        || !same_normal(normal_c, old.surface.normals[j])
        || !albedo(old.surface.albedo[j])
        || a != old.surface.albedo[j]
    {
        return no(2.);
    }
    let resolve_channel =
        |current: [f32; 4], prior: [f32; 4], layer: &[[f32; 4]]| -> ([f64; 4], f64) {
            let mut result = current.map(f64::from);
            if !lit(current) {
                return (result, 0.);
            }
            if !lit(prior)
                || (prior[3] - current[3]).abs() > 8.
                || (0..3)
                    .any(|k| (prior[k] - current[k]).abs() > 0.025_f32.max(0.35_f32 * current[k]))
            {
                return (result, 3.);
            }
            let mut lo = v3(current);
            let mut hi = lo;
            for y in px[1].saturating_sub(1)..=(px[1] + 1).min(e[1] - 1) {
                for x in px[0].saturating_sub(1)..=(px[0] + 1).min(e[0] - 1) {
                    let q = [x, y];
                    let j = idx(e, q);
                    let v = layer[j];
                    let Some(z) = point32(p, e, q, cur.surface) else {
                        continue;
                    };
                    if !lit(v)
                        || !same_depth(center[2], z[2])
                        || !same_normal(normal_c, cur.surface.normals[j])
                        || !facing(cur.surface.normals[j], z)
                        || cur.surface.albedo[j] != a
                    {
                        continue;
                    }
                    for k in 0..3 {
                        lo[k] = lo[k].min(f64::from(v[k]));
                        hi[k] = hi[k].max(f64::from(v[k]));
                    }
                }
            }
            for k in 0..3 {
                result[k] += (f64::from(prior[k]).clamp(lo[k], hi[k]) - result[k])
                    * f64::from(HISTORY_WEIGHT);
            }
            (result, 4.)
        };
    let (b, br) = resolve_channel(fresh[0], old.bounce[j], cur.bounce);
    let (sky, sr) = resolve_channel(fresh[1], old.sky[j], cur.sky);
    Ok(Resolved {
        bounce: b,
        sky,
        diagnostic: [f64::from(op[0]), f64::from(op[1]), br, sr],
    })
}
/// Original owned base excludes these computed contributions. Each lane is independently
/// sanitized; no previous contribution to a currently unsupported receiver. Bounded HDR.
pub fn composite(original: [f32; 4], b: [f32; 4], sky: [f32; 4]) -> [f64; 4] {
    if !base(original) {
        return [0.; 4];
    }
    let mut c = original.map(f64::from);
    for v in [b, sky] {
        if valid_layer(v) {
            for k in 0..3 {
                // Inactive channels retain original bits, including signed zero and
                // positive subnormal base values. Avoid addition by neutral/FTZ RGB.
                if v[k] >= f32::MIN_POSITIVE {
                    c[k] = (c[k] + f64::from(v[k])).min(f64::from(MAX_LIGHT));
                }
            }
        }
    }
    c
}

/// Only current, already accepted joint diffuse signals and their exact current
/// source geometry, never prior light or a filtered history.
#[derive(Clone, Copy)]
pub struct SpatialImage<'a> {
    pub depth: &'a [f32],
    pub normals: &'a [[f32; 4]],
    pub albedo: &'a [[f32; 4]],
    pub bounce: &'a [[f32; 4]],
    pub sky: &'a [[f32; 4]],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialSample {
    pub bounce: [f64; 4],
    pub sky: [f64; 4],
    pub accepted: [u32; 2],
}
fn spatial_raw_nonnegative(v: f32) -> bool {
    let b = v.to_bits();
    b & 0x8000_0000 == 0 || b & 0x7fff_ffff == 0
}
fn spatial_layer(v: [f32; 4]) -> bool {
    valid_layer(v)
        && v.into_iter().all(spatial_raw_nonnegative)
        && ((v[3].to_bits() & 0x7fff_ffff != 0 && v[3] >= f32::MIN_POSITIVE)
            || v.into_iter().all(|x| x.to_bits() & 0x7fff_ffff == 0))
}
/// Independent f64 reconstruction. Center support is never invented and
/// center inactive channel bits must survive; filtered output is a convex
/// current-only neighborhood average, never a new temporal source.
pub fn spatial(f: Frame, px: [u32; 2], image: SpatialImage<'_>) -> Result<SpatialSample, Refusal> {
    f.validate()?;
    let g = f.geometry;
    let e = g.extent;
    let p = g.projection;
    let count = (e[0] * e[1]) as usize;
    if px[0] >= e[0]
        || px[1] >= e[1]
        || [
            image.depth.len(),
            image.normals.len(),
            image.albedo.len(),
            image.bounce.len(),
            image.sky.len(),
        ]
        .into_iter()
        .any(|n| n != count)
    {
        return Err(Refusal::InvalidViews);
    }
    let empty = SpatialSample {
        bounce: [0.; 4],
        sky: [0.; 4],
        accepted: [0; 2],
    };
    let i = idx(e, px);
    let n = image.normals[i];
    let a = image.albedo[i];
    if !spatial_raw_nonnegative(image.depth[i]) || !a.into_iter().all(spatial_raw_nonnegative) {
        return Ok(empty);
    }
    let Some(center) = crate::ao::reconstruct(p, e, px, image.depth[i])
        .ok()
        .flatten()
    else {
        return Ok(empty);
    };
    if !normal(n) || !albedo(a) || dot(v3(n), center) >= -0.001 {
        return Ok(empty);
    }
    let mask = f.settings.effective().lane_mask();
    let mut centers = [image.bounce[i], image.sky[i]];
    for (lane, v) in centers.iter_mut().enumerate() {
        if mask & (1 << lane) == 0 || !spatial_layer(*v) {
            *v = [0.; 4];
        }
    }
    let mut totals = centers.map(|v| 4. * f64::from(v[3]));
    let mut differences = [[0.; 3]; 2];
    let mut accepted = [0; 2];
    for dy in -1..=1 {
        for dx in -1..=1 {
            if dx == 0 && dy == 0 {
                continue;
            }
            let q = [px[0] as i32 + dx, px[1] as i32 + dy];
            if (0..2).any(|k| q[k] < 0 || q[k] >= e[k] as i32) {
                continue;
            }
            let q = q.map(|v| v as u32);
            let j = idx(e, q);
            let qn = image.normals[j];
            let qa = image.albedo[j];
            if !spatial_raw_nonnegative(image.depth[j])
                || !qa.into_iter().all(spatial_raw_nonnegative)
                || !normal(qn)
                || !albedo(qa)
                || qa.map(f32::to_bits) != a.map(f32::to_bits)
            {
                continue;
            }
            let Some(qp) = crate::ao::reconstruct(p, e, q, image.depth[j])
                .ok()
                .flatten()
            else {
                continue;
            };
            if dot(v3(qn), qp) >= -0.001 {
                continue;
            }
            let cosine = dot(v3(n), v3(qn)).min(1.);
            if cosine <= 0.95 {
                continue;
            }
            let cap = (0.015 * center[2].min(qp[2])).max(0.01);
            let dz = (qp[2] - center[2]).abs();
            if dz >= cap {
                continue;
            }
            let delta = sub(qp, center);
            let plane = dot(v3(n), delta).abs().max(dot(v3(qn), delta).abs());
            if plane >= 0.025 {
                continue;
            }
            let geometric = (if dx == 0 || dy == 0 { 2. } else { 1. }) * (cosine - 0.95) / 0.05
                * (1. - dz / cap)
                * (1. - plane / 0.025);
            for (lane, neighbor) in [image.bounce[j], image.sky[j]].into_iter().enumerate() {
                let c = centers[lane];
                if !lit(c)
                    || !spatial_layer(neighbor)
                    || !lit(neighbor)
                    || (c[3] - neighbor[3]).abs() > 8.
                {
                    continue;
                }
                let difference: [f64; 3] =
                    std::array::from_fn(|k| f64::from(neighbor[k]) - f64::from(c[k]));
                if (0..3).any(|k| {
                    difference[k].abs() > 0.025f64.max(0.35 * f64::from(neighbor[k].min(c[k])))
                }) {
                    continue;
                }
                let w = geometric * f64::from(neighbor[3].min(c[3]));
                if w <= 0. {
                    continue;
                }
                for (d, v) in differences[lane].iter_mut().zip(difference) {
                    *d += v * w;
                }
                totals[lane] += w;
                accepted[lane] += 1;
            }
        }
    }
    let mut lanes = centers.map(|v| v.map(f64::from));
    for (lane, center) in centers.into_iter().enumerate() {
        if !lit(center) || accepted[lane] == 0 {
            continue;
        }
        for (k, v) in lanes[lane].iter_mut().enumerate().take(3) {
            let delta = differences[lane][k] / totals[lane];
            if center[k] >= f32::MIN_POSITIVE && delta.abs() >= f64::from(f32::MIN_POSITIVE) {
                *v = (*v + delta).clamp(0., f64::from(MAX_LIGHT));
            }
        }
    }
    Ok(SpatialSample {
        bounce: lanes[0],
        sky: lanes[1],
        accepted,
    })
}
