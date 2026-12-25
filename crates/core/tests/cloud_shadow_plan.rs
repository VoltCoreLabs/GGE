//! Exact portable G08 owned ground receiver component authority.
use gge_core::frame_graph::*;
fn declarations() -> [Resource; 8] {
    [
        Domain::SceneLinearRec709,
        Domain::CloudShadowDirect,
        Domain::CloudShadowDepth,
        Domain::CloudShadowNormal,
        Domain::CloudShadowReceiverMask,
        Domain::SceneLinearRec709,
        Domain::CloudShadowOptical,
        Domain::CloudShadowDiagnostic,
    ]
    .map(|domain| Shape {
        width: 5,
        height: 3,
        samples: 1,
        domain,
        format: if domain == Domain::CloudShadowDepth {
            Format::R32DepthFamily
        } else {
            Format::Rgba32Float
        },
    })
    .into_iter()
    .enumerate()
    .map(|(i, shape)| Resource {
        id: ResourceId(i as u16),
        shape,
        storage: if i < 5 {
            Storage::Input {
                backing: i as u64 + 1,
            }
        } else {
            Storage::Retained
        },
    })
    .collect::<Vec<_>>()
    .try_into()
    .unwrap()
}
fn plan(r: &[Resource; 8], exports: &[ResourceId]) -> Result<Compiled, PlanError> {
    let port = |r: &Resource| Port {
        id: r.id,
        expected: r.shape,
    };
    let reads = r[..5].iter().map(port).collect::<Vec<_>>();
    let writes = r[5..].iter().map(port).collect::<Vec<_>>();
    let v = Variant::new(1).unwrap();
    let pass = Pass {
        id: PassId(10),
        name: "cloud shadow",
        reads: &reads,
        writes: &writes,
        after: &[],
        variants: Variants::only(v),
    };
    compile(r, &[pass], exports, v)
}
#[test]
fn cloud_shadow_current_ground_authority_and_internal_diagnostics() {
    let r = declarations();
    assert!(plan(&r, &[ResourceId(5)]).is_ok());
    assert_ne!(r[1].shape, r[3].shape);
    assert_ne!(r[3].shape, r[4].shape);
    for id in [1, 2, 3, 4, 6, 7] {
        assert!(
            matches!(plan(&r,&[ResourceId(id)]),Err(PlanError::InternalOnly(ResourceId(n))) if n==id)
        );
    }
    for id in 1..5 {
        for storage in [
            Storage::Transient,
            Storage::Retained,
            Storage::PreviousHistory { backing: 90 },
            Storage::NextHistory,
            Storage::ExternalOutput { backing: 90 },
        ] {
            let mut r = r;
            r[id].storage = storage;
            assert!(
                matches!(plan(&r,&[ResourceId(5)]),Err(PlanError::InternalOnly(ResourceId(n))) if n==id as u16)
            );
        }
    }
    for id in [6, 7] {
        for storage in [
            Storage::Input { backing: 90 },
            Storage::PreviousHistory { backing: 90 },
            Storage::NextHistory,
            Storage::ExternalOutput { backing: 90 },
        ] {
            let mut r = r;
            r[id].storage = storage;
            assert!(
                matches!(plan(&r,&[ResourceId(5)]),Err(PlanError::InternalOnly(ResourceId(n))) if n==id as u16)
            );
        }
    }
}
#[test]
fn cloud_shadow_exact_single_sample_and_bounded_native_shape() {
    let r = declarations();
    for i in [1, 2, 3, 4, 6, 7] {
        for shape in [
            Shape {
                samples: 2,
                ..r[i].shape
            },
            Shape {
                width: 4097,
                ..r[i].shape
            },
            Shape {
                width: 1024,
                height: 257,
                ..r[i].shape
            },
            Shape {
                width: 0,
                ..r[i].shape
            },
            Shape {
                format: Format::Rgba16Float,
                ..r[i].shape
            },
        ] {
            let mut r = r;
            r[i].shape = shape;
            assert!(
                matches!(plan(&r,&[ResourceId(5)]),Err(PlanError::InvalidShape(ResourceId(n))) if n==i as u16)
            );
        }
    }
}
