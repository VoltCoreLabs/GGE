//! Owned bounded participating-medium fog lab. Explicit light/density/weather,
//! actual metric opaque or known sky path plus an optional exact authored front layer.
use crate::{
    ao::{Format, Projection, Stamp, View},
    weather_light::{self as wl, Weather},
};
pub mod density;
pub mod local;

pub const CONSTANT_BYTES: usize = 128;
pub const MAX_COLOR: f32 = 64.;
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
pub struct Medium {
    pub density: f32,
    pub height_falloff: f32,
    pub tint: [f32; 3],
}
impl Medium {
    pub fn profile(w: Weather) -> Self {
        let (density, height_falloff, tint) = match w {
            Weather::Clear => (0.0025, 0.035, [0.85, 0.90, 1.]),
            Weather::Overcast => (0.008, 0.045, [0.85, 0.88, 0.92]),
            Weather::Rain => (0.018, 0.055, [0.72, 0.80, 0.90]),
            Weather::Storm => (0.035, 0.070, [0.62, 0.68, 0.80]),
            Weather::Fog => (0.075, 0.140, [0.95, 0.96, 0.98]),
            Weather::Snow => (0.025, 0.080, [0.92, 0.96, 1.]),
        };
        Self {
            density,
            height_falloff,
            tint,
        }
    }
    fn lerp(self, b: Self, t: f64) -> Self {
        if t <= 0. {
            return self;
        }
        if t >= 1. {
            return b;
        }
        let s = t * t * (3. - 2. * t);
        let mix = |a: f32, b: f32| (f64::from(a) + (f64::from(b) - f64::from(a)) * s) as f32;
        Self {
            density: mix(self.density, b.density),
            height_falloff: mix(self.height_falloff, b.height_falloff),
            tint: std::array::from_fn(|k| mix(self.tint[k], b.tint[k])),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub density_scale: f32,
    pub max_distance: f32,
    pub base_height: f32,
    pub anisotropy: f32,
    pub quality: Quality,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub to_sun: [f32; 3],
    pub direct: [f32; 3],
    pub ambient: [f32; 3],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub weather: wl::Frame,
    pub settings: Settings,
    pub light: Light,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Stale,
    UnknownWeather,
    InvalidTime,
    InvalidSettings,
    MissingInputs,
    StaleEvidence,
    InvalidViews,
    Aliased,
    Uncommitted,
}
fn normal_or_zero(x: f32) -> bool {
    x == 0. || x >= f32::MIN_POSITIVE
}
impl Frame {
    pub fn validate_controls(self) -> Result<(), Error> {
        let s = self.settings;
        let [x, y, z] = self.light.to_sun;
        if !(0. ..=2.).contains(&s.density_scale)
            || !(5. ..=512.).contains(&s.max_distance)
            || !(-1024. ..=1024.).contains(&s.base_height)
            || !(-0.5..=0.85).contains(&s.anisotropy)
            || !self
                .light
                .to_sun
                .into_iter()
                .all(|v| (-1. ..=1.).contains(&v))
            || (((x * x + y * y) + z * z) - 1.).abs() > 1e-4
            || self
                .light
                .direct
                .into_iter()
                .chain(self.light.ambient)
                .any(|x| !(0. ..=8.).contains(&x) || !normal_or_zero(x))
        {
            return Err(Error::InvalidSettings);
        }
        Ok(())
    }
    pub fn validate(self) -> Result<Weather, Error> {
        self.validate_controls()?;
        self.weather.validate().map_err(|why| match why {
            wl::Error::UnknownWeather => Error::UnknownWeather,
            wl::Error::InvalidTime => Error::InvalidTime,
            _ => Error::InvalidSettings,
        })
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Original,
    Background,
    BackDepth,
    Front,
    FrontDepth,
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
    pub background: Proven,
    pub back_depth: Proven,
    pub front: Proven,
    pub front_depth: Proven,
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
    let types = [F, F, D, F, D, F, F, F, F];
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
    let g = f.weather.geometry;
    let v = Format::Float4;
    let d = Format::DepthR32Float;
    let check = |p: Proven, r: Role, fmt: Format| {
        if p.stamp != g.stamp || p.role != r {
            return Err(Error::StaleEvidence);
        }
        if !view_ok(p.view, fmt, g.extent) {
            return Err(Error::InvalidViews);
        }
        Ok(p.view)
    };
    let views = [
        check(i.original, Role::Original, v)?,
        check(i.background, Role::Background, v)?,
        check(i.back_depth, Role::BackDepth, d)?,
        check(i.front, Role::Front, v)?,
        check(i.front_depth, Role::FrontDepth, d)?,
        check(i.mask, Role::Mask, v)?,
    ];
    if !unique(&views) {
        return Err(Error::Aliased);
    }
    Ok(())
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Transition {
    from: Medium,
    target: Weather,
    start: u64,
    duration: u64,
}
impl Transition {
    fn endpoint(target: Weather, clock: u64, duration: u64) -> Self {
        Self {
            from: Medium::profile(target),
            target,
            start: clock,
            duration,
        }
    }
    fn progress(self, clock: u64) -> f64 {
        if self.from == Medium::profile(self.target) {
            1.
        } else {
            (clock.saturating_sub(self.start) as f64 / self.duration as f64).clamp(0., 1.)
        }
    }
    fn sample(self, clock: u64) -> Medium {
        self.from
            .lerp(Medium::profile(self.target), self.progress(clock))
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    frame: Frame,
    transition: Transition,
    medium: Medium,
    sigma: f32,
    sun: [f32; 3],
    ambient: [f32; 3],
}
impl Work {
    pub const fn frame(self) -> Frame {
        self.frame
    }
    pub const fn medium(self) -> Medium {
        self.medium
    }
    pub const fn sigma(self) -> f32 {
        self.sigma
    }
    pub const fn adjusted_sun(self) -> [f32; 3] {
        self.sun
    }
    pub const fn adjusted_ambient(self) -> [f32; 3] {
        self.ambient
    }
    pub fn progress(self) -> f64 {
        self.transition
            .progress(self.frame.weather.geometry.clock_ns)
    }
    pub fn constants(self) -> [u8; CONSTANT_BYTES] {
        let g = self.frame.weather.geometry;
        let p = g.projection;
        let s = self.frame.settings;
        let l = self.frame.light;
        let words = [
            p.near.to_bits(),
            p.far.to_bits(),
            p.tan_half_fov[0].to_bits(),
            p.tan_half_fov[1].to_bits(),
            g.origin[0].to_bits(),
            g.origin[1].to_bits(),
            g.origin[2].to_bits(),
            s.max_distance.to_bits(),
            self.sigma.to_bits(),
            self.medium.height_falloff.to_bits(),
            s.base_height.to_bits(),
            s.anisotropy.to_bits(),
            l.to_sun[0].to_bits(),
            l.to_sun[1].to_bits(),
            l.to_sun[2].to_bits(),
            0,
            self.sun[0].to_bits(),
            self.sun[1].to_bits(),
            self.sun[2].to_bits(),
            0,
            self.ambient[0].to_bits(),
            self.ambient[1].to_bits(),
            self.ambient[2].to_bits(),
            0,
            self.medium.tint[0].to_bits(),
            self.medium.tint[1].to_bits(),
            self.medium.tint[2].to_bits(),
            0,
            g.extent[0],
            g.extent[1],
            s.quality.steps(),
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
    reason = "finite owned planning state without allocation"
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
        let g = f.weather.geometry;
        if self.last_attempt.is_some_and(|p| {
            let p = p.weather.geometry;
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
        let previous = self.committed.take();
        if !enabled {
            return Ok(Action::Original);
        }
        f.validate_controls()?;
        if f.settings.density_scale < f32::MIN_POSITIVE {
            return Ok(Action::Original);
        }
        let target = f.validate()?;
        let clock = g.clock_ns;
        let prior = previous.filter(|p| {
            !g.camera_cut && p.frame.weather.geometry.stamp.generation == g.stamp.generation
        });
        let transition = if let Some(old) = prior {
            let elapsed = clock
                .checked_sub(old.frame.weather.geometry.clock_ns)
                .ok_or(Error::InvalidTime)?;
            let solar_delta =
                (f.weather.solar_ns + wl::DAY_NS - old.frame.weather.solar_ns) % wl::DAY_NS;
            if u128::from(solar_delta) > u128::from(elapsed) * wl::MAX_SOLAR_RATE {
                return Err(Error::InvalidTime);
            }
            if target == old.transition.target {
                old.transition
            } else {
                Transition {
                    from: old.transition.sample(clock),
                    target,
                    start: clock,
                    duration: f.weather.duration_ns,
                }
            }
        } else {
            Transition::endpoint(target, clock, f.weather.duration_ns)
        };
        let medium = transition.sample(clock);
        let sigma = medium.density * f.settings.density_scale;
        if sigma < f32::MIN_POSITIVE {
            return Ok(Action::Original);
        }
        qualify(f, inputs.ok_or(Error::MissingInputs)?)?;
        let solar = wl::solar_profile(f.weather.solar_ns).map_err(|_| Error::InvalidTime)?;
        let mul = |a: [f32; 3], b: [f32; 3]| {
            std::array::from_fn(|k| {
                let v = a[k] * b[k];
                if v < f32::MIN_POSITIVE { 0. } else { v }
            })
        };
        let work = Work {
            frame: f,
            transition,
            medium,
            sigma,
            sun: mul(f.light.direct, solar.direct),
            ambient: mul(f.light.ambient, solar.sky),
        };
        self.pending = Some(work);
        Ok(Action::Apply(work))
    }
    pub fn commit(&mut self, work: Work) -> Result<(), Error> {
        if self.pending != Some(work) {
            return Err(Error::Uncommitted);
        }
        self.pending = None;
        self.committed = Some(work);
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pixel {
    pub original: [f32; 4],
    pub background: [f32; 4],
    pub back_depth: f32,
    pub front: [f32; 4],
    pub front_depth: f32,
    pub mask: [f32; 4],
}
fn rgb(v: [f32; 4]) -> bool {
    v[..3].iter().all(|x| (0. ..=MAX_COLOR).contains(x))
}
fn base(v: [f32; 4]) -> bool {
    rgb(v) && (0. ..=1.).contains(&v[3])
}
fn exact(a: [f32; 4], b: [f32; 4]) -> bool {
    a.map(f32::to_bits) == b.map(f32::to_bits)
}
fn zero(v: [f32; 4]) -> bool {
    v.into_iter().all(|v| v == 0.)
}
fn depth(d: f32) -> bool {
    (0. ..1.).contains(&d)
}
fn mask(m: [f32; 4]) -> bool {
    (m[0] == 1. || m[0] == 2.) && (m[1] == 0. || m[1] == 1.) && m[2] == 1. && m[3] == 0.
}
/// Exact authored coverage blend; alpha is original background metadata, front alpha
/// is explicit independent coverage. No inference from scene alpha/unknown transparency.
/// Nonzero mixed RGB/coverage must be normal binary32; endpoints preserve raw color.
pub fn compose_original(background: [f32; 4], front: [f32; 4], present: bool) -> Option<[f32; 4]> {
    if !base(background) || !base(front) {
        return None;
    }
    if !present {
        return zero(front).then_some(background);
    }
    let a = front[3];
    if !normal_or_zero(a) {
        return None;
    }
    if a == 0. {
        return Some(background);
    }
    if a == 1. {
        return Some([front[0], front[1], front[2], background[3]]);
    }
    if background[..3]
        .iter()
        .chain(&front[..3])
        .any(|&x| !normal_or_zero(x))
    {
        return None;
    }
    // SM5 flushes arithmetic denormals. Canonicalize signed zero and tiny
    // intermediate contributions explicitly in this mixed branch, never in the
    // exact coverage endpoints or the untouched original alpha.
    let ftz = |v: f32| if v.abs() < f32::MIN_POSITIVE { 0. } else { v };
    let c = std::array::from_fn::<_, 3, _>(|k| {
        let delta = ftz(front[k] - background[k]);
        let weighted = ftz(delta * a);
        ftz(background[k] + weighted)
    });
    Some([c[0], c[1], c[2], background[3]])
}
fn ray(p: Projection, e: [u32; 2], px: [u32; 2]) -> [f32; 3] {
    let x = (((px[0] as f32 + 0.5) / e[0] as f32) * 2. - 1.) * p.tan_half_fov[0];
    let y = (((px[1] as f32 + 0.5) / e[1] as f32) * -2. + 1.) * p.tan_half_fov[1];
    let len = ((x * x + y * y) + 1.).sqrt();
    [x / len, y / len, 1. / len]
}
fn metric_z(d: f32, p: Projection) -> f32 {
    p.near / (1. - d * (1. - p.near / p.far))
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub color: [f64; 4],
    pub optical: [f64; 4],
    pub diagnostic: [f64; 4],
}
#[derive(Clone, Copy)]
struct Integrated {
    t: f64,
    s: [f64; 3],
}
impl Integrated {
    fn clear() -> Self {
        Self { t: 1., s: [0.; 3] }
    }
    fn pixel(self, c: [f32; 4]) -> [f64; 3] {
        std::array::from_fn(|k| self.t * f64::from(c[k]) + self.s[k])
    }
}
/// Independent f64 Beer–Lambert / single scattering reference over a bounded
/// metric perspective ray. Only actual known opaque/sky and separately authored
/// front coverage/depth enter the calculation; no invented offscreen source.
pub fn evaluate(w: Work, px: [u32; 2], p: Pixel) -> Result<Sample, Error> {
    let f = w.frame;
    let g = f.weather.geometry;
    let projection = g.projection;
    let e = g.extent;
    if px[0] >= e[0] || px[1] >= e[1] {
        return Err(Error::InvalidViews);
    }
    let original = p.original.map(f64::from);
    let unchanged = |color| {
        Ok(Sample {
            color,
            optical: [0.; 4],
            diagnostic: [0.; 4],
        })
    };
    if !base(p.original) {
        return unchanged([0.; 4]);
    }
    if !mask(p.mask) || !base(p.background) || !base(p.front) {
        return unchanged(original);
    }
    if p.mask[0] == 1. && !depth(p.back_depth) || p.mask[0] == 2. && p.back_depth != 1. {
        return unchanged(original);
    }
    let transparent = p.mask[1] == 1.;
    let Some(composed) = compose_original(p.background, p.front, transparent) else {
        return unchanged(original);
    };
    if !exact(composed, p.original) {
        return unchanged(original);
    }
    if !transparent && p.front_depth != 1. {
        return unchanged(original);
    }
    let cover = if transparent { p.front[3] } else { 0. };
    if cover > 0. && (!depth(p.front_depth) || p.mask[0] == 1. && p.front_depth >= p.back_depth) {
        return unchanged(original);
    }
    let r32 = ray(projection, e, px);
    let dir = r32.map(f64::from);
    let back = if p.mask[0] == 2. {
        f.settings.max_distance
    } else {
        (metric_z(p.back_depth, projection) / r32[2]).min(f.settings.max_distance)
    };
    let front = if cover > 0. {
        (metric_z(p.front_depth, projection) / r32[2]).min(back)
    } else {
        0.
    };
    let sun = f.light.to_sun.map(f64::from);
    let mu = (0..3).map(|k| sun[k] * dir[k]).sum::<f64>().clamp(-1., 1.);
    let anisotropy = f64::from(f.settings.anisotropy);
    let hg = (1. - anisotropy * anisotropy)
        / (4.
            * std::f64::consts::PI
            * (1. + anisotropy * anisotropy - 2. * anisotropy * mu).powf(1.5));
    let light = std::array::from_fn::<_, 3, _>(|k| {
        (f64::from(w.medium.tint[k]) * (f64::from(w.ambient[k]) + f64::from(w.sun[k]) * hg))
            .clamp(0., f64::from(MAX_COLOR))
    });
    let mut back_acc = Integrated::clear();
    let mut front_acc = Integrated::clear();
    let mut captured = cover == 0.;
    let mut samples = 0;
    let count = f.settings.quality.steps();
    let step = back / count as f32;
    let mut integrate = |state: &mut Integrated, a: f32, b: f32| {
        if b <= a {
            return;
        }
        samples += 1;
        let mid = (f64::from(a) + f64::from(b)) * 0.5;
        let height =
            (f64::from(g.origin[1]) + dir[1] * mid - f64::from(f.settings.base_height)).max(0.);
        let sigma = f64::from(w.sigma) * (-f64::from(w.medium.height_falloff) * height).exp();
        let attenuation = (-sigma * (f64::from(b) - f64::from(a))).exp();
        let weight = state.t * (1. - attenuation);
        for (k, v) in state.s.iter_mut().enumerate() {
            *v += weight * light[k];
        }
        state.t *= attenuation;
    };
    for k in 0..count {
        let a = k as f32 * step;
        let b = if k + 1 == count {
            back
        } else {
            (k + 1) as f32 * step
        };
        if !captured && front <= b {
            integrate(&mut back_acc, a, front);
            front_acc = back_acc;
            captured = true;
            integrate(&mut back_acc, front, b);
        } else {
            integrate(&mut back_acc, a, b);
        }
    }
    let b = back_acc.pixel(p.background);
    let d = front_acc.pixel(p.front);
    let cover64 = f64::from(cover);
    let mut color = original;
    let neutral = if cover == 1. {
        front_acc.t == 1. && front_acc.s == [0.; 3]
    } else if cover == 0. {
        back_acc.t == 1. && back_acc.s == [0.; 3]
    } else {
        back_acc.t == 1. && back_acc.s == [0.; 3] && front_acc.t == 1. && front_acc.s == [0.; 3]
    };
    if !neutral {
        for (k, v) in color.iter_mut().take(3).enumerate() {
            let mixed = if cover == 0. {
                b[k]
            } else if cover == 1. {
                d[k]
            } else {
                b[k] + (d[k] - b[k]) * cover64
            };
            *v = mixed.clamp(0., f64::from(MAX_COLOR));
        }
    }
    Ok(Sample {
        color,
        optical: [f64::from(back), f64::from(front), back_acc.t, front_acc.t],
        diagnostic: [f64::from(samples), cover64, 1., 0.],
    })
}
