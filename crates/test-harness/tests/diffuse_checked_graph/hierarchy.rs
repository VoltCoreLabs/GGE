//! Exact old/new owned native comparison, reusing the existing diffuse chart,
//! reflection/compile/native resource helpers and cold resolve/composite.
use super::*;
use gge_core::frame_graph::depth_hierarchy::{DepthHierarchyLayout, DepthProjection};
const HIZ: PlanId = PlanId(3);
const COUNTS: Shape = Shape {
    domain: Domain::DiffuseVisibilityCounts,
    ..HDR
};
const HGATHER: &str = include_str!("../../../../shaders/gi/diffuse_hierarchy_gather_cs.hlsl");
const SEED: &str = include_str!("../../../../shaders/common/depth_hierarchy_seed_cs.hlsl");
const REDUCE: &str = include_str!("../../../../shaders/common/depth_hierarchy_reduce_cs.hlsl");
fn hierarchy_plan(layout: DepthHierarchyLayout) -> CheckedExecutionPlan {
    let v = Variant::new(HIZ.0).unwrap();
    let ranges = [1, 2, 3].map(|i| port(18 + u16::from(i), layout.shape(i).unwrap()));
    let mut decl = DECL.to_vec();
    decl.extend(ranges.map(|p| resource(p.id.0, p.expected, Storage::Retained)));
    decl.push(resource(22, COUNTS, Storage::Retained));
    let geo = [
        port(4, NORMAL),
        port(5, MOTION),
        port(6, ALBEDO),
        port(3, DEPTH),
    ];
    let gather = [
        port(3, DEPTH),
        port(4, NORMAL),
        port(1, DIRECT),
        port(6, ALBEDO),
        port(2, APERTURE),
        ranges[0],
        ranges[1],
        ranges[2],
    ];
    let outputs = [
        port(7, BOUNCE),
        port(8, SKY),
        port(9, GATHER_DIAG),
        port(22, COUNTS),
    ];
    let resolve = [
        port(7, BOUNCE),
        port(8, SKY),
        port(3, DEPTH),
        port(4, NORMAL),
        port(6, ALBEDO),
    ];
    let resolved = [port(10, BOUNCE), port(11, SKY), port(12, TEMP_DIAG)];
    let compose = [port(0, HDR), port(10, BOUNCE), port(11, SKY)];
    let composed = [port(13, HDR)];
    let export = [ResourceId(13)];
    let pass = |id, name, reads, writes| Pass {
        id: PassId(id),
        name,
        reads,
        writes,
        after: &[],
        variants: Variants::only(v),
    };
    let passes = [
        pass(10, "owned geometry", &[], &geo),
        pass(11, "shared depth seed", &geo[3..], &ranges[..1]),
        pass(12, "shared depth reduce4", &ranges[..1], &ranges[1..2]),
        pass(13, "shared depth reduce8", &ranges[1..2], &ranges[2..]),
        pass(20, "hierarchical joint gather", &gather, &outputs),
        pass(30, "cold joint resolve", &resolve, &resolved),
        pass(40, "same original composite", &compose, &composed),
    ];
    let compiled = compile(&decl, &passes, &export, v).unwrap();
    CheckedExecutionPlan::new(
        HIZ,
        Mode::Execute,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports: &export,
            history: &HISTORY,
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}
fn simple_compute(d: &ID3D11Device, source: &str, entry: PCSTR) -> ID3D11ComputeShader {
    let bytes = compile_native(source, entry, s!("cs_5_0"));
    let mut shader = None;
    unsafe {
        d.CreateComputeShader(&bytes, None::<&ID3D11ClassLinkage>, Some(&mut shader))
            .unwrap()
    };
    shader.unwrap()
}
fn bits(image: Image) -> Vec<[u32; 4]> {
    image.into_iter().map(|p| p.map(f32::to_bits)).collect()
}
#[test]
fn actual_owned_hierarchy_joint_diffuse_preserves_both_lanes_and_visibility_counts() {
    gge_shader_pack::verify_fullscreen_slices(META, VS, PS).unwrap();
    let (d, c) = device();
    let layout = DepthHierarchyLayout::new([W, H], 3).unwrap();
    let initial = chart(false);
    let base = input(&d, &initial.base);
    let direct = input(&d, &initial.direct);
    let aperture = input(&d, &initial.aperture);
    let inputs = [&base, &direct, &aperture];
    let host = input(&d, &vec![[0.25, 0.5, 0.75, 1.]; PIXELS]);
    let consumer = input(&d, &vec![[0.; 4]; PIXELS]);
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
    let mut descriptors = vec![
        depth, depth, color, color, color, color, storage, storage, storage, storage, color,
        storage, storage, storage, storage, storage,
    ];
    descriptors.extend((1..=3).map(|level| {
        let shape = layout.shape(level).unwrap();
        ResourceDesc::Texture {
            width: shape.width,
            height: shape.height,
            format: TextureFormat::Rgba32Float,
            role: TextureRole::Storage,
        }
    }));
    descriptors.push(storage);
    let Configured::Allocated(set) = arena.configure(&descriptors).unwrap() else {
        panic!()
    };
    let ts = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let extra: [_; 4] = std::array::from_fn(|i| {
        (
            ResourceId(19 + i as u16),
            arena.ticket(set, 16 + i).unwrap(),
        )
    });
    let epoch = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let controls = unsafe { DiffuseHierarchyConstants::new(&c, epoch, layout) }.unwrap();
    let mut vs = None;
    unsafe {
        d.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
            .unwrap()
    };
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
    let hiz = compute(
        &d,
        HGATHER,
        s!("CSDiffuseHierarchyGather"),
        &[
            "DeviceDepth",
            "WorldNormal",
            "DirectRadiance",
            "DiffuseAlbedo",
            "ExplicitSky",
            "Range2",
            "Range4",
            "Range8",
        ],
        &[
            "FreshBounce",
            "FreshSky",
            "GatherDiagnostic",
            "VisibilityCounts",
        ],
        Some(48),
    );
    let seed = simple_compute(&d, SEED, s!("CSDepthHierarchySeed"));
    let reduce = simple_compute(&d, REDUCE, s!("CSDepthHierarchyReduce"));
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
    let compose = compute(
        &d,
        COMPOSE,
        s!("CSDiffuseComposite"),
        &["LinearBase", "ResolvedBounce", "ResolvedSky"],
        &["Composite"],
        None,
    );
    let geometry_cb = [Some(constants(&d, &[W, H, 0, 0]))];
    let gather_cb = [Some(constants(&d, &gather_wire(3)))];
    let resolve_cb = [Some(constants(&d, &resolve_wire(false, 3)))];
    let geometry = |plan| {
        PassRecipe::DiffuseGeometry(GraphicsRecipe {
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
        })
    };
    let r = |plan, pass, shader, constants| ComputeRecipe {
        plan,
        pass: PassId(pass),
        shader,
        classes: &[],
        constants,
        samplers: &[],
        threads: [8, 8],
    };
    let level = |level, shader| DepthHierarchyRecipe {
        plan: HIZ,
        pass: PassId(10 + u16::from(level)),
        shader,
        controls: controls.depth_controls(),
        level,
    };
    let recipes = [
        geometry(COLD),
        PassRecipe::DiffuseGather(r(COLD, 20, &gather, &gather_cb)),
        PassRecipe::DiffuseResolve(r(COLD, 30, &resolve, &resolve_cb)),
        PassRecipe::DiffuseComposite(r(COLD, 40, &compose, &[])),
        geometry(HIZ),
        PassRecipe::DepthHierarchySeed(level(1, &seed)),
        PassRecipe::DepthHierarchyReduce(level(2, &reduce)),
        PassRecipe::DepthHierarchyReduce(level(3, &reduce)),
        PassRecipe::DiffuseHierarchyGather(DiffuseHierarchyRecipe {
            plan: HIZ,
            pass: PassId(20),
            shader: &hiz,
            controls: &controls,
        }),
        PassRecipe::DiffuseResolve(r(HIZ, 30, &resolve, &resolve_cb)),
        PassRecipe::DiffuseComposite(r(HIZ, 40, &compose, &[])),
    ];
    let plans = || vec![plan(OFF, false), plan(COLD, false), hierarchy_plan(layout)];
    let mut wrong = recipes;
    wrong[7] = PassRecipe::DepthHierarchyReduce(DepthHierarchyRecipe {
        pass: PassId(13),
        ..level(2, &reduce)
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &wrong) },
        Err(GraphError::InvalidRecipe(HIZ, _))
    ));
    let mut warm = recipes.to_vec();
    warm.extend([
        geometry(WARM),
        PassRecipe::DiffuseGather(r(WARM, 20, &gather, &gather_cb)),
        PassRecipe::DiffuseResolve(r(WARM, 31, &resolve, &resolve_cb)),
        PassRecipe::DiffuseComposite(r(WARM, 40, &compose, &[])),
    ]);
    let mut mixed = plans();
    mixed.push(plan(WARM, false));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, mixed, &warm) },
        Err(GraphError::InvalidRecipe(WARM, PassId(31)))
    ));
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &recipes) }.unwrap();
    assert!(matches!(
        unsafe { graph.create_joint_diffuse_profiler(&[HIZ], 1) },
        Err(ProfileError::UnsupportedRecipe(HIZ, PassId(20)))
    ));
    unsafe {
        c.CSSetShader(&compose, None);
        c.PSSetShader(&geo, None);
        let old: [Option<ID3D11ShaderResourceView>; 11] =
            std::array::from_fn(|_| Some(host.srv.clone()));
        c.CSSetShaderResources(0, Some(&old));
    }
    let before = state(&c);
    let projection = DepthProjection::new(NEAR, FAR).unwrap();
    let mut omitted_total = 0u32;
    let mut probes_total = 0u32;
    let mut blocked_total = 0u32;
    // Same exact old quality/source/control wire. Each standalone lane and
    // both together. The middle chart removes explicit sky authority on
    // one actual clear-depth strip; no synthesized aperture is permitted.
    for (index, (quality, mask)) in [
        (DiffuseHierarchyQuality::Low, 1),
        (DiffuseHierarchyQuality::Balanced, 3),
        (DiffuseHierarchyQuality::High, 2),
    ]
    .into_iter()
    .enumerate()
    {
        let mut sky = initial.aperture.clone();
        if index == 1 {
            for y in 0..H as usize {
                sky[y * W as usize + 16] = [0.; 4];
            }
        }
        upload(&c, &aperture.texture, &sky);
        let mut wire = gather_wire(mask);
        let kernel = quality.kernel();
        wire[10..].copy_from_slice(&kernel);
        update(&c, gather_cb[0].as_ref().unwrap(), &wire);
        update(
            &c,
            resolve_cb[0].as_ref().unwrap(),
            &resolve_wire(false, mask),
        );
        let submission = index as u64 * 2 + 1;
        let bs = bindings(graph.plan(COLD).unwrap(), epoch, submission, inputs, ts, 0);
        let baseline =
            unsafe { graph.execute_frame(COLD, epoch, submission, Some(&arena), &bs) }.unwrap();
        let out = baseline.exports().next().unwrap();
        unsafe {
            c.CopyResource(&consumer.texture, out.texture());
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
        let slots = [
            ts[11], ts[12], ts[13], ts[6], ts[8], ts[14], ts[15], ts[0], ts[2], ts[4],
        ];
        let raw = |t| {
            read_floats(&d, &c, texture(&arena, t), if t == ts[0] { 1 } else { 4 })
                .into_iter()
                .map(f32::to_bits)
                .collect::<Vec<_>>()
        };
        let expected = slots.map(raw);
        let expected_consumer = bits(four(&d, &c, &consumer.texture));
        for (lane, values) in expected[..2].iter().enumerate() {
            let present = values.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
            assert_eq!(present, mask & (1 << lane) != 0);
        }
        blocked_total += expected[2]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| f32::from_bits(p[2]) as u32)
            .sum::<u32>();
        assert!(expected[7].contains(&1f32.to_bits()));
        assert_eq!(state(&c), before);
        let submission = submission + 1;
        let bs = bindings_with_extra(
            graph.plan(HIZ).unwrap(),
            epoch,
            submission,
            inputs,
            ts,
            0,
            &extra,
        );
        let before_work = (graph.issued_dispatches(), graph.issued_draws());
        assert!(matches!(
            unsafe { graph.execute_frame(HIZ, epoch, submission, Some(&arena), &bs) },
            Err(GraphError::InvalidDepthHierarchyControls(HIZ, PassId(11)))
        ));
        assert_eq!(
            unsafe { graph.prepare_depth_hierarchy(HIZ, epoch, submission, projection) },
            Err(DepthHierarchyControlError::PairedPreparationRequired)
        );
        let work = DiffuseHierarchyWork {
            projection,
            tan_half_fov: TAN,
            radius_m: RADIUS,
            thickness_m: THICK,
            bounce_strength: f32::from((mask & 1) as u8),
            sky_strength: f32::from((mask >> 1) as u8),
            quality,
        };
        for invalid in [
            DiffuseHierarchyWork {
                bounce_strength: 0.,
                sky_strength: 0.,
                ..work
            },
            DiffuseHierarchyWork {
                bounce_strength: f32::NAN,
                ..work
            },
        ] {
            assert_eq!(
                unsafe { graph.prepare_diffuse_hierarchy(HIZ, epoch, submission, invalid) },
                Err(DiffuseHierarchyError::InvalidWork)
            );
        }
        unsafe { graph.prepare_diffuse_hierarchy(HIZ, epoch, submission, work) }.unwrap();
        let mut bad = bs.clone();
        bad.iter_mut()
            .find(|b| b.id == ResourceId(20))
            .unwrap()
            .source = Source::Arena { ticket: extra[0].1 };
        assert!(matches!(
            unsafe { graph.execute_frame(HIZ, epoch, submission, Some(&arena), &bad) },
            Err(GraphError::NativeView(ResourceId(20)))
        ));
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            before_work
        );
        let receipt =
            unsafe { graph.execute_frame(HIZ, epoch, submission, Some(&arena), &bs) }.unwrap();
        let out = receipt.exports().next().unwrap();
        assert_ne!(id(out.texture()), id(&base.texture));
        assert_ne!(id(out.texture()), id(&consumer.texture));
        unsafe {
            c.CopyResource(&consumer.texture, out.texture());
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
        assert_eq!(bits(four(&d, &c, &consumer.texture)), expected_consumer);
        for (t, want) in slots.into_iter().zip(expected) {
            assert_eq!(
                raw(t),
                want,
                "exact original/hierarchy bits {quality:?} mask {mask}"
            );
        }
        let bound = (kernel[0] * kernel[1] * 3) as f32;
        for [omitted, probes, loads, reserved] in four(&d, &c, texture(&arena, extra[3].1)) {
            assert!(
                omitted >= 0.
                    && omitted % 3. == 0.
                    && loads >= 0.
                    && loads.fract() == 0.
                    && omitted + loads <= bound
            );
            assert!(probes >= 0. && probes <= bound && probes.fract() == 0.);
            assert_eq!(reserved.to_bits(), 0);
            if omitted > 0. {
                assert!(probes > 0.);
            }
            omitted_total += omitted as u32;
            probes_total += probes as u32;
        }
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            (before_work.0 + 6, before_work.1 + 1)
        );
        assert_eq!(
            unsafe { graph.prepare_diffuse_hierarchy(HIZ, epoch, submission, work) },
            Err(DiffuseHierarchyError::Depth(
                DepthHierarchyControlError::Logical(ExecutionError::NonMonotonicSubmission)
            ))
        );
        assert_eq!(state(&c), before);
        assert_eq!(four(&d, &c, &base.texture), initial.base);
        assert_eq!(four(&d, &c, &direct.texture), initial.direct);
        assert_eq!(four(&d, &c, &aperture.texture), sky);
    }
    assert!(
        omitted_total > 0 && probes_total > 0 && blocked_total > 0,
        "nonvacuous visibility proof and original blocked fallback"
    );
    let previous = four(&d, &c, texture(&arena, extra[3].1));
    let bs = bindings(graph.plan(OFF).unwrap(), epoch, 7, inputs, ts, 0);
    let receipt = unsafe { graph.execute_frame(OFF, epoch, 7, None, &bs) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (27, 6));
    assert_eq!(four(&d, &c, texture(&arena, extra[3].1)), previous);
    assert_eq!(state(&c), before);
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout,"OWNED_DIFFUSE_HIERARCHY_OK omitted_visibility_d32_loads={omitted_total} hierarchy_probes={probes_total} original_blocked_candidates={blocked_total} paired_routes=3").unwrap();
    stdout.flush().unwrap();
}
