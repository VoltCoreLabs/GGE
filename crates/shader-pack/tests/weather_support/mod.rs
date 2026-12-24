use gge_shader_pack::cloud::weather::{Blend, Parameters, Profile};

pub fn parameters(profile: Profile) -> Parameters {
    Parameters {
        cloud: gge_shader_pack::cloud::Settings {
            box_min: [-48., 0., 0.],
            box_max: [48., 10., 12.],
            variation: 0.6,
            ..crate::cloud_support::settings()
        },
        weather: Blend::endpoint(profile),
    }
}

/// Isolate the rounded mask threshold and the FTZ peak product. Each pair is
/// (globally empty, admitted); the other gate stays open.
pub fn precision_cutoffs() -> [(Parameters, Parameters); 2] {
    let half_ulp_at_one: f32 = 1. / 33_554_432.;
    let clear_to_storm = |fraction| Parameters {
        weather: Blend {
            from: Profile::Clear,
            to: Profile::Storm,
            fraction,
        },
        ..parameters(Profile::Storm)
    };
    let tie = clear_to_storm(half_ulp_at_one);
    let above = clear_to_storm(f32::from_bits(half_ulp_at_one.to_bits() + 1));
    let mut subnormal_peak = clear_to_storm(0.5);
    subnormal_peak.cloud.extinction_per_meter = f32::MIN_POSITIVE;
    let mut normal_peak = subnormal_peak;
    normal_peak.cloud.extinction_per_meter = 2. * f32::MIN_POSITIVE;
    [(tie, above), (subnormal_peak, normal_peak)]
}

/// The original review witness: both resolved controls are normal, but the
/// threshold rounds up and the peak product is subnormal.
pub fn tiny_normal_blend() -> Parameters {
    Parameters {
        weather: Blend {
            from: Profile::Clear,
            to: Profile::Storm,
            fraction: 2. * f32::MIN_POSITIVE,
        },
        ..parameters(Profile::Storm)
    }
}
