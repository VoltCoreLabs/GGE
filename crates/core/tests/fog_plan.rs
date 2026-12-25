//! Independent portable G07 domain/authority/shape contract; no native claims.
use gge_core::frame_graph::*;
fn shape(domain: Domain) -> Shape {
    Shape {
        width: 5,
        height: 3,
        samples: 1,
        format: if matches!(domain, Domain::FogBackDepth | Domain::FogFrontDepth) {
            Format::R32DepthFamily
        } else {
            Format::Rgba32Float
        },
        domain,
    }
}
fn declarations() -> [Resource; 9] {
    [
        Domain::SceneLinearRec709,
        Domain::FogBackground,
        Domain::FogBackDepth,
        Domain::FogFrontLayer,
        Domain::FogFrontDepth,
        Domain::FogSurfaceMask,
        Domain::SceneLinearRec709,
        Domain::FogOpticalDiagnostic,
        Domain::FogSampleDiagnostic,
    ]
    .map(shape)
    .into_iter()
    .enumerate()
    .map(|(i, shape)| Resource {
        id: ResourceId(i as u16),
        shape,
        storage: if i < 6 {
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
fn plan(resources: &[Resource; 9], exports: &[ResourceId]) -> Result<Compiled, PlanError> {
    let reads = resources[..6]
        .iter()
        .map(|r| Port {
            id: r.id,
            expected: r.shape,
        })
        .collect::<Vec<_>>();
    let writes = resources[6..]
        .iter()
        .map(|r| Port {
            id: r.id,
            expected: r.shape,
        })
        .collect::<Vec<_>>();
    let v = Variant::new(1).unwrap();
    let pass = Pass {
        id: PassId(10),
        name: "fog",
        reads: &reads,
        writes: &writes,
        after: &[],
        variants: Variants::only(v),
    };
    compile(resources, &[pass], exports, v)
}
#[test]
fn fog_source_authority_diagnostics_and_distinct_depth_domains() {
    let r = declarations();
    assert!(plan(&r, &[ResourceId(6)]).is_ok());
    assert_ne!(r[2].shape, r[4].shape); // identical native format, different semantic roles
    for id in [1, 2, 3, 4, 5, 7, 8] {
        assert!(
            matches!(plan(&r,&[ResourceId(id)]),Err(PlanError::InternalOnly(ResourceId(n))) if n==id)
        );
    }
    for id in 1..6 {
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
                matches!(plan(&r,&[ResourceId(6)]),Err(PlanError::InternalOnly(ResourceId(n))) if n==id as u16)
            );
        }
    }
    for id in [7, 8] {
        for storage in [
            Storage::Input { backing: 90 },
            Storage::PreviousHistory { backing: 90 },
            Storage::NextHistory,
            Storage::ExternalOutput { backing: 90 },
        ] {
            let mut r = r;
            r[id].storage = storage;
            assert!(
                matches!(plan(&r,&[ResourceId(6)]),Err(PlanError::InternalOnly(ResourceId(n))) if n==id as u16)
            );
        }
    }
}
#[test]
fn fog_exact_single_sample_and_bounded_native_shape_contract() {
    for i in [1, 2, 3, 4, 5, 7, 8] {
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
                matches!(plan(&r,&[ResourceId(6)]),Err(PlanError::InvalidShape(ResourceId(n))) if n==i as u16)
            );
        }
    }
}
