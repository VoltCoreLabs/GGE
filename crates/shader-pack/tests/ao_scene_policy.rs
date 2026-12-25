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
    assert_eq!(scene::vertices().len(), 24);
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
