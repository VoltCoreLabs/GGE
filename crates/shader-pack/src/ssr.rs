//! Original owned-screen reflection lab; no game stage or off-screen radiance inference.
use crate::ao::{Format, Frame as Geometry, Projection, Refusal, Stamp, View};
pub mod environment;
pub mod fresnel;

pub const TRACE_BYTES: usize = 48;
pub const RESOLVE_BYTES: usize = 64;
pub const HISTORY_WEIGHT: f32 = 0.625;
pub const REFINEMENT: u32 = 5;
pub const MAX_RADIANCE: f32 = 64.;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Quality {
    Low,
    Balanced,
    High,
}
impl Quality {
    pub const fn steps(self) -> u32 {
        match self {
            Self::Low => 16,
            Self::Balanced => 32,
            Self::High => 64,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub distance_m: f32,
    pub thickness_m: f32,
    pub strength: f32,
    pub quality: Quality,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub geometry: Geometry,
    pub settings: Settings,
}
impl Frame {
    pub fn validate(self) -> Result<(), Refusal> {
        self.geometry.validate()?;
        let s = self.settings;
        if !(1. ..=12.).contains(&s.distance_m)
            || !(0.025..=0.5).contains(&s.thickness_m)
            || !(0. ..=1.).contains(&s.strength)
        {
            return Err(Refusal::InvalidSettings);
        }
        Ok(())
    }
    pub fn trace_constants(self) -> Result<[u8; TRACE_BYTES], Refusal> {
        self.validate()?;
        let g = self.geometry;
        let p = g.projection;
        let s = self.settings;
        Ok(wire([
            p.near.to_bits(),
            p.far.to_bits(),
            p.tan_half_fov[0].to_bits(),
            p.tan_half_fov[1].to_bits(),
            s.distance_m.to_bits(),
            s.thickness_m.to_bits(),
            s.strength.to_bits(),
            0,
            g.extent[0],
            g.extent[1],
            s.quality.steps(),
            REFINEMENT,
        ]))
    }
}
fn wire<const N: usize, const M: usize>(words: [u32; N]) -> [u8; M] {
    assert_eq!(M, N * 4);
    let mut b = [0; M];
    for (dst, v) in b.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        dst.copy_from_slice(&v.to_le_bytes());
    }
    b
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Depth,
    WorldNormal,
    Material,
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
    pub material: Proven,
    pub base: Proven,
    pub motion: Option<Proven>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum History {
    NoPrior,
    Cut,
    Generation,
    Sequence,
    Clock,
    Camera,
    Settings,
    Motion,
    Reproject,
}

/// Whether the proposed owned graph schedules a current motion producer.
/// This is planning metadata, not proof that a native motion resource exists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MotionSchedule {
    Unavailable,
    Scheduled,
}

/// Scalar temporal controls only. Does not confer native provenance, accepted
/// owner history, resource identity, ticket authority or graph admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryControls {
    history: History,
    resolve_constants: [u8; RESOLVE_BYTES],
}
impl HistoryControls {
    pub(crate) const fn new(history: History, resolve_constants: [u8; RESOLVE_BYTES]) -> Self {
        Self {
            history,
            resolve_constants,
        }
    }
    pub const fn history(self) -> History {
        self.history
    }
    pub const fn resolve_constants(self) -> [u8; RESOLVE_BYTES] {
        self.resolve_constants
    }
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
    let c = current.geometry;
    let p = prior.unwrap_or(current).geometry;
    let q = c.projection;
    wire([
        q.near.to_bits(),
        q.far.to_bits(),
        q.tan_half_fov[0].to_bits(),
        q.tan_half_fov[1].to_bits(),
        c.origin[0].to_bits(),
        c.origin[1].to_bits(),
        c.origin[2].to_bits(),
        if prior.is_some() {
            HISTORY_WEIGHT.to_bits()
        } else {
            0
        },
        p.origin[0].to_bits(),
        p.origin[1].to_bits(),
        p.origin[2].to_bits(),
        0,
        c.extent[0],
        c.extent[1],
        u32::from(prior.is_some()),
        0,
    ])
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "bounded stack frame plan without allocation"
)]
pub enum Action {
    Original,
    Trace(Work),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pass {
    Trace,
    FreshResolve,
    HistoryResolve,
    Composite,
}
fn view_ok(v: View, f: Format, e: [u32; 2]) -> bool {
    v.format == f && v.extent == e && v.samples == 1 && v.mip == 0 && v.slice == 0
}
fn unique(v: &[View]) -> bool {
    v.iter()
        .enumerate()
        .all(|(i, a)| v[..i].iter().all(|b| a.resource != b.resource))
}
pub fn validate_views(e: [u32; 2], p: Pass, v: &[View]) -> Result<(), Refusal> {
    use Format::{DepthR32Float as D, Float4 as F};
    let types: &[Format] = match p {
        Pass::Trace => &[D, F, F, F, F, F],
        Pass::FreshResolve => &[F, F, D, F, F, F, F],
        Pass::HistoryResolve => &[F, F, D, F, F, F, F, F, D, F, F, F, F],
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
    let v = [
        proof(i.depth, Role::Depth, Format::DepthR32Float)?,
        proof(i.normal, Role::WorldNormal, Format::Float4)?,
        proof(i.material, Role::Material, Format::Float4)?,
        proof(i.base, Role::LinearBase, Format::Float4)?,
    ];
    if !unique(&v) {
        return Err(Refusal::AliasedViews);
    }
    let motion = i
        .motion
        .and_then(|m| proof(m, Role::Motion, Format::Float4).ok())
        .is_some_and(|m| v.iter().all(|r| r.resource != m.resource));
    let reason = history_choice(c, prior, motion);
    Ok(Action::Trace(Work {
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
    Ok(c.settings.strength != 0.)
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
            .is_none_or(|d| d > 250_000_000)
            || (p.stamp.frame == g.stamp.frame && p.clock_ns != g.clock_ns)
        {
            History::Clock
        } else if p.projection != g.projection || len(sub(xyz(g.origin), xyz(p.origin))) > 1.5 {
            History::Camera
        } else if old.settings != c.settings {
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
/// A native owner still must qualify current producers, exact history tickets
/// and resource identities through its checked graph. This never returns Work.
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

fn xyz(v: [f32; 3]) -> [f64; 3] {
    v.map(f64::from)
}
fn v3(v: [f32; 4]) -> [f64; 3] {
    [v[0], v[1], v[2]].map(f64::from)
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
fn scale(a: [f64; 3], b: f64) -> [f64; 3] {
    a.map(|x| x * b)
}
fn normal(n: [f32; 4]) -> bool {
    n[3] == 1.
        && n[..3].iter().all(|v| (-1. ..=1.).contains(v))
        && (((n[0] * n[0] + n[1] * n[1]) + n[2] * n[2]) - 1.).abs() <= 1e-4
}
fn material(m: [f32; 4]) -> bool {
    (0. ..=1.).contains(&m[0]) && (0. ..=1.).contains(&m[1]) && m[2] == 1. && m[3] == 0.
}
fn rgb(c: [f32; 4]) -> bool {
    c[..3].iter().all(|x| (0. ..=MAX_RADIANCE).contains(x)) && (0. ..=1.).contains(&c[3])
}
fn idx(e: [u32; 2], p: [u32; 2]) -> usize {
    (p[1] * e[0] + p[0]) as usize
}
fn pixel(e: [u32; 2], uv: [f64; 2]) -> Option<[u32; 2]> {
    uv.into_iter()
        .all(|x| (0. ..1.).contains(&x))
        .then(|| std::array::from_fn(|k| (uv[k] * f64::from(e[k])).floor() as u32))
}
fn project(p: Projection, v: [f64; 3]) -> Option<[f64; 2]> {
    if v[2] < f64::from(p.near) || v[2] >= f64::from(p.far) || !v.into_iter().all(f64::is_finite) {
        return None;
    }
    Some([
        0.5 + 0.5 * v[0] / (v[2] * f64::from(p.tan_half_fov[0])),
        0.5 - 0.5 * v[1] / (v[2] * f64::from(p.tan_half_fov[1])),
    ])
}
#[derive(Clone, Copy)]
pub struct Surface<'a> {
    pub depth: &'a [f32],
    pub normals: &'a [[f32; 4]],
    pub materials: &'a [[f32; 4]],
    pub base: &'a [[f32; 4]],
}
impl Surface<'_> {
    fn valid(self, e: [u32; 2]) -> bool {
        [
            self.depth.len(),
            self.normals.len(),
            self.materials.len(),
            self.base.len(),
        ]
        .into_iter()
        .all(|n| n == e[0] as usize * e[1] as usize)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trace {
    pub color: [f64; 4],
    pub hit: [f64; 4],
    pub coarse_steps: u32,
}
fn miss(steps: u32) -> Trace {
    Trace {
        color: [0.; 4],
        hit: [0.; 4],
        coarse_steps: steps,
    }
}
fn pos(p: Projection, e: [u32; 2], px: [u32; 2], s: Surface<'_>) -> Option<[f64; 3]> {
    crate::ao::reconstruct(p, e, px, s.depth[idx(e, px)])
        .ok()
        .flatten()
}
/// Independent f64 screen trace, no off-screen or missing-depth fill. The first
/// front→back crossing must refine into a valid actual distinct visible texel.
pub fn trace(f: Frame, px: [u32; 2], s: Surface<'_>) -> Result<Trace, Refusal> {
    f.validate()?;
    let g = f.geometry;
    let e = g.extent;
    let p = g.projection;
    let cfg = f.settings;
    if px[0] >= e[0] || px[1] >= e[1] || !s.valid(e) {
        return Err(Refusal::InvalidViews);
    }
    let i = idx(e, px);
    let n = s.normals[i];
    let m = s.materials[i];
    if !normal(n)
        || !material(m)
        || m[0] >= 0.9
        || m[1] == 0.
        || cfg.strength == 0.
        || !rgb(s.base[i])
    {
        return Ok(miss(0));
    }
    let Some(point) = pos(p, e, px, s) else {
        return Ok(miss(0));
    };
    let n = v3(n);
    let incident = scale(point, 1. / len(point));
    if dot(n, incident) >= -0.05 {
        return Ok(miss(0));
    }
    let ray = sub(incident, scale(n, 2. * dot(incident, n)));
    let origin = add(point, scale(n, 0.06));
    let sample = |t: f64| -> Option<([u32; 2], f64, f64, [f64; 2])> {
        let q = add(origin, scale(ray, t));
        let uv = project(p, q)?;
        let ip = pixel(e, uv)?;
        let z = pos(p, e, ip, s)?[2];
        Some((ip, q[2] - z, z, uv))
    };
    let Some((_, mut last, _, _)) = sample(0.) else {
        return Ok(miss(0));
    };
    let mut previous_t = 0.;
    let steps = cfg.quality.steps();
    let stride = f64::from(cfg.distance_m) / f64::from(steps);
    for step in 1..=steps {
        let t = f64::from(step) * stride;
        let Some((ip, delta, _, _)) = sample(t) else {
            return Ok(miss(step));
        };
        if last < 0. && delta >= 0. && ip != px {
            let (mut lo, mut hi) = (previous_t, t);
            for _ in 0..REFINEMENT {
                let mid = (lo + hi) * 0.5;
                let Some((_, d, _, _)) = sample(mid) else {
                    return Ok(miss(step));
                };
                if d >= 0. { hi = mid } else { lo = mid }
            }
            let Some((hit, dz, z, uv)) = sample(hi) else {
                return Ok(miss(step));
            };
            let j = idx(e, hit);
            let hn = s.normals[j];
            if hit == px
                || hi < 0.12
                || dz > f64::from(cfg.thickness_m)
                || !normal(hn)
                || dot(v3(hn), ray) >= -0.05
                || !rgb(s.base[j])
            {
                return Ok(miss(step));
            }
            let edge = (0..2)
                .map(|k| uv[k].min(1. - uv[k]) * f64::from(e[k]) / 3.)
                .fold(1., f64::min)
                .clamp(0., 1.);
            let confidence = edge * (1. - f64::from(m[0])).powi(2) * f64::from(cfg.strength);
            if confidence <= 0. {
                return Ok(miss(step));
            }
            let c = s.base[j];
            return Ok(Trace {
                color: [
                    f64::from(c[0]),
                    f64::from(c[1]),
                    f64::from(c[2]),
                    confidence,
                ],
                hit: [f64::from(hit[0]), f64::from(hit[1]), z, 1.],
                coarse_steps: step,
            });
        }
        last = delta;
        previous_t = t;
    }
    Ok(miss(steps))
}
fn hit(h: [f32; 4], e: [u32; 2]) -> Option<[u32; 2]> {
    (h[3] == 1.
        && h[2].is_finite()
        && h[2] > 0.
        && (0. ..e[0] as f32).contains(&h[0])
        && (0. ..e[1] as f32).contains(&h[1])
        && h[0] == h[0].floor()
        && h[1] == h[1].floor())
    .then_some([h[0] as u32, h[1] as u32])
}
fn reflection(c: [f32; 4]) -> bool {
    rgb(c) && c[3] > 0.
}
// Stored texture and discrete reprojection admission use ordered binary32;
/// independent f64 ray marching and radiometric reference remain separate.
fn metric32(d: f32, p: Projection) -> Option<f32> {
    if !(0. ..1.).contains(&d) {
        return None;
    }
    Some(p.near / (1. - d * (1. - p.near / p.far)))
}
fn point32(p: Projection, e: [u32; 2], px: [u32; 2], surface: Surface<'_>) -> Option<[f32; 3]> {
    let z = metric32(surface.depth[idx(e, px)], p)?;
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
    normal(a) && normal(b) && ((a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]) >= 0.92_f32
}
#[derive(Clone, Copy)]
pub struct Layers<'a> {
    pub reflection: &'a [[f32; 4]],
    pub hit: &'a [[f32; 4]],
    pub surface: Surface<'a>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    pub color: [f64; 4],
    pub diagnostic: [f64; 4],
}
/// Both receiver and actual reflected surface are independently reprojected.
/// No past reflection resurrects a current screen-space miss.
pub fn resolve(
    w: Work,
    px: [u32; 2],
    cur: Layers<'_>,
    motion: Option<&[[f32; 4]]>,
    old: Option<Layers<'_>>,
) -> Result<Resolved, Refusal> {
    let c = w.current.geometry;
    let e = c.extent;
    let n = e[0] as usize * e[1] as usize;
    let p = c.projection;
    let layers_ok =
        |l: Layers<'_>| l.surface.valid(e) && l.reflection.len() == n && l.hit.len() == n;
    if px[0] >= e[0]
        || px[1] >= e[1]
        || !layers_ok(cur)
        || old.is_some_and(|o| !layers_ok(o))
        || motion.is_some_and(|m| m.len() != n)
    {
        return Err(Refusal::InvalidViews);
    }
    let i = idx(e, px);
    let fresh = cur.reflection[i];
    let h = cur.hit[i];
    let no = |color: [f32; 4], reason| {
        Ok(Resolved {
            color: color.map(f64::from),
            diagnostic: [0., -1., -1., reason],
        })
    };
    let Some(hp) = hit(h, e).filter(|&p| p != px && reflection(fresh)) else {
        return no([0.; 4], 0.);
    };
    let Some(prior) = w.prior else {
        return no(fresh, 0.);
    };
    let old = old.ok_or(Refusal::InvalidHistory)?;
    let m = motion.ok_or(Refusal::InvalidHistory)?;
    let pg = prior.geometry;
    let reproj = |cp: [u32; 2]| -> Option<[u32; 2]> {
        let j = idx(e, cp);
        let mv = m[j];
        if mv[2] != 1.
            || mv[3] != 4.
            || !mv.into_iter().all(f32::is_finite)
            || mv[0].abs() > 1.
            || mv[1].abs() > 1.
        {
            return None;
        }
        let current = point32(p, e, cp, cur.surface)?;
        let prev = std::array::from_fn(|k| (current[k] + c.origin[k]) - pg.origin[k]);
        let pu = uv32(p, prev)?;
        let uv = std::array::from_fn(|k| ((cp[k] as f32 + 0.5) / e[k] as f32) + mv[k]);
        if (0..2).any(|k| (pu[k] - uv[k]).abs() * e[k] as f32 > 0.125_f32) {
            return None;
        }
        let op = texel32(e, uv)?;
        if texel32(e, pu)? != op {
            return None;
        }
        let oj = idx(e, op);
        if !same_depth(prev[2], point32(p, e, op, old.surface)?[2])
            || !same_normal(cur.surface.normals[j], old.surface.normals[oj])
            || !material(cur.surface.materials[j])
            || !material(old.surface.materials[oj])
            || cur.surface.materials[j] != old.surface.materials[oj]
        {
            return None;
        }
        Some(op)
    };
    let Some(op) = reproj(px) else {
        return no(fresh, 1.);
    };
    let Some(oh) = reproj(hp) else {
        return no(fresh, 2.);
    };
    let j = idx(e, op);
    let a = old.reflection[j];
    let oldh = old.hit[j];
    if oh == op
        || hit(oldh, e) != Some(oh)
        || !reflection(a)
        || (0..3).any(|k| (a[k] - fresh[k]).abs() > 0.125_f32.max(0.35_f32 * fresh[k]))
        || !same_depth(
            oldh[2],
            point32(p, e, oh, old.surface).ok_or(Refusal::InvalidHistory)?[2],
        )
        || !same_depth(
            h[2],
            point32(p, e, hp, cur.surface).ok_or(Refusal::InvalidHistory)?[2],
        )
    {
        return no(fresh, 3.);
    }
    let Some(center) = point32(p, e, px, cur.surface) else {
        return no(fresh, 1.);
    };
    let mut lo = v3(fresh);
    let mut hi = lo;
    for y in px[1].saturating_sub(1)..=(px[1] + 1).min(e[1] - 1) {
        for x in px[0].saturating_sub(1)..=(px[0] + 1).min(e[0] - 1) {
            let q = [x, y];
            let j = idx(e, q);
            let a = cur.reflection[j];
            let hq = cur.hit[j];
            let Some(hq) = hit(hq, e).filter(|&p| p != q) else {
                continue;
            };
            let Some(z) = point32(p, e, q, cur.surface) else {
                continue;
            };
            let hm = cur.surface.materials[idx(e, hp)];
            let qm = cur.surface.materials[idx(e, hq)];
            let Some(actual_hit_z) = point32(p, e, hq, cur.surface).map(|p| p[2]) else {
                continue;
            };
            if !reflection(a)
                || !material(hm)
                || !material(qm)
                || hm != qm
                || !same_depth(cur.hit[j][2], actual_hit_z)
                || !same_depth(center[2], z[2])
                || !same_normal(cur.surface.normals[i], cur.surface.normals[j])
                || cur.surface.materials[i] != cur.surface.materials[j]
                || !same_normal(
                    cur.surface.normals[idx(e, hp)],
                    cur.surface.normals[idx(e, hq)],
                )
                || !same_depth(h[2], cur.hit[j][2])
            {
                continue;
            }
            for k in 0..3 {
                lo[k] = lo[k].min(f64::from(a[k]));
                hi[k] = hi[k].max(f64::from(a[k]));
            }
        }
    }
    let mut color = fresh.map(f64::from);
    for k in 0..3 {
        color[k] += (f64::from(a[k]).clamp(lo[k], hi[k]) - color[k]) * f64::from(HISTORY_WEIGHT);
    }
    Ok(Resolved {
        color,
        diagnostic: [
            f64::from(HISTORY_WEIGHT),
            f64::from(op[0]),
            f64::from(op[1]),
            4.,
        ],
    })
}
/// Original owned base + bounded energy-conserving reflection mix, never alpha modification.
/// Malformed original is diagnostic zero, not an accepted image.
pub fn composite(base: [f32; 4], m: [f32; 4], r: [f32; 4]) -> [f64; 4] {
    if !rgb(base) {
        return [0.; 4];
    }
    let mut c = base.map(f64::from);
    if !material(m) || !reflection(r) || m[1] == 0. || m[0] >= 0.9 {
        return c;
    }
    let w = f64::from(m[1]) * f64::from(r[3]);
    for k in 0..3 {
        c[k] += (f64::from(r[k]) - c[k]) * w;
    }
    c
}
