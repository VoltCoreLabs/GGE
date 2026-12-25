#[path = "water_support/chart.rs"]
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
    water::{self, Action, Error, Frame, Inputs, Light, Planner, Proven, Quality, Role, Settings},
    weather_light::{self as wl, SECOND_NS, Weather},
};
use std::num::NonZeroU64;
fn frame(seq: u64, t: u64, weather: Option<Weather>, q: Quality) -> Frame {
    Frame {
        weather: wl::Frame {
            geometry: scene::frame(
                seq,
                1,
                scene::EXTENT,
                [0.; 3],
                t * SECOND_NS,
                ao::Quality::Low,
                false,
            ),
            solar_ns: 12 * 3600 * SECOND_NS,
            target: weather,
            duration_ns: 10 * SECOND_NS,
        },
        settings: Settings {
            water_strength: 1.,
            wetness_strength: 1.,
            max_distance: 10.,
            thickness: 0.35,
            absorption: [0.18, 0.08, 0.035],
            quality: q,
        },
        light: Light {
            to_sun: [0., 0.8, -0.6],
            radiance: [2., 1.5, 1.],
        },
    }
}
fn inputs(f: Frame) -> Inputs {
    use Format::{DepthR32Float as D, Float4 as F};
    let p = |id, role, format| Proven {
        stamp: f.weather.geometry.stamp,
        role,
        view: View {
            resource: NonZeroU64::new(id).unwrap(),
            format,
            extent: f.weather.geometry.extent,
            samples: 1,
            mip: 0,
            slice: 0,
        },
    };
    Inputs {
        original: p(1, Role::Original, F),
        surface_depth: p(2, Role::SurfaceDepth, D),
        surface_normal: p(3, Role::SurfaceNormal, F),
        material: p(4, Role::Material, F),
        diffuse: p(5, Role::Diffuse, F),
        background_depth: p(6, Role::BackgroundDepth, D),
        background_normal: p(7, Role::BackgroundNormal, F),
        background_color: p(8, Role::BackgroundColor, F),
    }
}
fn commit(p: &mut Planner, f: Frame) -> water::Work {
    let Action::Apply(w) = p.plan(true, f, Some(inputs(f))).unwrap() else {
        panic!("expected active")
    };
    p.commit(w).unwrap();
    w
}
#[test]
fn additive_exact_abi_and_zero_known_weather_retains_ramp() {
    assert_eq!(Layout::WaterOwnedLab.abi(), "gge.d3d11.water-owned-lab.v1");
    assert_eq!(Layout::LitWater.abi(), "gge.d3d11.lit-water.v1");
    assert_eq!(Layout::WaterOwnedLab.specs()[0].entry, "CSWaterWetness");
    assert_eq!(water::CONSTANT_BYTES, 96);
    let mut p = Planner::default();
    let f = |seq, t, target| {
        let mut f = frame(seq, t, Some(target), Quality::High);
        f.settings.water_strength = 0.;
        f
    };
    let dry = f(1, 0, Weather::Clear);
    assert_eq!(p.plan(true, dry, Some(inputs(dry))), Ok(Action::Original));
    assert_eq!(p.committed(), None);
    let rain = f(2, 1, Weather::Rain);
    assert_eq!(p.plan(true, rain, Some(inputs(rain))), Ok(Action::Original));
    let mid = commit(&mut p, f(3, 6, Weather::Rain));
    assert_eq!(mid.progress(), 0.5);
    assert_eq!(mid.wetness(), 0.375);
    let repeat = commit(&mut p, f(4, 6, Weather::Rain));
    assert_eq!(repeat.wetness(), mid.wetness());
    let interrupt = commit(&mut p, f(5, 6, Weather::Storm));
    assert_eq!(interrupt.wetness(), mid.wetness());
    assert_eq!(interrupt.progress(), 0.);
    let end = commit(&mut p, f(6, 16, Weather::Storm));
    assert_eq!(end.wetness(), 1.);
    let wire = end.constants();
    assert_eq!(&wire[88..92], &64u32.to_le_bytes());
    assert_eq!(&wire[92..96], &5u32.to_le_bytes());
    assert_eq!(p.plan(true, rain, Some(inputs(rain))), Err(Error::Stale));
    assert_eq!(p.committed(), Some(end));
    let mut bad = f(7, 17, Weather::Rain);
    bad.light.radiance[0] = -f32::from_bits(1);
    assert_eq!(
        p.plan(true, bad, Some(inputs(bad))),
        Err(Error::InvalidSettings)
    );
    assert_eq!(p.committed(), None);
    let resumed = commit(&mut p, f(8, 18, Weather::Snow));
    assert_eq!(resumed.wetness(), water::weather_wetness(Weather::Snow));
}
#[test]
fn quality_actual_water_hits_misses_dry_and_wet_radiance() {
    for q in [Quality::Low, Quality::Balanced, Quality::High] {
        let f = frame(1, 0, Some(Weather::Rain), q);
        let w = commit(&mut Planner::default(), f);
        let g = f.weather.geometry;
        let image = chart::chart(g);
        let mut counts = [0usize; 5];
        let mut clear_f = f;
        clear_f.weather.target = Some(Weather::Clear);
        let clear = commit(&mut Planner::default(), clear_f);
        for (i, p) in image.iter().enumerate() {
            let px = [i as u32 % g.extent[0], i as u32 / g.extent[0]];
            let out = water::evaluate(w, px, &image).unwrap();
            let dry = water::evaluate(clear, px, &image).unwrap();
            assert_eq!(out.color[3], f64::from(p.original[3]));
            assert!(
                out.color
                    .into_iter()
                    .all(|x| x.is_finite() && (0. ..=64.).contains(&x))
            );
            if p.material[0] == 3. {
                if out.diagnostic[3] == 1. {
                    counts[0] += 1;
                    assert_eq!(out.diagnostic[0], 3.);
                    assert_eq!(out, dry, "water independent of rain coefficient");
                    assert!(out.diagnostic[2] <= f64::from((q.steps() + 7) * 2));
                    let hit = |v: [f64; 4]| {
                        image[(v[1] as u32 * g.extent[0] + v[0] as u32) as usize].back_color
                    };
                    let r = hit(out.reflection);
                    let t = hit(out.transmission);
                    let fresnel = out.diagnostic[1];
                    assert!((0.02..=1.).contains(&fresnel));
                    for k in 0..3 {
                        let expected = f64::from(r[k]) * fresnel
                            + f64::from(t[k])
                                * (1. - fresnel)
                                * (-f64::from(f.settings.absorption[k]) * out.transmission[3])
                                    .exp();
                        assert!((out.color[k] - expected).abs() < 1e-10);
                    }
                } else {
                    counts[1] += 1;
                    assert_eq!(out.color, p.original.map(f64::from));
                    assert_eq!(out.reflection, [0.; 4]);
                    assert_eq!(out.transmission, [0.; 4]);
                }
            } else if out.diagnostic[0] == 2. {
                counts[2] += 1;
                assert_eq!(dry.color, p.original.map(f64::from));
                assert_ne!(out.color, dry.color);
            } else {
                counts[if p.material[0] == 1. { 3 } else { 4 }] += 1;
                assert_eq!(out.color, p.original.map(f64::from));
            }
        }
        assert!(counts.into_iter().all(|n| n > 0), "{q:?} {counts:?}");
    }
}
#[test]
fn owned_wrong_role_alias_and_zero_controls_refuse_or_no_work() {
    let mut p = Planner::default();
    let mut f = frame(1, 0, Some(Weather::Rain), Quality::High);
    f.settings.water_strength = f32::from_bits(1);
    f.settings.wetness_strength = 0.;
    assert_eq!(p.plan(true, f, None), Ok(Action::Original));
    f = frame(2, 1, Some(Weather::Rain), Quality::High);
    let mut i = inputs(f);
    i.material.role = Role::Diffuse;
    assert_eq!(p.plan(true, f, Some(i)), Err(Error::StaleEvidence));
    f = frame(3, 1, Some(Weather::Rain), Quality::High);
    let mut i = inputs(f);
    i.background_color.view.resource = i.original.view.resource;
    assert_eq!(p.plan(true, f, Some(i)), Err(Error::Aliased));
    f = frame(4, 1, Some(Weather::Rain), Quality::High);
    let Action::Apply(w) = p.plan(true, f, Some(inputs(f))).unwrap() else {
        panic!()
    };
    f = frame(5, 1, Some(Weather::Clear), Quality::High);
    let resumed = commit(&mut p, f);
    assert_eq!(resumed.wetness(), 0.);
    assert_eq!(p.commit(w), Err(Error::Uncommitted));
}
#[test]
fn positive_water_and_wettable_reject_missing_or_malformed_source() {
    let f = frame(1, 0, Some(Weather::Storm), Quality::High);
    let w = commit(&mut Planner::default(), f);
    let g = f.weather.geometry;
    let mut image = chart::chart(g);
    let locate = |class| {
        (0..image.len())
            .find(|&i| {
                water::evaluate(w, [i as u32 % g.extent[0], i as u32 / g.extent[0]], &image)
                    .unwrap()
                    .diagnostic[0]
                    == class
            })
            .unwrap()
    };
    let wi = locate(3.);
    let li = locate(2.);
    let px = |i: usize| [i as u32 % g.extent[0], i as u32 / g.extent[0]];
    let water_src = image[wi];
    let land = image[li];
    for m in [
        [3., f32::from_bits(1), 0., 1.],
        [3., 0., 0., f32::from_bits(1)],
        [0., 0., 0., 1.],
    ] {
        image[wi].material = m;
        assert_eq!(
            water::evaluate(w, px(wi), &image).unwrap().color,
            water_src.original.map(f64::from)
        );
    }
    image[wi] = water_src;
    image[wi].depth = water_src.back_depth;
    assert_eq!(
        water::evaluate(w, px(wi), &image).unwrap().diagnostic,
        [0.; 4]
    );
    image[wi] = water_src;
    let valid = water::evaluate(w, px(wi), &image).unwrap();
    let hit = (valid.reflection[1] as u32 * g.extent[0] + valid.reflection[0] as u32) as usize;
    let old = image[hit].back_normal;
    image[hit].back_normal = [0.; 4];
    assert_eq!(
        water::evaluate(w, px(wi), &image).unwrap().color,
        water_src.original.map(f64::from)
    );
    image[hit].back_normal = old;
    image[li].diffuse = [land.original[0] + 1., 0., 0., 0.];
    assert_eq!(
        water::evaluate(w, px(li), &image).unwrap().color,
        land.original.map(f64::from)
    );
    image[li] = land;
    image[li].diffuse[0] = -f32::from_bits(1);
    assert_eq!(
        water::evaluate(w, px(li), &image).unwrap().diagnostic,
        [0.; 4]
    );
    image[li] = land;
    image[li].back_color[0] += 0.125;
    assert_eq!(
        water::evaluate(w, px(li), &image).unwrap().diagnostic,
        [0.; 4]
    );
}
#[test]
fn moving_and_resized_fixture_has_real_water_and_shore_witnesses() {
    for q in [Quality::Low, Quality::Balanced, Quality::High] {
        for (extent, origin) in [(scene::EXTENT, [0.1, 0.1, 0.1]), ([33, 25], [0.; 3])] {
            let mut f = frame(1, 0, Some(Weather::Rain), q);
            f.weather.geometry.extent = extent;
            f.weather.geometry.origin = origin;
            let w = commit(&mut Planner::default(), f);
            let image = chart::chart(f.weather.geometry);
            let mut counts = [0usize; 3];
            for (i, p) in image.iter().enumerate() {
                let x = water::evaluate(w, [i as u32 % extent[0], i as u32 / extent[0]], &image)
                    .unwrap();
                counts[0] += usize::from(x.diagnostic[0] == 3.);
                counts[1] += usize::from(p.material[0] == 3. && x.diagnostic[3] == 0.);
                counts[2] += usize::from(x.diagnostic[0] == 2.);
            }
            assert!(
                counts.into_iter().all(|n| n > 0),
                "{q:?}/{extent:?}/{origin:?}: {counts:?}"
            );
        }
    }
}
