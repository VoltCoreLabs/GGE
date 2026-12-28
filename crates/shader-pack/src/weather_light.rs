//! Owned explicit G11 solar/weather light-coefficient lab. No inferred environment,
//! gameplay clock, whole-frame filter, fog/precipitation, exposure or HUD transform.
use crate::ao::{Format, Frame as Geometry, Stamp, View};
pub mod sun_disk;

pub const CONSTANT_BYTES: usize = 64;
pub const ATMOSPHERE_CONSTANT_BYTES: usize = 112;
pub const SECOND_NS: u64 = 1_000_000_000;
pub const DAY_NS: u64 = 86_400 * SECOND_NS;
pub const MAX_SOLAR_RATE: u128 = 128;
pub const MAX_COLOR: f32 = 64.;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Weather {
    Clear,
    Overcast,
    Rain,
    Storm,
    Fog,
    Snow,
}
impl Weather {
    pub const ALL: [Self; 6] = [
        Self::Clear,
        Self::Overcast,
        Self::Rain,
        Self::Storm,
        Self::Fog,
        Self::Snow,
    ];
    pub fn profile(self) -> Lighting {
        match self {
            Self::Clear => Lighting::IDENTITY,
            Self::Overcast => {
                Lighting::new([0.52, 0.58, 0.65], [0.93, 0.98, 1.05], [0.8, 0.85, 0.9])
            }
            Self::Rain => Lighting::new([0.38, 0.44, 0.53], [0.74, 0.82, 0.95], [0.61, 0.7, 0.85]),
            Self::Storm => {
                Lighting::new([0.19, 0.25, 0.34], [0.46, 0.57, 0.73], [0.35, 0.44, 0.62])
            }
            Self::Fog => Lighting::new([0.57, 0.61, 0.65], [1.0, 1.04, 1.07], [0.94, 0.95, 0.98]),
            Self::Snow => Lighting::new([0.66, 0.71, 0.82], [1.08, 1.14, 1.25], [0.98, 1.03, 1.13]),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SolarPhase {
    Night,
    Dawn,
    Morning,
    Day,
    Sunset,
    Evening,
}
impl SolarPhase {
    pub const ALL: [Self; 6] = [
        Self::Night,
        Self::Dawn,
        Self::Morning,
        Self::Day,
        Self::Sunset,
        Self::Evening,
    ];
    pub const fn anchor_seconds(self) -> u64 {
        match self {
            Self::Night => 0,
            Self::Dawn => 6 * 3600,
            Self::Morning => 9 * 3600,
            Self::Day => 12 * 3600,
            Self::Sunset => 18 * 3600,
            Self::Evening => 21 * 3600,
        }
    }
    pub fn profile(self) -> Lighting {
        match self {
            Self::Night => {
                Lighting::new([0.05, 0.07, 0.12], [0.12, 0.18, 0.30], [0.09, 0.14, 0.30])
            }
            Self::Dawn => Lighting::new([0.80, 0.45, 0.25], [0.55, 0.50, 0.50], [0.70, 0.50, 0.40]),
            Self::Morning => {
                Lighting::new([1.05, 0.95, 0.80], [0.90, 0.95, 1.05], [0.90, 1.00, 1.10])
            }
            Self::Day => Lighting::new([1.08, 1.02, 0.92], [1.00, 1.02, 1.08], [1.00, 1.05, 1.15]),
            Self::Sunset => {
                Lighting::new([0.85, 0.45, 0.22], [0.62, 0.48, 0.42], [0.90, 0.48, 0.28])
            }
            Self::Evening => {
                Lighting::new([0.22, 0.18, 0.30], [0.30, 0.35, 0.55], [0.25, 0.30, 0.62])
            }
        }
    }
}
/// Explicit bounded coefficients for known scene-linear lighting terms, not
/// measured atmospheric/spectral calibration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lighting {
    pub direct: [f32; 3],
    pub ambient: [f32; 3],
    pub sky: [f32; 3],
}
impl Lighting {
    pub const IDENTITY: Self = Self::new([1.; 3], [1.; 3], [1.; 3]);
    pub const fn new(direct: [f32; 3], ambient: [f32; 3], sky: [f32; 3]) -> Self {
        Self {
            direct,
            ambient,
            sky,
        }
    }
    pub fn valid(self) -> bool {
        [self.direct, self.ambient, self.sky]
            .into_iter()
            .flatten()
            .all(|v| (0. ..=2.).contains(&v) && (v == 0. || v >= f32::MIN_POSITIVE))
    }
    fn interpolate(self, to: Self, t: f64) -> Self {
        if t <= 0. {
            return self;
        }
        if t >= 1. {
            return to;
        }
        let s = t * t * (3. - 2. * t);
        let blend = |a: [f32; 3], b: [f32; 3]| {
            std::array::from_fn(|k| {
                (f64::from(a[k]) + (f64::from(b[k]) - f64::from(a[k])) * s) as f32
            })
        };
        Self::new(
            blend(self.direct, to.direct),
            blend(self.ambient, to.ambient),
            blend(self.sky, to.sky),
        )
    }
    fn multiply(self, weather: Self) -> Self {
        let product = |a: [f32; 3], b: [f32; 3]| {
            std::array::from_fn(|k| (f64::from(a[k]) * f64::from(b[k])) as f32)
        };
        Self::new(
            product(self.direct, weather.direct),
            product(self.ambient, weather.ambient),
            product(self.sky, weather.sky),
        )
    }
    pub fn constants(self, e: [u32; 2]) -> Result<[u8; CONSTANT_BYTES], Error> {
        if !self.valid() || !extent(e) {
            return Err(Error::InvalidSettings);
        }
        let mut b = [0; CONSTANT_BYTES];
        for (i, v) in [
            self.direct[0].to_bits(),
            self.direct[1].to_bits(),
            self.direct[2].to_bits(),
            0,
            self.ambient[0].to_bits(),
            self.ambient[1].to_bits(),
            self.ambient[2].to_bits(),
            0,
            self.sky[0].to_bits(),
            self.sky[1].to_bits(),
            self.sky[2].to_bits(),
            0,
            e[0],
            e[1],
            0,
            0,
        ]
        .into_iter()
        .enumerate()
        {
            b[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
        Ok(b)
    }
}
fn extent(e: [u32; 2]) -> bool {
    !e.contains(&0)
        && e.iter().all(|&x| x <= 4096)
        && e[0]
            .checked_mul(e[1])
            .is_some_and(|p| p <= crate::ao::MAX_PIXELS)
}
/// Cyclic smooth solar interpolation. The last Evening→Night segment ends at an
/// identical Night endpoint; coefficients and first derivative are continuous at wrap.
pub fn solar_profile(solar_ns: u64) -> Result<Lighting, Error> {
    if solar_ns >= DAY_NS {
        return Err(Error::InvalidTime);
    }
    let phases = SolarPhase::ALL;
    for (i, &phase) in phases.iter().enumerate() {
        let start = phase.anchor_seconds() * SECOND_NS;
        let next = phases.get(i + 1).copied().unwrap_or(SolarPhase::Night);
        let end = if i + 1 == phases.len() {
            DAY_NS
        } else {
            next.anchor_seconds() * SECOND_NS
        };
        if solar_ns >= start && solar_ns < end {
            return Ok(phase.profile().interpolate(
                next.profile(),
                (solar_ns - start) as f64 / (end - start) as f64,
            ));
        }
    }
    Err(Error::InvalidTime)
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub geometry: Geometry,
    /// Explicit owner-authored simulation time of day, not the operator's wallclock.
    pub solar_ns: u64,
    pub target: Option<Weather>,
    pub duration_ns: u64,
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
impl Frame {
    pub fn validate(self) -> Result<Weather, Error> {
        self.geometry
            .validate()
            .map_err(|_| Error::InvalidSettings)?;
        if self.solar_ns >= DAY_NS {
            return Err(Error::InvalidTime);
        }
        if !(SECOND_NS..=600 * SECOND_NS).contains(&self.duration_ns) {
            return Err(Error::InvalidSettings);
        }
        self.target.ok_or(Error::UnknownWeather)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Base,
    Direct,
    Ambient,
    ExplicitSky,
    BoundarySky,
    SkyRay,
    Mask,
    Depth,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Proven {
    pub stamp: Stamp,
    pub role: Role,
    pub view: View,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Inputs {
    pub base: Proven,
    pub direct: Proven,
    pub ambient: Proven,
    pub sky: Proven,
    pub mask: Proven,
    pub depth: Proven,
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
    let types = [F, F, F, F, F, D, F, F];
    if !extent(e) || v.len() != types.len() || v.iter().zip(types).any(|(&v, f)| !view_ok(v, f, e))
    {
        return Err(Error::InvalidViews);
    }
    if !unique(v) {
        return Err(Error::Aliased);
    }
    Ok(())
}
fn qualify(f: Frame, i: Inputs, sky_role: Role) -> Result<(), Error> {
    let g = f.geometry;
    let v = Format::Float4;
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
        check(i.base, Role::Base, v)?,
        check(i.direct, Role::Direct, v)?,
        check(i.ambient, Role::Ambient, v)?,
        check(i.sky, sky_role, v)?,
        check(i.mask, Role::Mask, v)?,
        check(i.depth, Role::Depth, Format::DepthR32Float)?,
    ];
    if !unique(&views) {
        return Err(Error::Aliased);
    }
    Ok(())
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Transition {
    from: Lighting,
    target: Weather,
    start: u64,
    duration: u64,
}
impl Transition {
    fn endpoint(target: Weather, clock: u64, duration: u64) -> Self {
        Self {
            from: target.profile(),
            target,
            start: clock,
            duration,
        }
    }
    fn progress(self, clock: u64) -> f64 {
        if self.from == self.target.profile() {
            1.
        } else {
            (clock.saturating_sub(self.start) as f64 / self.duration as f64).clamp(0., 1.)
        }
    }
    fn sample(self, clock: u64) -> Lighting {
        self.from
            .interpolate(self.target.profile(), self.progress(clock))
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    frame: Frame,
    transition: Transition,
    solar: Lighting,
    weather: Lighting,
    lighting: Lighting,
}
impl Work {
    pub const fn frame(self) -> Frame {
        self.frame
    }
    pub const fn lighting(self) -> Lighting {
        self.lighting
    }
    pub const fn solar(self) -> Lighting {
        self.solar
    }
    pub const fn weather(self) -> Lighting {
        self.weather
    }
    pub fn progress(self) -> f64 {
        self.transition.progress(self.frame.geometry.clock_ns)
    }
    pub fn constants(self) -> Result<[u8; CONSTANT_BYTES], Error> {
        self.lighting.constants(self.frame.geometry.extent)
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
/// Monotonic, transactional weather planning. Commit only after actual successful native
/// submission. Invalid/off/failed newer attempts invalidate the previous interpolation
/// anchor; stale older attempts never mutate pending/committed authority.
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
        self.plan_with_sky(enabled, f, inputs, Role::ExplicitSky)
    }
    fn plan_with_sky(
        &mut self,
        enabled: bool,
        f: Frame,
        inputs: Option<Inputs>,
        sky_role: Role,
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
        let previous = self.committed.take();
        if !enabled {
            return Ok(Action::Original);
        }
        let target = f.validate()?;
        qualify(f, inputs.ok_or(Error::MissingInputs)?, sky_role)?;
        let clock = g.clock_ns;
        let prior = previous
            .filter(|p| !g.camera_cut && p.frame.geometry.stamp.generation == g.stamp.generation);
        let transition = if let Some(old) = prior {
            let elapsed = clock
                .checked_sub(old.frame.geometry.clock_ns)
                .ok_or(Error::InvalidTime)?;
            let solar_delta = (f.solar_ns + DAY_NS - old.frame.solar_ns) % DAY_NS;
            if u128::from(solar_delta) > u128::from(elapsed) * MAX_SOLAR_RATE {
                return Err(Error::InvalidTime);
            }
            if target == old.transition.target {
                old.transition
            } else {
                Transition {
                    from: old.transition.sample(clock),
                    target,
                    start: clock,
                    duration: f.duration_ns,
                }
            }
        } else {
            Transition::endpoint(target, clock, f.duration_ns)
        };
        let solar = solar_profile(f.solar_ns)?;
        let weather = transition.sample(clock);
        let lighting = solar.multiply(weather);
        if !lighting.valid() {
            return Err(Error::InvalidSettings);
        }
        let work = Work {
            frame: f,
            transition,
            solar,
            weather,
            lighting,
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
fn raw_zero(x: f32) -> bool {
    x.to_bits() & 0x7fff_ffff == 0
}
fn raw_normal_or_zero(x: f32) -> bool {
    raw_zero(x) || x.to_bits() & 0x7fff_ffff >= 0x0080_0000
}
fn positive_bounded(x: f32, cap: f32) -> bool {
    raw_zero(x)
        || (x.to_bits() & 0x8000_0000 == 0 && raw_normal_or_zero(x) && x.is_finite() && x <= cap)
}
fn unit(v: [f32; 3]) -> bool {
    v.into_iter()
        .all(|x| (-1. ..=1.).contains(&x) && raw_normal_or_zero(x))
        && (((v[0] * v[0] + v[1] * v[1]) + v[2] * v[2]) - 1.).abs() <= 1e-4
}
/// Explicit owner-known finite-column parameters, not inferred meteorology.
/// Directional incident irradiance and independent uniform ambient radiance
/// are different authored sources. Density is zero or bounded [.01,2].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmosphereSettings {
    pub to_sun: [f32; 3],
    pub rayleigh_density: f32,
    pub sun_irradiance: [f32; 3],
    pub mie_density: f32,
    pub ambient_radiance: [f32; 3],
}
impl AtmosphereSettings {
    pub fn validate(self) -> Result<(), Error> {
        let density = |x: f32| raw_zero(x) || (positive_bounded(x, 2.) && x >= 0.01);
        if unit(self.to_sun)
            && density(self.rayleigh_density)
            && density(self.mie_density)
            && self
                .sun_irradiance
                .into_iter()
                .all(|v| positive_bounded(v, 8.))
            && self
                .ambient_radiance
                .into_iter()
                .all(|v| positive_bounded(v, 4.))
        {
            Ok(())
        } else {
            Err(Error::InvalidSettings)
        }
    }
}
/// Explicit owned orbit for the standalone chart (fixed inclination, no
/// real latitude, local timezone or game). Horizon anchors are exactly zero.
pub fn authored_sun_direction(solar_ns: u64) -> Result<[f32; 3], Error> {
    if solar_ns >= DAY_NS {
        return Err(Error::InvalidTime);
    }
    if solar_ns == 6 * 3600 * SECOND_NS {
        return Ok([1., 0., 0.]);
    }
    if solar_ns == 18 * 3600 * SECOND_NS {
        return Ok([-1., 0., 0.]);
    }
    let angle = std::f64::consts::TAU * (solar_ns as f64 / DAY_NS as f64 - 0.25);
    let (a, b) = angle.sin_cos();
    Ok([
        b as f32,
        (a * 0.85) as f32,
        (a * (1f64 - 0.85 * 0.85).sqrt()) as f32,
    ])
}
/// Exact current owned unscattered boundary sky (distinct t3 role) and
/// separate authored t6 direction/coverage, all six base views still checked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AtmosphereInputs {
    pub base: Inputs,
    pub ray: Proven,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmosphereWork {
    base: Work,
    settings: AtmosphereSettings,
    ray: Proven,
    boundary: Proven,
}
impl AtmosphereWork {
    pub const fn frame(self) -> Frame {
        self.base.frame()
    }
    pub const fn lighting(self) -> Lighting {
        self.base.lighting()
    }
    pub const fn solar(self) -> Lighting {
        self.base.solar()
    }
    pub const fn weather(self) -> Lighting {
        self.base.weather()
    }
    pub const fn settings(self) -> AtmosphereSettings {
        self.settings
    }
    pub fn progress(self) -> f64 {
        self.base.progress()
    }
    pub fn constants(self) -> Result<[u8; ATMOSPHERE_CONSTANT_BYTES], Error> {
        let mut b = [0; ATMOSPHERE_CONSTANT_BYTES];
        b[..CONSTANT_BYTES].copy_from_slice(&self.base.constants()?);
        let s = self.settings;
        s.validate()?;
        let words = [
            s.to_sun[0].to_bits(),
            s.to_sun[1].to_bits(),
            s.to_sun[2].to_bits(),
            s.rayleigh_density.to_bits(),
            s.sun_irradiance[0].to_bits(),
            s.sun_irradiance[1].to_bits(),
            s.sun_irradiance[2].to_bits(),
            s.mie_density.to_bits(),
            s.ambient_radiance[0].to_bits(),
            s.ambient_radiance[1].to_bits(),
            s.ambient_radiance[2].to_bits(),
            0,
        ];
        for (i, w) in words.into_iter().enumerate() {
            b[64 + i * 4..68 + i * 4].copy_from_slice(&w.to_le_bytes());
        }
        Ok(b)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "bounded owned planning state without allocation"
)]
pub enum AtmosphereAction {
    Original,
    Apply(AtmosphereWork),
}
#[derive(Default)]
pub struct AtmospherePlanner {
    base: Planner,
    pending: Option<AtmosphereWork>,
    committed: Option<AtmosphereWork>,
}
impl AtmospherePlanner {
    pub const fn committed(&self) -> Option<AtmosphereWork> {
        self.committed
    }
    pub fn plan(
        &mut self,
        enabled: bool,
        f: Frame,
        settings: Option<AtmosphereSettings>,
        inputs: Option<AtmosphereInputs>,
    ) -> Result<AtmosphereAction, Error> {
        let action = self
            .base
            .plan_with_sky(enabled, f, inputs.map(|i| i.base), Role::BoundarySky);
        if action == Err(Error::Stale) {
            return Err(Error::Stale);
        }
        self.pending = None;
        self.committed = None;
        let Action::Apply(base) = action? else {
            return Ok(AtmosphereAction::Original);
        };
        let Some(settings) = settings else {
            self.base.pending = None;
            return Err(Error::InvalidSettings);
        };
        if let Err(e) = settings.validate() {
            self.base.pending = None;
            return Err(e);
        }
        let inputs = inputs.expect("base active requires current source proof");
        let p = inputs.ray;
        let error = if p.stamp != f.geometry.stamp || p.role != Role::SkyRay {
            Some(Error::StaleEvidence)
        } else if !view_ok(p.view, Format::Float4, f.geometry.extent) {
            Some(Error::InvalidViews)
        } else if [
            inputs.base.base,
            inputs.base.direct,
            inputs.base.ambient,
            inputs.base.sky,
            inputs.base.mask,
            inputs.base.depth,
        ]
        .iter()
        .any(|v| v.view.resource == p.view.resource)
        {
            Some(Error::Aliased)
        } else {
            None
        };
        if let Some(e) = error {
            self.base.pending = None;
            return Err(e);
        }
        let w = AtmosphereWork {
            base,
            settings,
            ray: p,
            boundary: inputs.base.sky,
        };
        self.pending = Some(w);
        Ok(AtmosphereAction::Apply(w))
    }
    pub fn commit(&mut self, w: AtmosphereWork) -> Result<(), Error> {
        if self.pending != Some(w) {
            return Err(Error::Uncommitted);
        }
        self.base.commit(w.base)?;
        self.pending = None;
        self.committed = Some(w);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pixel {
    pub base: [f32; 4],
    pub direct: [f32; 4],
    pub ambient: [f32; 4],
    pub sky: [f32; 4],
    pub mask: [f32; 4],
    pub depth: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub color: [f64; 4],
    pub diagnostic: [f64; 4],
}
fn rgb(v: [f32; 4]) -> bool {
    v[..3].iter().all(|x| (0. ..=MAX_COLOR).contains(x))
}
fn component(v: [f32; 4]) -> bool {
    rgb(v) && v[3] == 0. && v[..3].iter().all(|&x| x == 0. || x >= f32::MIN_POSITIVE)
}
fn zero(v: [f32; 4]) -> bool {
    v.into_iter().all(|x| x == 0.)
}
fn mask(m: [f32; 4]) -> bool {
    m[2] == 1. && m[3] == 0. && ((m[0] == 1. && m[1] == 0.) || (m[0] == 0. && m[1] == 1.))
}
/// Exact nonnegative normal component sum fits a raw base magnitude. The larger
/// component is either <= half the base (sum fits), or subtraction by Sterbenz
/// is exact. A nonzero normal remainder cannot turn into a false permission from FTZ.
fn sum_fits(a: f32, b: f32, base: f32) -> bool {
    let (hi, lo) = (a.max(b), a.min(b));
    let magnitude = |x: f32| x.to_bits() & 0x7fff_ffff;
    if magnitude(hi) > magnitude(base) {
        return false;
    }
    if lo == 0. || hi < base * 0.5 {
        return true;
    }
    magnitude(lo) <= magnitude(base - hi)
}
/// Independent f64 component-only color evaluation; raw finite decomposition
/// guards reject invalid channels as a whole; exactly inactive channels remain original.
pub fn apply(lighting: Lighting, p: Pixel) -> Sample {
    apply_inner(lighting, p, None)
}
/// Independent f64 finite-column spectral proxy, on explicitly owned sky only.
pub fn apply_atmosphere(w: AtmosphereWork, p: Pixel, ray: [f32; 4]) -> Sample {
    apply_inner(w.lighting(), p, Some((w.settings(), ray)))
}
fn atmosphere_target(
    lighting: Lighting,
    settings: AtmosphereSettings,
    boundary: [f32; 4],
    ray: [f32; 4],
) -> [f64; 3] {
    let mass = |y: f64| {
        let mu = y.clamp(0., 1.);
        1. / (mu * mu + 0.0225 * (1. - mu * mu)).sqrt()
    };
    let c = ray[..3]
        .iter()
        .zip(settings.to_sun)
        .map(|(&a, b)| f64::from(a) * f64::from(b))
        .sum::<f64>()
        .clamp(-1., 1.);
    let pi = std::f64::consts::PI;
    let r_phase = 3. * (1. + c * c) / (16. * pi);
    let g = 0.65f64;
    let denominator = 1. + g * g - 2. * g * c;
    let m_phase = (1. - g * g) / (4. * pi * denominator.powf(1.5));
    let sun_y = f64::from(settings.to_sun[1]);
    let v = (sun_y / 0.04).clamp(0., 1.);
    let visibility = v * v * (3. - 2. * v);
    std::array::from_fn(|k| {
        let r = [0.062, 0.12, 0.29][k] * f64::from(settings.rayleigh_density);
        let m = 0.08 * f64::from(settings.mie_density);
        let tau = r + m;
        let tv = (-tau * mass(f64::from(ray[1]))).exp();
        let ts = (-tau * mass(sun_y)).exp();
        let weighted = (r * r_phase + m * m_phase) / tau;
        let source = ts
            * f64::from(settings.sun_irradiance[k])
            * f64::from(lighting.direct[k])
            * weighted
            * visibility
            + f64::from(settings.ambient_radiance[k]) * f64::from(lighting.ambient[k]);
        let old = f64::from(boundary[k]) * f64::from(lighting.sky[k]);
        let atmosphere = tv * old + (1. - tv) * source;
        old + f64::from(ray[3]) * (atmosphere - old)
    })
}
fn apply_inner(
    lighting: Lighting,
    p: Pixel,
    atmosphere: Option<(AtmosphereSettings, [f32; 4])>,
) -> Sample {
    let original = p.base.map(f64::from);
    let unchanged = |color| Sample {
        color,
        diagnostic: [0.; 4],
    };
    if !rgb(p.base) || !(0. ..=1.).contains(&p.base[3]) {
        return unchanged([0.; 4]);
    }
    if !lighting.valid()
        || !mask(p.mask)
        || !component(p.direct)
        || !component(p.ambient)
        || !component(p.sky)
    {
        return unchanged(original);
    }
    let lane = if p.mask[0] == 1. {
        if !(0. ..1.).contains(&p.depth)
            || !zero(p.sky)
            || (0..3).any(|k| !sum_fits(p.direct[k], p.ambient[k], p.base[k]))
        {
            return unchanged(original);
        }
        1.
    } else {
        if p.depth != 1.
            || !zero(p.direct)
            || !zero(p.ambient)
            || (0..3)
                .any(|k| (p.sky[k].to_bits() & 0x7fff_ffff) > (p.base[k].to_bits() & 0x7fff_ffff))
        {
            return unchanged(original);
        }
        2.
    };
    let atmosphere = if let Some((settings, ray)) = atmosphere {
        if settings.validate().is_err() {
            return unchanged(original);
        }
        if ray.into_iter().all(raw_zero) {
            None
        } else {
            if lane != 2.
                || !unit([ray[0], ray[1], ray[2]])
                || (!raw_zero(ray[1]) && ray[1].to_bits() & 0x8000_0000 != 0)
                || raw_zero(ray[3])
                || !positive_bounded(ray[3], 1.)
            {
                return unchanged(original);
            }
            if raw_zero(settings.rayleigh_density) && raw_zero(settings.mie_density) {
                None
            } else {
                Some(atmosphere_target(lighting, settings, p.sky, ray))
            }
        }
    } else {
        None
    };
    let mut color = original;
    let mut changed = false;
    for (k, out) in color.iter_mut().enumerate().take(3) {
        let delta = if let Some(target) = atmosphere {
            target[k] - f64::from(p.sky[k])
        } else if lane == 1. {
            f64::from(p.direct[k]) * (f64::from(lighting.direct[k]) - 1.)
                + f64::from(p.ambient[k]) * (f64::from(lighting.ambient[k]) - 1.)
        } else {
            f64::from(p.sky[k]) * (f64::from(lighting.sky[k]) - 1.)
        };
        if delta.abs() >= f64::from(f32::MIN_POSITIVE) {
            *out = (*out + delta).clamp(0., f64::from(MAX_COLOR));
            changed |= *out as f32 != p.base[k];
        }
    }
    Sample {
        color,
        diagnostic: [1., lane, f64::from(u32::from(changed)), 0.],
    }
}
