//! Portable weather admission, shape and independent radiometric tests; no game data.
#[allow(dead_code)]
mod cloud_support;
mod weather_support;

use cloud_support::{SOURCE, ray};
use gge_shader_pack::{
    Layout,
    cloud::{
        Action, Ray, Refusal,
        weather::{self, Blend, Parameters, Profile},
    },
    preview::{View, ViewFormat},
};
use std::num::NonZeroU64;
use weather_support::{parameters, precision_cutoffs, tiny_normal_blend};

fn blend(params: Parameters, from: Profile, to: Profile, fraction: f32) -> Parameters {
    Parameters {
        weather: Blend { from, to, fraction },
        ..params
    }
}

#[test]
fn explicit_profiles_and_additive_weather_wire_contract() {
    let endpoints = [
        (Profile::Clear, [0., 0., 0.125, 0.25]),
        (Profile::Cumulus, [0.375, 0.625, 0.1875, 0.21875]),
        (Profile::Overcast, [0.875, 0.75, 0.125, 0.09375]),
        (Profile::Storm, [1., 1., 0.1875, 0.15625]),
    ];
    assert_eq!(Layout::CloudReference.abi(), "gge.d3d11.cloud-reference.v1");
    assert_eq!(
        Layout::CloudWeatherReference.abi(),
        "gge.d3d11.cloud-weather-reference.v1"
    );
    let [spec] = Layout::CloudWeatherReference.specs() else {
        panic!("one separate weather compute program")
    };
    assert_eq!(
        (spec.source, spec.entry, spec.profile, spec.file),
        (
            "cloud_weather_cs.hlsl",
            "CSCloudWeatherReference",
            "cs_5_0",
            "cloud_weather_cs.dxbc"
        )
    );
    for (profile, expected) in endpoints {
        let p = parameters(profile);
        let wire = p.constants([8, 3]).unwrap();
        assert_eq!(wire.len(), 144);
        assert_eq!(&wire[..128], &p.cloud.constants([8, 3]).unwrap());
        assert_eq!(
            wire[128..]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|w| f32::from_le_bytes(*w))
                .collect::<Vec<_>>(),
            expected
        );
    }
    let middle = blend(
        parameters(Profile::Cumulus),
        Profile::Cumulus,
        Profile::Overcast,
        0.5,
    );
    assert_eq!(
        middle.weather.controls().unwrap(),
        [0.625, 0.6875, 0.15625, 0.15625]
    );
}

#[test]
fn weather_changes_spatial_occupancy_and_optical_depth_not_background_exposure() {
    // Same +Z geometry, path length and lighting. Fixed seed/aperture witnesses from opposite
    // columns of the lab: Cumulus leaves one clear and attenuates the other.
    let samples = |name| {
        [-24., 0.].map(|x| {
            let mut p = parameters(name);
            p.cloud.origin[0] = x;
            weather::reference(p, ray(), SOURCE).unwrap()
        })
    };
    let clear = samples(Profile::Clear);
    assert!(clear.iter().all(|p| {
        p.transmittance == 1. && p.scatter == [0.; 3] && p.color == SOURCE.map(f64::from)
    }));
    let cumulus = samples(Profile::Cumulus);
    assert_eq!(cumulus[0], clear[0]);
    assert!(cumulus[1].transmittance < 0.9);
    assert!(cumulus[1].scatter[0] > 0.);
    let overcast = samples(Profile::Overcast);
    let storm = samples(Profile::Storm);
    for i in 0..2 {
        assert!(overcast[i].transmittance < cumulus[i].transmittance - 0.05);
        assert!(storm[i].transmittance < overcast[i].transmittance - 0.05);
        assert!(storm[i].color.iter().all(|v| v.is_finite() && *v >= 0.));
        assert_eq!(storm[i].color[3], f64::from(SOURCE[3]));
    }
    // With no radiance from the medium, the unaffected column stays bit-exact and the cloud
    // column obeys Beer–Lambert on each RGB channel. This is not a global exposure control.
    let mut unlit = parameters(Profile::Cumulus);
    unlit.cloud.ambient = [0.; 3];
    unlit.cloud.sun_radiance = [0.; 3];
    let opaque = weather::reference(unlit, ray(), SOURCE).unwrap();
    assert_eq!(opaque.transmittance, cumulus[1].transmittance);
    assert_eq!(opaque.scatter, [0.; 3]);
    for (value, input) in opaque.color[..3].iter().zip(SOURCE) {
        assert_eq!(*value, f64::from(input) * opaque.transmittance);
    }
    unlit.cloud.origin[0] = -24.;
    assert_eq!(weather::reference(unlit, ray(), SOURCE).unwrap(), clear[0]);
}

#[test]
fn transitions_preserve_endpoints_and_replay_through_continuous_world_field() {
    let base = parameters(Profile::Cumulus);
    let from = Profile::Cumulus;
    let to = Profile::Overcast;
    let observe = |t| weather::reference(blend(base, from, to, t), ray(), SOURCE).unwrap();
    assert_eq!(
        observe(0.),
        weather::reference(base, ray(), SOURCE).unwrap()
    );
    assert_eq!(
        observe(1.),
        weather::reference(parameters(to), ray(), SOURCE).unwrap()
    );
    let center = observe(0.5);
    assert_eq!(observe(0.5), center, "same seed/clock must replay");
    assert!(observe(0.).transmittance > center.transmittance + 0.02);
    assert!(center.transmittance > observe(1.).transmittance + 0.02);
    for (a, b) in [(0., 0.0001), (0.499, 0.501), (0.9999, 1.)] {
        assert!((observe(a).transmittance - observe(b).transmittance).abs() < 0.01);
    }
    // Entering from zero coverage also fades continuously, rather than snapping to a new seed.
    let from_clear = |t| {
        weather::reference(
            blend(base, Profile::Clear, Profile::Storm, t),
            ray(),
            SOURCE,
        )
        .unwrap()
    };
    assert_eq!(from_clear(0.).transmittance, 1.);
    assert!((from_clear(0.0001).transmittance - 1.).abs() < 0.0001);
    assert!(from_clear(0.5).transmittance < 0.99);
    assert!((from_clear(0.9999).transmittance - from_clear(1.).transmittance).abs() < 0.01);

    let medium = blend(base, from, to, 0.5);
    let mut advanced = medium;
    advanced.cloud.time_seconds = 8.;
    let with_wind = weather::reference(advanced, ray(), SOURCE).unwrap();
    let mut translated = medium;
    translated.cloud.origin[0] = -2.;
    let moved_camera = weather::reference(translated, ray(), SOURCE).unwrap();
    assert!((with_wind.transmittance - moved_camera.transmittance).abs() < 1e-14);
    assert!((with_wind.transmittance - center.transmittance).abs() > 0.001);
    let mut still = advanced;
    still.cloud.wind = [0.; 2];
    assert_eq!(weather::reference(still, ray(), SOURCE).unwrap(), center);
}

#[test]
fn weather_preserves_foreground_and_finite_scene_alpha() {
    let p = parameters(Profile::Storm);
    let full = weather::reference(p, ray(), SOURCE).unwrap();
    let partial = weather::reference(
        p,
        Ray {
            opaque_distance: 10.,
            ..ray()
        },
        SOURCE,
    )
    .unwrap();
    assert!(full.transmittance < partial.transmittance && partial.transmittance < 1.);
    assert_eq!(partial.color[3], f64::from(SOURCE[3]));
    for distance in [0., 4., 8.] {
        let no_cloud = weather::reference(
            p,
            Ray {
                opaque_distance: distance,
                ..ray()
            },
            SOURCE,
        )
        .unwrap();
        assert_eq!(no_cloud.color, SOURCE.map(f64::from));
        assert_eq!(no_cloud.scatter, [0.; 3]);
        assert_eq!(no_cloud.transmittance, 1.);
    }
}

fn view(id: u64) -> View {
    View {
        resource: NonZeroU64::new(id).unwrap(),
        extent: [8, 3],
        format: ViewFormat::Rgba32Float,
        samples: 1,
        mip_level: 0,
        array_slice: 0,
    }
}

#[test]
fn precision_empty_mask_and_peak_bypass_before_dispatch() {
    let [src, rays, output, diag] = [view(1), view(2), view(3), view(4)];
    let bad = View {
        extent: [0, 0],
        ..src
    };
    let [(tie, above), (subnormal_peak, normal_peak)] = precision_cutoffs();
    let controls = |p: Parameters| p.weather.controls().unwrap();
    let threshold = |p| 1.0_f32 - controls(p)[0];
    let peak = |p: Parameters| p.cloud.extinction_per_meter * controls(p)[1];

    // Both mask inputs are normal with normal peak products. Only 1-coverage
    // rounds to 1 at the tie (round-to-nearest-even); the adjacent input opens it.
    assert!(controls(tie)[0].is_normal());
    assert!(peak(tie).is_normal() && peak(above).is_normal());
    assert_eq!(threshold(tie), 1.);
    assert_eq!(threshold(above).to_bits(), 1.0_f32.to_bits() - 1);

    // Independent peak-product underflow with normal inputs and an open mask.
    assert_eq!(threshold(subnormal_peak), 0.5);
    assert_eq!(threshold(normal_peak), 0.5);
    assert!(subnormal_peak.cloud.extinction_per_meter.is_normal());
    assert!(controls(subnormal_peak)[1].is_normal());
    assert!(peak(subnormal_peak).is_subnormal());
    assert_eq!(peak(normal_peak), f32::MIN_POSITIVE);

    let tiny = tiny_normal_blend();
    assert!(controls(tiny)[0].is_normal() && controls(tiny)[1].is_normal());
    assert_eq!(threshold(tiny), 1.);
    assert!(peak(tiny).is_subnormal());
    let clear = weather::reference(parameters(Profile::Clear), ray(), SOURCE).unwrap();
    for p in [tie, subnormal_peak, tiny] {
        assert_eq!(
            weather::select(true, p, bad, bad, bad, bad),
            Ok(Action::Original)
        );
        assert_eq!(weather::reference(p, ray(), SOURCE).unwrap(), clear);
    }
    for p in [above, normal_peak] {
        assert_eq!(
            weather::select(true, p, src, rays, output, diag),
            Ok(Action::Dispatch { groups: [1, 1, 1] })
        );
    }
}

#[test]
fn zero_off_and_malformed_inputs_are_fail_closed() {
    let [src, rays, output, diag] = [view(1), view(2), view(3), view(4)];
    let bad = View {
        extent: [0, 0],
        ..src
    };
    let clear = parameters(Profile::Clear);
    for p in [
        clear,
        blend(clear, Profile::Clear, Profile::Storm, 0.),
        blend(clear, Profile::Storm, Profile::Clear, 1.),
        blend(clear, Profile::Clear, Profile::Clear, 0.5),
        blend(clear, Profile::Clear, Profile::Storm, f32::from_bits(1)),
    ] {
        assert_eq!(
            weather::select(true, p, bad, bad, bad, bad),
            Ok(Action::Original)
        );
    }
    let mut dry_storm = parameters(Profile::Storm);
    dry_storm.cloud.extinction_per_meter = 0.;
    assert_eq!(
        weather::select(true, dry_storm, bad, bad, bad, bad),
        Ok(Action::Original)
    );
    dry_storm.cloud.extinction_per_meter = f32::from_bits(1);
    assert_eq!(
        weather::select(true, dry_storm, bad, bad, bad, bad),
        Ok(Action::Original)
    );
    let mut broken = clear;
    broken.cloud.steps = 0;
    assert_eq!(
        weather::select(true, broken, bad, bad, bad, bad),
        Err(Refusal::InvalidSettings)
    );
    for t in [-0.01, 1.01, f32::NAN, f32::INFINITY] {
        let invalid = blend(clear, Profile::Clear, Profile::Storm, t);
        assert_eq!(
            weather::select(false, invalid, bad, bad, bad, bad),
            Ok(Action::Original)
        );
        assert_eq!(
            weather::select(true, invalid, src, rays, output, diag),
            Err(Refusal::InvalidSettings)
        );
        assert_eq!(invalid.constants([8, 3]), Err(Refusal::InvalidSettings));
    }
    let storm = parameters(Profile::Storm);
    assert_eq!(
        weather::select(true, storm, src, rays, output, diag),
        Ok(Action::Dispatch { groups: [1, 1, 1] })
    );
    assert_eq!(
        weather::select(true, storm, src, rays, src, diag),
        Err(Refusal::AliasedViews)
    );
    assert_eq!(
        weather::select(true, storm, src, bad, output, diag),
        Err(Refusal::InvalidViews)
    );
    for ray in [
        Ray {
            direction: [0.; 3],
            ..ray()
        },
        Ray {
            opaque_distance: f32::NAN,
            ..ray()
        },
    ] {
        assert_eq!(
            weather::reference(storm, ray, SOURCE),
            Err(Refusal::InvalidRay)
        );
    }
}
