//! Owned directional contact-shadow lab. No inferred game light, caster or occlusion.
use crate::{
    ao::{Format, Frame as Geometry, Projection, Refusal, Stamp, View},
    ssr::History,
};
pub const TRACE_BYTES: usize = 64;
pub const RESOLVE_BYTES: usize = 64;
pub const HISTORY_WEIGHT: f32 = 0.625;
pub const REFINEMENT: u32 = 4;
pub const MAX_LIGHT: f32 = 64.;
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
    pub to_light: [f32; 3],
    pub distance_m: f32,
    pub thickness_m: f32,
    pub strength: f32,
    pub quality: Quality,
}
impl Settings {
    pub fn enabled(self) -> bool {
        self.strength >= f32::MIN_POSITIVE
    }
    pub fn effective(self) -> Self {
        Self {
            strength: if self.enabled() { self.strength } else { 0. },
            ..self
        }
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
        let [x, y, z] = s.to_light;
        if !s.to_light.into_iter().all(|v| (-1. ..=1.).contains(&v))
            || (((x * x + y * y) + z * z) - 1.).abs() > 1e-4
            || !(0.25..=3.).contains(&s.distance_m)
            || !(0.015..=0.25).contains(&s.thickness_m)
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
        let s = self.settings.effective();
        Ok(wire([
            p.near.to_bits(),
            p.far.to_bits(),
            p.tan_half_fov[0].to_bits(),
            p.tan_half_fov[1].to_bits(),
            s.to_light[0].to_bits(),
            s.to_light[1].to_bits(),
            s.to_light[2].to_bits(),
            s.strength.to_bits(),
            s.distance_m.to_bits(),
            s.thickness_m.to_bits(),
            0,
            0,
            g.extent[0],
            g.extent[1],
            s.quality.steps(),
            REFINEMENT,
        ]))
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Depth,
    WorldNormal,
    ReceiverCasterMask,
    DirectLight,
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
    pub mask: Proven,
    pub direct: Proven,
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
        let g = self.current.geometry;
        let old = self.prior.unwrap_or(self.current).geometry;
        let p = g.projection;
        wire([
            p.near.to_bits(),
            p.far.to_bits(),
            p.tan_half_fov[0].to_bits(),
            p.tan_half_fov[1].to_bits(),
            g.origin[0].to_bits(),
            g.origin[1].to_bits(),
            g.origin[2].to_bits(),
            if self.prior.is_some() {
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
            u32::from(self.prior.is_some()),
            0,
        ])
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "bounded owned frame plan without allocation"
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
        Pass::Trace => &[D, F, F, F, F, F, F, F],
        Pass::FreshResolve => &[F, F, D, F, F, F, F],
        Pass::HistoryResolve => &[F, F, D, F, F, F, F, F, D, F, F, F, F],
        Pass::Composite => &[F, F, F, F, F],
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
    if !enabled {
        return Ok(Action::Original);
    }
    c.validate()?;
    if !c.settings.enabled() {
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
    let v = Format::Float4;
    let required = [
        proof(i.depth, Role::Depth, Format::DepthR32Float)?,
        proof(i.normal, Role::WorldNormal, v)?,
        proof(i.mask, Role::ReceiverCasterMask, v)?,
        proof(i.direct, Role::DirectLight, v)?,
        proof(i.base, Role::LinearBase, v)?,
    ];
    if !unique(&required) {
        return Err(Refusal::AliasedViews);
    }
    let motion = i
        .motion
        .and_then(|m| proof(m, Role::Motion, v).ok())
        .is_some_and(|m| required.iter().all(|p| p.resource != m.resource));
    let reason = if g.camera_cut {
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
    };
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
fn mask(m: [f32; 4]) -> bool {
    [m[0], m[1]].into_iter().all(|x| x == 0. || x == 1.) && m[2] == 1. && m[3] == 0.
}
fn base(c: [f32; 4]) -> bool {
    c[..3].iter().all(|x| (0. ..=MAX_LIGHT).contains(x)) && (0. ..=1.).contains(&c[3])
}
fn direct(c: [f32; 4], d: [f32; 4]) -> bool {
    base(c) && d[3] == 0. && (0..3).all(|k| (0. ..=c[k]).contains(&d[k]))
}
fn shadow(v: [f32; 4]) -> bool {
    v[0] >= 0.
        && v[0] < 1.
        && v[1].is_finite()
        && v[1] >= 0.08
        && v[1] <= 3.
        && v[2] == 1.
        && v[3] == 0.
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
    if !uv.into_iter().all(|s| (0. ..1.).contains(&s)) {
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
    pub masks: &'a [[f32; 4]],
    pub direct: &'a [[f32; 4]],
    pub base: &'a [[f32; 4]],
}
impl Surface<'_> {
    fn valid(self, e: [u32; 2]) -> bool {
        [
            self.depth.len(),
            self.normals.len(),
            self.masks.len(),
            self.direct.len(),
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
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trace {
    pub shade: [f64; 4],
    pub hit: [f64; 4],
    pub diagnostic: [f64; 4],
}
fn miss(coarse: u32, refined: u32) -> Trace {
    Trace {
        shade: [1., 0., 0., 0.],
        hit: [0.; 4],
        diagnostic: [f64::from(coarse), f64::from(refined), 0., 0.],
    }
}
#[derive(Clone, Copy)]
struct Sample {
    pixel: [u32; 2],
    depth: f64,
    delta: f64,
    normal: [f32; 4],
    mask: [f32; 4],
    t: f64,
}
fn same_caster(a: Sample, b: Sample) -> bool {
    a.mask == b.mask
        && mask(a.mask)
        && a.mask[1] == 1.
        && normal(a.normal)
        && normal(b.normal)
        && dot(v3(a.normal), v3(b.normal)) >= 0.95
        && (a.depth - b.depth).abs() <= 0.025f64.max(a.depth.abs() * 0.01)
        && (0..2).all(|k| a.pixel[k].abs_diff(b.pixel[k]) <= 1)
}
/// Independent f64 bounded contact approximation: actual visible caster and near-depth
/// behind-surface contact only; refine sign crossings only within the same qualified surface.
pub fn trace(f: Frame, px: [u32; 2], s: Surface<'_>) -> Result<Trace, Refusal> {
    f.validate()?;
    let g = f.geometry;
    let e = g.extent;
    let p = g.projection;
    let cfg = f.settings.effective();
    if px[0] >= e[0] || px[1] >= e[1] || !s.valid(e) {
        return Err(Refusal::InvalidViews);
    }
    let i = idx(e, px);
    let n = s.normals[i];
    let m = s.masks[i];
    let d = s.direct[i];
    if !cfg.enabled()
        || !normal(n)
        || !mask(m)
        || m[0] != 1.
        || !direct(s.base[i], d)
        || !d[..3].iter().any(|&v| v >= f32::MIN_POSITIVE)
    {
        return Ok(miss(0, 0));
    }
    let Some(c) = point(p, e, px, s) else {
        return Ok(miss(0, 0));
    };
    let n = v3(n);
    let light = cfg.to_light.map(f64::from);
    if dot(n, c) >= -0.001 || dot(n, light) <= 0.01 {
        return Ok(miss(0, 0));
    }
    let origin = add(c, scale(n, 0.04));
    let radius = f64::from(cfg.distance_m);
    let thickness = f64::from(cfg.thickness_m);
    let sample = |t: f64| -> Option<Sample> {
        let q = add(origin, scale(light, t));
        let pixel = coord(e, p, q)?;
        let j = idx(e, pixel);
        let z = point(p, e, pixel, s)?[2];
        Some(Sample {
            pixel,
            depth: z,
            delta: q[2] - z,
            normal: s.normals[j],
            mask: s.masks[j],
            t,
        })
    };
    let candidate =
        |q: Sample| q.pixel != px && mask(q.mask) && q.mask[1] == 1. && normal(q.normal);
    let Some(mut prev) = sample(0.) else {
        return Ok(miss(0, 0));
    };
    let mut refined = 0;
    let steps = cfg.quality.steps();
    for step in 1..=steps {
        let t = f64::from(step) * radius / f64::from(steps);
        let Some(now) = sample(t) else {
            return Ok(miss(step, refined));
        };
        // An unknown opaque sample in front of the ray cannot be bypassed to claim
        // a later qualified caster. An explicitly non-casting surface is distinct.
        if now.pixel != px && now.delta >= 0. && (!mask(now.mask) || !normal(now.normal)) {
            return Ok(miss(step, refined));
        }
        let mut h = now;
        let zero_cross = (prev.delta < 0.) != (now.delta < 0.);
        let band_cross = prev.delta > thickness && now.delta >= 0. && now.delta <= thickness;
        if candidate(prev) && candidate(now) && same_caster(prev, now) && (zero_cross || band_cross)
        {
            let threshold = if zero_cross { 0. } else { thickness };
            let (mut a, mut b) = (prev, now);
            for _ in 0..REFINEMENT {
                refined += 1;
                let Some(mid) = sample((a.t + b.t) * 0.5) else {
                    return Ok(miss(step, refined));
                };
                if !candidate(mid) || !same_caster(prev, mid) {
                    return Ok(miss(step, refined));
                }
                if (mid.delta < threshold) == (a.delta < threshold) {
                    a = mid
                } else {
                    b = mid
                }
            }
            h = if zero_cross {
                if a.delta >= 0. { a } else { b }
            } else if a.delta <= thickness {
                a
            } else {
                b
            };
        }
        if candidate(h) && h.t >= 0.08 && h.delta >= 0. && h.delta <= thickness {
            let radial = (1. - h.t / radius).clamp(0., 1.);
            let opacity = f64::from(cfg.strength) * radial * radial;
            let visibility = 1f32 - opacity as f32;
            if visibility < 1. {
                return Ok(Trace {
                    shade: [f64::from(visibility), h.t, 1., 0.],
                    hit: [f64::from(h.pixel[0]), f64::from(h.pixel[1]), h.depth, 1.],
                    diagnostic: [f64::from(step), f64::from(refined), 1., 0.],
                });
            }
        }
        prev = now;
    }
    Ok(miss(steps, refined))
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
    (a - b).abs() <= 0.035_f32.max(a.abs() * 0.02)
}
fn same_normal(a: [f32; 4], b: [f32; 4]) -> bool {
    normal(a) && normal(b) && dot32(a, b) >= 0.92
}
#[derive(Clone, Copy)]
pub struct Layers<'a> {
    pub shade: &'a [[f32; 4]],
    pub hit: &'a [[f32; 4]],
    pub surface: Surface<'a>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    pub shade: [f64; 4],
    pub diagnostic: [f64; 4],
}
/// Independent f64 shadow visibility history; exact binary32 motion/depth admission.
/// No prior shadows on a fresh lit receiver or unknown current blocker.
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
    let valid = |l: Layers<'_>| l.surface.valid(e) && l.shade.len() == n && l.hit.len() == n;
    if px[0] >= e[0]
        || px[1] >= e[1]
        || !valid(cur)
        || old.is_some_and(|o| !valid(o))
        || motion.is_some_and(|m| m.len() != n)
    {
        return Err(Refusal::InvalidViews);
    }
    let i = idx(e, px);
    let fresh = cur.shade[i];
    let h = cur.hit[i];
    let no = |shade: [f32; 4], reason| {
        Ok(Resolved {
            shade: shade.map(f64::from),
            diagnostic: [0., -1., -1., reason],
        })
    };
    let neutral = [1., 0., 0., 0.];
    let Some(blocker) = hit(h, e).filter(|&b| b != px && shadow(fresh)) else {
        return no(neutral, 0.);
    };
    let j = idx(e, blocker);
    let Some(z) = point32(p, e, blocker, cur.surface).map(|p| p[2]) else {
        return no(neutral, 0.);
    };
    if !mask(cur.surface.masks[i])
        || cur.surface.masks[i][0] != 1.
        || !normal(cur.surface.normals[i])
        || !mask(cur.surface.masks[j])
        || cur.surface.masks[j][1] != 1.
        || !normal(cur.surface.normals[j])
        || !same_depth(h[2], z)
        || point32(p, e, px, cur.surface).is_none_or(|q| {
            let n = cur.surface.normals[i];
            ((n[0] * q[0] + n[1] * q[1]) + n[2] * q[2]) >= -0.001_f32
        })
    {
        return no(neutral, 0.);
    }
    let Some(prior) = w.prior else {
        return no(fresh, 0.);
    };
    let old = old.ok_or(Refusal::InvalidHistory)?;
    let mv = motion.ok_or(Refusal::InvalidHistory)?;
    let reproj = |cp: [u32; 2]| -> Option<[u32; 2]> {
        let j = idx(e, cp);
        let m = mv[j];
        if m[2] != 1.
            || m[3] != 4.
            || !m.into_iter().all(f32::is_finite)
            || m[0].abs() > 1.
            || m[1].abs() > 1.
        {
            return None;
        }
        let current = point32(p, e, cp, cur.surface)?;
        let relative =
            std::array::from_fn(|k| (current[k] + c.origin[k]) - prior.geometry.origin[k]);
        let uv = uv32(p, relative)?;
        let m = std::array::from_fn(|k| ((cp[k] as f32 + 0.5) / e[k] as f32) + m[k]);
        if (0..2).any(|k| (uv[k] - m[k]).abs() * e[k] as f32 > 0.125_f32) {
            return None;
        }
        let op = texel32(e, m)?;
        if texel32(e, uv) != Some(op) {
            return None;
        }
        let oj = idx(e, op);
        if !same_depth(relative[2], point32(p, e, op, old.surface)?[2])
            || !same_normal(cur.surface.normals[j], old.surface.normals[oj])
            || !mask(cur.surface.masks[j])
            || !mask(old.surface.masks[oj])
            || cur.surface.masks[j] != old.surface.masks[oj]
        {
            return None;
        }
        Some(op)
    };
    let Some(op) = reproj(px) else {
        return no(fresh, 1.);
    };
    let Some(ob) = reproj(blocker) else {
        return no(fresh, 2.);
    };
    let oi = idx(e, op);
    let a = old.shade[oi];
    let oh = old.hit[oi];
    if ob == op
        || hit(oh, e) != Some(ob)
        || !shadow(a)
        || (a[0] - fresh[0]).abs() > 0.25
        || (a[1] - fresh[1]).abs() > 0.25
        || !same_depth(
            oh[2],
            point32(p, e, ob, old.surface).ok_or(Refusal::InvalidHistory)?[2],
        )
    {
        return no(fresh, 3.);
    }
    let center = point32(p, e, px, cur.surface).ok_or(Refusal::InvalidHistory)?;
    let mut lo = f64::from(fresh[0]);
    let mut hi = lo;
    for y in px[1].saturating_sub(1)..=(px[1] + 1).min(e[1] - 1) {
        for x in px[0].saturating_sub(1)..=(px[0] + 1).min(e[0] - 1) {
            let q = [x, y];
            let j = idx(e, q);
            let qs = cur.shade[j];
            let qh = cur.hit[j];
            let Some(qb) = hit(qh, e).filter(|&b| b != q) else {
                continue;
            };
            let Some(qp) = point32(p, e, q, cur.surface) else {
                continue;
            };
            let Some(bz) = point32(p, e, qb, cur.surface).map(|p| p[2]) else {
                continue;
            };
            let qi = idx(e, qb);
            let bi = idx(e, blocker);
            let qn = cur.surface.normals[j];
            if !shadow(qs)
                || ((qn[0] * qp[0] + qn[1] * qp[1]) + qn[2] * qp[2]) >= -0.001_f32
                || !same_depth(center[2], qp[2])
                || !same_normal(cur.surface.normals[i], cur.surface.normals[j])
                || !mask(cur.surface.masks[j])
                || cur.surface.masks[i] != cur.surface.masks[j]
                || !same_depth(qh[2], bz)
                || !same_depth(h[2], qh[2])
                || !same_normal(cur.surface.normals[bi], cur.surface.normals[qi])
                || !mask(cur.surface.masks[qi])
                || cur.surface.masks[bi] != cur.surface.masks[qi]
            {
                continue;
            }
            lo = lo.min(f64::from(qs[0]));
            hi = hi.max(f64::from(qs[0]));
        }
    }
    let mut result = fresh.map(f64::from);
    result[0] += (f64::from(a[0]).clamp(lo, hi) - result[0]) * f64::from(HISTORY_WEIGHT);
    Ok(Resolved {
        shade: result,
        diagnostic: [
            f64::from(HISTORY_WEIGHT),
            f64::from(op[0]),
            f64::from(op[1]),
            4.,
        ],
    })
}
/// Only the exact known direct-light portion is attenuated. Preserve other light,
/// signed-zero/subnormal inactive base channels and exact alpha. No guessed lighting.
pub fn composite(original: [f32; 4], d: [f32; 4], m: [f32; 4], s: [f32; 4]) -> [f64; 4] {
    if !base(original) {
        return [0.; 4];
    }
    let mut c = original.map(f64::from);
    if !direct(original, d) || !mask(m) || m[0] != 1. || !shadow(s) {
        return c;
    }
    let a = 1. - f64::from(s[0]);
    for k in 0..3 {
        if d[k] * (1. - s[0]) >= f32::MIN_POSITIVE {
            c[k] = (c[k] - f64::from(d[k]) * a).max(0.);
        }
    }
    c
}
