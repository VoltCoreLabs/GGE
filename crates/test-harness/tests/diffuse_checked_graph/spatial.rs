//! One additional native route in the existing joint diffuse fixture.
use super::*;
use gge_shader_pack::{ao, diffuse};

fn wire<const WIRE: usize, const BYTES: usize>(words: [u32; WIRE]) -> [u8; BYTES] {
    assert_eq!(WIRE * 4, BYTES);
    std::array::from_fn(|i| words[i / 4].to_le_bytes()[i % 4])
}

pub(super) fn run() {
    let (d, c) = device();
    let initial = chart(false);
    let base = input(&d, &initial.base);
    let direct = input(&d, &initial.direct);
    let aperture = input(&d, &initial.aperture);
    let inputs = [&base, &direct, &aperture];
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let depth = ResourceDesc::Depth {
        width: W,
        height: H,
        format: DepthFormat::D32Float,
    };
    let color = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Color,
    };
    let storage = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let Configured::Allocated(set) = arena
        .configure(&[
            depth, depth, color, color, color, color, storage, storage, storage, storage, color,
            storage, storage, storage, storage, storage, storage, storage, storage,
        ])
        .unwrap()
    else {
        panic!()
    };
    let ts = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let extras = [
        (ResourceId(24), arena.ticket(set, 16).unwrap()),
        (ResourceId(25), arena.ticket(set, 17).unwrap()),
        (ResourceId(26), arena.ticket(set, 18).unwrap()),
    ];
    let epoch = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let mut vs = None;
    unsafe {
        d.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
            .unwrap();
    }
    let vs = vs.unwrap();
    let geo = geo_shader(&d);
    let gather = compute(
        &d,
        GATHER,
        s!("CSDiffuseGather"),
        &[
            "DeviceDepth",
            "WorldNormal",
            "DirectRadiance",
            "DiffuseAlbedo",
            "ExplicitSky",
        ],
        &["FreshBounce", "FreshSky", "GatherDiagnostic"],
        Some(48),
    );
    let resolve = compute(
        &d,
        RESOLVE,
        s!("CSDiffuseTemporal"),
        &[
            "FreshBounce",
            "FreshSky",
            "CurrentDepth",
            "CurrentNormal",
            "CurrentAlbedo",
            "MotionStatus",
            "PreviousBounce",
            "PreviousSky",
            "PreviousDepth",
            "PreviousNormal",
            "PreviousAlbedo",
        ],
        &["ResolvedBounce", "ResolvedSky", "Diagnostic"],
        Some(64),
    );
    let filter = compute(
        &d,
        SPATIAL,
        s!("CSDiffuseSpatial"),
        &[
            "ResolvedBounce",
            "ResolvedSky",
            "CurrentDepth",
            "CurrentNormal",
            "CurrentAlbedo",
        ],
        &["FilteredBounce", "FilteredSky", "SpatialDiagnostic"],
        Some(32),
    );
    let compose = compute(
        &d,
        COMPOSE,
        s!("CSDiffuseComposite"),
        &["LinearBase", "ResolvedBounce", "ResolvedSky"],
        &["Composite"],
        None,
    );
    let geometry_cb = [Some(constants(&d, &[W, H, 0, 0]))];
    let controls = unsafe { DiffuseSpatialConstants::new(&c, epoch, [W, H]).unwrap() };
    let other = unsafe { DiffuseSpatialConstants::new(&c, epoch, [W, H]).unwrap() };
    let geometry = |plan| GraphicsRecipe {
        plan,
        pass: PassId(10),
        vertex: &vs,
        vertex_classes: &[],
        vertex_constants: &[],
        vertex_samplers: &[],
        vertex_reads: 0,
        pixel: &geo,
        pixel_classes: &[],
        pixel_constants: &geometry_cb,
        pixel_samplers: &[],
    };
    let step = |plan, pass, shader| DiffuseSpatialRecipe {
        plan,
        pass: PassId(pass),
        shader,
        constants: &controls,
    };
    let composite = |plan| ComputeRecipe {
        plan,
        pass: PassId(40),
        shader: &compose,
        classes: &[],
        constants: &[],
        samplers: &[],
        threads: [8, 8],
    };
    let recipes = [
        PassRecipe::DiffuseGeometry(geometry(COLD)),
        PassRecipe::DiffuseSpatialGather(step(COLD, 20, &gather)),
        PassRecipe::DiffuseSpatialResolve(step(COLD, 30, &resolve)),
        PassRecipe::DiffuseSpatialFilter(step(COLD, 35, &filter)),
        PassRecipe::DiffuseSpatialComposite(composite(COLD)),
        PassRecipe::DiffuseGeometry(geometry(WARM)),
        PassRecipe::DiffuseSpatialGather(step(WARM, 20, &gather)),
        PassRecipe::DiffuseSpatialResolve(step(WARM, 31, &resolve)),
        PassRecipe::DiffuseSpatialFilter(step(WARM, 35, &filter)),
        PassRecipe::DiffuseSpatialComposite(composite(WARM)),
    ];
    let routes = || {
        vec![
            plan_for(OFF, false, true),
            plan_for(COLD, false, true),
            plan_for(WARM, false, true),
        ]
    };
    let mut crossed = recipes;
    crossed[3] = PassRecipe::DiffuseSpatialFilter(DiffuseSpatialRecipe {
        constants: &other,
        ..step(COLD, 35, &filter)
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, routes(), &crossed) },
        Err(GraphError::InvalidRecipe(COLD, PassId(35)))
    ));
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, epoch, routes(), &recipes) }.unwrap();
    assert!(unsafe { graph.create_joint_diffuse_profiler(&[COLD], 1) }.is_err());
    let before = state(&c);
    let native = bindings_with_extra(graph.plan(COLD).unwrap(), epoch, 1, inputs, ts, 0, &extras);
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, epoch, 1, Some(&arena), &native) },
        Err(GraphError::InvalidDiffuseSpatialControls(COLD, PassId(35)))
    ));
    let mut bad = resolve_wire(false, 3);
    bad[0] = 0.2f32.to_bits();
    bad[7] = 0;
    assert!(matches!(
        unsafe { controls.update(&c, epoch, 1, &wire(gather_wire(3)), &wire(bad)) },
        Err(DiffuseSpatialControlError::InvalidControls)
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
    let mut cold_history: Option<[Image; 2]> = None;
    for (submission, which, current, mask) in [(2, COLD, 0, 3), (3, WARM, 1, 1)] {
        let mut resolve_words = resolve_wire(which == WARM, mask);
        if which == COLD {
            resolve_words[7] = 0;
        }
        unsafe {
            controls
                .update(
                    &c,
                    epoch,
                    submission,
                    &wire(gather_wire(mask)),
                    &wire(resolve_words),
                )
                .unwrap();
        }
        let native = bindings_with_extra(
            graph.plan(which).unwrap(),
            epoch,
            submission,
            inputs,
            ts,
            current,
            &extras,
        );
        let receipt =
            unsafe { graph.execute_frame(which, epoch, submission, Some(&arena), &native) }
                .unwrap();
        assert_eq!(receipt.logical().submission(), submission);
        assert_eq!(
            id(receipt.exports().next().unwrap().texture()),
            id(texture(&arena, ts[15]))
        );
        assert_eq!(state(&c), before);
        let depth = read_floats(&d, &c, texture(&arena, ts[current]), 1);
        let normal = four(&d, &c, texture(&arena, ts[2 + current]));
        let albedo = four(&d, &c, texture(&arena, ts[4 + current]));
        let resolved = [
            four(&d, &c, texture(&arena, ts[6 + current])),
            four(&d, &c, texture(&arena, ts[8 + current])),
        ];
        let filtered = [
            four(&d, &c, texture(&arena, extras[0].1)),
            four(&d, &c, texture(&arena, extras[1].1)),
        ];
        let diag = four(&d, &c, texture(&arena, extras[2].1));
        let output = four(&d, &c, texture(&arena, ts[15]));
        if let Some(old) = cold_history.as_ref() {
            assert_eq!(four(&d, &c, texture(&arena, ts[6])), old[0]);
            assert_eq!(four(&d, &c, texture(&arena, ts[8])), old[1]);
        } else {
            for lane in 0..2 {
                assert_eq!(resolved[lane], four(&d, &c, texture(&arena, ts[11 + lane])));
            }
            cold_history = Some(resolved.clone());
        }
        let nz = NonZeroU64::new(submission).unwrap();
        let geometry = ao::Frame {
            stamp: ao::Stamp {
                generation: NonZeroU64::new(1).unwrap(),
                frame: nz,
                submission: nz,
            },
            extent: [W, H],
            space: ao::Space::OwnedForwardPerspectiveFixedAxes,
            origin: [0.; 3],
            clock_ns: submission,
            camera_cut: which == COLD,
            projection: ao::Projection {
                near: NEAR,
                far: FAR,
                tan_half_fov: TAN,
            },
            settings: ao::Settings {
                radius_m: 1.,
                angular_bias: 0.,
                strength: 1.,
                quality: ao::Quality::Balanced,
            },
        };
        let f = diffuse::Frame {
            geometry,
            settings: diffuse::Settings {
                radius_m: RADIUS,
                thickness_m: THICK,
                bounce: 1.,
                sky: f32::from((mask >> 1) as u8),
                quality: diffuse::Quality::Balanced,
            },
        };
        let mut changed = [0; 2];
        let mut neighbors = [0; 2];
        let mut misses = [0; 2];
        for i in 0..PIXELS {
            let expected = diffuse::spatial(
                f,
                [(i % W as usize) as u32, (i / W as usize) as u32],
                diffuse::SpatialImage {
                    depth: &depth,
                    normals: &normal,
                    albedo: &albedo,
                    bounce: &resolved[0],
                    sky: &resolved[1],
                },
            )
            .unwrap();
            let mut bits = 0u32;
            for (lane, want) in [expected.bounce, expected.sky].into_iter().enumerate() {
                close(filtered[lane][i], want, 3e-5);
                assert_eq!(
                    filtered[lane][i][3].to_bits(),
                    resolved[lane][i][3].to_bits()
                );
                for k in 0..3 {
                    if resolved[lane][i][k] < f32::MIN_POSITIVE {
                        assert_eq!(
                            filtered[lane][i][k].to_bits(),
                            resolved[lane][i][k].to_bits()
                        );
                    }
                }
                if !lit(resolved[lane][i]) {
                    misses[lane] += 1;
                    assert_eq!(
                        filtered[lane][i].map(f32::to_bits),
                        resolved[lane][i].map(f32::to_bits)
                    );
                    assert_eq!(expected.accepted[lane], 0);
                }
                if filtered[lane][i].map(f32::to_bits) != resolved[lane][i].map(f32::to_bits) {
                    changed[lane] += 1;
                    bits |= 1 << lane;
                }
                neighbors[lane] += expected.accepted[lane];
            }
            assert_eq!(
                diag[i],
                [
                    expected.accepted[0] as f32,
                    expected.accepted[1] as f32,
                    bits as f32,
                    0.
                ]
            );
            let orig = initial.base[i];
            let want = std::array::from_fn(|k| {
                if k == 3 {
                    f64::from(orig[k])
                } else {
                    (f64::from(orig[k]) + expected.bounce[k] + expected.sky[k]).min(64.)
                }
            });
            close(output[i], want, 5e-5);
            assert_eq!(output[i][3].to_bits(), orig[3].to_bits());
            if !lit(resolved[0][i]) && !lit(resolved[1][i]) {
                assert_eq!(output[i].map(f32::to_bits), orig.map(f32::to_bits));
            }
        }
        assert!(neighbors[0] > 0 && changed[0] > 0 && misses[0] > 0 && misses[1] > 0);
        if which == COLD {
            assert!(neighbors[1] > 0 && changed[1] > 0);
        } else {
            assert_eq!((neighbors[1], changed[1]), (0, 0));
        }
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (8, 2));
    let native = bindings_with_extra(graph.plan(OFF).unwrap(), epoch, 4, inputs, ts, 0, &extras);
    let receipt = unsafe { graph.execute_frame(OFF, epoch, 4, None, &native) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (8, 2));
    assert_eq!(four(&d, &c, &base.texture), initial.base);
    assert_eq!(state(&c), before);
}
