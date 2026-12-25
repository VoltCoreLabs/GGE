//! Independent portable G09 domain/authority/shape contract; no native claims.
use gge_core::frame_graph::*;
fn shape(domain: Domain) -> Shape {
    Shape {
        width: 5,
        height: 3,
        samples: 1,
        format: if matches!(
            domain,
            Domain::WaterBackgroundDepth | Domain::WaterSurfaceDepth
        ) {
            Format::R32DepthFamily
        } else {
            Format::Rgba32Float
        },
        domain,
    }
}
fn declarations() -> [Resource; 12] {
    [
        Domain::SceneLinearRec709,
        Domain::WaterSurfaceDepth,
        Domain::WaterSurfaceNormal,
        Domain::WaterMaterial,
        Domain::WaterDiffuseComponent,
        Domain::WaterBackgroundDepth,
        Domain::WaterBackgroundNormal,
        Domain::WaterBackgroundColor,
        Domain::SceneLinearRec709,
        Domain::WaterReflectionHit,
        Domain::WaterTransmissionHit,
        Domain::WaterDiagnostic,
    ]
    .map(shape)
    .into_iter()
    .enumerate()
    .map(|(i, shape)| Resource {
        id: ResourceId(i as u16),
        shape,
        storage: if i < 8 {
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
fn plan(resources: &[Resource; 12], exports: &[ResourceId]) -> Result<Compiled, PlanError> {
    let reads = resources[..8]
        .iter()
        .map(|r| Port {
            id: r.id,
            expected: r.shape,
        })
        .collect::<Vec<_>>();
    let writes = resources[8..]
        .iter()
        .map(|r| Port {
            id: r.id,
            expected: r.shape,
        })
        .collect::<Vec<_>>();
    let v = Variant::new(1).unwrap();
    let pass = Pass {
        id: PassId(10),
        name: "water",
        reads: &reads,
        writes: &writes,
        after: &[],
        variants: Variants::only(v),
    };
    compile(resources, &[pass], exports, v)
}
#[test]
fn water_source_authority_diagnostics_and_distinct_depth_domains() {
    let r = declarations();
    assert!(plan(&r, &[ResourceId(8)]).is_ok());
    assert_ne!(r[1].shape, r[5].shape); // identical native format, different semantic roles
    assert_ne!(r[2].shape, r[6].shape);
    let mut alias = r;
    alias[5].storage = alias[1].storage;
    assert!(matches!(
        plan(&alias, &[ResourceId(8)]),
        Err(PlanError::AmbiguousBacking(_, _))
    ));
    for id in [1, 2, 3, 4, 5, 6, 7, 9, 10, 11] {
        assert!(
            matches!(plan(&r,&[ResourceId(id)]),Err(PlanError::InternalOnly(ResourceId(n))) if n==id)
        );
    }
    for id in 1..8 {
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
                matches!(plan(&r,&[ResourceId(8)]),Err(PlanError::InternalOnly(ResourceId(n))) if n==id as u16)
            );
        }
    }
    for id in [9, 10, 11] {
        for storage in [
            Storage::Input { backing: 90 },
            Storage::PreviousHistory { backing: 90 },
            Storage::NextHistory,
            Storage::ExternalOutput { backing: 90 },
        ] {
            let mut r = r;
            r[id].storage = storage;
            assert!(
                matches!(plan(&r,&[ResourceId(8)]),Err(PlanError::InternalOnly(ResourceId(n))) if n==id as u16)
            );
        }
    }
}
#[test]
fn water_exact_single_sample_and_bounded_native_shape_contract() {
    for i in [1, 2, 3, 4, 5, 6, 7, 9, 10, 11] {
        for invalid in [
            Shape {
                samples: 2,
                ..declarations()[i].shape
            },
            Shape {
                width: 4097,
                ..declarations()[i].shape
            },
            Shape {
                width: 1024,
                height: 257,
                ..declarations()[i].shape
            },
            Shape {
                width: 0,
                ..declarations()[i].shape
            },
            Shape {
                format: Format::Rgba16Float,
                ..declarations()[i].shape
            },
        ] {
            let mut r = declarations();
            r[i].shape = invalid;
            assert!(
                matches!(plan(&r,&[ResourceId(8)]),Err(PlanError::InvalidShape(ResourceId(n))) if n==i as u16)
            );
        }
    }
}
