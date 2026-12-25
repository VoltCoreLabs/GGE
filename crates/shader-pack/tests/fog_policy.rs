#[path = "fog_support/chart.rs"]
mod chart;
#[allow(
    dead_code,
    reason = "reuse exact independent world-plane fixture without a native device"
)]
#[path = "ao_support/scene.rs"]
mod scene;
use gge_shader_pack::{
    Layout,
    ao::{self, Format, View},
    fog::{
        self, Action, Error, Frame, Inputs, Light, Pixel, Planner, Proven, Quality, Role, Settings,
    },
    weather_light::{self as wl, SECOND_NS, Weather},
};
use std::num::NonZeroU64;
fn frame(seq: u64, clock: u64, target: Option<Weather>, q: Quality) -> Frame {
    Frame {
        weather: wl::Frame {
            geometry: scene::frame(
                seq,
                1,
                scene::EXTENT,
                [0.; 3],
                clock,
                ao::Quality::Low,
                false,
            ),
            solar_ns: 12 * 3600 * SECOND_NS,
            target,
            duration_ns: 10 * SECOND_NS,
        },
        settings: Settings {
            density_scale: 1.,
            max_distance: 80.,
            base_height: 0.,
            anisotropy: 0.35,
            quality: q,
        },
        light: Light {
            to_sun: [0., 0.6, -0.8],
            direct: [2., 1.5, 1.],
            ambient: [0.3, 0.4, 0.8],
        },
    }
}
fn inputs(f: Frame) -> Inputs {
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
    use Format::{DepthR32Float as D, Float4 as F};
    Inputs {
        original: p(1, Role::Original, F),
        background: p(2, Role::Background, F),
        back_depth: p(3, Role::BackDepth, D),
        front: p(4, Role::Front, F),
        front_depth: p(5, Role::FrontDepth, D),
        mask: p(6, Role::Mask, F),
    }
}
fn commit(p: &mut Planner, f: Frame) -> fog::Work {
    let Action::Apply(w) = p.plan(true, f, Some(inputs(f))).unwrap() else {
        panic!("expected active fog")
    };
    p.commit(w).unwrap();
    w
}
fn dep(f: Frame, z: f64) -> f32 {
    let p = f.weather.geometry.projection;
    let n = f64::from(p.near);
    let far = f64::from(p.far);
    (far / (far - n) * (1. - n / z)) as f32
}
fn pixel(f: Frame, cover: f32, present: bool, sky: bool) -> Pixel {
    let background = [1., 2., 3., 0.5];
    let front = if present {
        [0.25, 0.5, 1., cover]
    } else {
        [0.; 4]
    };
    Pixel {
        original: fog::compose_original(background, front, present).unwrap(),
        background,
        back_depth: if sky { 1. } else { dep(f, 6.) },
        front,
        front_depth: if present { dep(f, 2.1) } else { 1. },
        mask: [
            if sky { 2. } else { 1. },
            if present { 1. } else { 0. },
            1.,
            0.,
        ],
    }
}
#[test]
fn additive_exact_abi_and_bounded_six_weather_profiles() {
    assert_eq!(Layout::FogOwnedLab.abi(), "gge.d3d11.fog-owned-lab.v1");
    assert_eq!(
        Layout::WeatherLightLab.abi(),
        "gge.d3d11.weather-light-lab.v1"
    );
    let spec = &Layout::FogOwnedLab.specs()[0];
    assert_eq!(spec.entry, "CSFogVolume");
    assert_eq!(spec.profile, "cs_5_0");
    assert_eq!(fog::CONSTANT_BYTES, 128);
    for target in Weather::ALL {
        for (q, steps) in [
            (Quality::Low, 16),
            (Quality::Balanced, 32),
            (Quality::High, 64),
        ] {
            let f = frame(1, 0, Some(target), q);
            let w = commit(&mut Planner::default(), f);
            assert_eq!(w.medium(), fog::Medium::profile(target));
            assert_eq!(w.sigma(), w.medium().density);
            let wire = w.constants();
            assert_eq!(
                u32::from_le_bytes(wire[120..124].try_into().unwrap()),
                steps
            );
            assert_eq!(&wire[124..], &[0; 4]);
        }
    }
}
#[test]
fn continuous_interruption_stale_and_failed_attempt_invalidate_only_newer() {
    let mut p = Planner::default();
    let f = |seq, t, target| frame(seq, t * SECOND_NS, Some(target), Quality::High);
    let initial = commit(&mut p, f(1, 0, Weather::Clear));
    let start = commit(&mut p, f(2, 2, Weather::Fog));
    assert_eq!(start.medium(), initial.medium());
    assert_eq!(start.progress(), 0.);
    let middle = commit(&mut p, f(3, 7, Weather::Fog));
    assert_eq!(middle.progress(), 0.5);
    assert!(middle.sigma() > start.sigma());
    let interrupted = commit(&mut p, f(4, 7, Weather::Rain));
    assert_eq!(interrupted.medium(), middle.medium());
    assert_eq!(interrupted.progress(), 0.);
    let end = commit(&mut p, f(5, 17, Weather::Rain));
    assert_eq!(end.medium(), fog::Medium::profile(Weather::Rain));
    assert_eq!(p.plan(true, f(4, 7, Weather::Fog), None), Err(Error::Stale));
    assert_eq!(p.committed(), Some(end));
    let mut bad = f(6, 18, Weather::Rain);
    bad.light.direct[0] = -f32::from_bits(1);
    assert_eq!(
        p.plan(true, bad, Some(inputs(bad))),
        Err(Error::InvalidSettings)
    );
    assert_eq!(p.committed(), None);
    let resumed = commit(&mut p, f(7, 19, Weather::Snow));
    assert_eq!(resumed.medium(), fog::Medium::profile(Weather::Snow));
    let unknown = frame(8, 20 * SECOND_NS, None, Quality::High);
    assert_eq!(
        p.plan(true, unknown, Some(inputs(unknown))),
        Err(Error::UnknownWeather)
    );
    assert_eq!(p.committed(), None);
    assert_eq!(
        p.plan(false, f(9, 21, Weather::Storm), None),
        Ok(Action::Original)
    );
}
#[test]
fn zero_effective_density_no_inputs_and_aliased_stale_proofs_refuse() {
    let mut p = Planner::default();
    let mut f;
    for (seq, scale) in [(1, 0.), (2, f32::from_bits(1)), (3, f32::MIN_POSITIVE)] {
        f = frame(seq, 0, Some(Weather::Clear), Quality::Balanced);
        f.settings.density_scale = scale;
        assert_eq!(p.plan(true, f, None), Ok(Action::Original));
        assert_eq!(p.committed(), None);
    }
    f = frame(4, 0, Some(Weather::Clear), Quality::Balanced);
    let mut i = inputs(f);
    i.original.role = Role::Mask;
    assert_eq!(p.plan(true, f, Some(i)), Err(Error::StaleEvidence));
    f = frame(5, 0, Some(Weather::Clear), Quality::Balanced);
    let mut i = inputs(f);
    i.front.view.resource = i.original.view.resource;
    assert_eq!(p.plan(true, f, Some(i)), Err(Error::Aliased));
    f = frame(6, 0, Some(Weather::Fog), Quality::Balanced);
    let Action::Apply(w) = p.plan(true, f, Some(inputs(f))).unwrap() else {
        panic!()
    };
    f = frame(7, SECOND_NS, Some(Weather::Rain), Quality::Balanced);
    let next = commit(&mut p, f);
    assert_eq!(next.medium(), fog::Medium::profile(Weather::Rain));
    assert_eq!(p.commit(w), Err(Error::Uncommitted));
    let i = inputs(f);
    let mut views = vec![
        i.original.view,
        i.background.view,
        i.back_depth.view,
        i.front.view,
        i.front_depth.view,
        i.mask.view,
    ];
    for id in 7..=9 {
        let mut v = i.original.view;
        v.resource = NonZeroU64::new(id).unwrap();
        views.push(v);
    }
    assert_eq!(
        fog::validate_views(f.weather.geometry.extent, &views),
        Ok(())
    );
    views[8].resource = views[0].resource;
    assert_eq!(
        fog::validate_views(f.weather.geometry.extent, &views),
        Err(Error::Aliased)
    );
}
#[test]
fn independently_analytic_homogeneous_medium_and_explicit_front_layer() {
    let mut f = frame(1, 0, Some(Weather::Fog), Quality::High);
    f.weather.geometry.extent = [8, 3];
    f.settings.base_height = 1024.;
    f.light.direct = [0.; 3];
    let work = commit(&mut Planner::default(), f);
    let px = [3, 1];
    let p = pixel(f, 0.25, true, false);
    let r = fog::evaluate(work, px, p).unwrap();
    assert!(r.optical[0] > 6. && r.optical[1] > 2.1 && r.optical[1] < r.optical[0]);
    let sigma = f64::from(work.sigma());
    let bf = (-sigma * r.optical[0]).exp();
    let ff = (-sigma * r.optical[1]).exp();
    assert!((r.optical[2] - bf).abs() < 1e-10 && (r.optical[3] - ff).abs() < 1e-10);
    for k in 0..3 {
        let l = f64::from(work.medium().tint[k]) * f64::from(work.adjusted_ambient()[k]);
        let b = f64::from(p.background[k]) * bf + l * (1. - bf);
        let a = f64::from(p.front[k]) * ff + l * (1. - ff);
        assert!((r.color[k] - (b + (a - b) * 0.25)).abs() < 1e-10);
    }
    assert_eq!(r.color[3], 0.5);
    assert!((64. ..=65.).contains(&r.diagnostic[0]));
    let opaque = fog::evaluate(work, px, pixel(f, 0., false, false)).unwrap();
    let transparent_zero = fog::evaluate(work, px, pixel(f, 0., true, false)).unwrap();
    assert_eq!(opaque, transparent_zero);
    let front = fog::evaluate(work, px, pixel(f, 1., true, false)).unwrap();
    assert_eq!(front.optical, r.optical);
    assert_ne!(front.color, r.color);
    let sky = fog::evaluate(work, px, pixel(f, 0., false, true)).unwrap();
    assert_eq!(sky.optical[0], 80.);
    assert!(sky.optical[2] < opaque.optical[2]);
}
#[test]
fn malformed_sources_exact_original_and_every_quality_actual_chart() {
    let f = frame(1, 0, Some(Weather::Fog), Quality::Balanced);
    let w = commit(&mut Planner::default(), f);
    let p = pixel(f, 0.25, true, false);
    let mut cases = Vec::new();
    let mut bad = p;
    bad.mask[0] = 0.;
    cases.push(bad);
    bad = p;
    bad.mask[0] = 2.;
    cases.push(bad);
    bad = p;
    bad.front_depth = bad.back_depth;
    cases.push(bad);
    bad = p;
    bad.front_depth = f32::NAN;
    cases.push(bad);
    bad = p;
    bad.original[1] += 0.125;
    cases.push(bad);
    bad = p;
    bad.front[3] = f32::from_bits(1);
    cases.push(bad);
    bad = p;
    bad.mask[3] = f32::from_bits(1);
    cases.push(bad);
    for bad in cases {
        let r = fog::evaluate(w, [3, 1], bad).unwrap();
        assert_eq!(r.color, bad.original.map(f64::from));
        assert_eq!(r.diagnostic, [0.; 4]);
    }
    for target in Weather::ALL {
        for quality in [Quality::Low, Quality::Balanced, Quality::High] {
            let f = frame(1, 0, Some(target), quality);
            let g = f.weather.geometry;
            let w = commit(&mut Planner::default(), f);
            let c = chart::chart(g);
            let mut counts = [0usize; 4];
            for (i, s) in scene::pixels(g).into_iter().enumerate() {
                let p = Pixel {
                    original: c.original[i],
                    background: s.original,
                    back_depth: s.depth,
                    front: c.front[i],
                    front_depth: c.front_depth[i],
                    mask: c.mask[i],
                };
                let r =
                    fog::evaluate(w, [i as u32 % g.extent[0], i as u32 / g.extent[0]], p).unwrap();
                assert_eq!(r.diagnostic[2], 1.);
                assert_eq!(r.color[3], f64::from(p.original[3]));
                assert!((0. ..=1.).contains(&r.optical[2]));
                assert!((r.optical[2]..=1.).contains(&r.optical[3]));
                counts[usize::from(s.kind == scene::Kind::Sky)] += 1;
                counts[2] += usize::from(p.front[3] > 0.);
                counts[3] += usize::from(r.diagnostic[0] > f64::from(quality.steps()));
            }
            assert!(
                counts.into_iter().all(|n| n > 0),
                "{target:?}/{quality:?}: {counts:?}"
            );
        }
    }
}

#[test]
fn raw_coverage_endpoints_and_canonical_mixed_arithmetic() {
    let tiny = f32::MIN_POSITIVE;
    let back = [tiny, 2., 3., -0.];
    let front = [2. * tiny, 0.5, 1., 0.25];
    let blended = fog::compose_original(back, front, true).unwrap();
    assert_eq!(blended[0].to_bits(), tiny.to_bits());
    assert_eq!(blended[3].to_bits(), (-0.0f32).to_bits());
    let raw = [-0., f32::from_bits(1), 0., -0.];
    assert_eq!(
        fog::compose_original(raw, [1., 1., 1., 0.], true)
            .unwrap()
            .map(f32::to_bits),
        raw.map(f32::to_bits)
    );
    let full = [-0., f32::from_bits(1), 0., 1.];
    assert_eq!(
        fog::compose_original(back, full, true)
            .unwrap()
            .map(f32::to_bits),
        raw.map(f32::to_bits)
    );
    assert!(fog::compose_original(raw, [1., 1., 1., 0.25], true).is_none());
    assert!(fog::compose_original(back, [-f32::from_bits(1), 1., 1., 0.25], true).is_none());
}

#[test]
fn henyey_greenstein_valid_pow_base_is_strictly_positive() {
    // Abstract binary32 domain witness for the actual FXC expression. The
    // analytic bound is (1-|g|)^2, and the original f64 oracle remains
    // independent. No clamp, epsilon or scattering change is needed.
    for i in 0..=135 {
        let g = (-0.5f64 + f64::from(i) / 100.) as f32;
        for j in 0..=400 {
            let mu = (-1.0f64 + f64::from(j) / 200.) as f32;
            let base = 1.0f32 + g * g - 2. * g * mu;
            assert!(base.is_finite() && base > 0.0224);
            assert_eq!(base.abs().to_bits(), base.to_bits());
            let original = (1. - g * g) / ((12.5663706f64 as f32) * base.powf(1.5));
            let corrected = (1. - g * g) / ((12.5663706f64 as f32) * base.abs().powf(1.5));
            assert_eq!(corrected.to_bits(), original.to_bits());
            let (g, mu) = (f64::from(g), f64::from(mu));
            let reference =
                (1. - g * g) / (4. * std::f64::consts::PI * (1. + g * g - 2. * g * mu).powf(1.5));
            assert!(corrected.is_finite() && corrected > 0.);
            assert!((f64::from(corrected) - reference).abs() <= 2e-5 * reference);
        }
    }
}
