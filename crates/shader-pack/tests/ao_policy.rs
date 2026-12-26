use gge_shader_pack::{
    Layout,
    ao::{
        self, Action, Current, Format, Frame, History, Inputs, Pass, Previous, Projection, Proven,
        Quality, Refusal, Role, Settings, Space, Stamp, Surface, View,
    },
};
use std::num::NonZeroU64;
fn id(v: u64) -> NonZeroU64 {
    NonZeroU64::new(v).unwrap()
}
fn frame(serial: u64) -> Frame {
    Frame {
        stamp: Stamp {
            generation: id(1),
            frame: id(serial),
            submission: id(serial),
        },
        extent: [16, 12],
        space: Space::OwnedForwardPerspectiveFixedAxes,
        origin: [0.; 3],
        clock_ns: serial * 10_000_000,
        camera_cut: false,
        projection: Projection {
            near: 0.5,
            far: 20.,
            tan_half_fov: [0.72, 0.54],
        },
        settings: Settings {
            radius_m: 1.5,
            angular_bias: 0.04,
            strength: 1.,
            quality: Quality::Balanced,
        },
    }
}
fn inputs(f: Frame) -> Inputs {
    let p = |i, role, format| Proven {
        stamp: f.stamp,
        role,
        view: View {
            resource: id(i),
            format,
            extent: f.extent,
            samples: 1,
            mip: 0,
            slice: 0,
        },
    };
    Inputs {
        original: p(1, Role::OriginalLinear, Format::Float4),
        ambient: p(2, Role::OwnedDiffuseAmbient, Format::Float4),
        depth: p(3, Role::NativeDepthLess, Format::DepthR32Float),
        normal: p(4, Role::WorldNormalValid, Format::Float4),
        motion: Some(p(5, Role::PreviousUvMotionStatus, Format::Float4)),
    }
}
fn active(f: Frame, i: Inputs, p: Option<Frame>) -> ao::Work {
    let Action::Active(w) = ao::select(true, f, Some(i), p).unwrap() else {
        panic!("expected AO")
    };
    w
}
fn device_depth(p: Projection, z: f32) -> f32 {
    ((f64::from(p.far) / (f64::from(p.far) - f64::from(p.near)))
        * (1. - f64::from(p.near) / f64::from(z))) as f32
}
#[test]
fn exact_additive_abi_projection_wire_and_quality() {
    let specs = Layout::AoOwnedLab.specs();
    assert_eq!(Layout::AoOwnedLab.abi(), "gge.d3d11.ao-owned-lab.v1");
    assert_eq!(specs.len(), 3);
    assert_eq!(
        [specs[0].entry, specs[1].entry, specs[2].entry],
        ["CSAoReconstruct", "CSAoTemporal", "CSAoAmbientComposite"]
    );
    let runtime = Layout::AoRuntimeLab.specs();
    assert_eq!(Layout::AoRuntimeLab.abi(), "gge.d3d11.ao-runtime-lab.v1");
    assert_eq!(runtime.len(), 4);
    for (old, new) in specs.iter().zip(runtime) {
        assert_eq!(
            (old.id, old.source, old.entry, old.profile, old.file),
            (new.id, new.source, new.entry, new.profile, new.file)
        );
    }
    assert_eq!(
        (runtime[3].source, runtime[3].entry, runtime[3].profile),
        ("owned_geometry_ps.hlsl", "PSOwnedGeometry", "ps_5_0")
    );
    assert_eq!(
        Layout::CloudTemporalLab.abi(),
        "gge.d3d11.cloud-temporal-lab.v1"
    );
    assert_eq!(Layout::CloudWeatherReference.specs().len(), 1);
    for (q, k) in [
        (Quality::Low, [4, 2]),
        (Quality::Balanced, [8, 2]),
        (Quality::High, [8, 4]),
    ] {
        let mut f = frame(2);
        f.settings.quality = q;
        let b = f.march_constants().unwrap();
        let word = |i: usize| u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap());
        assert_eq!(b.len(), 48);
        assert_eq!([word(8), word(9), word(10), word(11)], [16, 12, k[0], k[1]]);
        assert_eq!(f32::from_bits(word(4)), 1.5);
    }
    let p = frame(1);
    let mut f = frame(2);
    f.origin[0] = 0.5;
    let w = active(f, inputs(f), Some(p));
    assert_eq!(w.history(), History::Reproject);
    let b = w.resolve_constants();
    let word = |i: usize| u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap());
    assert_eq!(b.len(), 64);
    assert_eq!(f32::from_bits(word(4)), 0.5);
    assert_eq!(f32::from_bits(word(7)), ao::HISTORY_WEIGHT);
    assert_eq!([word(12), word(13), word(14), word(15)], [16, 12, 1, 0]);
}
#[test]
fn off_zero_and_unknown_inputs_do_not_schedule_or_invent_depth() {
    let mut f = frame(2);
    f.space = Space::UnknownOrUnsupported;
    f.settings.radius_m = f32::NAN;
    assert_eq!(ao::select(false, f, None, None), Ok(Action::Original));
    assert_eq!(
        ao::select(true, f, None, None),
        Err(Refusal::UnsupportedProjection)
    );
    f = frame(2);
    f.settings.strength = 0.;
    assert_eq!(ao::select(true, f, None, None), Ok(Action::Original));
    f = frame(2);
    assert_eq!(ao::select(true, f, None, None), Err(Refusal::MissingInputs));
    let i = inputs(f);
    let mut bad = i;
    bad.depth.stamp = frame(1).stamp;
    assert_eq!(
        ao::select(true, f, Some(bad), None),
        Err(Refusal::StaleEvidence)
    );
    bad = i;
    bad.depth.view.format = Format::Float4;
    assert_eq!(
        ao::select(true, f, Some(bad), None),
        Err(Refusal::InvalidViews)
    );
    bad = i;
    bad.normal.view.resource = i.original.view.resource;
    assert_eq!(
        ao::select(true, f, Some(bad), None),
        Err(Refusal::AliasedViews)
    );
    bad = i;
    bad.ambient.role = Role::OriginalLinear;
    assert_eq!(
        ao::select(true, f, Some(bad), None),
        Err(Refusal::StaleEvidence)
    );
    let mut bad_frame = f;
    bad_frame.projection.far = bad_frame.projection.near;
    assert_eq!(
        ao::select(true, bad_frame, Some(i), None),
        Err(Refusal::UnsupportedProjection)
    );
    bad_frame = f;
    bad_frame.extent = [4096, 4096];
    assert_eq!(
        ao::select(true, bad_frame, Some(i), None),
        Err(Refusal::InvalidViews)
    );
}
#[test]
fn motion_missing_or_stale_is_fresh_and_camera_generation_cut_settings_reset() {
    let p = frame(1);
    let c = frame(2);
    let i = inputs(c);
    assert_eq!(active(c, i, Some(p)).history(), History::Reproject);
    let mut bad = i;
    bad.motion = None;
    let w = active(c, bad, Some(p));
    assert_eq!(w.history(), History::NoMotion);
    assert!(w.previous().is_none());
    assert_eq!(&w.resolve_constants()[56..60], &[0; 4]);
    bad = i;
    bad.motion.as_mut().unwrap().stamp = p.stamp;
    assert_eq!(active(c, bad, Some(p)).history(), History::NoMotion);
    bad = i;
    bad.motion.as_mut().unwrap().view.resource = i.depth.view.resource;
    assert_eq!(active(c, bad, Some(p)).history(), History::NoMotion);
    let mut f = c;
    f.camera_cut = true;
    assert_eq!(active(f, inputs(f), Some(p)).history(), History::Cut);
    f = c;
    f.stamp.generation = id(2);
    assert_eq!(active(f, inputs(f), Some(p)).history(), History::Generation);
    f = c;
    f.extent = [17, 12];
    assert_eq!(active(f, inputs(f), Some(p)).history(), History::Generation);
    f = c;
    f.stamp.submission = id(4);
    assert_eq!(active(f, inputs(f), Some(p)).history(), History::Sequence);
    f = c;
    f.clock_ns = 500_000_000;
    assert_eq!(active(f, inputs(f), Some(p)).history(), History::Clock);
    f = c;
    f.origin[0] = 2.;
    assert_eq!(active(f, inputs(f), Some(p)).history(), History::Camera);
    f = c;
    f.projection.tan_half_fov[0] = 0.8;
    assert_eq!(active(f, inputs(f), Some(p)).history(), History::Camera);
    f = c;
    f.settings.quality = Quality::High;
    assert_eq!(active(f, inputs(f), Some(p)).history(), History::Settings);
}
#[test]
fn metric_reconstruction_and_no_sky_or_far_silhouette_halo() {
    let f = frame(1);
    let p = f.projection;
    let e = f.extent;
    let center = [7, 5];
    let v = ao::reconstruct(p, e, center, device_depth(p, 6.))
        .unwrap()
        .unwrap();
    assert!((v[2] - 6.).abs() < 1e-5);
    assert!(v[0] < 0. && v[1] > 0.);
    assert_eq!(ao::reconstruct(p, e, [0, 0], 1.).unwrap(), None);
    assert_eq!(ao::reconstruct(p, e, [0, 0], f32::NAN).unwrap(), None);
    assert!((ao::reconstruct(p, e, [0, 0], 0.).unwrap().unwrap()[2] - 0.5).abs() < 1e-12);
    let norm = [[0., 0., -1., 1.]; 192];
    let mut d = [device_depth(p, 6.); 192];
    let flat = ao::reference(
        f,
        center,
        Surface {
            depth: &d,
            normals: &norm,
        },
    )
    .unwrap();
    assert!(flat.valid && flat.support > 0);
    assert_eq!(flat.visibility, 1.);
    for (x, y) in [(8, 5), (9, 5), (8, 6), (9, 6)] {
        d[y * 16 + x] = device_depth(p, 5.55);
    }
    let contact = ao::reference(
        f,
        center,
        Surface {
            depth: &d,
            normals: &norm,
        },
    )
    .unwrap();
    assert!(
        contact.visibility < 0.99 && contact.visibility >= f64::from(ao::MIN_VISIBILITY),
        "{contact:?}"
    );
    for (x, y) in [(8, 5), (9, 5), (8, 6), (9, 6)] {
        d[y * 16 + x] = device_depth(p, 2.5);
    }
    let halo = ao::reference(
        f,
        center,
        Surface {
            depth: &d,
            normals: &norm,
        },
    )
    .unwrap();
    assert_eq!(halo.visibility, 1.);
    d[5 * 16 + 7] = 1.;
    let sky = ao::reference(
        f,
        center,
        Surface {
            depth: &d,
            normals: &norm,
        },
    )
    .unwrap();
    assert!(!sky.valid);
    assert_eq!(sky.visibility, 1.);
    d[5 * 16 + 7] = device_depth(p, 6.);
    let mut bad = norm;
    bad[5 * 16 + 7] = [0., 0., 0., 0.];
    let rejected = ao::reference(
        f,
        center,
        Surface {
            depth: &d,
            normals: &bad,
        },
    )
    .unwrap();
    assert!(!rejected.valid);
    assert_eq!(rejected.visibility, 1.);
}
#[test]
fn motion_reprojects_to_prior_pixel_with_metric_depth_normal_and_neighborhood_clamp() {
    let p = frame(1);
    let mut c = frame(2);
    c.origin[0] = 0.55;
    let w = active(c, inputs(c), Some(p));
    let e = c.extent;
    let d = [device_depth(c.projection, 6.); 192];
    let normal = [[0., 0., -1., 1.]; 192];
    let points: Vec<[f32; 4]> = (0..e[1])
        .flat_map(|y| {
            (0..e[0]).map(move |x| {
                let v = ao::reconstruct(c.projection, e, [x, y], d[(y * 16 + x) as usize])
                    .unwrap()
                    .unwrap();
                [v[0] as f32, v[1] as f32, v[2] as f32, 1.]
            })
        })
        .collect();
    let mut fresh = [[0.8, 8., 1., 0.]; 192];
    let center = 87;
    fresh[center - 1][0] = 0.7;
    fresh[center + 1][0] = 0.9;
    let mut history = [[0.8, 8., 1., 0.]; 192];
    history[center + 1][0] = 0.74;
    let shift = c.origin[0] / (2. * c.projection.tan_half_fov[0] * points[center][2]);
    let mut motion = [[shift, 0., 1., 4.]; 192];
    let run = |m: &[[f32; 4]], a: &[[f32; 4]], depth: &[f32], normal_prior: &[[f32; 4]]| {
        ao::resolve_reference(
            w,
            [7, 5],
            Current {
                ao: &fresh,
                points: &points,
                normals: &normal,
                motion: Some(m),
            },
            Some(Previous {
                ao: a,
                surface: Surface {
                    depth,
                    normals: normal_prior,
                },
            }),
        )
        .unwrap()
    };
    let result = run(&motion, &history, &d, &normal);
    assert_eq!(result.previous_pixel, Some([8, 5]));
    assert_eq!(result.reason, 4);
    assert!((result.ao[0] - 0.755).abs() < 1e-6, "{result:?}");
    history[center + 1][0] = 0.61;
    let clamped = run(&motion, &history, &d, &normal);
    assert!((clamped.ao[0] - 0.725).abs() < 1e-6);
    motion[center][2] = 0.;
    motion[center][3] = 3.;
    assert_eq!(run(&motion, &history, &d, &normal).reason, 1);
    motion[center] = [0., 0., 1., 4.];
    assert_eq!(run(&motion, &history, &d, &normal).reason, 2);
    motion[center] = [shift, 0., 1., 4.];
    let mut old_d = d;
    old_d[center + 1] = 1.;
    assert_eq!(run(&motion, &history, &old_d, &normal).reason, 3);
    old_d[center + 1] = device_depth(c.projection, 3.);
    assert_eq!(run(&motion, &history, &old_d, &normal).reason, 3);
    let mut old_n = normal;
    old_n[center + 1] = [0., 1., 0., 1.];
    assert_eq!(run(&motion, &history, &d, &old_n).reason, 3);
    history[center + 1][0] = f32::NAN;
    assert_eq!(run(&motion, &history, &d, &normal).reason, 3);
}
#[test]
fn exact_ambient_only_and_binding_roles() {
    let a = [10., 4., 1., 0.5];
    let ambient = [2., 1., 0.25, 0.];
    let visibility = [0.5, 8., 1., 0.];
    assert_eq!(
        ao::composite_reference(a, ambient, visibility),
        Ok([9., 3.5, 0.875, 0.5])
    );
    assert_eq!(
        ao::composite_reference(a, [12., 0., 0., 0.], visibility),
        Ok(a.map(f64::from))
    );
    assert_eq!(
        ao::composite_reference(a, ambient, [1., 0., 0., 0.]),
        Ok(a.map(f64::from))
    );
    assert_eq!(
        ao::composite_reference([f32::NAN, 0., 0., 1.], ambient, visibility),
        Err(Refusal::InvalidPixel)
    );
    let e = [16, 12];
    let base = View {
        resource: id(1),
        format: Format::Float4,
        extent: e,
        samples: 1,
        mip: 0,
        slice: 0,
    };
    let mut march = std::array::from_fn::<_, 4, _>(|i| View {
        resource: id(i as u64 + 1),
        ..base
    });
    march[0].format = Format::DepthR32Float;
    assert_eq!(ao::validate_views(e, Pass::March, &march), Ok(()));
    assert_eq!(
        ao::validate_views(e, Pass::March, &march[..3]),
        Err(Refusal::InvalidViews)
    );
    let mut wrong = march;
    wrong[2].resource = wrong[1].resource;
    assert_eq!(
        ao::validate_views(e, Pass::March, &wrong),
        Err(Refusal::AliasedViews)
    );
    wrong = march;
    wrong[2].samples = 4;
    assert_eq!(
        ao::validate_views(e, Pass::March, &wrong),
        Err(Refusal::InvalidViews)
    );
    wrong = march;
    wrong[0].format = Format::Float4;
    assert_eq!(
        ao::validate_views(e, Pass::March, &wrong),
        Err(Refusal::InvalidViews)
    );
}
#[test]
fn binary32_motion_boundary_and_integer_support_are_exact() {
    let mut p = frame(1);
    p.extent = [8, 3];
    p.projection = Projection {
        near: 1.,
        far: 4.,
        tan_half_fov: [1., 1.],
    };
    let mut c = p;
    c.stamp = frame(2).stamp;
    c.clock_ns = frame(2).clock_ns;
    let w = active(c, inputs(c), Some(p));
    let depth = [0.75; 24];
    let normals = [[0., 0., -1., 1.]; 24];
    let mut points = [[0.; 4]; 24];
    for (i, dst) in points.iter_mut().enumerate() {
        let v = ao::reconstruct(
            p.projection,
            p.extent,
            [(i % 8) as u32, (i / 8) as u32],
            depth[i],
        )
        .unwrap()
        .unwrap();
        *dst = [v[0] as f32, v[1] as f32, v[2] as f32, 1.];
    }
    let mut fresh = [[0.75, 8., 1., 0.]; 24];
    fresh[10][0] = 0.5;
    let old = [0.625, 8., 1., 0.];
    let verify = |m, prior| {
        ao::resolve_reference(
            w,
            [3, 1],
            Current {
                ao: &fresh,
                points: &points,
                normals: &normals,
                motion: Some(&[m; 24]),
            },
            Some(Previous {
                ao: &[prior; 24],
                surface: Surface {
                    depth: &depth,
                    normals: &normals,
                },
            }),
        )
        .unwrap()
    };
    // The representable 1/8-pixel boundary shares the exact nearest texel.
    let at = verify([0.015625, 0., 1., 4.], old);
    assert_eq!(at.previous_pixel, Some([3, 1]));
    assert_eq!(at.ao, [0.65625, 8., 1., 0.]);
    let out = verify([0.0157, 0., 1., 4.], old);
    assert_eq!(out.reason, 2);
    assert_eq!(out.ao, [0.75, 8., 1., 0.]);
    let fractional = verify([0., 0., 1., 4.], [0.625, 8.5, 1., 0.]);
    assert_eq!(fractional.reason, 3);
    assert_eq!(fractional.ao, [0.75, 8., 1., 0.]);
}

#[test]
fn explicit_binary32_ao_finite_guard_preserves_ieee_classes_and_existing_lane_rules() {
    // All exponent classes in both signs, with the mantissa endpoints, signaling
    // and quiet NaN boundary, and adjacent payloads. In particular signed zeros,
    // denormals and maximum finite values are finite; all infinity/NaN payloads
    // are not. This checks only finiteness, not the subsequent AO range rules.
    for sign in [0u32, 0x80000000] {
        for exponent in 0..=255u32 {
            for mantissa in [0, 1, 0x3fffff, 0x400000, 0x400001, 0x7fffff] {
                let raw = sign | (exponent << 23) | mantissa;
                assert_eq!(
                    raw & 0x7f800000 != 0x7f800000,
                    f32::from_bits(raw).is_finite(),
                    "raw {raw:08x}"
                );
            }
        }
    }
    let base = [10., 4., 1., 0.5];
    let ambient = [2., 1., 0.25, 0.];
    let good = [0.5, 8., 1., 0.];
    let darkened = Ok([9., 3.5, 0.875, 0.5]);
    assert_eq!(ao::composite_reference(base, ambient, good), darkened);
    assert_eq!(
        ao::composite_reference(base, ambient, [0.5, -0., 1., -0.]),
        darkened
    );
    for lane in 0..4 {
        for bits in [
            0x7f800000, 0xff800000, 0x7fc00000, 0xffc00000, 0x7f800001, 0xff800001,
        ] {
            let mut invalid = good;
            invalid[lane] = f32::from_bits(bits);
            assert_eq!(
                ao::composite_reference(base, ambient, invalid),
                Ok(base.map(f64::from))
            );
        }
    }
    // Finite is necessary but insufficient: the pre-existing range, integer,
    // valid-receiver and reserved-zero rules must still reject these inputs.
    for invalid in [
        [0., 8., 1., 0.],
        [1.01, 8., 1., 0.],
        [0.5, 8.5, 1., 0.],
        [0.5, 33., 1., 0.],
        [0.5, 8., 0., 0.],
        [0.5, 8., 1., 1.],
    ] {
        assert_eq!(
            ao::composite_reference(base, ambient, invalid),
            Ok(base.map(f64::from))
        );
    }
}
