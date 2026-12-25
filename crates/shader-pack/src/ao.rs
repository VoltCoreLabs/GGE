//! Owned metric screen-space ambient occlusion reference (G02 lab, not a game adapter).
//! Forward D3D perspective +Z, world axes fixed; no inferred projection, depth or material data.
use std::num::NonZeroU64;

pub const MARCH_BYTES: usize = 48;
pub const RESOLVE_BYTES: usize = 64;
pub const MAX_PIXELS: u32 = 262_144;
pub const MIN_VISIBILITY: f32 = 0.35;
pub const HISTORY_WEIGHT: f32 = 0.75;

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
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Space {
    OwnedForwardPerspectiveFixedAxes,
    UnknownOrUnsupported,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projection {
    pub near: f32,
    pub far: f32,
    pub tan_half_fov: [f32; 2],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub radius_m: f32,
    pub angular_bias: f32,
    pub strength: f32,
    pub quality: Quality,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stamp {
    pub generation: NonZeroU64,
    pub frame: NonZeroU64,
    pub submission: NonZeroU64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub stamp: Stamp,
    pub extent: [u32; 2],
    pub space: Space,
    pub origin: [f32; 3],
    pub clock_ns: u64,
    pub camera_cut: bool,
    pub projection: Projection,
    pub settings: Settings,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    InvalidSettings,
    UnsupportedProjection,
    InvalidViews,
    AliasedViews,
    MissingInputs,
    StaleEvidence,
    InvalidHistory,
    InvalidPixel,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    DepthR32Float,
    Float4,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct View {
    pub resource: NonZeroU64,
    pub format: Format,
    pub extent: [u32; 2],
    pub samples: u32,
    pub mip: u32,
    pub slice: u32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    OriginalLinear,
    OwnedDiffuseAmbient,
    NativeDepthLess,
    WorldNormalValid,
    PreviousUvMotionStatus,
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
    pub ambient: Proven,
    pub depth: Proven,
    pub normal: Proven,
    pub motion: Option<Proven>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum History {
    NoPrevious,
    NoMotion,
    Cut,
    Generation,
    Sequence,
    Clock,
    Camera,
    Settings,
    Reproject,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    current: Frame,
    previous: Option<Frame>,
    history: History,
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "finite frame plan stays on stack; no per-frame heap allocation"
)]
pub enum Action {
    Original,
    Active(Work),
}

fn bounded<const N: usize>(v: [f32; N], a: f32, b: f32) -> bool {
    v.into_iter().all(|x| (a..=b).contains(&x))
}
fn extent_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|v| (1..=4096).contains(&v))
        && e[0].checked_mul(e[1]).is_some_and(|p| p <= MAX_PIXELS)
}
impl Projection {
    pub fn validate(self) -> Result<(), Refusal> {
        if !(0.05..=10.).contains(&self.near)
            || !(self.near + 0.01..=1024.).contains(&self.far)
            || self.far <= self.near + 0.01
            || self.far / self.near > 4096.
            || !bounded(self.tan_half_fov, 0.05, 2.)
        {
            return Err(Refusal::UnsupportedProjection);
        }
        Ok(())
    }
    fn row(self) -> [f32; 4] {
        [
            self.near,
            self.far,
            self.tan_half_fov[0],
            self.tan_half_fov[1],
        ]
    }
}
impl Frame {
    pub fn validate(self) -> Result<(), Refusal> {
        if self.space != Space::OwnedForwardPerspectiveFixedAxes {
            return Err(Refusal::UnsupportedProjection);
        }
        self.projection.validate()?;
        if !extent_valid(self.extent) {
            return Err(Refusal::InvalidViews);
        }
        if !bounded(self.origin, -1024., 1024.)
            || !(0.05..=5.).contains(&self.settings.radius_m)
            || !(0. ..=0.25).contains(&self.settings.angular_bias)
            || !(0. ..=1.).contains(&self.settings.strength)
        {
            return Err(Refusal::InvalidSettings);
        }
        Ok(())
    }
    pub fn march_constants(self) -> Result<[u8; MARCH_BYTES], Refusal> {
        self.validate()?;
        let mut data = [0; MARCH_BYTES];
        let rows = [
            self.projection.row(),
            [
                self.settings.radius_m,
                self.settings.angular_bias,
                self.settings.strength,
                0.,
            ],
        ];
        let words = data.as_chunks_mut::<4>().0;
        for (dst, v) in words[..8].iter_mut().zip(rows.as_flattened()) {
            *dst = v.to_le_bytes();
        }
        let [dirs, rings] = self.settings.quality.kernel();
        for (dst, v) in words[8..]
            .iter_mut()
            .zip([self.extent[0], self.extent[1], dirs, rings])
        {
            *dst = v.to_le_bytes();
        }
        Ok(data)
    }
}
fn view_ok(v: View, format: Format, e: [u32; 2]) -> bool {
    v.format == format && v.extent == e && v.samples == 1 && v.mip == 0 && v.slice == 0
}
fn qualify(f: Frame, p: Proven, role: Role, format: Format) -> Result<View, Refusal> {
    if p.stamp != f.stamp || p.role != role {
        return Err(Refusal::StaleEvidence);
    }
    if !view_ok(p.view, format, f.extent) {
        return Err(Refusal::InvalidViews);
    }
    Ok(p.view)
}
fn distinct(views: &[View]) -> bool {
    views
        .iter()
        .enumerate()
        .all(|(i, a)| views[..i].iter().all(|b| a.resource != b.resource))
}
fn input_views(f: Frame, i: Inputs) -> Result<bool, Refusal> {
    let required = [
        qualify(f, i.original, Role::OriginalLinear, Format::Float4)?,
        qualify(f, i.ambient, Role::OwnedDiffuseAmbient, Format::Float4)?,
        qualify(f, i.depth, Role::NativeDepthLess, Format::DepthR32Float)?,
        qualify(f, i.normal, Role::WorldNormalValid, Format::Float4)?,
    ];
    if !distinct(&required) {
        return Err(Refusal::AliasedViews);
    }
    Ok(i.motion
        .and_then(|m| qualify(f, m, Role::PreviousUvMotionStatus, Format::Float4).ok())
        .is_some_and(|v| required.iter().all(|a| a.resource != v.resource)))
}
fn length(v: [f64; 3]) -> f64 {
    dot(v, v).sqrt()
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn history_reason(c: Frame, p: Option<Frame>, motion: bool) -> History {
    if c.camera_cut {
        return History::Cut;
    }
    let Some(p) = p else {
        return History::NoPrevious;
    };
    if p.validate().is_err() || p.stamp.generation != c.stamp.generation || p.extent != c.extent {
        return History::Generation;
    }
    if p.stamp.submission.get().checked_add(1) != Some(c.stamp.submission.get())
        || p.stamp.frame > c.stamp.frame
    {
        return History::Sequence;
    }
    if c.clock_ns
        .checked_sub(p.clock_ns)
        .is_none_or(|v| v > 250_000_000)
        || c.stamp.frame == p.stamp.frame && c.clock_ns != p.clock_ns
    {
        return History::Clock;
    }
    if c.projection != p.projection
        || length(sub(c.origin.map(f64::from), p.origin.map(f64::from))) > 1.5
    {
        return History::Camera;
    }
    if c.settings != p.settings {
        return History::Settings;
    }
    if !motion {
        return History::NoMotion;
    }
    History::Reproject
}
/// Off or exactly zero strength returns original without optional views/work. Enabled requests
/// require actual native stage evidence; unqualified optional motion is ignored (fresh fallback).
/// Previous represents only the last successful submitted active frame in this private session.
pub fn select(
    enabled: bool,
    current: Frame,
    inputs: Option<Inputs>,
    previous: Option<Frame>,
) -> Result<Action, Refusal> {
    if !enabled {
        return Ok(Action::Original);
    }
    current.validate()?;
    if current.settings.strength == 0. {
        return Ok(Action::Original);
    }
    let motion = input_views(current, inputs.ok_or(Refusal::MissingInputs)?)?;
    let history = history_reason(current, previous, motion);
    Ok(Action::Active(Work {
        current,
        previous: if history == History::Reproject {
            previous
        } else {
            None
        },
        history,
    }))
}
impl Work {
    pub const fn current(self) -> Frame {
        self.current
    }
    pub const fn previous(self) -> Option<Frame> {
        self.previous
    }
    pub const fn history(self) -> History {
        self.history
    }
    pub fn resolve_constants(self) -> [u8; RESOLVE_BYTES] {
        let p = self.previous.unwrap_or(self.current);
        let weight = if self.previous.is_some() {
            HISTORY_WEIGHT
        } else {
            0.
        };
        let row = |v: [f32; 3], w: f32| [v[0], v[1], v[2], w];
        let rows = [
            p.projection.row(),
            row(self.current.origin, weight),
            row(p.origin, 0.),
        ];
        let mut bytes = [0; RESOLVE_BYTES];
        let words = bytes.as_chunks_mut::<4>().0;
        for (dst, v) in words[..12].iter_mut().zip(rows.as_flattened()) {
            *dst = v.to_le_bytes();
        }
        for (dst, v) in words[12..].iter_mut().zip([
            self.current.extent[0],
            self.current.extent[1],
            u32::from(self.previous.is_some()),
            0,
        ]) {
            *dst = v.to_le_bytes();
        }
        bytes
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pass {
    March,
    FreshResolve,
    HistoryResolve,
    AmbientComposite,
}
/// Ordered binding roles from actual native GetResource/descriptor identities; exact counts,
/// formats and pairwise nonaliasing. No generic arbitrary view producer is trusted by this gate.
pub fn validate_views(extent: [u32; 2], pass: Pass, views: &[View]) -> Result<(), Refusal> {
    use Format::{DepthR32Float as D, Float4 as F};
    let types: &[Format] = match pass {
        Pass::March => &[D, F, F, F],
        Pass::FreshResolve => &[F, F, F, F, F],
        Pass::HistoryResolve => &[F, F, F, F, F, D, F, F, F],
        Pass::AmbientComposite => &[F, F, F, F],
    };
    if !extent_valid(extent)
        || views.len() != types.len()
        || views
            .iter()
            .zip(types)
            .any(|(&v, &f)| !view_ok(v, f, extent))
    {
        return Err(Refusal::InvalidViews);
    }
    if !distinct(views) {
        return Err(Refusal::AliasedViews);
    }
    Ok(())
}

fn valid_depth(d: f32) -> bool {
    (0. ..1.).contains(&d)
}
fn valid_normal(n: [f32; 4]) -> bool {
    let [x, y, z, a] = n;
    let err = ((x * x + y * y) + z * z) - 1.;
    a == 1. && bounded([x, y, z], -1., 1.) && err.abs() <= 1e-4
}
fn metric_z32(depth: f32, p: Projection) -> f32 {
    let ratio = p.near / p.far;
    let denom = 1. - depth * (1. - ratio);
    p.near / denom
}
fn dot32(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}
fn xyz32(v: [f32; 4]) -> [f32; 3] {
    [v[0], v[1], v[2]]
}
fn point32(p: Projection, e: [u32; 2], px: [u32; 2], depth: f32) -> [f32; 3] {
    let z = metric_z32(depth, p);
    let ndc = [
        ((px[0] as f32 + 0.5) / e[0] as f32) * 2. - 1.,
        ((px[1] as f32 + 0.5) / e[1] as f32) * -2. + 1.,
    ];
    [
        ndc[0] * p.tan_half_fov[0] * z,
        ndc[1] * p.tan_half_fov[1] * z,
        z,
    ]
}
/// Independent f64 reconstruction of view space with perspective rays. Clear depth=1 is not
/// a far surface. A projection must be known, not guessed from a scalar depth range.
pub fn reconstruct(
    projection: Projection,
    extent: [u32; 2],
    pixel: [u32; 2],
    depth: f32,
) -> Result<Option<[f64; 3]>, Refusal> {
    projection.validate()?;
    if !extent_valid(extent) || pixel[0] >= extent[0] || pixel[1] >= extent[1] {
        return Err(Refusal::InvalidViews);
    }
    if !valid_depth(depth) {
        return Ok(None);
    }
    let z = f64::from(projection.near)
        / (1. - f64::from(depth) * (1. - f64::from(projection.near) / f64::from(projection.far)));
    let x = (2. * (f64::from(pixel[0]) + 0.5) / f64::from(extent[0]) - 1.)
        * f64::from(projection.tan_half_fov[0])
        * z;
    let y = (1. - 2. * (f64::from(pixel[1]) + 0.5) / f64::from(extent[1]))
        * f64::from(projection.tan_half_fov[1])
        * z;
    Ok(Some([x, y, z]))
}
fn pixel_index(e: [u32; 2], p: [u32; 2]) -> usize {
    (p[1] * e[0] + p[0]) as usize
}
#[derive(Clone, Copy, Debug)]
pub struct Surface<'a> {
    pub depth: &'a [f32],
    pub normals: &'a [[f32; 4]],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub visibility: f64,
    pub support: u32,
    pub point: [f64; 4],
    pub valid: bool,
}
impl Sample {
    fn neutral() -> Self {
        Self {
            visibility: 1.,
            support: 0,
            point: [0.; 4],
            valid: false,
        }
    }
    pub fn ao(self) -> [f64; 4] {
        [
            self.visibility,
            f64::from(self.support),
            if self.valid { 1. } else { 0. },
            0.,
        ]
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
fn len_ok(e: [u32; 2], surface: Surface<'_>) -> bool {
    let n = (e[0] * e[1]) as usize;
    surface.depth.len() == n && surface.normals.len() == n
}
fn xyz(n: [f32; 4]) -> [f64; 3] {
    [f64::from(n[0]), f64::from(n[1]), f64::from(n[2])]
}
/// Independent f64 AO oracle: the declared binary32 discrete footprint selects identical texels,
/// and radius/depth/normal admission use ordered binary32; independent reconstruction and radiometric
/// distance, angular occlusion and quadrature are evaluated in f64.
pub fn reference(frame: Frame, pixel: [u32; 2], surface: Surface<'_>) -> Result<Sample, Refusal> {
    frame.validate()?;
    let e = frame.extent;
    if pixel[0] >= e[0] || pixel[1] >= e[1] || !len_ok(e, surface) {
        return Err(Refusal::InvalidViews);
    }
    let i = pixel_index(e, pixel);
    let n = surface.normals[i];
    let Some(center) = reconstruct(frame.projection, e, pixel, surface.depth[i])? else {
        return Ok(Sample::neutral());
    };
    let center32 = point32(frame.projection, e, pixel, surface.depth[i]);
    if !valid_normal(n) || dot32(xyz32(n), center32) >= -0.001_f32 {
        return Ok(Sample::neutral());
    }
    let z = metric_z32(surface.depth[i], frame.projection);
    let rad = frame.settings.radius_m;
    let footprint = std::array::from_fn::<_, 2, _>(|k| {
        (rad * e[k] as f32) / (2. * frame.projection.tan_half_fov[k] * z)
    });
    let [directions, rings] = frame.settings.quality.kernel();
    let mut sum = 0.;
    let mut support = 0;
    for &dir in &DIR[..directions as usize] {
        for ring in 1..=rings {
            let fraction = ring as f32 / (rings + 1) as f32;
            let offset = std::array::from_fn::<_, 2, _>(|i| {
                ((footprint[i] * dir[i]) * fraction).round_ties_even() as i32
            });
            if offset == [0, 0] {
                continue;
            }
            let q = std::array::from_fn::<_, 2, _>(|i| pixel[i] as i32 + offset[i]);
            if q.iter().zip(e).any(|(&a, b)| a < 0 || a >= b as i32) {
                continue;
            }
            let q = q.map(|v| v as u32);
            let j = pixel_index(e, q);
            if !valid_normal(surface.normals[j]) {
                continue;
            }
            let Some(p) = reconstruct(frame.projection, e, q, surface.depth[j])? else {
                continue;
            };
            let delta = sub(p, center);
            let len = length(delta);
            let radius = f64::from(rad);
            let q32 = point32(frame.projection, e, q, surface.depth[j]);
            let delta32 = std::array::from_fn(|k| q32[k] - center32[k]);
            let len2 = dot32(delta32, delta32);
            if !len2.is_finite()
                || len2 <= 1e-8_f32
                || len2 >= rad * rad
                || delta32[2].abs() > rad * 0.75_f32
            {
                continue;
            }
            let cosine = dot(xyz(n), delta) / len;
            let b = f64::from(frame.settings.angular_bias);
            let angular = ((cosine - b) / (1. - b)).clamp(0., 1.);
            let radial = (1. - len / radius).clamp(0., 1.);
            sum += angular * radial * radial;
            support += 1;
        }
    }
    let vis = (1.
        - 0.65
            * (3. * f64::from(frame.settings.strength) * sum / f64::from(directions * rings))
                .clamp(0., 1.))
    .clamp(f64::from(MIN_VISIBILITY), 1.);
    Ok(Sample {
        visibility: vis,
        support,
        point: [center[0], center[1], center[2], 1.],
        valid: true,
    })
}
fn valid_ao(a: [f32; 4]) -> bool {
    a.into_iter().all(f32::is_finite)
        && (MIN_VISIBILITY..=1.).contains(&a[0])
        && (0. ..=32.).contains(&a[1])
        && a[1] == a[1].floor()
        && a[2] == 1.
        && a[3] == 0.
}
fn valid_point(p: [f32; 4]) -> bool {
    p.into_iter().all(f32::is_finite) && p[3] == 1. && p[2] > 0.
}
#[derive(Clone, Copy, Debug)]
pub struct Current<'a> {
    pub ao: &'a [[f32; 4]],
    pub points: &'a [[f32; 4]],
    pub normals: &'a [[f32; 4]],
    pub motion: Option<&'a [[f32; 4]]>,
}
#[derive(Clone, Copy, Debug)]
pub struct Previous<'a> {
    pub ao: &'a [[f32; 4]],
    pub surface: Surface<'a>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    pub ao: [f64; 4],
    pub previous_pixel: Option<[u32; 2]>,
    pub reason: u8,
}
/// Independent f64 resolve oracle. May use actual fresh GPU layer bits to isolate history math;
/// reconstruction/AO itself is separately checked by reference(). No CPU feedback to production.
pub fn resolve_reference(
    work: Work,
    pixel: [u32; 2],
    current: Current<'_>,
    previous: Option<Previous<'_>>,
) -> Result<Resolved, Refusal> {
    let c = work.current;
    let e = c.extent;
    let n = (e[0] * e[1]) as usize;
    if pixel[0] >= e[0]
        || pixel[1] >= e[1]
        || [
            current.ao.len(),
            current.points.len(),
            current.normals.len(),
        ]
        .into_iter()
        .any(|v| v != n)
        || current.motion.is_some_and(|m| m.len() != n)
        || previous.is_some_and(|p| p.ao.len() != n || !len_ok(e, p.surface))
    {
        return Err(Refusal::InvalidViews);
    }
    let i = pixel_index(e, pixel);
    let point = current.points[i];
    let normal = current.normals[i];
    let fresh = if valid_ao(current.ao[i]) && valid_point(point) && valid_normal(normal) {
        current.ao[i]
    } else {
        [1., 0., 0., 0.]
    };
    let fresh64 = fresh.map(f64::from);
    let no = |reason| {
        Ok(Resolved {
            ao: fresh64,
            previous_pixel: None,
            reason,
        })
    };
    let Some(p) = work.previous else {
        return no(0);
    };
    let old = previous.ok_or(Refusal::InvalidHistory)?;
    let motion = current.motion.ok_or(Refusal::InvalidHistory)?[i];
    if !valid_ao(fresh)
        || !motion.into_iter().all(f32::is_finite)
        || motion[2] != 1.
        || motion[3] != 4.
        || motion[0].abs() > 1.
        || motion[1].abs() > 1.
    {
        return no(1);
    }
    // Discrete nearest-pixel and rejection comparisons use the same explicit ordered
    // binary32 operations as SM5; f64 reference color integration and reconstruction remain
    // independent. Actual geometry motion/projection is independently tested from world planes.
    let relative = std::array::from_fn::<_, 3, _>(|k| (point[k] + c.origin[k]) - p.origin[k]);
    if !relative.into_iter().all(f32::is_finite)
        || relative[2] < p.projection.near
        || relative[2] >= p.projection.far
    {
        return no(2);
    }
    let uv =
        std::array::from_fn::<_, 2, _>(|k| ((pixel[k] as f32 + 0.5) / e[k] as f32) + motion[k]);
    let projected = [
        (relative[0] / (relative[2] * p.projection.tan_half_fov[0])) * 0.5 + 0.5,
        (relative[1] / (relative[2] * p.projection.tan_half_fov[1])) * -0.5 + 0.5,
    ];
    if uv
        .into_iter()
        .chain(projected)
        .any(|v| !(0. ..1.).contains(&v))
        || uv
            .into_iter()
            .zip(projected)
            .zip(e)
            .any(|((a, b), size)| (a - b).abs() * size as f32 > 0.125_f32)
    {
        return no(2);
    }
    let coord = |uv: [f32; 2]| std::array::from_fn(|k| (uv[k] * e[k] as f32).floor() as u32);
    let prior = coord(uv);
    if prior[0] >= e[0] || prior[1] >= e[1] || prior != coord(projected) {
        return no(2);
    }
    let j = pixel_index(e, prior);
    let previous_normal = old.surface.normals[j];
    let oldao = old.ao[j];
    let previous_depth = old.surface.depth[j];
    if !valid_depth(previous_depth)
        || !valid_normal(previous_normal)
        || !valid_ao(oldao)
        || dot32(xyz32(normal), xyz32(previous_normal)) < 0.92_f32
        || (metric_z32(previous_depth, p.projection) - relative[2]).abs()
            > 0.025_f32.max(0.02_f32 * relative[2])
        || (oldao[0] - fresh[0]).abs() > 0.25_f32
    {
        return no(3);
    }
    let mut lo = fresh64[0];
    let mut hi = lo;
    for y in pixel[1].saturating_sub(1)..=(pixel[1] + 1).min(e[1] - 1) {
        for x in pixel[0].saturating_sub(1)..=(pixel[0] + 1).min(e[0] - 1) {
            let j = pixel_index(e, [x, y]);
            let q = current.points[j];
            let qn = current.normals[j];
            let a = current.ao[j];
            if !valid_point(q)
                || !valid_normal(qn)
                || !valid_ao(a)
                || dot32(xyz32(normal), xyz32(qn)) < 0.92_f32
                || (q[2] - point[2]).abs() > 0.025_f32.max(0.02_f32 * point[2])
            {
                continue;
            }
            lo = lo.min(f64::from(a[0]));
            hi = hi.max(f64::from(a[0]));
        }
    }
    let mut ao = fresh64;
    ao[0] += (f64::from(oldao[0]).clamp(lo, hi) - ao[0]) * f64::from(HISTORY_WEIGHT);
    Ok(Resolved {
        ao,
        previous_pixel: Some(prior),
        reason: 4,
    })
}
/// Explicit known diffuse ambient contribution only. Direct/emissive/other light and alpha
/// remain; invalid decomposition/visibility safely leaves the actual original color unchanged.
pub fn composite_reference(
    original: [f32; 4],
    ambient: [f32; 4],
    ao: [f32; 4],
) -> Result<[f64; 4], Refusal> {
    if !bounded([original[0], original[1], original[2]], 0., 10000.)
        || !(0. ..=1.).contains(&original[3])
    {
        return Err(Refusal::InvalidPixel);
    }
    if ambient[3] != 0.
        || ambient[..3]
            .iter()
            .zip(original)
            .any(|(&a, o)| !(0. ..=o).contains(&a))
        || !valid_ao(ao)
        || ao[0] == 1.
    {
        return Ok(original.map(f64::from));
    }
    Ok(std::array::from_fn(|k| {
        if k == 3 {
            f64::from(original[3])
        } else {
            (f64::from(original[k]) - f64::from(ambient[k]) * (1. - f64::from(ao[0]))).max(0.)
        }
    }))
}
