use gge_shader_pack::cloud::{MAX_DISTANCE, Ray, Settings};

pub fn settings() -> Settings {
    Settings {
        origin: [0., 5., -8.],
        time_seconds: 0.,
        box_min: [-4., 0., 0.],
        extinction_per_meter: 0.125,
        box_max: [4., 10., 12.],
        variation: 0.,
        wind: [0.25, 0.],
        noise_scale: 0.25,
        sun_direction: [0., 0., 1.],
        anisotropy: 0.,
        sun_radiance: [3., 2., 1.],
        ambient: [0.1, 0.2, 0.3],
        steps: 64,
        seed: 0x1234_abcd,
    }
}
pub const SOURCE: [f32; 4] = [0.3, 0.5, 1.25, 0.625];

const BOUNDARY_X: f32 = f32::from_bits(0x3dcc_dd94);
/// (Admitted, rejected) at the upper and lower squared-length limits, with adjacent z bits.
/// The old f64 gate accepted the upper rejected vector and rejected the lower admitted one.
pub const UNIT_LENGTH_BOUNDARIES: [([f32; 3], [f32; 3]); 2] = [
    (
        [BOUNDARY_X, 0., f32::from_bits(0x3f7e_ba93)],
        [BOUNDARY_X, 0., f32::from_bits(0x3f7e_ba94)],
    ),
    (
        [BOUNDARY_X, 0., f32::from_bits(0x3f7e_b3fe)],
        [BOUNDARY_X, 0., f32::from_bits(0x3f7e_b3fd)],
    ),
];
pub fn ray() -> Ray {
    Ray {
        direction: [0., 0., 1.],
        opaque_distance: MAX_DISTANCE,
    }
}
