//! Bounded, stateless cloud-volume reference for GGE's own synthetic lab.
//! Inputs are world-space rays and an explicitly supplied opaque distance, not game depth.
use crate::preview::{View, ViewFormat};

pub mod multiple_scatter;
pub mod reduced;
pub mod self_shadow;
pub mod temporal;
pub mod weather;

pub const MAX_STEPS: u32 = 64;
pub const MAX_DISTANCE: f32 = 100_000.;
pub const CONSTANT_BYTES: usize = 128;
const MAX_COORD: f32 = 100_000.;
const MAX_RADIANCE: f32 = 10_000.;
const MAX_EXTENT: u32 = 4096;
const UNIT_LENGTH_SQUARED_TOLERANCE: f32 = 1e-4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub origin: [f32; 3],
    pub time_seconds: f32,
    pub box_min: [f32; 3],
    pub extinction_per_meter: f32,
    pub box_max: [f32; 3],
    /// 0 = analytic homogeneous medium, 1 = spatially varying cloud.
    pub variation: f32,
    /// Horizontal velocity in world-space metres per second, X and Z.
    pub wind: [f32; 2],
    pub noise_scale: f32,
    pub sun_direction: [f32; 3],
    pub anisotropy: f32,
    pub sun_radiance: [f32; 3],
    pub ambient: [f32; 3],
    pub steps: u32,
    pub seed: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    /// Unit direction from the camera; +Y up.
    pub direction: [f32; 3],
    /// Distance along the ray in metres, not D3D device depth. Sky uses MAX_DISTANCE.
    pub opaque_distance: f32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    InvalidSettings,
    InvalidRay,
    InvalidColor,
    InvalidViews,
    AliasedViews,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    /// The caller returns its actual upstream image. No resource creation, dispatch, or copy.
    Original,
    Dispatch {
        groups: [u32; 3],
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    /// Linear Rec.709 radiance contributed by the volume (premultiplied).
    pub scatter: [f64; 3],
    pub transmittance: f64,
    pub color: [f64; 4],
}

fn between(x: f32, min: f32, max: f32) -> bool {
    x.is_finite() && (min..=max).contains(&x)
}
fn bounded<const N: usize>(xs: [f32; N], min: f32, max: f32) -> bool {
    xs.into_iter().all(|x| between(x, min, max))
}
fn unit(v: [f32; 3]) -> bool {
    if !bounded(v, -1., 1.) {
        return false;
    }
    // Same ordered binary32 admission as precise SM5; the f64 oracle remains independent.
    let [x, y, z] = v;
    let length2 = (x * x + y * y) + z * z;
    (length2 - 1.).abs() <= UNIT_LENGTH_SQUARED_TOLERANCE
}
fn color_valid(c: [f32; 4]) -> bool {
    bounded([c[0], c[1], c[2]], 0., MAX_RADIANCE) && between(c[3], 0., 1.)
}
impl Settings {
    pub fn validate(self) -> Result<(), Refusal> {
        if !bounded(self.origin, -MAX_COORD, MAX_COORD)
            || !bounded(self.box_min, -MAX_COORD, MAX_COORD)
            || !bounded(self.box_max, -MAX_COORD, MAX_COORD)
            || self
                .box_min
                .into_iter()
                .zip(self.box_max)
                .any(|(a, b)| b - a < 0.01)
            || !between(self.time_seconds, 0., 10_000.)
            || !between(self.extinction_per_meter, 0., 1.)
            || !between(self.variation, 0., 1.)
            || !bounded(self.wind, -100., 100.)
            || !between(self.noise_scale, 1e-5, 1.)
            || !unit(self.sun_direction)
            || !between(self.anisotropy, -0.8, 0.8)
            || !bounded(self.sun_radiance, 0., 1_000.)
            || !bounded(self.ambient, 0., 1_000.)
            || !(1..=MAX_STEPS).contains(&self.steps)
        {
            return Err(Refusal::InvalidSettings);
        }
        Ok(())
    }
    /// Exactly seven float4 rows and one uint4 row, register b0. No implicit Rust layout.
    pub fn constants(self, extent: [u32; 2]) -> Result<[u8; CONSTANT_BYTES], Refusal> {
        self.validate()?;
        if !valid_extent(extent) {
            return Err(Refusal::InvalidViews);
        }
        let f = [
            [
                self.origin[0],
                self.origin[1],
                self.origin[2],
                self.time_seconds,
            ],
            [
                self.box_min[0],
                self.box_min[1],
                self.box_min[2],
                self.extinction_per_meter,
            ],
            [
                self.box_max[0],
                self.box_max[1],
                self.box_max[2],
                self.variation,
            ],
            [self.wind[0], 0., self.wind[1], self.noise_scale],
            [
                self.sun_direction[0],
                self.sun_direction[1],
                self.sun_direction[2],
                self.anisotropy,
            ],
            [
                self.sun_radiance[0],
                self.sun_radiance[1],
                self.sun_radiance[2],
                0.,
            ],
            [self.ambient[0], self.ambient[1], self.ambient[2], 0.],
        ];
        let mut bytes = [0; CONSTANT_BYTES];
        let words = bytes.as_chunks_mut::<4>().0;
        for (dst, val) in words[..28].iter_mut().zip(f.as_flattened()) {
            *dst = val.to_le_bytes();
        }
        for (dst, val) in words[28..]
            .iter_mut()
            .zip([extent[0], extent[1], self.steps, self.seed])
        {
            *dst = val.to_le_bytes();
        }
        Ok(bytes)
    }
}

fn valid_extent(extent: [u32; 2]) -> bool {
    extent.into_iter().all(|v| (1..=MAX_EXTENT).contains(&v))
}

/// This gate is private-lab policy, not proof of native ownership. The caller constructs the
/// descriptions from the four actual owned textures on its own device; no inferred game stage.
/// The off path ignores every optional cloud input, including those absent when disabled.
pub fn select(
    enabled: bool,
    settings: Settings,
    source: View,
    rays: View,
    output: View,
    scatter_t: View,
) -> Result<Action, Refusal> {
    if !enabled {
        return Ok(Action::Original);
    }
    settings.validate()?;
    let all = [source, rays, output, scatter_t];
    if !valid_extent(source.extent)
        || all.iter().any(|v| {
            v.extent != source.extent
                || v.format != ViewFormat::Rgba32Float
                || v.samples != 1
                || v.mip_level != 0
                || v.array_slice != 0
        })
    {
        return Err(Refusal::InvalidViews);
    }
    for (i, a) in all.iter().enumerate() {
        if all[..i].iter().any(|b| a.resource == b.resource) {
            return Err(Refusal::AliasedViews);
        }
    }
    Ok(Action::Dispatch {
        groups: [
            source.extent[0].div_ceil(8),
            source.extent[1].div_ceil(8),
            1,
        ],
    })
}

impl Ray {
    pub fn validate(self) -> Result<(), Refusal> {
        if !unit(self.direction) || !between(self.opaque_distance, 0., MAX_DISTANCE) {
            return Err(Refusal::InvalidRay);
        }
        Ok(())
    }
}

/// Clip to the box, forward half-line, and the first opaque surface. Parallel axes are
/// handled without reciprocals: subnormal directions are equivalent to zero at lab scale.
fn segment(settings: Settings, ray: Ray) -> Option<(f64, f64)> {
    let mut lo = 0f64;
    let mut hi = f64::from(ray.opaque_distance);
    for i in 0..3 {
        let o = f64::from(settings.origin[i]);
        let d = f64::from(ray.direction[i]);
        let a = f64::from(settings.box_min[i]);
        let b = f64::from(settings.box_max[i]);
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

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}
fn hash(cell: [i32; 3], seed: u32) -> f64 {
    // Integer lattice hash. Only unsigned wrapping is defined across CPU and SM5.
    let mut h = seed
        ^ (cell[0] as u32).wrapping_mul(0x9e37_79b9)
        ^ (cell[1] as u32).wrapping_mul(0x85eb_ca6b)
        ^ (cell[2] as u32).wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    f64::from(h >> 8) / 16_777_215.
}
fn advected_position(settings: Settings, mut p: [f64; 3]) -> [f64; 3] {
    p[0] -= f64::from(settings.wind[0]) * f64::from(settings.time_seconds);
    p[2] -= f64::from(settings.wind[1]) * f64::from(settings.time_seconds);
    p.map(|v| v * f64::from(settings.noise_scale))
}

fn lattice_noise(q: [f64; 3], seed: u32) -> f64 {
    let cell = q.map(|v| v.floor() as i32);
    let frac = std::array::from_fn::<_, 3, _>(|i| smooth(q[i] - f64::from(cell[i])));
    // Explicit eight-corner weighted sum rather than the shader's nested interpolation.
    let mut value = 0.;
    for mask in 0..8u32 {
        let c = std::array::from_fn(|i| cell[i] + ((mask >> i) & 1) as i32);
        let weight = (0..3)
            .map(|i| {
                if mask & (1 << i) != 0 {
                    frac[i]
                } else {
                    1. - frac[i]
                }
            })
            .product::<f64>();
        value += weight * hash(c, seed);
    }
    value
}

fn vertical_weight(settings: Settings, p: [f64; 3], width: f64) -> f64 {
    let height = (p[1] - f64::from(settings.box_min[1]))
        / (f64::from(settings.box_max[1]) - f64::from(settings.box_min[1]));
    smooth(height / width) * smooth((1. - height) / width)
}

fn density(settings: Settings, p: [f64; 3]) -> f64 {
    if settings.variation == 0. {
        return f64::from(settings.extinction_per_meter);
    }
    let value = lattice_noise(advected_position(settings, p), settings.seed);
    let vertical = vertical_weight(settings, p, 0.15);
    let field = vertical * smooth((value - 0.2) / 0.6);
    let variation = f64::from(settings.variation);
    f64::from(settings.extinction_per_meter) * ((1. - variation) + variation * field)
}

fn unchanged(source: [f32; 4]) -> Sample {
    Sample {
        scatter: [0.; 3],
        transmittance: 1.,
        color: source.map(f64::from),
    }
}

/// Independent f64 ground truth. Uniform density is integrated analytically; heterogeneous
/// density uses a prescribed midpoint quadrature. The source radiance of this single-scatter
/// reference is constant along a ray (no light shadow march), so integration reduces to Beer–
/// Lambert transmittance and its exact complementary weight.
pub fn reference(settings: Settings, ray: Ray, source: [f32; 4]) -> Result<Sample, Refusal> {
    let homogeneous =
        (settings.variation == 0.).then_some(f64::from(settings.extinction_per_meter));
    integrate(settings, ray, source, homogeneous, |p| density(settings, p))
}

fn integrate(
    settings: Settings,
    ray: Ray,
    source: [f32; 4],
    homogeneous: Option<f64>,
    extinction: impl Fn([f64; 3]) -> f64,
) -> Result<Sample, Refusal> {
    settings.validate()?;
    ray.validate()?;
    if !color_valid(source) {
        return Err(Refusal::InvalidColor);
    }
    let Some((entry, exit)) = segment(settings, ray) else {
        return Ok(unchanged(source));
    };
    if settings.extinction_per_meter == 0. || homogeneous == Some(0.) {
        return Ok(unchanged(source));
    }
    let length = exit - entry;
    let tau = if let Some(extinction) = homogeneous {
        length * extinction
    } else {
        let step = length / f64::from(settings.steps);
        (0..settings.steps)
            .map(|n| {
                let t = entry + (f64::from(n) + 0.5) * step;
                let p = std::array::from_fn(|i| {
                    f64::from(settings.origin[i]) + t * f64::from(ray.direction[i])
                });
                extinction(p) * step
            })
            .sum()
    };
    let t = (-tau).exp();
    let opacity = -(-tau).exp_m1();
    let mu = (0..3)
        .map(|i| f64::from(ray.direction[i]) * f64::from(settings.sun_direction[i]))
        .sum::<f64>()
        .clamp(-1., 1.);
    let g = f64::from(settings.anisotropy);
    // Observer direction is opposite the viewing ray; incident direction is opposite to-sun.
    let phase = (1. - g * g) / (4. * std::f64::consts::PI * (1. + g * g - 2. * g * mu).powf(1.5));
    let scatter = std::array::from_fn(|i| {
        opacity * (f64::from(settings.ambient[i]) + phase * f64::from(settings.sun_radiance[i]))
    });
    let color = std::array::from_fn(|i| {
        if i == 3 {
            f64::from(source[i])
        } else {
            t * f64::from(source[i]) + scatter[i]
        }
    });
    Ok(Sample {
        scatter,
        transmittance: t,
        color,
    })
}
