//! P06.1b: authored weather controls for the owned cloud laboratory, not game weather data.
//! The existing CloudReference ABI and its homogeneous analytic witness remain unchanged.
use super::{Action, Ray, Refusal, Sample, Settings, View};

pub const CONSTANT_BYTES: usize = super::CONSTANT_BYTES + 16;

/// Laboratory shape endpoints, not names inferred from GTA or an external weather feed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Profile {
    Clear,
    Cumulus,
    Overcast,
    Storm,
}

impl Profile {
    /// Wire order: coverage threshold control, extinction gain, edge feather, vertical taper.
    /// Coverage is monotone in the mask threshold, not a measured screen/sky percentage.
    fn controls(self) -> [f32; 4] {
        match self {
            Self::Clear => [0., 0., 0.125, 0.25],
            Self::Cumulus => [0.375, 0.625, 0.1875, 0.21875],
            Self::Overcast => [0.875, 0.75, 0.125, 0.09375],
            Self::Storm => [1., 1., 0.1875, 0.15625],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blend {
    pub from: Profile,
    pub to: Profile,
    /// Explicit scripted progress in [0, 1]; no internal clock or seed mutation.
    pub fraction: f32,
}

impl Blend {
    pub const fn endpoint(profile: Profile) -> Self {
        Self {
            from: profile,
            to: profile,
            fraction: 0.,
        }
    }

    /// Interpolate the actual spatial/density controls, never two composited images.
    /// The shader receives these resolved binary32 values; the f64 oracle uses the same wire
    /// controls, but independently computes optical depth and scattering.
    pub fn controls(self) -> Result<[f32; 4], Refusal> {
        if !super::between(self.fraction, 0., 1.) {
            return Err(Refusal::InvalidSettings);
        }
        let from = self.from.controls();
        let to = self.to.controls();
        let resolved = match self.fraction {
            0. => from,
            1. => to,
            t => std::array::from_fn(|i| {
                (from[i] + (to[i] - from[i]) * t).clamp(from[i].min(to[i]), from[i].max(to[i]))
            }),
        };
        // Binary32 subnormals have no resolved optical effect in SM5 float arithmetic.
        // Canonicalize tiny nonnegative coverage/gain to zero before the host bypass decision.
        Ok(resolved.map(|x| if x < f32::MIN_POSITIVE { 0. } else { x }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parameters {
    pub cloud: Settings,
    pub weather: Blend,
}

impl Parameters {
    pub(super) fn controls(self) -> Result<[f32; 4], Refusal> {
        self.cloud.validate()?;
        self.weather.controls()
    }

    pub(super) fn empty(self, controls: [f32; 4]) -> bool {
        // Match the explicit SM5 binary32 operations, including the subtraction's
        // rounding to 1 and flush-to-zero of a subnormal peak extinction. All remaining
        // shape multipliers are in [0, 1]; a globally zero mask/peak needs no dispatch.
        let threshold = 1.0_f32 - controls[0];
        let peak = self.cloud.extinction_per_meter * controls[1];
        threshold == 1. || peak < f32::MIN_POSITIVE
    }

    /// New CloudWeatherReference b0: the unchanged 128-byte base followed by four
    /// little-endian binary32 weather controls at byte offset 128.
    pub fn constants(self, extent: [u32; 2]) -> Result<[u8; CONSTANT_BYTES], Refusal> {
        let controls = self.controls()?;
        let mut bytes = [0; CONSTANT_BYTES];
        bytes[..super::CONSTANT_BYTES].copy_from_slice(&self.cloud.constants(extent)?);
        for (dst, value) in bytes[super::CONSTANT_BYTES..]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(controls)
        {
            *dst = value.to_le_bytes();
        }
        Ok(bytes)
    }
}

/// Off ignores optional input descriptors and invalid optional settings. For enabled weather,
/// validate all settings before bypass; a globally empty binary32 coverage/peak extinction
/// needs no cloud resources, allocation, dispatch or copy. Individual rays may still be empty
/// in an admitted dispatch. As for v1, the native caller must own the source
/// object and construct real view descriptions, not infer game resources.
pub fn select(
    enabled: bool,
    params: Parameters,
    source: View,
    rays: View,
    output: View,
    scatter_t: View,
) -> Result<Action, Refusal> {
    if !enabled {
        return Ok(Action::Original);
    }
    let controls = params.controls()?;
    if params.empty(controls) {
        return Ok(Action::Original);
    }
    super::select(true, params.cloud, source, rays, output, scatter_t)
}

pub(super) fn density(settings: Settings, controls: [f32; 4], p: [f64; 3]) -> f64 {
    let [coverage, gain, feather, taper] = controls.map(f64::from);
    let q = super::advected_position(settings, p);
    // A broad, continuous horizontal lattice shapes the silhouette. Fixed lattice plane
    // separates it from the detail field without introducing another seed or moving phase.
    let broad = super::lattice_noise([q[0] * 0.25, 11., q[2] * 0.25], settings.seed);
    let mask = super::smooth((broad - (1. - coverage)) / feather);
    let vertical = super::vertical_weight(settings, p, taper);
    let detail = super::smooth((super::lattice_noise(q, settings.seed) - 0.2) / 0.6);
    let mix = f64::from(settings.variation);
    f64::from(settings.extinction_per_meter) * gain * mask * vertical * ((1. - mix) + mix * detail)
}

/// Independent f64 midpoint integration of the weather-modulated extinction field. A
/// homogeneous detail control does not remove its macro coverage or vertical shape.
pub fn reference(params: Parameters, ray: Ray, source: [f32; 4]) -> Result<Sample, Refusal> {
    let controls = params.controls()?;
    let homogeneous = params.empty(controls).then_some(0.);
    super::integrate(params.cloud, ray, source, homogeneous, |p| {
        density(params.cloud, controls, p)
    })
}
