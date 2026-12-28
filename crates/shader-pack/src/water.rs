//! Owned G09 water/wetness reference. Explicit current surface, separately known
//! opaque background, controlled rain response and actual visible ray hits only.
pub mod puddle;
use crate::{
    ao::{Format, Projection, Stamp, View},
    weather_light::{self as wl, Weather},
};
pub const CONSTANT_BYTES: usize = 96;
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
pub struct Settings {
    pub water_strength: f32,
    pub wetness_strength: f32,
    pub max_distance: f32,
    pub thickness: f32,
    pub absorption: [f32; 3],
    pub quality: Quality,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub to_sun: [f32; 3],
    pub radiance: [f32; 3],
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
fn nonzero(x: f32) -> f32 {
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
    pub fn validate(self) -> Result<Weather, Error> {
        let s = self.settings;
        if !(0. ..=1.).contains(&s.water_strength)
            || !(0. ..=1.).contains(&s.wetness_strength)
            || !(1. ..=16.).contains(&s.max_distance)
            || !(0.025..=0.5).contains(&s.thickness)
            || !unit(self.light.to_sun)
            || s.absorption
                .into_iter()
                .any(|x| !(0. ..=2.).contains(&x) || !normal_or_zero(x))
            || self
                .light
                .radiance
                .into_iter()
                .any(|x| !(0. ..=8.).contains(&x) || !normal_or_zero(x))
        {
            return Err(Error::InvalidSettings);
        }
        self.weather.validate().map_err(|why| match why {
            wl::Error::UnknownWeather => Error::UnknownWeather,
            wl::Error::InvalidTime => Error::InvalidTime,
            _ => Error::InvalidSettings,
        })
    }
}
/// Engineering reference rainfall retention, not inferred precipitation.
pub const fn weather_wetness(w: Weather) -> f32 {
    match w {
        Weather::Clear => 0.,
        Weather::Overcast => 0.1,
        Weather::Rain => 0.75,
        Weather::Storm => 1.,
        Weather::Fog => 0.25,
        Weather::Snow => 0.2,
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Original,
    SurfaceDepth,
    SurfaceNormal,
    Material,
    Diffuse,
    BackgroundDepth,
    BackgroundNormal,
    BackgroundColor,
    DetailFoam,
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
    pub surface_depth: Proven,
    pub surface_normal: Proven,
    pub material: Proven,
    pub diffuse: Proven,
    pub background_depth: Proven,
    pub background_normal: Proven,
    pub background_color: Proven,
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
    let types = [F, D, F, F, F, D, F, F, F, F, F, F];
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
        check(i.surface_depth, Role::SurfaceDepth, D)?,
        check(i.surface_normal, Role::SurfaceNormal, F)?,
        check(i.material, Role::Material, F)?,
        check(i.diffuse, Role::Diffuse, F)?,
        check(i.background_depth, Role::BackgroundDepth, D)?,
        check(i.background_normal, Role::BackgroundNormal, F)?,
        check(i.background_color, Role::BackgroundColor, F)?,
    ];
    if !unique(&views) {
        return Err(Error::Aliased);
    }
    Ok(())
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Transition {
    from: f32,
    target: Weather,
    start: u64,
    duration: u64,
}
impl Transition {
    fn endpoint(target: Weather, clock: u64, duration: u64) -> Self {
        Self {
            from: weather_wetness(target),
            target,
            start: clock,
            duration,
        }
    }
    fn progress(self, clock: u64) -> f64 {
        if self.from == weather_wetness(self.target) {
            1.
        } else {
            (clock.saturating_sub(self.start) as f64 / self.duration as f64).clamp(0., 1.)
        }
    }
    fn sample(self, clock: u64) -> f32 {
        let t = self.progress(clock);
        if t <= 0. {
            self.from
        } else if t >= 1. {
            weather_wetness(self.target)
        } else {
            (f64::from(self.from)
                + (f64::from(weather_wetness(self.target)) - f64::from(self.from))
                    * (t * t * (3. - 2. * t))) as f32
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Anchor {
    frame: Frame,
    transition: Transition,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    anchor: Anchor,
    water: f32,
    wetness: f32,
    sun: [f32; 3],
}
impl Work {
    pub const fn frame(self) -> Frame {
        self.anchor.frame
    }
    pub const fn water(self) -> f32 {
        self.water
    }
    pub const fn wetness(self) -> f32 {
        self.wetness
    }
    pub const fn sun(self) -> [f32; 3] {
        self.sun
    }
    pub fn progress(self) -> f64 {
        self.anchor
            .transition
            .progress(self.anchor.frame.weather.geometry.clock_ns)
    }
    pub fn constants(self) -> [u8; CONSTANT_BYTES] {
        let f = self.frame();
        let p = f.weather.geometry.projection;
        let s = f.settings;
        let e = f.weather.geometry.extent;
        let words = [
            p.near.to_bits(),
            p.far.to_bits(),
            p.tan_half_fov[0].to_bits(),
            p.tan_half_fov[1].to_bits(),
            s.max_distance.to_bits(),
            s.thickness.to_bits(),
            self.water.to_bits(),
            self.wetness.to_bits(),
            s.absorption[0].to_bits(),
            s.absorption[1].to_bits(),
            s.absorption[2].to_bits(),
            0,
            f.light.to_sun[0].to_bits(),
            f.light.to_sun[1].to_bits(),
            f.light.to_sun[2].to_bits(),
            0,
            self.sun[0].to_bits(),
            self.sun[1].to_bits(),
            self.sun[2].to_bits(),
            0,
            e[0],
            e[1],
            s.quality.steps(),
            5,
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
    anchor: Option<Anchor>,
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
        self.committed = None;
        let previous = self.anchor.take();
        if !enabled {
            return Ok(Action::Original);
        }
        let target = f.validate()?;
        let water = nonzero(f.settings.water_strength);
        let strength = nonzero(f.settings.wetness_strength);
        if water == 0. && strength == 0. {
            return Ok(Action::Original);
        }
        qualify(f, inputs.ok_or(Error::MissingInputs)?)?;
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
        let anchor = Anchor {
            frame: f,
            transition,
        };
        let wetness = nonzero(transition.sample(clock) * strength);
        if water == 0. && wetness == 0. {
            // A genuine known dry endpoint/transition is logical owner state,
            // not a GPU receipt. Retain the ramp without allocating/dispatching.
            self.anchor = Some(anchor);
            return Ok(Action::Original);
        }
        let solar = wl::solar_profile(f.weather.solar_ns).map_err(|_| Error::InvalidTime)?;
        let sun = std::array::from_fn(|k| nonzero(f.light.radiance[k] * solar.direct[k]));
        let w = Work {
            anchor,
            water,
            wetness,
            sun,
        };
        self.pending = Some(w);
        Ok(Action::Apply(w))
    }
    pub fn commit(&mut self, w: Work) -> Result<(), Error> {
        if self.pending != Some(w) {
            return Err(Error::Uncommitted);
        }
        self.pending = None;
        self.anchor = Some(w.anchor);
        self.committed = Some(w);
        Ok(())
    }
}
/// Separate current source proof for world optical normals and explicit foam.
/// A logical dry-only transition can retain its base proof without a detail SRV.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WaveInputs {
    pub base: Inputs,
    pub detail: Option<Proven>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaveWork {
    base: Work,
    detail: Proven,
}
impl WaveWork {
    pub const fn frame(self) -> Frame {
        self.base.frame()
    }
    pub const fn water(self) -> f32 {
        self.base.water()
    }
    pub const fn wetness(self) -> f32 {
        self.base.wetness()
    }
    pub const fn sun(self) -> [f32; 3] {
        self.base.sun()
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
pub enum WaveAction {
    Original,
    Apply(WaveWork),
}
/// Dedicated owner timeline. Preserve the existing weather transition
/// semantics, but require a distinct current ninth view for active native work.
#[derive(Default)]
pub struct WavePlanner {
    base: Planner,
    pending: Option<WaveWork>,
    committed: Option<WaveWork>,
}
impl WavePlanner {
    pub const fn committed(&self) -> Option<WaveWork> {
        self.committed
    }
    pub fn plan(
        &mut self,
        enabled: bool,
        f: Frame,
        inputs: Option<WaveInputs>,
    ) -> Result<WaveAction, Error> {
        let action = self.base.plan(enabled, f, inputs.map(|i| i.base));
        if action == Err(Error::Stale) {
            return Err(Error::Stale);
        }
        self.pending = None;
        self.committed = None;
        let Action::Apply(base) = action? else {
            // No optional allocation or dispatch for OFF/a genuine dry state.
            return Ok(WaveAction::Original);
        };
        let i = inputs.expect("base active requires current input proof");
        let Some(p) = i.detail else {
            self.base.pending = None;
            return Err(Error::MissingInputs);
        };
        let g = f.weather.geometry;
        let error = if p.stamp != g.stamp || p.role != Role::DetailFoam {
            Some(Error::StaleEvidence)
        } else if !view_ok(p.view, Format::Float4, g.extent) {
            Some(Error::InvalidViews)
        } else if [
            i.base.original,
            i.base.surface_depth,
            i.base.surface_normal,
            i.base.material,
            i.base.diffuse,
            i.base.background_depth,
            i.base.background_normal,
            i.base.background_color,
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
        let work = WaveWork { base, detail: p };
        self.pending = Some(work);
        Ok(WaveAction::Apply(work))
    }
    pub fn commit(&mut self, work: WaveWork) -> Result<(), Error> {
        if self.pending != Some(work) {
            return Err(Error::Uncommitted);
        }
        self.base.commit(work.base)?;
        self.pending = None;
        self.committed = Some(work);
        Ok(())
    }
}

/// Distinct current in-water single-scattering proxy. All three channels are
/// explicit authored coefficients/source; never inferred from water colour.
pub const MEDIUM_CONSTANT_BYTES: usize = 128;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediumSettings {
    pub scattering: [f32; 3],
    pub source: [f32; 3],
}
impl MediumSettings {
    fn valid(self) -> bool {
        let row = |v: [f32; 3], cap| {
            v.into_iter().all(|x| {
                x.is_finite()
                    && (x.to_bits() >> 31 == 0 || raw_zero(x))
                    && raw_normal_or_zero(x)
                    && x <= cap
            })
        };
        row(self.scattering, 2.) && row(self.source, 16.)
    }
    fn inactive(self) -> bool {
        self.scattering.into_iter().all(raw_zero)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediumWork {
    wave: WaveWork,
    medium: MediumSettings,
    resources: [std::num::NonZeroU64; 9],
}
impl MediumWork {
    pub const fn wave(self) -> WaveWork {
        self.wave
    }
    pub const fn inputs(self) -> [std::num::NonZeroU64; 9] {
        self.resources
    }
    pub fn constants(self) -> [u8; MEDIUM_CONSTANT_BYTES] {
        let mut bytes = [0; MEDIUM_CONSTANT_BYTES];
        bytes[..CONSTANT_BYTES].copy_from_slice(&self.wave.constants());
        let words = [
            self.medium.scattering[0].to_bits(),
            self.medium.scattering[1].to_bits(),
            self.medium.scattering[2].to_bits(),
            0,
            self.medium.source[0].to_bits(),
            self.medium.source[1].to_bits(),
            self.medium.source[2].to_bits(),
            0,
        ];
        for (out, word) in bytes[CONSTANT_BYTES..]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(words)
        {
            *out = word.to_le_bytes();
        }
        bytes
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediumAction {
    Original,
    /// Explicit old v2 route: no additional medium pass or private 128B upload.
    Base(WaveWork),
    Apply(MediumWork),
}
/// A separate owner timeline retains the existing logically dry transition
/// and never commits an unsubmitted active base or medium work.
#[derive(Default)]
pub struct MediumPlanner {
    base: WavePlanner,
    pending: Option<MediumAction>,
    committed: Option<MediumAction>,
}
impl MediumPlanner {
    pub fn committed(&self) -> Option<MediumAction> {
        self.committed
    }
    pub fn plan(
        &mut self,
        enabled: bool,
        frame: Frame,
        inputs: Option<WaveInputs>,
        medium: MediumSettings,
    ) -> Result<MediumAction, Error> {
        let action = self.base.plan(enabled, frame, inputs);
        if action == Err(Error::Stale) {
            return Err(Error::Stale);
        }
        self.pending = None;
        self.committed = None;
        let WaveAction::Apply(wave) = action? else {
            return Ok(MediumAction::Original);
        };
        if !medium.valid() {
            self.base.pending = None;
            self.base.base.pending = None;
            return Err(Error::InvalidSettings);
        }
        let action = if medium.inactive() || raw_zero(wave.water()) {
            MediumAction::Base(wave)
        } else {
            let input = inputs.expect("active wave owns qualified input views");
            let resources = [
                input.base.original,
                input.base.surface_depth,
                input.base.surface_normal,
                input.base.material,
                input.base.diffuse,
                input.base.background_depth,
                input.base.background_normal,
                input.base.background_color,
                input.detail.expect("active wave detail"),
            ]
            .map(|p| p.view.resource);
            MediumAction::Apply(MediumWork {
                wave,
                medium,
                resources,
            })
        };
        self.pending = Some(action);
        Ok(action)
    }
    pub fn commit(&mut self, action: MediumAction) -> Result<(), Error> {
        if self.pending != Some(action) {
            return Err(Error::Uncommitted);
        }
        let wave = match action {
            MediumAction::Original => return Err(Error::Uncommitted),
            MediumAction::Base(w) => w,
            MediumAction::Apply(w) => w.wave,
        };
        self.base.commit(wave)?;
        self.pending = None;
        self.committed = Some(action);
        Ok(())
    }
}

/// Authored detail for an explicitly owned horizontal analytic water plane.
/// This is the gradient of two small traveling height waves, not displaced
/// geometry, a solver or a known GTA source. The caller supplies real world
/// plane coordinates and the current clock. Only a separately authored
/// distance to its actual shore boundary enables a smooth foam coverage band.
pub fn authored_plane_detail(
    world_xz: [f32; 2],
    clock_ns: u64,
    shore_distance_m: Option<f32>,
) -> Result<[f32; 4], Error> {
    if !world_xz.into_iter().all(|v| (-4096. ..=4096.).contains(&v))
        || shore_distance_m.is_some_and(|v| !(0. ..=4096.).contains(&v))
    {
        return Err(Error::InvalidSettings);
    }
    let [x, z] = world_xz.map(f64::from);
    let tau = std::f64::consts::TAU;
    let phase = tau * (clock_ns % 8_000_000_000) as f64 / 8_000_000_000.;
    let p = tau * (x / 2.5 + z / 3.5) - phase;
    let q = tau * (-x / 4. + z / 2.75) - phase * 2.;
    // h=.010*sin(p)+.006*sin(q) metres. Exact analytic spatial gradient.
    let dx = tau * (0.010 / 2.5 * p.cos() - 0.006 / 4. * q.cos());
    let dz = tau * (0.010 / 3.5 * p.cos() + 0.006 / 2.75 * q.cos());
    let norm = (1. + dx * dx + dz * dz).sqrt();
    let foam = shore_distance_m.map_or(0., |distance| {
        let band = (1. - f64::from(distance) / 1.2).clamp(0., 1.);
        0.65 * band * band * (3. - 2. * band) * (0.75 + 0.25 * p.sin())
    });
    Ok([
        (-dx / norm) as f32,
        (1. / norm) as f32,
        (-dz / norm) as f32,
        nonzero(foam as f32),
    ])
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pixel {
    pub original: [f32; 4],
    pub depth: f32,
    pub normal: [f32; 4],
    pub material: [f32; 4],
    pub diffuse: [f32; 4],
    pub back_depth: f32,
    pub back_normal: [f32; 4],
    pub back_color: [f32; 4],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub color: [f64; 4],
    pub reflection: [f64; 4],
    pub transmission: [f64; 4],
    pub diagnostic: [f64; 4],
}
#[derive(Clone, Copy)]
struct Hit {
    xy: [u32; 2],
    z: f32,
    t: f32,
    color: [f32; 4],
}
fn rgb(v: [f32; 4]) -> bool {
    v[..3].iter().all(|x| (0. ..=MAX_COLOR).contains(x))
}
fn color(v: [f32; 4]) -> bool {
    rgb(v) && (0. ..=1.).contains(&v[3])
}
fn exact(a: [f32; 4], b: [f32; 4]) -> bool {
    a.map(f32::to_bits) == b.map(f32::to_bits)
}
fn normal(n: [f32; 4]) -> bool {
    n[3] == 1. && unit([n[0], n[1], n[2]])
}
fn depth(d: f32) -> bool {
    (0. ..1.).contains(&d)
}
fn vec3(v: [f32; 4]) -> [f32; 3] {
    [v[0], v[1], v[2]]
}
fn metric_z(d: f32, p: Projection) -> f32 {
    p.near / (1. - d * (1. - p.near / p.far))
}
fn normalize(v: [f32; 3]) -> [f32; 3] {
    let n = dot(v, v).sqrt();
    v.map(|x| x / n)
}
fn point(px: [u32; 2], e: [u32; 2], z: f32, p: Projection) -> [f32; 3] {
    [
        (((px[0] as f32 + 0.5) / e[0] as f32) * 2. - 1.) * p.tan_half_fov[0] * z,
        (((px[1] as f32 + 0.5) / e[1] as f32) * -2. + 1.) * p.tan_half_fov[1] * z,
        z,
    ]
}
fn offset(p: [f32; 3], v: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|k| p[k] + v[k] * t)
}
fn project(p: [f32; 3], e: [u32; 2], projection: Projection) -> Option<[u32; 2]> {
    if !p.into_iter().all(f32::is_finite) || p[2] < projection.near || p[2] >= projection.far {
        return None;
    }
    let u = p[0] / (p[2] * projection.tan_half_fov[0]) * 0.5 + 0.5;
    let v = p[1] / (p[2] * projection.tan_half_fov[1]) * (-0.5) + 0.5;
    if !(0. ..1.).contains(&u) || !(0. ..1.).contains(&v) {
        return None;
    }
    let q = [(u * e[0] as f32) as u32, (v * e[1] as f32) as u32];
    (q[0] < e[0] && q[1] < e[1]).then_some(q)
}
fn index(px: [u32; 2], e: [u32; 2]) -> usize {
    (px[1] * e[0] + px[0]) as usize
}
/// Discrete texel selection deliberately uses ordered binary32 D32 math;
/// optical energy and wetness response are independently integrated in f64.
fn trace(
    w: Work,
    origin: [f32; 3],
    direction: [f32; 3],
    image: &[Pixel],
    samples: &mut u32,
) -> Option<Hit> {
    let f = w.frame();
    let g = f.weather.geometry;
    let e = g.extent;
    let p = g.projection;
    let mut sample = |t: f32| {
        *samples += 1;
        let at = offset(origin, direction, t);
        let q = project(at, e, p)?;
        let src = image[index(q, e)];
        if !depth(src.back_depth) {
            return None;
        }
        let z = metric_z(src.back_depth, p);
        Some((q, at[2] - z, z, src))
    };
    let mut last = sample(0.)?.1;
    if last >= 0. {
        return None;
    }
    let step = f.settings.max_distance / f.settings.quality.steps() as f32;
    let mut previous_t = 0.;
    for k in 1..=f.settings.quality.steps() {
        let t = k as f32 * step;
        let (_, delta, _, _) = sample(t)?;
        if last < 0. && delta >= 0. {
            let mut lo = previous_t;
            let mut hi = t;
            for _ in 0..5 {
                let mid = (lo + hi) * 0.5;
                if sample(mid)?.1 >= 0. {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            let (q, d, z, src) = sample(hi)?;
            if hi < 0.12
                || d > f.settings.thickness
                || !normal(src.back_normal)
                || dot(vec3(src.back_normal), direction) >= -0.05
                || !color(src.back_color)
            {
                return None;
            }
            return Some(Hit {
                xy: q,
                z,
                t: hi,
                color: src.back_color,
            });
        }
        last = delta;
        previous_t = t;
    }
    None
}
pub fn evaluate(w: Work, px: [u32; 2], image: &[Pixel]) -> Result<Sample, Error> {
    evaluate_inner(w, px, image, None)
}
/// Independent binary32 ray selection and f64 optical/foam energy reference.
pub fn evaluate_wave(
    w: WaveWork,
    px: [u32; 2],
    image: &[Pixel],
    detail: &[[f32; 4]],
) -> Result<Sample, Error> {
    if detail.len() != image.len() {
        return Err(Error::InvalidViews);
    }
    evaluate_inner(w.base, px, image, Some(detail))
}
fn raw_zero(x: f32) -> bool {
    x.to_bits() & 0x7fff_ffff == 0
}
fn raw_normal_or_zero(x: f32) -> bool {
    raw_zero(x) || x.to_bits() & 0x7fff_ffff >= 0x0080_0000
}
fn evaluate_inner(
    w: Work,
    px: [u32; 2],
    image: &[Pixel],
    detail: Option<&[[f32; 4]]>,
) -> Result<Sample, Error> {
    let f = w.frame();
    let g = f.weather.geometry;
    let e = g.extent;
    if px[0] >= e[0] || px[1] >= e[1] || image.len() != (e[0] * e[1]) as usize {
        return Err(Error::InvalidViews);
    }
    let src = image[index(px, e)];
    let original = src.original.map(f64::from);
    let unchanged = |color| Sample {
        color,
        reflection: [0.; 4],
        transmission: [0.; 4],
        diagnostic: [0.; 4],
    };
    if !color(src.original) {
        return Ok(unchanged([0.; 4]));
    }
    let mut out = unchanged(original);
    let m = src.material;
    if m[3] != 1. || !(m[0] == 2. || m[0] == 3.) || !depth(src.depth) || !normal(src.normal) {
        return Ok(out);
    }
    let n = vec3(src.normal);
    let p = point(px, e, metric_z(src.depth, g.projection), g.projection);
    let i = normalize(p);
    let facing = dot(n, i).max(-1.);
    if facing >= -0.05 {
        return Ok(out);
    }
    let detail = detail
        .map(|d| d[index(px, e)])
        .filter(|d| !d.iter().copied().all(raw_zero));
    if detail.is_some() && m[0] != 3. {
        return Ok(out);
    }
    if m[0] == 2. {
        if w.wetness == 0.
            || !(0. ..=1.).contains(&m[1])
            || !normal_or_zero(m[1])
            || !(0.1..=1.).contains(&m[2])
            || m[1] == 0.
            || !depth(src.back_depth)
            || src.depth.to_bits() != src.back_depth.to_bits()
            || !exact(src.normal, src.back_normal)
            || !exact(src.original, src.back_color)
            || !rgb(src.diffuse)
            || src.diffuse[3] != 0.
            || src.diffuse[..3]
                .iter()
                .zip(src.original)
                .any(|(&d, b)| d > b || !normal_or_zero(d))
        {
            return Ok(out);
        }
        let a = f64::from(nonzero(w.wetness * m[1]));
        if a == 0. {
            return Ok(out);
        }
        let l = f.light.to_sun;
        let nl = f64::from(dot(n, l)).max(0.);
        let half = std::array::from_fn::<_, 3, _>(|k| f64::from(l[k]) - f64::from(i[k]));
        let norm = half.iter().map(|x| x * x).sum::<f64>().sqrt();
        let nh = if norm > 1e-6 {
            (0..3)
                .map(|k| f64::from(n[k]) * half[k] / norm)
                .sum::<f64>()
                .clamp(0., 1.)
        } else {
            0.
        };
        let exponent = 8. + 120. * (1. - f64::from(m[2]));
        let spec = 0.04 * a * nl * nh.powf(exponent);
        for (k, &base) in original.iter().enumerate().take(3) {
            let d = -0.35 * a * f64::from(src.diffuse[k]) + spec * f64::from(w.sun[k]);
            if d.abs() >= f64::from(f32::MIN_POSITIVE) {
                out.color[k] = (base + d).clamp(0., f64::from(MAX_COLOR));
            }
        }
        out.diagnostic = [2., a, 0., 1.];
        return Ok(out);
    }
    if w.water == 0.
        || m[1] != 0.
        || m[2] != 0.
        || src.diffuse.into_iter().any(|x| x != 0.)
        || !depth(src.back_depth)
        || src.depth >= src.back_depth
    {
        return Ok(out);
    }
    let (optical, facing, foam) = if let Some(d) = detail {
        let v = vec3(d);
        let w = d[3];
        let raw_coverage = w.to_bits();
        if !unit(v)
            || !v.into_iter().all(raw_normal_or_zero)
            || !(raw_zero(w)
                || (f32::MIN_POSITIVE.to_bits()..=1f32.to_bits()).contains(&raw_coverage))
            || dot(n, v) < 0.94
        {
            return Ok(out);
        }
        if !raw_zero(w) {
            let back = point(px, e, metric_z(src.back_depth, g.projection), g.projection);
            let separation = -dot(n, std::array::from_fn(|j| back[j] - p[j]));
            if !(0.02..=0.45).contains(&separation) {
                return Ok(out);
            }
        }
        let facing = dot(v, i).max(-1.);
        if facing >= -0.05 {
            return Ok(out);
        }
        (v, facing, f64::from(w))
    } else {
        (n, facing, 0.)
    };
    const ETA: f32 = 1. / 1.333;
    let reflect = offset(i, optical, -2. * facing);
    let k = 1. - ETA * ETA * (1. - facing * facing);
    if k <= 0. {
        return Ok(out);
    }
    let transmit = std::array::from_fn(|j| ETA * i[j] - (ETA * facing + k.sqrt()) * optical[j]);
    if detail.is_some() && (dot(reflect, n) <= 0.05 || dot(transmit, n) >= -0.05) {
        return Ok(out);
    }
    let mut samples = 0;
    let rr = trace(w, offset(p, n, 0.06), reflect, image, &mut samples);
    let tr = trace(w, offset(p, n, -0.06), transmit, image, &mut samples);
    let (Some(rr), Some(tr)) = (rr, tr) else {
        return Ok(out);
    };
    let eta = f64::from(ETA);
    let f0 = ((1. - eta) / (1. + eta)).powi(2);
    let fresnel = f0 + (1. - f0) * (1. + f64::from(facing)).powi(5);
    for (j, &base) in original.iter().enumerate().take(3) {
        let attenuation = (-f64::from(f.settings.absorption[j]) * f64::from(tr.t)).exp();
        let target = f64::from(rr.color[j]) * fresnel
            + f64::from(tr.color[j]) * (1. - fresnel) * attenuation;
        let target = if foam > 0. {
            let nl = optical
                .into_iter()
                .zip(f.light.to_sun)
                .map(|(a, b)| f64::from(a) * f64::from(b))
                .sum::<f64>()
                .max(0.);
            let foam_lit = 0.78 / std::f64::consts::PI * nl * f64::from(w.sun[j]);
            (1. - foam) * target + foam * foam_lit
        } else {
            target
        };
        out.color[j] =
            (base + (target - base) * f64::from(w.water)).clamp(0., f64::from(MAX_COLOR));
    }
    let receipt = |h: Hit| {
        [
            f64::from(h.xy[0]),
            f64::from(h.xy[1]),
            f64::from(h.z),
            f64::from(h.t),
        ]
    };
    out.reflection = receipt(rr);
    out.transmission = receipt(tr);
    out.diagnostic = [3., fresnel, f64::from(samples), 1.];
    Ok(out)
}
