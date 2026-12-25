#[path = "cloud_shadow_support/chart.rs"]
mod chart;
#[allow(
    dead_code,
    reason = "reuse exact independent geometry chart without native GPU"
)]
#[path = "ao_support/scene.rs"]
mod scene;
use gge_shader_pack::{
    Layout,
    ao::{self, Format, View},
    cloud::{
        self, Settings,
        temporal::{self, Camera, Quality},
        weather::{self, Blend, Parameters, Profile},
    },
    cloud_shadow::{self, Action, Error, Frame, Inputs, Planner, Proven, Role},
};
use std::num::NonZeroU64;
fn frame(
    seq: u64,
    generation: u64,
    e: [u32; 2],
    camera: [f32; 3],
    clock: u64,
    quality: Quality,
    weather: Blend,
) -> Frame {
    let geometry = scene::frame(seq, generation, e, camera, clock, ao::Quality::Low, false);
    let params = Parameters {
        cloud: Settings {
            origin: camera,
            time_seconds: (clock as f64 / 1e9) as f32,
            box_min: [-1.6, 2., 3.7],
            box_max: [1.6, 5., 6.4],
            extinction_per_meter: 0.65,
            variation: 0.65,
            wind: [0.85, 0.28],
            noise_scale: 0.45,
            sun_direction: [0., 1., 0.],
            anisotropy: 0.35,
            sun_radiance: [2., 1.5, 1.],
            ambient: [0.3, 0.4, 0.5],
            steps: quality.steps(),
            seed: 0x1234_5678,
        },
        weather,
    };
    Frame {
        geometry,
        volume: temporal::Frame {
            generation,
            sequence: seq,
            extent: e,
            camera: Camera {
                origin: camera,
                right: [1., 0., 0.],
                up: [0., 1., 0.],
                forward: [0., 0., 1.],
                tan_half_fov: geometry.projection.tan_half_fov,
            },
            params,
            quality,
            cut: false,
        },
        strength: 1.,
    }
}
fn inputs(f: Frame) -> Inputs {
    use Format::{DepthR32Float as D, Float4 as F};
    let p = |id, role, format| Proven {
        stamp: f.geometry.stamp,
        role,
        view: View {
            resource: NonZeroU64::new(id).unwrap(),
            format,
            extent: f.geometry.extent,
            samples: 1,
            mip: 0,
            slice: 0,
        },
    };
    Inputs {
        original: p(1, Role::Original, F),
        direct: p(2, Role::Direct, F),
        depth: p(3, Role::Depth, D),
        normal: p(4, Role::Normal, F),
        mask: p(5, Role::Mask, F),
    }
}
fn commit(p: &mut Planner, f: Frame) -> cloud_shadow::Work {
    let Action::Apply(w) = p.plan(true, f, Some(inputs(f))).unwrap() else {
        panic!("expected active")
    };
    p.commit(w).unwrap();
    w
}
#[test]
fn exact_cloud_b0_and_receiver_b1_global_off_clear_empty_horizon() {
    assert_eq!(
        Layout::CloudShadowLab.abi(),
        "gge.d3d11.cloud-shadow-lab.v1"
    );
    assert_eq!(
        Layout::CloudWeatherReference.abi(),
        "gge.d3d11.cloud-weather-reference.v1"
    );
    assert_eq!(Layout::CloudShadowLab.specs()[0].entry, "CSCloudShadow");
    assert_eq!(cloud_shadow::CLOUD_BYTES, 144);
    assert_eq!(cloud_shadow::RECEIVER_BYTES, 32);
    let f = |seq, weather| frame(seq, 1, scene::EXTENT, [0.; 3], 0, Quality::High, weather);
    let mut p = Planner::default();
    let a = f(1, Blend::endpoint(Profile::Storm));
    let w = commit(&mut p, a);
    let (b0, b1) = w.constants().unwrap();
    assert_eq!(b0, a.volume.params.constants(a.geometry.extent).unwrap());
    assert_eq!(&b1[16..20], &1f32.to_le_bytes());
    assert_eq!(&b1[20..], &[0; 12]);
    assert_eq!(p.plan(false, a, None), Err(Error::Stale));
    assert_eq!(p.committed(), Some(w));
    assert_eq!(
        p.plan(true, f(2, Blend::endpoint(Profile::Clear)), None),
        Ok(Action::Original)
    );
    let empty = f(
        3,
        Blend {
            from: Profile::Clear,
            to: Profile::Storm,
            fraction: 2. * f32::MIN_POSITIVE,
        },
    );
    assert_eq!(p.plan(true, empty, None), Ok(Action::Original));
    let mut below = f(4, Blend::endpoint(Profile::Storm));
    below.volume.params.cloud.sun_direction = [0., 0., 1.];
    assert_eq!(p.plan(true, below, None), Ok(Action::Original));
    let mut zero = f(5, Blend::endpoint(Profile::Storm));
    zero.strength = f32::from_bits(1);
    assert_eq!(p.plan(true, zero, None), Ok(Action::Original));
    assert_eq!(p.committed(), None);
}
#[test]
fn strict_same_cloud_geometry_clock_camera_quality_and_native_proofs() {
    let f = |seq| {
        frame(
            seq,
            1,
            scene::EXTENT,
            [0.; 3],
            1_000_000_000,
            Quality::High,
            Blend::endpoint(Profile::Storm),
        )
    };
    let mut p = Planner::default();
    let w = commit(&mut p, f(1));
    let mut x = f(2);
    x.volume.sequence = 99;
    assert_eq!(p.plan(true, x, Some(inputs(x))), Err(Error::StaleEvidence));
    assert_eq!(p.committed(), None);
    let mut x = f(3);
    x.volume.params.cloud.time_seconds = 2.;
    assert_eq!(p.plan(true, x, Some(inputs(x))), Err(Error::StaleEvidence));
    let mut x = f(4);
    x.volume.camera.origin[0] = 0.1;
    assert_eq!(p.plan(true, x, Some(inputs(x))), Err(Error::StaleEvidence));
    let mut x = f(5);
    x.volume.params.cloud.steps = 32;
    assert_eq!(
        p.plan(true, x, Some(inputs(x))),
        Err(Error::InvalidSettings)
    );
    let x = f(6);
    let mut i = inputs(x);
    i.mask.role = Role::Direct;
    assert_eq!(p.plan(true, x, Some(i)), Err(Error::StaleEvidence));
    let x = f(7);
    let mut i = inputs(x);
    i.normal.view.resource = i.original.view.resource;
    assert_eq!(p.plan(true, x, Some(i)), Err(Error::Aliased));
    let x = f(8);
    let new = commit(&mut p, x);
    assert_eq!(p.commit(w), Err(Error::Uncommitted));
    assert_eq!(p.committed(), Some(new));
}
#[test]
fn exact_existing_weather_reference_metric_ground_and_known_direct_only() {
    for quality in [Quality::Low, Quality::Balanced, Quality::High] {
        for (extent, camera) in [
            (scene::EXTENT, [0.; 3]),
            (scene::EXTENT, [0.1, 0.1, 0.1]),
            ([33, 25], [0.; 3]),
        ] {
            let f = frame(
                1,
                1,
                extent,
                camera,
                0,
                quality,
                Blend::endpoint(Profile::Storm),
            );
            let w = commit(&mut Planner::default(), f);
            let image = chart::chart(f);
            let truth = scene::pixels(f.geometry);
            let mut counts = [0usize; 3];
            for (i, p) in image.into_iter().enumerate() {
                let px = [i as u32 % extent[0], i as u32 / extent[0]];
                let out = cloud_shadow::evaluate(w, px, p).unwrap();
                assert_eq!(out.color[3], f64::from(p.base[3]));
                if p.mask[0] == 1. {
                    assert_eq!(out.diagnostic[0], 1.);
                    let world = cloud_shadow::world_position(f.geometry, px, p.depth).unwrap();
                    let expected = truth[i].point.unwrap();
                    assert!(
                        world
                            .into_iter()
                            .zip(expected)
                            .all(|(a, b)| (f64::from(a) - b).abs() < 0.00005)
                    );
                    if out.diagnostic[1] == 1. {
                        counts[0] += 1;
                        let mut params = f.volume.params;
                        params.cloud.origin = world;
                        let expected = weather::reference(
                            params,
                            cloud::Ray {
                                direction: params.cloud.sun_direction,
                                opaque_distance: cloud::MAX_DISTANCE,
                            },
                            [0.; 4],
                        )
                        .unwrap();
                        assert_eq!(out.optical[2], expected.transmittance);
                        assert_eq!(out.optical[3], f64::from(quality.steps()));
                        for k in 0..3 {
                            assert!(
                                (out.color[k]
                                    - (f64::from(p.base[k])
                                        - f64::from(p.direct[k]) * (1. - expected.transmittance)))
                                    .abs()
                                    < 1e-10
                            );
                        }
                    } else {
                        counts[1] += 1;
                        assert_eq!(out.color, p.base.map(f64::from));
                        assert_eq!(out.optical, [0., 0., 1., 0.]);
                    }
                } else {
                    counts[2] += 1;
                    assert_eq!(out.color, p.base.map(f64::from));
                    assert_eq!(out.diagnostic, [0.; 4]);
                }
            }
            assert!(
                counts.into_iter().all(|n| n > 0),
                "{quality:?}/{extent:?}/{camera:?} {counts:?}"
            );
        }
    }
}
#[test]
fn actual_weather_control_and_world_wind_change_only_receivers() {
    let f = |seq, clock, weather| {
        frame(
            seq,
            1,
            scene::EXTENT,
            [0.; 3],
            clock,
            Quality::High,
            weather,
        )
    };
    let storm = f(1, 0, Blend::endpoint(Profile::Storm));
    let w = commit(&mut Planner::default(), storm);
    let image = chart::chart(storm);
    let moved = f(2, 1_000_000_000, Blend::endpoint(Profile::Storm));
    let wind = commit(&mut Planner::default(), moved);
    let middle = f(
        3,
        0,
        Blend {
            from: Profile::Clear,
            to: Profile::Storm,
            fraction: 0.5,
        },
    );
    let half = commit(&mut Planner::default(), middle);
    let mut moved_count = 0;
    let mut softer = 0;
    let mut changed = 0;
    for (i, p) in image.into_iter().enumerate() {
        let px = [i as u32 % scene::EXTENT[0], i as u32 / scene::EXTENT[0]];
        let a = cloud_shadow::evaluate(w, px, p).unwrap();
        let b = cloud_shadow::evaluate(wind, px, p).unwrap();
        let c = cloud_shadow::evaluate(half, px, p).unwrap();
        if p.mask[0] == 1. {
            moved_count += usize::from((a.optical[2] - b.optical[2]).abs() > 0.001);
            softer += usize::from(c.optical[2] > a.optical[2] + 0.001);
            changed += usize::from(a.diagnostic[2] == 1.);
        } else {
            assert_eq!(a, b);
            assert_eq!(a, c);
        }
    }
    assert!(moved_count > 0 && softer > 0 && changed > 0);
}
#[test]
fn malformed_receiver_positive_condition_and_raw_base_preserved() {
    let f = frame(
        1,
        1,
        scene::EXTENT,
        [0.; 3],
        0,
        Quality::High,
        Blend::endpoint(Profile::Storm),
    );
    let w = commit(&mut Planner::default(), f);
    let image = chart::chart(f);
    let i = (0..image.len())
        .find(|&i| {
            cloud_shadow::evaluate(
                w,
                [i as u32 % scene::EXTENT[0], i as u32 / scene::EXTENT[0]],
                image[i],
            )
            .unwrap()
            .diagnostic[2]
                == 1.
        })
        .unwrap();
    let p = image[i];
    let px = [i as u32 % scene::EXTENT[0], i as u32 / scene::EXTENT[0]];
    let mut cases = Vec::new();
    let mut x = p;
    x.mask[3] = f32::from_bits(1);
    cases.push(x);
    x = p;
    x.mask[0] = 0.;
    cases.push(x);
    x = p;
    x.direct[0] = -f32::from_bits(1);
    cases.push(x);
    x = p;
    x.direct[0] = p.base[0] + 1.;
    cases.push(x);
    x = p;
    x.depth = 1.;
    cases.push(x);
    x = p;
    x.normal = [0.; 4];
    cases.push(x);
    x = p;
    x.normal = [0., -1., 0., 1.];
    cases.push(x);
    for bad in cases {
        let out = cloud_shadow::evaluate(w, px, bad).unwrap();
        assert_eq!(out.color, bad.base.map(f64::from));
        assert_eq!(out.optical, [0., 0., 1., 0.]);
        assert_eq!(out.diagnostic, [0.; 4]);
    }
    let mut x = p;
    x.mask = [0.; 4];
    x.base = [-0., f32::from_bits(1), 0., -0.];
    let out = cloud_shadow::evaluate(w, px, x).unwrap();
    assert_eq!(
        out.color.map(f64::to_bits),
        x.base.map(f64::from).map(f64::to_bits)
    );
}
#[test]
fn tilted_known_sun_and_moved_ground_keep_nonvacuous_shadow_and_miss() {
    for quality in [Quality::Low, Quality::Balanced, Quality::High] {
        let mut f = frame(
            1,
            1,
            scene::EXTENT,
            [0.; 3],
            1_010_000_000,
            quality,
            Blend::endpoint(Profile::Storm),
        );
        f.volume.params.cloud.sun_direction = [0.6, 0.8, 0.];
        let w = commit(&mut Planner::default(), f);
        let mut counts = [0usize; 3];
        for (i, p) in chart::chart(f).into_iter().enumerate() {
            let r = cloud_shadow::evaluate(
                w,
                [i as u32 % scene::EXTENT[0], i as u32 / scene::EXTENT[0]],
                p,
            )
            .unwrap();
            counts[0] += usize::from(r.diagnostic[1] == 1.);
            counts[1] += usize::from(r.diagnostic[2] == 1.);
            counts[2] += usize::from(r.diagnostic[0] == 1. && r.diagnostic[1] == 0.);
        }
        assert!(counts.into_iter().all(|n| n > 0), "{quality:?}: {counts:?}");
    }
}
