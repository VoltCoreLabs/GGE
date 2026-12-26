//! Owned cloud lab: camera/world-space reprojection and explicit history provenance.
//! No inferred game inputs, timing or production capability. No history on opaque rays.
use super::{MAX_DISTANCE, Ray, Refusal, Sample, weather};

pub const RESOLVE_BYTES: usize = 112;
pub const HISTORY_WEIGHT: f32 = 0.75;
pub const MAX_LAB_PIXELS: u32 = 512 * 512;
const MAX_HISTORY_TRANSMITTANCE: f32 = 1.0_f32 - 0.0001_f32;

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
pub struct Camera {
    pub origin: [f32; 3],
    /// Orthonormal right-handed basis (right cross up = positive forward).
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub forward: [f32; 3],
    pub tan_half_fov: [f32; 2],
}
fn d(v: [f32; 3]) -> [f64; 3] {
    v.map(f64::from)
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}
// Match explicit non-contracted SM5 products/adds for the *admission* boundary.
fn dot32(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}
fn cross32(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn length(v: [f64; 3]) -> f64 {
    dot(v, v).sqrt()
}
impl Camera {
    pub fn validate(self) -> Result<(), Refusal> {
        let [r, u, f] = [self.right, self.up, self.forward];
        let cross = cross32(r, u);
        if !super::bounded(self.origin, -MAX_DISTANCE, MAX_DISTANCE)
            || !super::bounded(self.tan_half_fov, 0.05, 2.)
            || ![self.right, self.up, self.forward]
                .into_iter()
                .all(super::unit)
            || [dot32(r, u), dot32(r, f), dot32(u, f)]
                .into_iter()
                .any(|v| v.abs() > 1e-4)
            || dot32(cross, f) < 0.9999
        {
            return Err(Refusal::InvalidSettings);
        }
        Ok(())
    }
    /// Perspective pixel-center ray in metres; top-left raster. No device-depth inference.
    pub fn ray(self, extent: [u32; 2], pixel: [u32; 2]) -> Result<[f32; 3], Refusal> {
        self.validate()?;
        if !extent_valid(extent) || pixel[0] >= extent[0] || pixel[1] >= extent[1] {
            return Err(Refusal::InvalidViews);
        }
        let x = (2. * (f64::from(pixel[0]) + 0.5) / f64::from(extent[0]) - 1.)
            * f64::from(self.tan_half_fov[0]);
        let y = (1. - 2. * (f64::from(pixel[1]) + 0.5) / f64::from(extent[1]))
            * f64::from(self.tan_half_fov[1]);
        let v = std::array::from_fn(|i| {
            f64::from(self.forward[i]) + x * f64::from(self.right[i]) + y * f64::from(self.up[i])
        });
        let n = length(v);
        let unit = v.map(|f| (f / n) as f32);
        if !super::unit(unit) {
            return Err(Refusal::InvalidRay);
        }
        Ok(unit)
    }
}
fn extent_valid(extent: [u32; 2]) -> bool {
    super::valid_extent(extent)
        && extent[0]
            .checked_mul(extent[1])
            .is_some_and(|p| p <= MAX_LAB_PIXELS)
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub generation: u64,
    pub sequence: u64,
    pub extent: [u32; 2],
    pub camera: Camera,
    pub params: weather::Parameters,
    pub quality: Quality,
    /// Authoritative producer declares discontinuity; a camera cut always rejects old history.
    pub cut: bool,
}
impl Frame {
    fn validate_with_coverage(self, coverage: weather::CoverageScale) -> Result<[f32; 4], Refusal> {
        if self.generation == 0 || self.sequence == 0 || !extent_valid(self.extent) {
            return Err(Refusal::InvalidViews);
        }
        self.camera.validate()?;
        if self.params.cloud.origin != self.camera.origin
            || self.params.cloud.steps != self.quality.steps()
        {
            return Err(Refusal::InvalidSettings);
        }
        self.params.controls_with_coverage(coverage)
    }
}
/// Intent is attached to the exact owner's frame, separately from known weather.
/// No inference of geometry, environment or quality from a preset scalar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoveredFrame {
    pub frame: Frame,
    pub coverage: weather::CoverageScale,
}
impl CoveredFrame {
    pub const fn full(frame: Frame) -> Self {
        Self {
            frame,
            coverage: weather::CoverageScale::FULL,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum History {
    NoPrevious,
    Cut,
    Generation,
    Sequence,
    Camera,
    Weather,
    Settings,
    Clock,
    Reproject,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolve {
    pub current: Frame,
    pub previous: Option<Frame>,
    pub history: History,
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "fixed 408-byte frame admission value stays on stack; no per-frame heap allocation"
)]
pub enum Action {
    Original,
    Active(Resolve),
}

/// The producer supplies only the preceding successfully submitted active frame on the same serialized context. Off/empty/
/// invalid submissions, failed dispatch and resource/device recreation must erase this state.
/// Pure admission: no allocations, queries, bindings or dispatch on the Original path.
pub fn select(enabled: bool, current: Frame, preceding: Option<Frame>) -> Result<Action, Refusal> {
    Ok(
        match select_covered(
            enabled,
            CoveredFrame::full(current),
            preceding.map(CoveredFrame::full),
        )? {
            CoveredAction::Original => Action::Original,
            CoveredAction::Active(plan) => Action::Active(Resolve {
                current: plan.current.frame,
                previous: plan.previous.map(|p| p.frame),
                history: plan.history,
            }),
        },
    )
}
/// Sealed active admission retains effective coverage with both current and
/// actual preceding owner frames. Callers cannot retag a selected history.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoveredResolve {
    current: CoveredFrame,
    previous: Option<CoveredFrame>,
    history: History,
}
impl CoveredResolve {
    pub const fn current(self) -> CoveredFrame {
        self.current
    }
    pub const fn previous(self) -> Option<CoveredFrame> {
        self.previous
    }
    pub const fn history(self) -> History {
        self.history
    }
    pub fn march_constants(self) -> Result<[u8; weather::CONSTANT_BYTES], Refusal> {
        let current = self.current;
        current
            .frame
            .params
            .constants_with_coverage(current.frame.extent, current.coverage)
    }
    pub fn constants(self) -> Result<[u8; RESOLVE_BYTES], Refusal> {
        // Only a sealed, validated current/prior selection can encode history.
        encode_resolve(self.current.frame, self.previous.map(|p| p.frame))
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "fixed covered frame admission stays on stack; no per-frame heap allocation"
)]
pub enum CoveredAction {
    Original,
    Active(CoveredResolve),
}
/// Exactly the same native temporal rules, with the *actual effective* four
/// weather controls on the current and preceding admitted volume. Zero/FTZ
/// request is Original before optional world inputs or history are examined.
pub fn select_covered(
    enabled: bool,
    current: CoveredFrame,
    preceding: Option<CoveredFrame>,
) -> Result<CoveredAction, Refusal> {
    if !enabled || current.coverage.is_empty() {
        return Ok(CoveredAction::Original);
    }
    let controls = current.frame.validate_with_coverage(current.coverage)?;
    if current.frame.params.empty(controls) {
        return Ok(CoveredAction::Original);
    }
    let reason = match preceding {
        _ if current.frame.cut => History::Cut,
        None => History::NoPrevious,
        Some(p) => history_reason(current, controls, p),
    };
    Ok(CoveredAction::Active(CoveredResolve {
        current,
        previous: if reason == History::Reproject {
            preceding
        } else {
            None
        },
        history: reason,
    }))
}
fn history_reason(c: CoveredFrame, controls: [f32; 4], p: CoveredFrame) -> History {
    let (c, p_frame) = (c.frame, p.frame);
    if p_frame.generation != c.generation || p_frame.extent != c.extent {
        return History::Generation;
    }
    if p_frame.sequence.checked_add(1) != Some(c.sequence) {
        return History::Sequence;
    }
    let Ok(old_controls) = p_frame.validate_with_coverage(p.coverage) else {
        return History::Settings;
    };
    if p_frame.params.empty(old_controls) {
        return History::Weather;
    }
    let dt = c.params.cloud.time_seconds - p_frame.params.cloud.time_seconds;
    if !(0. ..=0.25).contains(&dt) {
        return History::Clock;
    }
    if length(sub(d(c.camera.origin), d(p_frame.camera.origin))) > 40.
        || dot(d(c.camera.forward), d(p_frame.camera.forward)) < 0.98
        || dot(d(c.camera.up), d(p_frame.camera.up)) < 0.98
        || c.camera.tan_half_fov != p_frame.camera.tan_half_fov
    {
        return History::Camera;
    }
    let mut same = c.params.cloud;
    same.origin = p_frame.params.cloud.origin;
    same.time_seconds = p_frame.params.cloud.time_seconds;
    if same != p_frame.params.cloud || c.quality != p_frame.quality {
        return History::Settings;
    }
    // Compare the resolved continuous controls, not arbitrary enum transitions. A small blend
    // is temporally admissible without reseeding, an abrupt weather jump is always fresh.
    if controls
        .into_iter()
        .zip(old_controls)
        .any(|(a, b)| (a - b).abs() > 0.02)
    {
        return History::Weather;
    }
    History::Reproject
}
impl Resolve {
    pub fn constants(self) -> Result<[u8; RESOLVE_BYTES], Refusal> {
        // Re-run admission; an externally fabricated Resolve cannot silently enable old history.
        let Action::Active(validated) = select(true, self.current, self.previous)? else {
            return Err(Refusal::InvalidSettings);
        };
        if self.previous.is_some() && validated.history != History::Reproject {
            return Err(Refusal::InvalidSettings);
        }
        encode_resolve(self.current, validated.previous)
    }
}
fn encode_resolve(c: Frame, previous: Option<Frame>) -> Result<[u8; RESOLVE_BYTES], Refusal> {
    let p = previous.unwrap_or(c);
    let dt = c.params.cloud.time_seconds - p.params.cloud.time_seconds;
    let weight = if previous.is_some() {
        HISTORY_WEIGHT
    } else {
        0.
    };
    let row = |v: [f32; 3], w: f32| [v[0], v[1], v[2], w];
    let rows = [
        row(c.camera.origin, 0.),
        row(p.camera.origin, p.camera.tan_half_fov[0]),
        row(p.camera.right, p.camera.tan_half_fov[1]),
        row(p.camera.up, weight),
        row(p.camera.forward, 0.),
        [
            c.params.cloud.wind[0] * dt,
            0.,
            c.params.cloud.wind[1] * dt,
            0.,
        ],
    ];
    let mut bytes = [0; RESOLVE_BYTES];
    let words = bytes.as_chunks_mut::<4>().0;
    for (dst, val) in words[..24].iter_mut().zip(rows.as_flattened()) {
        *dst = val.to_le_bytes();
    }
    for (dst, val) in
        words[24..]
            .iter_mut()
            .zip([c.extent[0], c.extent[1], u32::from(previous.is_some()), 0])
    {
        *dst = val.to_le_bytes();
    }
    Ok(bytes)
}

/// March oracle: independent f64 integration of optical depth and depth-weighted moment.
/// Returns the same geometric wire fields as u2. No positive centroid for empty density.
pub fn march_reference(
    params: weather::Parameters,
    ray: Ray,
    source: [f32; 4],
) -> Result<(Sample, [f64; 4]), Refusal> {
    march_reference_with_coverage(params, weather::CoverageScale::FULL, ray, source)
}
pub fn march_reference_with_coverage(
    params: weather::Parameters,
    coverage: weather::CoverageScale,
    ray: Ray,
    source: [f32; 4],
) -> Result<(Sample, [f64; 4]), Refusal> {
    let sample = weather::reference_with_coverage(params, coverage, ray, source)?;
    let controls = params.controls_with_coverage(coverage)?;
    if params.empty(controls) {
        return Ok((sample, [0., 0., 0., -1.]));
    }
    let Some((entry, exit)) = super::segment(params.cloud, ray) else {
        return Ok((sample, [0., 0., 0., -1.]));
    };
    let step = (exit - entry) / f64::from(params.cloud.steps);
    let mut tau = 0.;
    let mut moment = 0.;
    for i in 0..params.cloud.steps {
        let t = entry + (f64::from(i) + 0.5) * step;
        let point = std::array::from_fn(|j| {
            f64::from(params.cloud.origin[j]) + t * f64::from(ray.direction[j])
        });
        let optical = weather::density(params.cloud, controls, point) * step;
        tau += optical;
        moment += optical * t;
    }
    let mean = if tau > 1e-5 {
        (moment / tau).clamp(entry, exit)
    } else {
        0.
    };
    Ok((sample, [mean, entry, exit, f64::from(ray.opaque_distance)]))
}
#[derive(Clone, Copy, Debug)]
pub struct Layers<'a> {
    pub scatter: &'a [[f32; 4]],
    pub geometry: &'a [[f32; 4]],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    pub scatter_t: [f64; 4],
    pub color: [f64; 4],
    pub previous_pixel: Option<[u32; 2]>,
    /// GPU diagnostic reason: 0 no admission, 1 current invalid/opaque, 2 projection,
    /// 3 previous data/depth/optical mismatch, 4 reused.
    pub reason: u8,
}
fn geo_valid(g: [f32; 4]) -> bool {
    g.into_iter().all(f32::is_finite)
        && g[0] > 0.
        && g[1] >= 0.
        && g[0] >= g[1]
        && g[2] >= g[0]
        && g[2] > g[1]
        && g[3] >= g[2]
        && g[3] <= MAX_DISTANCE
}
fn pixel_index(extent: [u32; 2], pixel: [u32; 2]) -> usize {
    (pixel[1] * extent[0] + pixel[0]) as usize
}
fn current_color(
    source: [f32; 4],
    st: [f64; 4],
    previous_pixel: Option<[u32; 2]>,
    reason: u8,
) -> Resolved {
    Resolved {
        scatter_t: st,
        color: std::array::from_fn(|i| {
            if i == 3 {
                f64::from(source[3])
            } else {
                st[3] * f64::from(source[i]) + st[i]
            }
        }),
        previous_pixel,
        reason,
    }
}
/// Independent f64 reprojection/clamp oracle for fixture readback. The oracle can use the
/// *actual* fresh GPU march buffers to isolate resolve error; march is checked separately.
pub fn resolve_reference(
    plan: Resolve,
    pixel: [u32; 2],
    source: [f32; 4],
    rays: &[Ray],
    fresh: Layers<'_>,
    previous: Option<Layers<'_>>,
) -> Result<Resolved, Refusal> {
    plan.constants()?;
    resolve_reference_selected(
        plan.current,
        plan.previous,
        pixel,
        source,
        rays,
        fresh,
        previous,
    )
}
pub fn resolve_reference_covered(
    plan: CoveredResolve,
    pixel: [u32; 2],
    source: [f32; 4],
    rays: &[Ray],
    fresh: Layers<'_>,
    previous: Option<Layers<'_>>,
) -> Result<Resolved, Refusal> {
    plan.constants()?;
    resolve_reference_selected(
        plan.current.frame,
        plan.previous.map(|p| p.frame),
        pixel,
        source,
        rays,
        fresh,
        previous,
    )
}
fn resolve_reference_selected(
    c: Frame,
    prior: Option<Frame>,
    pixel: [u32; 2],
    source: [f32; 4],
    rays: &[Ray],
    fresh: Layers<'_>,
    previous: Option<Layers<'_>>,
) -> Result<Resolved, Refusal> {
    let count = (c.extent[0] * c.extent[1]) as usize;
    if pixel[0] >= c.extent[0]
        || pixel[1] >= c.extent[1]
        || rays.len() != count
        || fresh.scatter.len() != count
        || fresh.geometry.len() != count
        || previous.is_some_and(|p| p.scatter.len() != count || p.geometry.len() != count)
    {
        return Err(Refusal::InvalidViews);
    }
    let idx = pixel_index(c.extent, pixel);
    if !super::color_valid(source) || !super::color_valid(fresh.scatter[idx]) {
        return Err(Refusal::InvalidColor);
    }
    let st = fresh.scatter[idx].map(f64::from);
    let no = |reason| Ok(current_color(source, st, None, reason));
    let Some(p) = prior else {
        return no(0);
    };
    let old = previous.ok_or(Refusal::InvalidViews)?;
    let ray = rays[idx];
    let geom = fresh.geometry[idx];
    if ray.validate().is_err()
        || ray.opaque_distance != MAX_DISTANCE
        || !geo_valid(geom)
        || geom[3] != MAX_DISTANCE
        || fresh.scatter[idx][3] >= MAX_HISTORY_TRANSMITTANCE
    {
        return no(1);
    }
    let dt = f64::from(c.params.cloud.time_seconds - p.params.cloud.time_seconds);
    let wind = c.params.cloud.wind;
    let adv = [f64::from(wind[0]) * dt, 0., f64::from(wind[1]) * dt];
    let relative = std::array::from_fn(|i| {
        f64::from(c.camera.origin[i]) + f64::from(ray.direction[i]) * f64::from(geom[0])
            - adv[i]
            - f64::from(p.camera.origin[i])
    });
    let z = dot(relative, d(p.camera.forward));
    if z <= 0. {
        return no(2);
    }
    let uv = [
        0.5 + 0.5 * dot(relative, d(p.camera.right)) / (z * f64::from(p.camera.tan_half_fov[0])),
        0.5 - 0.5 * dot(relative, d(p.camera.up)) / (z * f64::from(p.camera.tan_half_fov[1])),
    ];
    if uv.into_iter().any(|v| !(0. ..1.).contains(&v)) {
        return no(2);
    }
    let prior = std::array::from_fn(|i| (uv[i] * f64::from(c.extent[i])).floor() as u32);
    let i = pixel_index(c.extent, prior);
    let history = old.scatter[i];
    let geometry = old.geometry[i];
    let expected = length(relative);
    if !super::color_valid(history)
        || !geo_valid(geometry)
        || geometry[3] != MAX_DISTANCE
        || history[3] >= MAX_HISTORY_TRANSMITTANCE
        || (expected - f64::from(geometry[0])).abs() > 2f64.max(0.025 * expected)
        || (history[3] - fresh.scatter[idx][3]).abs() > 0.15_f32
    {
        return no(3);
    }
    let mut lo = st;
    let mut hi = st;
    for y in pixel[1].saturating_sub(1)..=(pixel[1] + 1).min(c.extent[1] - 1) {
        for x in pixel[0].saturating_sub(1)..=(pixel[0] + 1).min(c.extent[0] - 1) {
            let j = pixel_index(c.extent, [x, y]);
            if rays[j].validate().is_err()
                || rays[j].opaque_distance != MAX_DISTANCE
                || fresh.geometry[j][3] != MAX_DISTANCE
                || !super::color_valid(fresh.scatter[j])
            {
                continue;
            }
            for k in 0..4 {
                let v = f64::from(fresh.scatter[j][k]);
                lo[k] = lo[k].min(v);
                hi[k] = hi[k].max(v);
            }
        }
    }
    let resolved = std::array::from_fn(|k| {
        st[k] * (1. - f64::from(HISTORY_WEIGHT))
            + f64::from(history[k]).clamp(lo[k], hi[k]) * f64::from(HISTORY_WEIGHT)
    });
    Ok(current_color(source, resolved, Some(prior), 4))
}

/// Validate native view descriptions used by a dedicated context. No caller-supplied aliases:
/// all input/output roles (including prior ping/pong images) have distinct actual identities.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pass {
    March,
    ResolveFresh,
    ResolveHistory,
}
pub fn validate_views(extent: [u32; 2], pass: Pass, views: &[super::View]) -> Result<(), Refusal> {
    let count = match pass {
        Pass::March => 5,
        Pass::ResolveFresh => 7,
        Pass::ResolveHistory => 9,
    };
    if !extent_valid(extent) || views.len() != count {
        return Err(Refusal::InvalidViews);
    }
    for (i, v) in views.iter().enumerate() {
        if v.extent != extent
            || v.format != super::ViewFormat::Rgba32Float
            || v.samples != 1
            || v.mip_level != 0
            || v.array_slice != 0
        {
            return Err(Refusal::InvalidViews);
        }
        if views[..i].iter().any(|a| a.resource == v.resource) {
            return Err(Refusal::AliasedViews);
        }
    }
    Ok(())
}
