//! Test-only owned quality/appearance experiments, not production preset
//! catalog, runtime effect admission, measured FPS or GPU budget claims.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Profile {
    Natural,
    Performance,
    Balanced,
    Quality,
}
impl Profile {
    pub const ALL: [Self; 4] = [
        Self::Natural,
        Self::Performance,
        Self::Balanced,
        Self::Quality,
    ];
    pub const fn name(self) -> &'static str {
        match self {
            Self::Natural => "natural",
            Self::Performance => "performance",
            Self::Balanced => "balanced",
            Self::Quality => "quality",
        }
    }
    pub const fn tier(self) -> Tier {
        match self {
            Self::Performance => Tier::Low,
            Self::Natural | Self::Balanced => Tier::Balanced,
            Self::Quality => Tier::High,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Tier {
    Low,
    Balanced,
    High,
    Fixed,
}
impl Tier {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Balanced => "balanced",
            Self::High => "high",
            Self::Fixed => "fixed",
        }
    }
    const fn kernel(self) -> u32 {
        match self {
            Self::Low => 8,
            Self::Balanced => 16,
            Self::High => 32,
            Self::Fixed => 0,
        }
    }
    const fn steps(self) -> u32 {
        match self {
            Self::Low => 16,
            Self::Balanced => 32,
            Self::High => 64,
            Self::Fixed => 0,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Effect {
    Ao,
    Ssr,
    Diffuse,
    Contact,
    Fog,
    Water,
    Material,
    Weather,
    CloudShadow,
    HdrPost,
    CloudVolume,
}
impl Effect {
    pub const ALL: [Self; 11] = [
        Self::Ao,
        Self::Ssr,
        Self::Diffuse,
        Self::Contact,
        Self::Fog,
        Self::Water,
        Self::Material,
        Self::Weather,
        Self::CloudShadow,
        Self::HdrPost,
        Self::CloudVolume,
    ];
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ao => "g02-ao",
            Self::Ssr => "g05-ssr",
            Self::Diffuse => "g03-g04-diffuse",
            Self::Contact => "g06-contact",
            Self::Fog => "g07-fog",
            Self::Water => "g09-water",
            Self::Material => "g10-material",
            Self::Weather => "g11-weather",
            Self::CloudShadow => "g08-cloud-shadow",
            Self::HdrPost => "g01-hdr-post",
            Self::CloudVolume => "g08-cloud-volume",
        }
    }
}
/// Independent structural upper bounds per pixel on the explicitly named loops
/// in the original shader path. Not equivalent operations, GPU cycles, elapsed
/// time, VRAM or cross-effect aggregate work. Fixed arithmetic not counted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Bound {
    pub dispatches: u8,
    pub kernel_taps: u32,
    pub visibility_probes_per_tap: u32,
    pub rays: u32,
    pub march_steps_per_ray: u32,
    pub refinements_per_ray: u32,
    pub medium_intervals: u32,
    pub temporal_clamp_neighbors: u32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Plan {
    pub tier: Tier,
    pub primary: Option<f32>,
    pub secondary: Option<f32>,
    pub bound: Bound,
}
impl Profile {
    pub const fn plan(self, e: Effect) -> Option<Plan> {
        let tier = self.tier();
        let natural = matches!(self, Self::Natural);
        let full = if natural { 0.625 } else { 1. };
        let secondary = if natural { 0.75 } else { 1. };
        let mut b = Bound {
            dispatches: 1,
            kernel_taps: 0,
            visibility_probes_per_tap: 0,
            rays: 0,
            march_steps_per_ray: 0,
            refinements_per_ray: 0,
            medium_intervals: 0,
            temporal_clamp_neighbors: 0,
        };
        let (tier, primary, second) = match e {
            Effect::Ao => {
                b.dispatches = 3;
                b.kernel_taps = tier.kernel();
                b.temporal_clamp_neighbors = 9;
                (tier, Some(full), None)
            }
            Effect::Diffuse => {
                b.dispatches = 3;
                b.kernel_taps = tier.kernel();
                b.visibility_probes_per_tap = 3;
                b.temporal_clamp_neighbors = 9;
                (tier, Some(full), Some(secondary))
            }
            Effect::Ssr => {
                b.dispatches = 3;
                b.rays = 1;
                b.march_steps_per_ray = tier.steps();
                b.refinements_per_ray = 5;
                b.temporal_clamp_neighbors = 9;
                (tier, Some(full), None)
            }
            Effect::Contact => {
                b.dispatches = 3;
                b.rays = 1;
                b.march_steps_per_ray = tier.steps();
                b.refinements_per_ray = 4;
                b.temporal_clamp_neighbors = 9;
                (tier, Some(full), None)
            }
            Effect::Fog => {
                b.rays = 1;
                b.march_steps_per_ray = tier.steps();
                b.medium_intervals = 2;
                (tier, Some(full), None)
            }
            Effect::Water => {
                b.rays = 2;
                b.march_steps_per_ray = tier.steps();
                b.refinements_per_ray = 5;
                (tier, Some(secondary), Some(full))
            }
            Effect::CloudShadow => {
                b.rays = 1;
                b.march_steps_per_ray = tier.steps();
                (tier, Some(full), None)
            }
            Effect::Material => (Tier::Fixed, Some(full), None),
            Effect::Weather => (Tier::Fixed, None, None), // actual owner weather, no artificial strength or tier
            // Different HDR/HUD and cloud-volume harnesses; no matched profile
            // evidence is claimed here or substituted with this matrix.
            Effect::HdrPost | Effect::CloudVolume => return None,
        };
        Some(Plan {
            tier,
            primary,
            secondary: second,
            bound: b,
        })
    }
}
