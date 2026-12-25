#[path = "ao_support/scene.rs"]
mod scene;
use gge_shader_pack::ao::{
    self, Action, Current, Format, Frame, Inputs, Previous, Proven, Quality, Role, Surface, View,
};
use std::num::NonZeroU64;
fn id(i: u64) -> NonZeroU64 {
    NonZeroU64::new(i).unwrap()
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
#[test]
fn actual_geometry_fixture_has_contact_far_edge_motion_rejection_and_history_contribution_for_all_qualities()
 {
    for quality in [Quality::Low, Quality::Balanced, Quality::High] {
        let a = scene::frame(1, 1, scene::EXTENT, [0.; 3], 0, quality, false);
        let b = scene::frame(
            2,
            1,
            scene::EXTENT,
            [0.41, 0.06, 0.],
            33_333_333,
            quality,
            false,
        );
        let wire = scene::uniform(b, Some(a));
        assert_eq!(wire.len(), 144);
        assert_eq!(&wire[128..132], &1f32.to_le_bytes());
        assert_eq!(&scene::uniform(a, None)[128..132], &0f32.to_le_bytes());
        let pa = scene::pixels(a);
        let pb = scene::pixels(b);
        let da: Vec<_> = pa.iter().map(|p| p.depth).collect();
        let db: Vec<_> = pb.iter().map(|p| p.depth).collect();
        let na: Vec<_> = pa.iter().map(|p| p.normal).collect();
        let nb: Vec<_> = pb.iter().map(|p| p.normal).collect();
        let build = |f: Frame, d: &[f32], n: &[[f32; 4]]| {
            let mut factors = Vec::new();
            let mut points = Vec::new();
            for y in 0..f.extent[1] {
                for x in 0..f.extent[0] {
                    let q = ao::reference(
                        f,
                        [x, y],
                        Surface {
                            depth: d,
                            normals: n,
                        },
                    )
                    .unwrap();
                    factors.push(q.ao().map(|v| v as f32));
                    points.push(q.point.map(|v| v as f32));
                }
            }
            (factors, points)
        };
        let (old, _) = build(a, &da, &na);
        let (fresh, points) = build(b, &db, &nb);
        let motions: Vec<_> = pb
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                scene::motion(
                    b,
                    Some((a, &da)),
                    i as u32 % b.extent[0],
                    i as u32 / b.extent[0],
                    p,
                )
            })
            .collect();
        let Action::Active(plan) = ao::select(true, b, Some(inputs(b)), Some(a)).unwrap() else {
            panic!("fixture active")
        };
        let mut contact = 0;
        let mut far = 0;
        let mut sky = 0;
        let mut shifted = 0;
        let mut changed = 0;
        let mut rejected = 0;
        for (i, p) in pb.iter().enumerate() {
            assert_eq!(p.ambient[3], 0.);
            assert!(
                p.ambient[..3]
                    .iter()
                    .zip(p.original)
                    .all(|(&a, b)| a >= 0. && a <= b)
            );
            if fresh[i][0] < 0.995 && (p.kind == scene::Kind::Wall || p.kind == scene::Kind::Floor)
            {
                contact += 1;
            }
            if p.kind == scene::Kind::Sky {
                assert_eq!(fresh[i], [1., 0., 0., 0.]);
                sky += 1;
            }
            let r = ao::resolve_reference(
                plan,
                [i as u32 % b.extent[0], i as u32 / b.extent[0]],
                Current {
                    ao: &fresh,
                    points: &points,
                    normals: &nb,
                    motion: Some(&motions),
                },
                Some(Previous {
                    ao: &old,
                    surface: Surface {
                        depth: &da,
                        normals: &na,
                    },
                }),
            )
            .unwrap();
            if scene::far_edge(&pb, b.extent, i) && fresh[i][0] == 1. && r.ao[0] == 1. {
                far += 1;
            }
            if r.previous_pixel
                .is_some_and(|p| p != [i as u32 % b.extent[0], i as u32 / b.extent[0]])
            {
                shifted += 1;
            }
            if r.previous_pixel.is_some() && r.ao.map(|v| v as f32) != fresh[i] {
                changed += 1;
            }
            if motions[i][3] == 3. {
                assert!(r.previous_pixel.is_none());
                rejected += 1;
            }
        }
        assert!(
            contact > 0 && far > 0 && sky > 0 && shifted > 0 && changed > 0 && rejected > 0,
            "{quality:?}: contact={contact} far={far} sky={sky} shifted={shifted} changed={changed} rejected={rejected}"
        );
    }
}

#[test]
fn raster_lattice_tessellation_preserves_static_world_coverage_depth_and_motion_inputs() {
    // All unique actual native Producer camera/extent pairs, including off/cut/moved,
    // foreign-owner, profile, resumed and resized cases shared by nine fixtures.
    let cases = [
        ([32, 24], [0., 0., 0.]),
        ([32, 24], [0.41, 0.06, 0.]),
        ([32, 24], [0.5, 0.08, 0.]),
        ([32, 24], [0.55, 0.08, 0.]),
        ([32, 24], [0.6, 0.09, 0.]),
        ([32, 24], [0.65, 0.09, 0.]),
        ([33, 25], [0.65, 0.09, 0.]),
        ([32, 24], [0.15, 0., 0.]),
        ([32, 24], [0.2, 0., 0.]),
        ([32, 24], [0.25, 0., 0.]),
        ([33, 25], [0.25, 0., 0.]),
        ([32, 24], [0.6, 0.08, 0.]),
        ([33, 25], [0.6, 0.08, 0.]),
        ([32, 24], [0.1, 0.1, 0.1]),
        ([33, 25], [0., 0., 0.]),
    ];
    // Regression witness: analytic ray sees the Contact plane at the exact pixel
    // whose unaligned right edge snapped to x=17.5 and excluded it in actual CI.
    let original = scene::frame(1, 1, cases[0].0, cases[0].1, 0, Quality::Low, false);
    assert_eq!(scene::pixel(original, 17, 7).kind, scene::Kind::Contact);
    let p = scene::pixel(original, 17, 7).point.unwrap();
    assert!((p[0] - 0.3699).abs() < 1e-6);
    let unsnapped_right =
        (0.5 + 0.5 * f64::from(0.37f32) / (f64::from(5.48f32) * f64::from(0.72f32))) * 32.;
    assert!(unsnapped_right > 17.5 && unsnapped_right < 17.5 + 0.5 / 256.);
    assert_eq!((unsnapped_right * 256.).round_ties_even() / 256., 17.5);

    let cross = |a: [i64; 2], b: [i64; 2], p: [i64; 2]| {
        (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
    };
    let mut max_depth_error = 0f64;
    let mut max_world_error = 0f64;
    let mut floor_pixels = 0;
    for (extent, origin) in cases {
        let f = scene::frame(2, 1, extent, origin, 0, Quality::Low, false);
        let mesh = scene::vertices(f).expect("all authored charts must admit a lattice mesh");
        assert!((12..=72).contains(&mesh.len()) && mesh.len().is_multiple_of(3));
        let wire = scene::uniform(f, None);
        let cb: Vec<f32> = wire[..64]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&p| f32::from_le_bytes(p))
            .collect();
        let truth = scene::pixels(f);
        // Model the actual uploaded row-major VP and both binary32 mul/add forms.
        // Independent integer raster intersections + f64 perspective interpolation
        // are compared against the pre-existing analytical world rays, not GPU readback.
        for fused in [false, true] {
            let triangles: Vec<_> = mesh
                .as_chunks::<3>()
                .0
                .iter()
                .map(|tri| {
                    std::array::from_fn::<_, 3, _>(|i| {
                        let v = tri[i];
                        let w = v[2] + cb[15];
                        let clip = |k: usize| {
                            if fused {
                                v[k].mul_add(cb[k * 5], cb[12 + k])
                            } else {
                                v[k] * cb[k * 5] + cb[12 + k]
                            }
                        };
                        let screen = [
                            f64::from((clip(0) / w * 0.5 + 0.5) * extent[0] as f32),
                            f64::from((clip(1) / w * -0.5 + 0.5) * extent[1] as f32),
                        ];
                        let grid = screen.map(|p| (p * 256.).round_ties_even() as i64);
                        for k in 0..2 {
                            assert!((screen[k] - grid[k] as f64 / 256.).abs() < 0.25 / 256.);
                            assert!(screen[k] > 0. && screen[k] < f64::from(extent[k]));
                        }
                        (grid, f64::from(clip(2) / w), f64::from(w), v)
                    })
                })
                .collect();
            for (i, expected) in truth.iter().enumerate() {
                let x = i as u32 % extent[0];
                let y = i as u32 / extent[0];
                let q = [i64::from(x) * 256 + 128, i64::from(y) * 256 + 128];
                let mut hit = None;
                let mut nearest = 1.;
                for tri in &triangles {
                    let [a, b, c] = tri.map(|v| v.0);
                    let area = cross(a, b, c);
                    if area == 0 {
                        continue;
                    }
                    let e = [cross(b, c, q), cross(c, a, q), cross(a, b, q)];
                    // D3D11 top-left rule on integral n.8 sample centers. The
                    // exterior polygon has no center on an edge; the fan's
                    // shared internal diagonal is owned by exactly one triangle.
                    let sign = area.signum();
                    let admitted = |a: [i64; 2], b: [i64; 2], v: i64| {
                        let dx = (b[0] - a[0]) * sign;
                        let dy = (b[1] - a[1]) * sign;
                        v * sign > 0 || (v == 0 && (dy < 0 || dy == 0 && dx > 0))
                    };
                    if !admitted(b, c, e[0]) || !admitted(c, a, e[1]) || !admitted(a, b, e[2]) {
                        continue;
                    }
                    let weights = e.map(|e| e as f64 / area as f64);
                    let depth: f64 = (0..3).map(|j| weights[j] * tri[j].1).sum();
                    if depth >= nearest {
                        continue;
                    }
                    nearest = depth;
                    let perspective: [f64; 3] = std::array::from_fn(|j| weights[j] / tri[j].2);
                    let total: f64 = perspective.iter().sum();
                    let world = std::array::from_fn::<_, 3, _>(|k| {
                        (0..3)
                            .map(|j| perspective[j] * f64::from(tri[j].3[k]))
                            .sum::<f64>()
                            / total
                    });
                    hit = Some((world, [tri[0].3[3], tri[0].3[4], tri[0].3[5], 1.]));
                }
                match (expected.point, hit) {
                    (None, None) => assert_eq!(nearest, 1.),
                    (Some(p), Some((world, normal))) => {
                        assert_eq!(expected.normal, normal, "{extent:?} {origin:?} pixel {i}");
                        max_depth_error =
                            max_depth_error.max((nearest - f64::from(expected.depth)).abs());
                        let error = p
                            .into_iter()
                            .zip(world)
                            .map(|(a, b)| (a - b).abs())
                            .fold(0., f64::max);
                        max_world_error = max_world_error.max(error);
                        assert!(
                            (nearest - f64::from(expected.depth)).abs() <= 1e-6,
                            "{extent:?} {origin:?} pixel {i} depth"
                        );
                        assert!(
                            error < 1e-5,
                            "{extent:?} {origin:?} pixel {i} world {p:?} vs {world:?}"
                        );
                        floor_pixels += usize::from(expected.kind == scene::Kind::Floor);
                        // PreviousClip/CurrentClip are projections of this SAME world point;
                        // their independently modeled UV delta must retain the tight native
                        // motion precision even for a translated camera and the oblique floor.
                        let uv = |p: [f64; 3], origin: [f32; 3]| {
                            let w = std::array::from_fn::<_, 3, _>(|k| p[k] - f64::from(origin[k]));
                            [
                                0.5 + 0.5 * w[0] / (w[2] * f64::from(f.projection.tan_half_fov[0])),
                                0.5 - 0.5 * w[1] / (w[2] * f64::from(f.projection.tan_half_fov[1])),
                            ]
                        };
                        let current = uv(world, origin);
                        let expected_current = uv(p, origin);
                        for (prior_extent, prior_origin) in cases {
                            if prior_extent != extent {
                                continue;
                            }
                            let old = uv(world, prior_origin);
                            let expected_old = uv(p, prior_origin);
                            for k in 0..2 {
                                assert!(
                                    ((old[k] - current[k])
                                        - (expected_old[k] - expected_current[k]))
                                        .abs()
                                        < 2e-5
                                );
                            }
                        }
                    }
                    _ => panic!(
                        "{extent:?} {origin:?} pixel {i}: native mesh coverage differs from static ray"
                    ),
                }
            }
        }
    }
    assert!(floor_pixels > 0);
    eprintln!(
        "static mesh CPU model: max D32 error={max_depth_error:.9} max world error={max_world_error:.9} floor witnesses={floor_pixels}"
    );
}
