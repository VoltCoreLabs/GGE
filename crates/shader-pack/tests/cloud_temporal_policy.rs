use gge_shader_pack::{
    Layout,
    cloud::{
        MAX_DISTANCE, Ray, Refusal, Settings,
        temporal::{self, Action, Camera, Frame, History, Layers, Quality},
        weather::{Blend, Parameters, Profile},
    },
    preview::{View, ViewFormat},
};

fn frame(sequence: u64) -> Frame {
    let camera = Camera {
        origin: [0., 0., 0.],
        right: [1., 0., 0.],
        up: [0., 1., 0.],
        forward: [0., 0., 1.],
        tan_half_fov: [0.5, 0.3],
    };
    Frame {
        generation: 1,
        sequence,
        extent: [8, 3],
        camera,
        params: Parameters {
            cloud: Settings {
                origin: camera.origin,
                time_seconds: 0.,
                box_min: [-250., -100., 50.],
                extinction_per_meter: 0.03,
                box_max: [250., 100., 250.],
                variation: 0.8,
                wind: [2., 1.],
                noise_scale: 0.02,
                sun_direction: [0., 0., 1.],
                anisotropy: 0.4,
                sun_radiance: [1.5, 1.3, 1.],
                ambient: [0.3, 0.4, 0.6],
                steps: 32,
                seed: 431,
            },
            weather: Blend::endpoint(Profile::Storm),
        },
        quality: Quality::Balanced,
        cut: false,
    }
}
fn active(f: Frame, prior: Option<Frame>) -> temporal::Resolve {
    let Action::Active(plan) = temporal::select(true, f, prior).unwrap() else {
        panic!("expected active lab")
    };
    plan
}
fn move_camera(f: &mut Frame, x: f32) {
    f.camera.origin[0] = x;
    f.params.cloud.origin = f.camera.origin;
}
fn rays(f: Frame) -> Vec<Ray> {
    (0..f.extent[1])
        .flat_map(|y| {
            (0..f.extent[0]).map(move |x| Ray {
                direction: f.camera.ray(f.extent, [x, y]).unwrap(),
                opaque_distance: MAX_DISTANCE,
            })
        })
        .collect()
}

#[test]
fn abi_is_additive_and_history_wire_is_explicit() {
    let specs = Layout::CloudTemporalLab.specs();
    assert_eq!(specs.len(), 2);
    assert_eq!(
        Layout::CloudTemporalLab.abi(),
        "gge.d3d11.cloud-temporal-lab.v1"
    );
    assert_eq!(specs[0].entry, "CSCloudTemporalMarch");
    assert_eq!(specs[1].entry, "CSCloudTemporalResolve");
    assert_eq!(gge_shader_pack::cloud::CONSTANT_BYTES, 128);
    assert_eq!(gge_shader_pack::cloud::weather::CONSTANT_BYTES, 144);
    let mut c = frame(2);
    let p = frame(1);
    c.params.cloud.time_seconds = 0.125;
    move_camera(&mut c, 12.5);
    let plan = active(c, Some(p));
    assert_eq!(plan.history, History::Reproject);
    let bytes = plan.constants().unwrap();
    let word = |i: usize| u32::from_le_bytes(bytes[i * 4..(i + 1) * 4].try_into().unwrap());
    assert_eq!(bytes.len(), 112);
    assert_eq!(f32::from_bits(word(0)), 12.5);
    assert_eq!(f32::from_bits(word(15)), temporal::HISTORY_WEIGHT);
    assert_eq!(f32::from_bits(word(20)), 0.25);
    assert_eq!(f32::from_bits(word(22)), 0.125);
    assert_eq!([word(24), word(25), word(26), word(27)], [8, 3, 1, 0]);
    let no = active(c, None).constants().unwrap();
    assert_eq!(&no[104..108], &[0; 4]);
}
#[test]
fn master_off_clear_and_malformed_inputs_are_distinct() {
    let mut c = frame(2);
    c.camera.origin[0] = f32::NAN;
    assert_eq!(
        temporal::select(false, c, Some(frame(1))),
        Ok(Action::Original)
    );
    assert_eq!(
        temporal::select(true, c, None),
        Err(Refusal::InvalidSettings)
    );
    c = frame(2);
    c.params.weather = Blend::endpoint(Profile::Clear);
    assert_eq!(
        temporal::select(true, c, Some(frame(1))),
        Ok(Action::Original)
    );
    c.params.cloud.steps = 64;
    assert_eq!(
        temporal::select(true, c, None),
        Err(Refusal::InvalidSettings)
    );
    c = frame(2);
    c.extent = [4096, 4096];
    assert_eq!(temporal::select(true, c, None), Err(Refusal::InvalidViews));
    c = frame(2);
    c.camera.right = [0., 1., 0.];
    assert_eq!(
        temporal::select(true, c, None),
        Err(Refusal::InvalidSettings)
    );
    c = frame(2);
    c.camera.forward = [0., 0., -1.];
    assert_eq!(
        temporal::select(true, c, None),
        Err(Refusal::InvalidSettings)
    );
}
#[test]
fn cuts_resize_gap_clock_quality_seed_weather_have_no_previous_bindings() {
    let p = frame(1);
    let c = frame(2);
    assert_eq!(active(c, Some(p)).history, History::Reproject);
    let mut changed = c;
    changed.cut = true;
    assert_eq!(active(changed, Some(p)).history, History::Cut);
    changed = c;
    changed.generation = 2;
    assert_eq!(active(changed, Some(p)).history, History::Generation);
    changed = c;
    changed.extent = [9, 3];
    assert_eq!(active(changed, Some(p)).history, History::Generation);
    changed = c;
    changed.sequence = 4;
    assert_eq!(active(changed, Some(p)).history, History::Sequence);
    changed = c;
    changed.params.cloud.time_seconds = 0.5;
    assert_eq!(active(changed, Some(p)).history, History::Clock);
    changed = c;
    move_camera(&mut changed, 42.);
    assert_eq!(active(changed, Some(p)).history, History::Camera);
    changed = c;
    changed.camera.tan_half_fov[0] = 0.6;
    assert_eq!(active(changed, Some(p)).history, History::Camera);
    changed = c;
    changed.quality = Quality::High;
    changed.params.cloud.steps = 64;
    assert_eq!(active(changed, Some(p)).history, History::Settings);
    changed = c;
    changed.params.cloud.seed += 1;
    assert_eq!(active(changed, Some(p)).history, History::Settings);
    changed = c;
    changed.params.weather = Blend::endpoint(Profile::Cumulus);
    assert_eq!(active(changed, Some(p)).history, History::Weather);
    changed = c;
    changed.params.weather = Blend {
        from: Profile::Storm,
        to: Profile::Overcast,
        fraction: 0.01,
    };
    assert_eq!(active(changed, Some(p)).history, History::Reproject);
    assert_eq!(active(c, None).history, History::NoPrevious);
}
#[test]
fn f64_march_centroid_clips_opaque_and_preserves_alpha() {
    let mut f = frame(1);
    f.params.cloud.variation = 0.;
    f.params.cloud.wind = [0.; 2];
    let ray = Ray {
        direction: [0., 0., 1.],
        opaque_distance: MAX_DISTANCE,
    };
    let source = [0.1, 0.2, 0.3, 0.375];
    let (a, g) = temporal::march_reference(f.params, ray, source).unwrap();
    assert!(g[0] > g[1] && g[0] < g[2]);
    assert_eq!((g[1], g[2], g[3]), (50., 250., 100000.));
    assert!(a.transmittance < 1.);
    assert_eq!(a.color[3], 0.375);
    let (near, geo) = temporal::march_reference(
        f.params,
        Ray {
            opaque_distance: 20.,
            ..ray
        },
        source,
    )
    .unwrap();
    assert_eq!(near.color, source.map(f64::from));
    assert_eq!(geo, [0., 0., 0., -1.]);
    let (mid, geo) = temporal::march_reference(
        f.params,
        Ray {
            opaque_distance: 160.,
            ..ray
        },
        source,
    )
    .unwrap();
    assert!(geo[0] >= 50. && geo[0] <= 160.);
    assert_eq!(geo[2], 160.);
    assert!(mid.transmittance >= a.transmittance);
}
#[test]
fn reprojects_to_other_pixel_and_clamps_history_to_current_neighbourhood() {
    let p = frame(1);
    let mut c = frame(2);
    move_camera(&mut c, 12.5);
    let plan = active(c, Some(p));
    let ray = rays(c);
    let geom = [[100., 80., 120., MAX_DISTANCE]; 24];
    let mut fresh = [[0.2, 0.2, 0.2, 0.6]; 24];
    let mut prior = [[0.2, 0.2, 0.2, 0.6]; 24];
    fresh[10] = [0.1, 0.1, 0.1, 0.5];
    fresh[12] = [0.3, 0.3, 0.3, 0.7];
    prior[12] = [9., 0.25, 0.05, 0.64];
    let result = temporal::resolve_reference(
        plan,
        [3, 1],
        [0.2, 0.3, 0.4, 0.375],
        &ray,
        Layers {
            scatter: &fresh,
            geometry: &geom,
        },
        Some(Layers {
            scatter: &prior,
            geometry: &geom,
        }),
    )
    .unwrap();
    assert_eq!(result.previous_pixel, Some([4, 1]));
    assert_eq!(result.reason, 4);
    for (a, e) in result
        .scatter_t
        .into_iter()
        .zip([0.275, 0.2375, 0.125, 0.63])
    {
        assert!((a - e).abs() < 1e-6, "{a} != {e}");
    }
    assert_eq!(result.color[3], 0.375);
}
#[test]
fn current_or_previous_opaque_bad_centroid_empty_and_optical_mismatch_reject_history() {
    let p = frame(1);
    let c = frame(2);
    let plan = active(c, Some(p));
    let mut ray = rays(c);
    let fresh = [[0.2, 0.2, 0.2, 0.6]; 24];
    let geom = [[100., 80., 120., MAX_DISTANCE]; 24];
    let source = [0.25, 0.3, 0.4, 0.5];
    let check = |ray: &[Ray], prior: &[[f32; 4]], old_geo: &[[f32; 4]]| {
        temporal::resolve_reference(
            plan,
            [3, 1],
            source,
            ray,
            Layers {
                scatter: &fresh,
                geometry: &geom,
            },
            Some(Layers {
                scatter: prior,
                geometry: old_geo,
            }),
        )
        .unwrap()
    };
    assert_eq!(check(&ray, &fresh, &geom).reason, 4);
    ray[11].opaque_distance = 60.;
    assert_eq!(check(&ray, &fresh, &geom).reason, 1);
    ray[11].opaque_distance = MAX_DISTANCE;
    let mut g = geom;
    g[11][3] = 200.;
    assert_eq!(check(&ray, &fresh, &g).reason, 3);
    g = geom;
    g[11] = [200., 180., 250., MAX_DISTANCE];
    assert_eq!(check(&ray, &fresh, &g).reason, 3);
    let mut old = fresh;
    old[11] = [0., 0., 0., 1.];
    assert_eq!(check(&ray, &old, &geom).reason, 3);
    old[11] = [0.2, 0.2, 0.2, 0.25];
    let r = check(&ray, &old, &geom);
    assert_eq!(r.reason, 3);
    assert_eq!(r.scatter_t, fresh[11].map(f64::from));
    let mut g = geom;
    g[11][0] = f32::NAN;
    assert_eq!(check(&ray, &fresh, &g).reason, 3);
}
#[test]
fn native_view_roles_cannot_alias_or_change_format_extent_mip() {
    use temporal::Pass;
    let v = View {
        resource: 1.try_into().unwrap(),
        extent: [8, 3],
        format: ViewFormat::Rgba32Float,
        samples: 1,
        mip_level: 0,
        array_slice: 0,
    };
    let valid: [View; 5] = std::array::from_fn(|i| View {
        resource: (i as u64 + 1).try_into().unwrap(),
        ..v
    });
    let gate = |a: &[View]| temporal::validate_views([8, 3], Pass::March, a);
    assert!(gate(&valid).is_ok());
    assert_eq!(gate(&valid[..4]), Err(Refusal::InvalidViews));
    assert_eq!(gate(&[]), Err(Refusal::InvalidViews));
    let mut bad = valid;
    bad[4].resource = v.resource;
    assert_eq!(gate(&bad), Err(Refusal::AliasedViews));
    bad = valid;
    bad[4].extent = [9, 3];
    assert_eq!(gate(&bad), Err(Refusal::InvalidViews));
    bad = valid;
    bad[4].mip_level = 1;
    assert_eq!(gate(&bad), Err(Refusal::InvalidViews));
    bad = valid;
    bad[4].array_slice = 1;
    assert_eq!(gate(&bad), Err(Refusal::InvalidViews));
    bad = valid;
    bad[4].samples = 2;
    assert_eq!(gate(&bad), Err(Refusal::InvalidViews));
    bad = valid;
    bad[4].format = ViewFormat::Rgba8Unorm;
    assert_eq!(gate(&bad), Err(Refusal::InvalidViews));
}
#[test]
fn exact_binary32_opacity_and_basis_admission_boundaries() {
    let p = frame(1);
    let c = frame(2);
    let plan = active(c, Some(p));
    let ray = rays(c);
    let geom = [[100., 80., 120., MAX_DISTANCE]; 24];
    let source = [0.1, 0.2, 0.3, 1.];
    let boundary = 1_f32 - 0.0001_f32;
    let inside = f32::from_bits(boundary.to_bits() - 1);
    let mut fresh = [[0.001, 0.001, 0.001, inside]; 24];
    let mut prior = fresh;
    let check = |fresh: &[[f32; 4]], old: &[[f32; 4]]| {
        temporal::resolve_reference(
            plan,
            [3, 1],
            source,
            &ray,
            Layers {
                scatter: fresh,
                geometry: &geom,
            },
            Some(Layers {
                scatter: old,
                geometry: &geom,
            }),
        )
        .unwrap()
        .reason
    };
    assert_eq!(check(&fresh, &prior), 4);
    fresh[11][3] = boundary;
    assert_eq!(check(&fresh, &prior), 1);
    fresh[11][3] = inside;
    prior[11][3] = boundary;
    assert_eq!(check(&fresh, &prior), 3);
    // Controller witness: f64 determinant passes, ordered f32 cross/dot is just below bound.
    let mut bad = c;
    bad.camera.right = [-0.29278204, -0.14610215, 0.94491595];
    bad.camera.up = [0.9484121, 0.081047945, 0.3063969];
    bad.camera.forward = [-0.121352784, 0.9859101, 0.114839494];
    assert_eq!(
        temporal::select(true, bad, None),
        Err(Refusal::InvalidSettings)
    );
}
#[test]
fn quality_ids_sequences_and_previous_state_are_closed() {
    for q in [Quality::Low, Quality::Balanced, Quality::High] {
        let mut f = frame(1);
        f.quality = q;
        f.params.cloud.steps = q.steps();
        assert!(matches!(
            temporal::select(true, f, None),
            Ok(Action::Active(_))
        ));
    }
    let c = frame(2);
    let mut invalid = c;
    invalid.sequence = 0;
    assert_eq!(
        temporal::select(true, invalid, None),
        Err(Refusal::InvalidViews)
    );
    invalid = c;
    invalid.generation = 0;
    assert_eq!(
        temporal::select(true, invalid, None),
        Err(Refusal::InvalidViews)
    );
    let p = frame(1);
    assert_eq!(active(c, Some(c)).history, History::Sequence);
    let mut old = p;
    old.sequence = u64::MAX;
    assert_eq!(active(c, Some(old)).history, History::Sequence);
    old = p;
    old.params.cloud.time_seconds = 0.1;
    assert_eq!(active(c, Some(old)).history, History::Clock);
    old = p;
    old.camera.origin[0] = f32::NAN;
    assert_eq!(active(c, Some(old)).history, History::Settings);
    old = p;
    old.params.weather = Blend::endpoint(Profile::Clear);
    let a = active(c, Some(old));
    assert_eq!(a.history, History::Weather);
    assert!(a.previous.is_none());
    assert_eq!(&a.constants().unwrap()[104..108], &[0; 4]);
}
