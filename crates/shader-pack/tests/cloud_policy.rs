//! Portable contract and independent analytical checks for the lab-only cloud model.
mod cloud_support;
use cloud_support::*;
use gge_shader_pack::{
    cloud::{self, Action, MAX_DISTANCE, MAX_STEPS, Ray, Refusal},
    preview::{View, ViewFormat},
};
use std::num::NonZeroU64;

#[test]
fn homogeneous_cloud_is_exact_beer_lambert_for_every_step_budget() {
    let expected_t = (-1.5f64).exp(); // 12 m at exactly 0.125 m^-1
    for steps in [1, 2, 7, MAX_STEPS] {
        let p = cloud::reference(
            cloud::Settings {
                steps,
                ..settings()
            },
            ray(),
            SOURCE,
        )
        .unwrap();
        assert!((p.transmittance - expected_t).abs() < 1e-14);
        for (i, &background) in SOURCE[..3].iter().enumerate() {
            let ambient = f64::from(settings().ambient[i]);
            let solar = f64::from(settings().sun_radiance[i]) / (4. * std::f64::consts::PI);
            let expected_scatter = (1. - expected_t) * (ambient + solar);
            assert!((p.scatter[i] - expected_scatter).abs() < 1e-14);
            assert!(
                (p.color[i] - (f64::from(background) * expected_t + expected_scatter)).abs()
                    < 1e-14
            );
        }
        assert_eq!(p.color[3], f64::from(SOURCE[3]));
    }
}

#[test]
fn forward_box_clip_preserves_opaque_foreground_and_handles_grazing() {
    let s = settings();
    let clear = cloud::reference(
        cloud::Settings {
            extinction_per_meter: 0.,
            ..s
        },
        ray(),
        SOURCE,
    )
    .unwrap();
    assert_eq!(clear.transmittance, 1.);
    assert_eq!(clear.scatter, [0.; 3]);
    assert_eq!(clear.color, SOURCE.map(f64::from));
    for distance in [0., 4., 8.] {
        assert_eq!(
            cloud::reference(
                s,
                Ray {
                    opaque_distance: distance,
                    ..ray()
                },
                SOURCE
            )
            .unwrap(),
            clear
        );
    }
    for direction in [[0., 0., -1.], [1., 0., 0.], [0., 1., 0.]] {
        assert_eq!(
            cloud::reference(s, Ray { direction, ..ray() }, SOURCE).unwrap(),
            clear
        );
    }
    for x in [4.001, -4.001] {
        let outside = cloud::Settings {
            origin: [x, 5., -8.],
            ..s
        };
        assert_eq!(cloud::reference(outside, ray(), SOURCE).unwrap(), clear);
        let almost_parallel = Ray {
            direction: [f32::from_bits(1), 0., 1.],
            ..ray()
        };
        assert_eq!(
            cloud::reference(outside, almost_parallel, SOURCE).unwrap(),
            clear
        );
    }
    // Eye on a box face, and a camera inside the volume, have finite positive intervals.
    let face = cloud::Settings {
        origin: [4., 5., -8.],
        ..s
    };
    assert_eq!(
        cloud::reference(face, ray(), SOURCE).unwrap(),
        cloud::reference(s, ray(), SOURCE).unwrap()
    );
    let inside = cloud::Settings {
        origin: [0., 5., 3.],
        ..s
    };
    assert!(
        (cloud::reference(inside, ray(), SOURCE)
            .unwrap()
            .transmittance
            - (-9f64 / 8.).exp())
        .abs()
            < 1e-14
    );
    let clipped = cloud::reference(
        s,
        Ray {
            opaque_distance: 10.,
            ..ray()
        },
        SOURCE,
    )
    .unwrap();
    assert!((clipped.transmittance - (-0.25f64).exp()).abs() < 1e-14);
    assert_eq!(
        cloud::reference(
            s,
            Ray {
                opaque_distance: 8.,
                ..ray()
            },
            SOURCE
        )
        .unwrap(),
        clear
    );
    assert!(
        cloud::reference(
            s,
            Ray {
                opaque_distance: 8.00001,
                ..ray()
            },
            SOURCE
        )
        .unwrap()
        .transmittance
            < 1.
    );
}

#[test]
fn wind_advects_world_density_not_camera_or_screen_space() {
    let mut s = settings();
    s.variation = 1.;
    s.extinction_per_meter = 0.4;
    let at0 = cloud::reference(s, ray(), SOURCE).unwrap();
    let at8 = cloud::reference(
        cloud::Settings {
            time_seconds: 8.,
            ..s
        },
        ray(),
        SOURCE,
    )
    .unwrap();
    assert_eq!(
        at8,
        cloud::reference(
            cloud::Settings {
                time_seconds: 8.,
                ..s
            },
            ray(),
            SOURCE
        )
        .unwrap()
    );
    let translated = cloud::reference(
        cloud::Settings {
            origin: [-2., 5., -8.],
            ..s
        },
        ray(),
        SOURCE,
    )
    .unwrap();
    assert!((at8.transmittance - translated.transmittance).abs() < 1e-14);
    assert!(
        (at8.transmittance - at0.transmittance).abs() > 1e-3,
        "wind witness must visibly change optical depth"
    );
    let stationary = cloud::Settings {
        wind: [0., 0.],
        ..s
    };
    assert_eq!(
        cloud::reference(stationary, ray(), SOURCE).unwrap(),
        cloud::reference(
            cloud::Settings {
                time_seconds: 8.,
                ..stationary
            },
            ray(),
            SOURCE
        )
        .unwrap()
    );
    let other_seed = cloud::reference(
        cloud::Settings {
            seed: s.seed ^ 0xa51e,
            ..s
        },
        ray(),
        SOURCE,
    )
    .unwrap();
    assert!((other_seed.transmittance - at0.transmittance).abs() > 1e-3);
}

#[test]
fn anisotropic_phase_is_bounded_and_forward_scattering_witness() {
    let mut s = settings();
    s.anisotropy = 0.8;
    let toward = cloud::reference(s, ray(), SOURCE).unwrap();
    let away = cloud::reference(
        cloud::Settings {
            sun_direction: [0., 0., -1.],
            ..s
        },
        ray(),
        SOURCE,
    )
    .unwrap();
    assert_eq!(toward.transmittance, away.transmittance);
    assert!(toward.scatter[0] > 30. * away.scatter[0]);
    let extreme = cloud::Settings {
        origin: [0., 0., -50_000.],
        box_min: [-5., -5., -49_000.],
        box_max: [5., 5., 49_000.],
        extinction_per_meter: 1.,
        ambient: [1_000.; 3],
        sun_radiance: [1_000.; 3],
        ..s
    };
    let result = cloud::reference(extreme, ray(), [10_000., 10_000., 10_000., 1.]).unwrap();
    assert_eq!(result.transmittance, 0.);
    assert!(
        result
            .color
            .iter()
            .chain(&result.scatter)
            .all(|x| x.is_finite() && *x >= 0.)
    );
}

#[test]
fn binary32_unit_gate_agrees_at_both_admission_boundaries() {
    for (inside, outside) in UNIT_LENGTH_BOUNDARIES {
        let s = cloud::Settings {
            sun_direction: inside,
            ..settings()
        };
        let through_volume = Ray {
            direction: inside,
            ..ray()
        };
        let sample = cloud::reference(s, through_volume, SOURCE).unwrap();
        assert!(sample.transmittance < 0.5 && sample.scatter[0] > 0.);
        assert_eq!(
            cloud::reference(
                s,
                Ray {
                    direction: outside,
                    ..ray()
                },
                SOURCE,
            ),
            Err(Refusal::InvalidRay)
        );
        assert_eq!(
            cloud::Settings {
                sun_direction: outside,
                ..s
            }
            .constants([8, 3]),
            Err(Refusal::InvalidSettings)
        );
    }
}

#[test]
fn invalid_settings_rays_and_color_fail_before_submission() {
    let base = settings();
    for invalid in [
        cloud::Settings {
            origin: [f32::NAN, 0., 0.],
            ..base
        },
        cloud::Settings {
            box_min: base.box_max,
            ..base
        },
        cloud::Settings {
            time_seconds: -1.,
            ..base
        },
        cloud::Settings {
            extinction_per_meter: f32::INFINITY,
            ..base
        },
        cloud::Settings {
            variation: 1.01,
            ..base
        },
        cloud::Settings {
            wind: [101., 0.],
            ..base
        },
        cloud::Settings {
            noise_scale: 0.,
            ..base
        },
        cloud::Settings {
            sun_direction: [1.; 3],
            ..base
        },
        cloud::Settings {
            anisotropy: 1.,
            ..base
        },
        cloud::Settings {
            ambient: [-1.; 3],
            ..base
        },
        cloud::Settings { steps: 0, ..base },
        cloud::Settings {
            steps: MAX_STEPS + 1,
            ..base
        },
    ] {
        assert_eq!(invalid.validate(), Err(Refusal::InvalidSettings));
        assert_eq!(invalid.constants([16, 3]), Err(Refusal::InvalidSettings));
    }
    for invalid in [
        Ray {
            direction: [0.; 3],
            ..ray()
        },
        Ray {
            direction: [f32::NAN, 0., 1.],
            ..ray()
        },
        Ray {
            opaque_distance: -1.,
            ..ray()
        },
        Ray {
            opaque_distance: MAX_DISTANCE + 1.,
            ..ray()
        },
        Ray {
            opaque_distance: f32::INFINITY,
            ..ray()
        },
    ] {
        assert_eq!(
            cloud::reference(base, invalid, SOURCE),
            Err(Refusal::InvalidRay)
        );
    }
    for invalid in [
        [f32::NAN, 0., 0., 1.],
        [-1., 0., 0., 1.],
        [1., 1., 1., 1.1],
        [10_001., 0., 0., 1.],
    ] {
        assert_eq!(
            cloud::reference(base, ray(), invalid),
            Err(Refusal::InvalidColor)
        );
    }
}

fn texture(id: u64) -> View {
    View {
        resource: NonZeroU64::new(id).unwrap(),
        format: ViewFormat::Rgba32Float,
        extent: [17, 9],
        samples: 1,
        mip_level: 0,
        array_slice: 0,
    }
}
#[test]
fn off_never_schedules_and_enabled_requires_four_distinct_exact_views() {
    let s = settings();
    let [src, rays, dst, diag] = [texture(1), texture(2), texture(3), texture(4)];
    assert_eq!(
        cloud::select(true, s, src, rays, dst, diag),
        Ok(Action::Dispatch { groups: [3, 2, 1] })
    );
    let bad = View {
        extent: [0, 0],
        ..src
    };
    let bad_settings = cloud::Settings { steps: 0, ..s };
    assert_eq!(
        cloud::select(false, bad_settings, bad, bad, bad, bad),
        Ok(Action::Original)
    );
    for b in [
        View {
            format: ViewFormat::Rgba8Unorm,
            ..dst
        },
        View {
            extent: [17, 10],
            ..dst
        },
        View {
            mip_level: 1,
            ..dst
        },
        View {
            array_slice: 1,
            ..dst
        },
        View { samples: 4, ..dst },
    ] {
        assert_eq!(
            cloud::select(true, s, src, rays, b, diag),
            Err(Refusal::InvalidViews)
        );
    }
    for (a, b, c, d) in [
        (src, src, dst, diag),
        (src, rays, src, diag),
        (src, rays, dst, src),
        (src, rays, rays, diag),
        (src, rays, dst, rays),
        (src, rays, dst, dst),
    ] {
        assert_eq!(
            cloud::select(true, s, a, b, c, d),
            Err(Refusal::AliasedViews)
        );
    }
}

#[test]
fn register_rows_and_integer_words_are_exact_not_rust_layout() {
    let s = settings();
    let constants = s.constants([17, 9]).unwrap();
    assert_eq!(constants.len(), cloud::CONSTANT_BYTES);
    let f: Vec<f32> = constants[..112]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    assert_eq!(
        f,
        vec![
            0., 5., -8., 0., -4., 0., 0., 0.125, 4., 10., 12., 0., 0.25, 0., 0., 0.25, 0., 0., 1.,
            0., 3., 2., 1., 0., 0.1, 0.2, 0.3, 0.
        ]
    );
    assert_eq!(
        constants[112..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect::<Vec<_>>(),
        vec![17, 9, 64, 0x1234_abcd]
    );
    assert_eq!(s.constants([0, 9]), Err(Refusal::InvalidViews));
    assert_eq!(s.constants([4097, 9]), Err(Refusal::InvalidViews));
}
