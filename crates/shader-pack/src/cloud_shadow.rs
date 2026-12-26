//! Owned P06.3 reference: ground-to-sun transmittance through the exact
//! P06.1 weather-shaped world density. No production light-stage inference.
use crate::{
    ao::{Format, Projection, Stamp, View},
    cloud::{self, MAX_DISTANCE, Ray, temporal, weather},
};
pub const CLOUD_BYTES: usize = weather::CONSTANT_BYTES;
pub const RECEIVER_BYTES: usize = 32;
pub const MAX_COLOR: f32 = 64.;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub geometry: crate::ao::Frame,
    pub volume: temporal::Frame,
    pub strength: f32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Stale,
    InvalidSettings,
    StaleEvidence,
    MissingInputs,
    InvalidViews,
    Aliased,
    Uncommitted,
}
impl Frame {
    fn qualify(self, volume: temporal::CoveredFrame) -> Result<temporal::CoveredAction, Error> {
        let g = self.geometry;
        let v = self.volume;
        if volume.frame != v {
            return Err(Error::StaleEvidence);
        }
        let c = v.camera;
        if g.validate().is_err() || !(0. ..=1.).contains(&self.strength) {
            return Err(Error::InvalidSettings);
        }
        let clock = (g.clock_ns as f64 / 1e9) as f32;
        if v.generation != g.stamp.generation.get()
            || v.sequence != g.stamp.submission.get()
            || v.extent != g.extent
            || c.origin != g.origin
            || c.tan_half_fov != g.projection.tan_half_fov
            || c.right != [1., 0., 0.]
            || c.up != [0., 1., 0.]
            || c.forward != [0., 0., 1.]
            || v.cut != g.camera_cut
            || v.params.cloud.time_seconds.to_bits() != clock.to_bits()
        {
            return Err(Error::StaleEvidence);
        }
        temporal::select_covered(true, volume, None).map_err(|_| Error::InvalidSettings)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Original,
    Direct,
    Depth,
    Normal,
    Mask,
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
    pub direct: Proven,
    pub depth: Proven,
    pub normal: Proven,
    pub mask: Proven,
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
    let types = [F, F, D, F, F, F, F, F];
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
        check(i.direct, Role::Direct, F)?,
        check(i.depth, Role::Depth, D)?,
        check(i.normal, Role::Normal, F)?,
        check(i.mask, Role::Mask, F)?,
    ];
    if !unique(&views) {
        return Err(Error::Aliased);
    }
    Ok(())
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    frame: Frame,
    coverage: weather::CoverageScale,
}
impl Work {
    pub const fn frame(self) -> Frame {
        self.frame
    }
    /// The exact same known volume and effective request can drive the view.
    pub const fn covered_volume(self) -> temporal::CoveredFrame {
        temporal::CoveredFrame {
            frame: self.frame.volume,
            coverage: self.coverage,
        }
    }
    /// Exact existing CloudWeatherReference b0, unchanged. Separate receiver
    /// projection/strength at b1 (32B).
    pub fn constants(self) -> Result<([u8; CLOUD_BYTES], [u8; RECEIVER_BYTES]), Error> {
        let f = self.frame;
        let g = f.geometry;
        let p = g.projection;
        let cloud = f
            .volume
            .params
            .constants_with_coverage(g.extent, self.coverage)
            .map_err(|_| Error::InvalidSettings)?;
        let words = [
            p.near.to_bits(),
            p.far.to_bits(),
            p.tan_half_fov[0].to_bits(),
            p.tan_half_fov[1].to_bits(),
            f.strength.to_bits(),
            0,
            0,
            0,
        ];
        let mut b = [0; RECEIVER_BYTES];
        for (dst, w) in b.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *dst = w.to_le_bytes();
        }
        Ok((cloud, b))
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "exact owned weather/geometry frame value stays on stack"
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
        self.plan_covered(enabled, f, temporal::CoveredFrame::full(f.volume), inputs)
    }
    /// Reuse the *same* covered owner volume as the view march. No inferred
    /// light/receiver authority, and mismatched volume frame never retagged.
    pub fn plan_covered(
        &mut self,
        enabled: bool,
        f: Frame,
        volume: temporal::CoveredFrame,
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
        // An explicitly empty request needs no optional geometry/input
        // validation or dispatch; retire pending/committed authority above.
        if volume.coverage.is_empty() {
            return Ok(Action::Original);
        }
        let cloud = f.qualify(volume)?;
        if cloud == temporal::CoveredAction::Original
            || f.strength < f32::MIN_POSITIVE
            || f.volume.params.cloud.sun_direction[1] < f32::MIN_POSITIVE
        {
            return Ok(Action::Original);
        }
        qualify(f, inputs.ok_or(Error::MissingInputs)?)?;
        let w = Work {
            frame: f,
            coverage: volume.coverage,
        };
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
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pixel {
    pub base: [f32; 4],
    pub direct: [f32; 4],
    pub depth: f32,
    pub normal: [f32; 4],
    pub mask: [f32; 4],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub color: [f64; 4],
    pub optical: [f64; 4],
    pub diagnostic: [f64; 4],
}
fn rgb(v: [f32; 4]) -> bool {
    v[..3].iter().all(|x| (0. ..=MAX_COLOR).contains(x))
}
fn valid_direct(d: [f32; 4], base: [f32; 4]) -> bool {
    rgb(d)
        && d[3] == 0.
        && d[..3].iter().zip(base).all(|(&x, b)| {
            (x == 0. || x >= f32::MIN_POSITIVE)
                && (x.to_bits() & 0x7fff_ffff) <= (b.to_bits() & 0x7fff_ffff)
        })
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}
fn vec3(v: [f32; 4]) -> [f32; 3] {
    [v[0], v[1], v[2]]
}
fn normal(n: [f32; 4]) -> bool {
    let v = vec3(n);
    n[3] == 1. && v.into_iter().all(|x| (-1. ..=1.).contains(&x)) && (dot(v, v) - 1.).abs() <= 1e-4
}
fn metric_z(d: f32, p: Projection) -> f32 {
    p.near / (1. - d * (1. - p.near / p.far))
}
pub fn world_position(g: crate::ao::Frame, px: [u32; 2], d: f32) -> Result<[f32; 3], Error> {
    g.validate().map_err(|_| Error::InvalidSettings)?;
    if px[0] >= g.extent[0] || px[1] >= g.extent[1] || !(0. ..1.).contains(&d) {
        return Err(Error::InvalidViews);
    }
    let p = g.projection;
    let e = g.extent;
    let z = metric_z(d, p);
    let point = [
        (((px[0] as f32 + 0.5) / e[0] as f32) * 2. - 1.) * p.tan_half_fov[0] * z,
        (((px[1] as f32 + 0.5) / e[1] as f32) * -2. + 1.) * p.tan_half_fov[1] * z,
        z,
    ];
    Ok(std::array::from_fn(|k| g.origin[k] + point[k]))
}
fn segment(settings: cloud::Settings, origin: [f32; 3], ray: [f32; 3]) -> Option<(f64, f64)> {
    let mut lo = 0f64;
    let mut hi = f64::from(MAX_DISTANCE);
    for k in 0..3 {
        let d = f64::from(ray[k]);
        let o = f64::from(origin[k]);
        let a = f64::from(settings.box_min[k]);
        let b = f64::from(settings.box_max[k]);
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
/// Exact P06.1 independent f64 weather field, evaluated along the explicitly
/// supplied ground-to-sun ray; no invented offscreen geometry. Only known
/// direct sunlight is attenuated; original residual and alpha stay intact.
pub fn evaluate(w: Work, px: [u32; 2], p: Pixel) -> Result<Sample, Error> {
    let f = w.frame;
    let g = f.geometry;
    if px[0] >= g.extent[0] || px[1] >= g.extent[1] {
        return Err(Error::InvalidViews);
    }
    let original = p.base.map(f64::from);
    let unchanged = |color| Sample {
        color,
        optical: [0., 0., 1., 0.],
        diagnostic: [0.; 4],
    };
    if !rgb(p.base) || !(0. ..=1.).contains(&p.base[3]) {
        return Ok(unchanged([0.; 4]));
    }
    let mut out = unchanged(original);
    let sun = f.volume.params.cloud.sun_direction;
    if p.mask != [1., 0., 1., 0.]
        || !normal(p.normal)
        || !(0. ..1.).contains(&p.depth)
        || !valid_direct(p.direct, p.base)
        || p.direct[..3].iter().all(|&x| x == 0.)
        || dot(vec3(p.normal), sun) <= 0.
    {
        return Ok(out);
    }
    let origin = world_position(g, px, p.depth)?;
    let mut params = f.volume.params;
    if origin[1] >= params.cloud.box_min[1] {
        return Ok(out);
    }
    out.diagnostic[0] = 1.;
    let Some((entry, exit)) = segment(params.cloud, origin, sun) else {
        return Ok(out);
    };
    params.cloud.origin = origin;
    let reference = weather::reference_with_coverage(
        params,
        w.coverage,
        Ray {
            direction: sun,
            opaque_distance: MAX_DISTANCE,
        },
        [0.; 4],
    )
    .map_err(|_| Error::InvalidSettings)?;
    let t = reference.transmittance;
    out.optical = [entry, exit, t, f64::from(params.cloud.steps)];
    out.diagnostic[1] = 1.;
    for (k, v) in out.color.iter_mut().enumerate().take(3) {
        let delta = f64::from(p.direct[k]) * (1. - t) * f64::from(f.strength);
        if delta >= f64::from(f32::MIN_POSITIVE) {
            *v = (original[k] - delta).max(0.);
        }
    }
    out.diagnostic[2] = f64::from(u32::from(
        out.color.map(|x| (x as f32).to_bits()) != p.base.map(f32::to_bits),
    ));
    Ok(out)
}
