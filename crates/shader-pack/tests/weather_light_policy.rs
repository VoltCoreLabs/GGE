#[path = "weather_owned_support/chart.rs"]
mod chart;
#[allow(
    dead_code,
    reason = "reuse exact independent world-plane fixture; not every AO helper is weather-specific"
)]
#[path = "ao_support/scene.rs"]
mod scene;
use gge_shader_pack::{
    Layout,
    ao::{self, Format, View},
    weather_light::{
        self as wl, Action, DAY_NS, Error, Frame, Inputs, Lighting, Pixel, Planner, Proven, Role,
        SECOND_NS, SolarPhase, Weather,
    },
};
use std::num::NonZeroU64;
fn frame(seq: u64, clock: u64, solar: u64, target: Option<Weather>) -> Frame {
    Frame {
        geometry: scene::frame(
            seq,
            1,
            scene::EXTENT,
            [0.; 3],
            clock,
            ao::Quality::Low,
            false,
        ),
        solar_ns: solar,
        target,
        duration_ns: 10 * SECOND_NS,
    }
}
fn inputs(f: Frame) -> Inputs {
    let p = |i, r, fmt| Proven {
        stamp: f.geometry.stamp,
        role: r,
        view: View {
            resource: NonZeroU64::new(i).unwrap(),
            format: fmt,
            extent: f.geometry.extent,
            mip: 0,
            slice: 0,
            samples: 1,
        },
    };
    let v = Format::Float4;
    Inputs {
        base: p(1, Role::Base, v),
        direct: p(2, Role::Direct, v),
        ambient: p(3, Role::Ambient, v),
        sky: p(4, Role::ExplicitSky, v),
        mask: p(5, Role::Mask, v),
        depth: p(6, Role::Depth, Format::DepthR32Float),
    }
}
fn plan(p: &mut Planner, f: Frame) -> wl::Work {
    let Action::Apply(w) = p.plan(true, f, Some(inputs(f))).unwrap() else {
        panic!("expected active weather")
    };
    p.commit(w).unwrap();
    w
}
fn solar(sec: u64) -> u64 {
    sec * SECOND_NS
}
#[test]
fn exact_additive_abi_and_six_endpoint_cyclic_solar_profiles() {
    assert_eq!(
        Layout::WeatherLightLab.abi(),
        "gge.d3d11.weather-light-lab.v1"
    );
    assert_eq!(Layout::WeatherLightLab.specs()[0].entry, "CSWeatherLight");
    assert_eq!(Layout::CloudWeatherReference.specs().len(), 1);
    assert_eq!(Layout::ContactOwnedLab.specs().len(), 3);
    for p in SolarPhase::ALL {
        let at = p.anchor_seconds() * SECOND_NS;
        assert_eq!(wl::solar_profile(at).unwrap(), p.profile());
        assert!(p.profile().valid());
        if at > 0 {
            let before = wl::solar_profile(at - 1).unwrap();
            let next = wl::solar_profile(at + 1).unwrap();
            assert_eq!(before, p.profile());
            assert_eq!(next, p.profile());
        }
    }
    assert_eq!(
        wl::solar_profile(DAY_NS - 1).unwrap(),
        SolarPhase::Night.profile()
    );
    assert_eq!(wl::solar_profile(0).unwrap(), SolarPhase::Night.profile());
    assert_eq!(wl::solar_profile(DAY_NS), Err(Error::InvalidTime));
    let dawn = SolarPhase::Dawn.profile();
    let morning = SolarPhase::Morning.profile();
    let mid = wl::solar_profile(solar(7 * 3600 + 1800)).unwrap();
    let expected = (f64::from(dawn.direct[0]) + f64::from(morning.direct[0])) * 0.5;
    assert_eq!(mid.direct[0], expected as f32);
    let one = wl::solar_profile(solar(6 * 3600 + 2700)).unwrap();
    // Smoothstep quarter = 5/32, not a linear 1/4 blend.
    let expected = f64::from(dawn.direct[0])
        + (f64::from(morning.direct[0]) - f64::from(dawn.direct[0])) * 0.15625;
    assert_eq!(one.direct[0], expected as f32);
    for target in Weather::ALL {
        assert!(target.profile().valid());
        let w = plan(
            &mut Planner::default(),
            frame(1, 0, solar(12 * 3600), Some(target)),
        );
        assert_eq!(w.weather(), target.profile());
        assert_eq!(w.progress(), 1.);
        assert_eq!(w.constants().unwrap().len(), 64);
        let b = w.constants().unwrap();
        assert_eq!(&b[48..52], &32u32.to_le_bytes());
        assert_eq!(&b[52..56], &24u32.to_le_bytes());
        assert_eq!(&b[12..16], &[0; 4]);
    }
}
#[test]
fn weather_interruption_from_exact_evaluated_state_no_reseed_and_cyclic_wrap() {
    let mut planner = Planner::default();
    let day = solar(12 * 3600);
    let clear = plan(&mut planner, frame(1, 0, day, Some(Weather::Clear)));
    let start = plan(&mut planner, frame(2, SECOND_NS, day, Some(Weather::Rain)));
    assert_eq!(start.weather(), clear.weather());
    assert_eq!(start.lighting(), clear.lighting());
    assert_eq!(start.progress(), 0.);
    let middle = plan(
        &mut planner,
        frame(3, 6 * SECOND_NS, day, Some(Weather::Rain)),
    );
    let expected = (1. + f64::from(Weather::Rain.profile().direct[0])) * 0.5;
    assert_eq!(middle.weather().direct[0], expected as f32);
    assert_eq!(middle.progress(), 0.5);
    let mut same = frame(4, 6 * SECOND_NS, day, Some(Weather::Rain));
    same.duration_ns = 80 * SECOND_NS;
    let repeated = plan(&mut planner, same);
    assert_eq!(repeated.lighting(), middle.lighting());
    assert_eq!(repeated.progress(), 0.5);
    let changed = plan(
        &mut planner,
        frame(5, 6 * SECOND_NS, day, Some(Weather::Storm)),
    );
    assert_eq!(changed.weather(), middle.weather());
    assert_eq!(changed.lighting(), middle.lighting());
    assert_eq!(changed.progress(), 0.);
    let half = plan(
        &mut planner,
        frame(6, 11 * SECOND_NS, day, Some(Weather::Storm)),
    );
    let expected =
        (f64::from(middle.weather().sky[2]) + f64::from(Weather::Storm.profile().sky[2])) * 0.5;
    assert_eq!(half.weather().sky[2], expected as f32);
    let end = plan(
        &mut planner,
        frame(7, 16 * SECOND_NS, day, Some(Weather::Storm)),
    );
    assert_eq!(end.weather(), Weather::Storm.profile());
    assert_eq!(end.progress(), 1.);
    let mut wrap = Planner::default();
    let old = plan(&mut wrap, frame(1, 0, DAY_NS - 1, Some(Weather::Clear)));
    let new = plan(&mut wrap, frame(2, 1, 0, Some(Weather::Clear)));
    assert_eq!(old.lighting(), new.lighting());
}
#[test]
fn explicit_authority_stale_clock_unknown_and_transactional_commit() {
    let day = solar(12 * 3600);
    let f = frame(1, 0, day, Some(Weather::Clear));
    let mut planner = Planner::default();
    let Action::Apply(w) = planner.plan(true, f, Some(inputs(f))).unwrap() else {
        panic!("expected pending")
    };
    assert!(planner.committed().is_none());
    assert_eq!(planner.plan(true, f, Some(inputs(f))), Err(Error::Stale));
    planner.commit(w).unwrap();
    assert_eq!(planner.committed(), Some(w));
    assert_eq!(planner.commit(w), Err(Error::Uncommitted));
    let bad = frame(2, SECOND_NS, day, Some(Weather::Rain));
    let mut i = inputs(bad);
    i.direct.view.resource = i.base.view.resource;
    assert_eq!(planner.plan(true, bad, Some(i)), Err(Error::Aliased));
    assert!(planner.committed().is_none());
    let f = frame(3, 2 * SECOND_NS, day, None);
    assert_eq!(
        planner.plan(true, f, Some(inputs(f))),
        Err(Error::UnknownWeather)
    );
    assert_eq!(planner.commit(w), Err(Error::Uncommitted));
    let f = frame(4, 3 * SECOND_NS, day, Some(Weather::Overcast));
    let clear = plan(&mut planner, f);
    assert_eq!(clear.weather(), Weather::Overcast.profile()); // unknown prior is never reconstructed
    let stale_time = frame(5, 4 * SECOND_NS, day - 1, Some(Weather::Rain));
    assert_eq!(
        planner.plan(true, stale_time, Some(inputs(stale_time))),
        Err(Error::InvalidTime)
    );
    let f = frame(6, 5 * SECOND_NS, day, None);
    assert_eq!(planner.plan(false, f, None), Ok(Action::Original));
    let f = frame(7, 6 * SECOND_NS, day, Some(Weather::Clear));
    let mut i = inputs(f);
    i.sky.role = Role::Ambient;
    assert_eq!(planner.plan(true, f, Some(i)), Err(Error::StaleEvidence));
    let f = frame(8, 7 * SECOND_NS, day, Some(Weather::Clear));
    let Action::Apply(unsubmitted) = planner.plan(true, f, Some(inputs(f))).unwrap() else {
        panic!("pending")
    };
    let f2 = frame(9, 8 * SECOND_NS, day, Some(Weather::Snow));
    let snow = plan(&mut planner, f2);
    assert_eq!(snow.weather(), Weather::Snow.profile());
    assert_eq!(planner.commit(unsubmitted), Err(Error::Uncommitted));
    let mut cut = frame(10, 9 * SECOND_NS, solar(6 * 3600), Some(Weather::Fog));
    cut.geometry.camera_cut = true;
    let x = plan(&mut planner, cut);
    assert_eq!(x.weather(), Weather::Fog.profile());
    assert_eq!(x.solar(), SolarPhase::Dawn.profile());
}
fn geom_pixel() -> Pixel {
    Pixel {
        base: [1., 2., 3., 0.5],
        direct: [0.5, 0.5, 0.5, 0.],
        ambient: [0.25, 0.5, 0.75, 0.],
        sky: [0.; 4],
        mask: [1., 0., 1., 0.],
        depth: 0.75,
    }
}
#[test]
fn exact_component_only_sky_mask_raw_decomposition_and_neutral_bits() {
    let l = Lighting::new([2., 0.5, 1.], [0.5, 1., 2.], [0.5, 1., 1.5]);
    let p = geom_pixel();
    let c = wl::apply(l, p);
    assert_eq!(c.color, [1.375, 1.75, 3.75, 0.5]);
    assert_eq!(c.diagnostic, [1., 1., 1., 0.]);
    let sky = Pixel {
        base: [1., 2., 3., 0.5],
        direct: [0.; 4],
        ambient: [0.; 4],
        sky: [0.5, 0.5, 1., 0.],
        mask: [0., 1., 1., 0.],
        depth: 1.,
    };
    let x = wl::apply(l, sky);
    assert_eq!(x.color, [0.75, 2., 3.5, 0.5]);
    assert_eq!(x.diagnostic, [1., 2., 1., 0.]);
    for bad in [
        Pixel { depth: 0.9, ..sky },
        Pixel { depth: 1., ..p },
        Pixel {
            mask: [0., 0., 1., 0.],
            ..p
        },
        Pixel {
            direct: [f32::from_bits(1), 0.5, 0.5, 0.],
            ..p
        },
        Pixel {
            direct: [f32::from_bits(0x80000001), 0.5, 0.5, 0.],
            ..p
        },
        Pixel {
            direct: [1., 0.5, 0.5, 0.],
            ambient: [f32::MIN_POSITIVE, 0.5, 0.5, 0.],
            ..p
        },
        Pixel {
            direct: [0.5, 0.5, 0.5, 0.],
            ambient: [f32::from_bits(0x3f000001), 0.5, 0.5, 0.],
            ..p
        },
    ] {
        let x = wl::apply(l, bad);
        assert_eq!(x.color, bad.base.map(f64::from));
        assert_eq!(x.diagnostic, [0.; 4]);
    }
    // Exact equality after a finite Sterbenz remainder is allowed.
    let exact = Pixel {
        direct: [0.5, 0.5, 0.5, 0.],
        ambient: [0.5, 0.5, 0.5, 0.],
        ..p
    };
    assert_eq!(wl::apply(l, exact).diagnostic[0], 1.);
    let raw = [-0.0, f32::from_bits(1), 0.5, -0.0f32];
    let neutral = Pixel {
        base: raw,
        direct: [0., 0., 0.25, 0.],
        ambient: [0.; 4],
        ..p
    };
    assert_eq!(
        wl::apply(Lighting::IDENTITY, neutral)
            .color
            .map(|v| (v as f32).to_bits()),
        raw.map(f32::to_bits)
    );
    let l = Lighting::new([2.; 3], [1.; 3], [1.; 3]);
    assert_eq!(
        wl::apply(l, neutral).color.map(|v| (v as f32).to_bits()),
        [-0.0, f32::from_bits(1), 0.75, -0.0f32].map(f32::to_bits)
    );
    let bad = Lighting::new([f32::from_bits(1), 1., 1.], [1.; 3], [1.; 3]);
    assert_eq!(wl::apply(bad, p).diagnostic, [0.; 4]);
}
#[test]
fn all_weather_actual_analytic_synthetic_geometry_component_positive() {
    let q = frame(1, 0, solar(18 * 3600), Some(Weather::Rain));
    let source = scene::pixels(q.geometry);
    let chart = chart::chart(q.geometry);
    let mut prior = None;
    for target in Weather::ALL {
        let mut f = q;
        f.target = Some(target);
        let light = plan(&mut Planner::default(), f).lighting();
        let mut geometry = 0;
        let mut sky = 0;
        let mut changed = 0;
        let mut image = Vec::new();
        for (i, p) in source.iter().enumerate() {
            let out = wl::apply(
                light,
                Pixel {
                    base: p.original,
                    direct: chart.direct[i],
                    ambient: chart.ambient[i],
                    sky: chart.sky[i],
                    mask: chart.mask[i],
                    depth: p.depth,
                },
            );
            assert_eq!(out.diagnostic[0], 1.);
            assert_eq!(out.color[3], f64::from(p.original[3]));
            if out.diagnostic[1] == 1. {
                geometry += 1;
            } else {
                sky += 1;
            }
            if out.diagnostic[2] == 1. {
                changed += 1;
            }
            image.push(out.color.map(|v| v as f32));
        }
        assert!(geometry > 0 && sky > 0 && changed > 0);
        if let Some(old) = prior {
            assert_ne!(image, old);
        }
        prior = Some(image);
    }
}
