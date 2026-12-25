//! Independent portable G11 closed component authority, no native claim.
use gge_core::frame_graph::*;
fn declarations() -> [Resource; 8] {
    [
        Domain::SceneLinearRec709,
        Domain::WeatherDirect,
        Domain::WeatherAmbient,
        Domain::WeatherSky,
        Domain::WeatherSurfaceMask,
        Domain::WeatherDeviceDepth,
        Domain::SceneLinearRec709,
        Domain::WeatherDiagnostic,
    ]
    .map(|domain| Shape {
        width: 5,
        height: 3,
        samples: 1,
        domain,
        format: if domain == Domain::WeatherDeviceDepth {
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
fn plan(resources: &[Resource; 8], exports: &[ResourceId]) -> Result<Compiled, PlanError> {
    let port = |r: &Resource| Port {
        id: r.id,
        expected: r.shape,
    };
    let reads = resources[..6].iter().map(port).collect::<Vec<_>>();
    let writes = resources[6..].iter().map(port).collect::<Vec<_>>();
    let v = Variant::new(1).unwrap();
    let pass = Pass {
        id: PassId(10),
        name: "weather",
        reads: &reads,
        writes: &writes,
        after: &[],
        variants: Variants::only(v),
    };
    compile(resources, &[pass], exports, v)
}
#[test]
fn weather_exact_current_owned_component_authority_and_internal_diagnostic() {
    let r = declarations();
    assert!(plan(&r, &[ResourceId(6)]).is_ok());
    assert_ne!(r[1].shape, r[2].shape);
    assert_ne!(r[1].shape, r[3].shape);
    for id in [1, 2, 3, 4, 5, 7] {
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
    for storage in [
        Storage::Input { backing: 90 },
        Storage::PreviousHistory { backing: 90 },
        Storage::NextHistory,
        Storage::ExternalOutput { backing: 90 },
    ] {
        let mut r = r;
        r[7].storage = storage;
        assert!(matches!(
            plan(&r, &[ResourceId(6)]),
            Err(PlanError::InternalOnly(ResourceId(7)))
        ));
    }
}
#[test]
fn weather_exact_single_sample_and_bounded_native_shapes() {
    let r = declarations();
    for i in [1, 2, 3, 4, 5, 7] {
        for invalid in [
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
            r[i].shape = invalid;
            assert!(
                matches!(plan(&r,&[ResourceId(6)]),Err(PlanError::InvalidShape(ResourceId(n))) if n==i as u16)
            );
        }
    }
}
