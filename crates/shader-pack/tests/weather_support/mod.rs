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
