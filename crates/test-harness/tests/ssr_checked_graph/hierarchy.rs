//! Compact native comparison against the exact existing SSR program.
use super::*;
use gge_core::frame_graph::depth_hierarchy::{DepthHierarchyLayout, DepthProjection};
const HIZ: PlanId = PlanId(3);
const COUNTS: Shape = Shape {
    domain: Domain::ReflectionTraceCounts,
    ..HDR
};
const HTRACE: &str = include_str!("../../../../shaders/ssr/ssr_hierarchy_trace_cs.hlsl");
const SEED: &str = include_str!("../../../../shaders/common/depth_hierarchy_seed_cs.hlsl");
const REDUCE: &str = include_str!("../../../../shaders/common/depth_hierarchy_reduce_cs.hlsl");
fn hiz_plan(layout: DepthHierarchyLayout) -> CheckedExecutionPlan {
    hiz_plan_with_spatial(layout, false)
}
fn hiz_plan_with_spatial(layout: DepthHierarchyLayout, spatial: bool) -> CheckedExecutionPlan {
    let spatial_shape = Shape {
        domain: Domain::ReflectionSpatialSignal,
        ..SIGNAL
    };
    let v = Variant::new(HIZ.0).unwrap();
    let ranges = [1, 2, 3].map(|i| port(14 + u16::from(i), layout.shape(i).unwrap()));
    let mut decl = DECL.to_vec();
    decl.extend(ranges.map(|p| resource(p.id.0, p.expected, Storage::Retained)));
    decl.push(resource(18, COUNTS, Storage::Retained));
    if spatial {
        decl.push(resource(19, spatial_shape, Storage::Retained));
    }
    let geo = [
        port(2, NORMAL),
        port(3, MOTION),
        port(4, MATERIAL),
        port(1, DEPTH),
    ];
    let trace = [
        port(1, DEPTH),
        port(2, NORMAL),
        port(4, MATERIAL),
        port(0, HDR),
        ranges[0],
        ranges[1],
        ranges[2],
    ];
    let outputs = [port(5, SIGNAL), port(6, HIT), port(18, COUNTS)];
    let resolve = [
        port(5, SIGNAL),
        port(6, HIT),
        port(1, DEPTH),
        port(2, NORMAL),
        port(4, MATERIAL),
    ];
    let resolved = [port(7, SIGNAL), port(8, DIAG)];
    let spatial_reads = [
        port(7, SIGNAL),
        port(6, HIT),
        port(1, DEPTH),
        port(2, NORMAL),
        port(4, MATERIAL),
    ];
    let spatial_writes = [port(19, spatial_shape)];
    let compose = [
        port(0, HDR),
        port(4, MATERIAL),
        if spatial {
            spatial_writes[0]
        } else {
            port(7, SIGNAL)
        },
    ];
    let export = [ResourceId(9)];
    let composed = [port(9, HDR)];
    let pass = |id, name, reads, writes| Pass {
        id: PassId(id),
        name,
        reads,
        writes,
        after: &[],
        variants: Variants::only(v),
    };
    let mut passes = vec![
        pass(10, "geometry", &[], &geo),
        pass(11, "depth seed", &geo[3..], &ranges[..1]),
        pass(12, "depth reduce4", &ranges[..1], &ranges[1..2]),
        pass(13, "depth reduce8", &ranges[1..2], &ranges[2..]),
        pass(20, "hierarchical trace", &trace, &outputs),
        pass(30, "cold resolve", &resolve, &resolved),
        pass(40, "composite", &compose, &composed),
    ];
    if spatial {
        passes.insert(
            6,
            pass(
                35,
                "unqualified hierarchical spatial continuation",
                &spatial_reads,
                &spatial_writes,
            ),
        );
    }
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
#[test]
fn actual_owned_hierarchy_discrete_ssr_exact_original_hits_and_load_counts() {
    gge_shader_pack::verify_fullscreen_slices(META, VS, PS).unwrap();
    let (d, c) = device();
    let layout = DepthHierarchyLayout::new([W, H], 3).unwrap();
    let pixels = base_chart(false);
    let base = input(&d, &pixels);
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
        storage, storage, storage,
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
            ResourceId(15 + i as u16),
            arena.ticket(set, 14 + i).unwrap(),
        )
    });
    let epoch = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let controls = unsafe { SsrHierarchyConstants::new(&c, epoch, layout) }.unwrap();
    let mut vs = None;
    unsafe {
        d.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
            .unwrap()
    };
    let vs = vs.unwrap();
    // Exactly the same actual geometry program for both comparison routes,
    // with an explicit optional clear-depth strip to exercise mixed tile fallback.
    let geo_source = GEOMETRY.replace(
        "o.normal=floorSurface?",
        "if(ExtentVariant.w==1u && uint(position.x)==16u) o.depth=1.f;\n    o.normal=floorSurface?",
    );
    let geo = geo_shader_source(&d, &geo_source);
    let trace = compute(
        &d,
        TRACE,
        s!("CSSsrTrace"),
        &["DeviceDepth", "WorldNormal", "OwnedMaterial", "LinearBase"],
        &["FreshReflection", "CurrentHit"],
        Some(48),
    );
    let hiz = compute(
        &d,
        HTRACE,
        s!("CSSsrHierarchyTrace"),
        &[
            "DeviceDepth",
            "WorldNormal",
            "OwnedMaterial",
            "LinearBase",
            "Range2",
            "Range4",
            "Range8",
        ],
        &["FreshReflection", "CurrentHit", "TraceCounts"],
        Some(48),
    );
    let seed = simple_compute(&d, SEED, s!("CSDepthHierarchySeed"));
    let reduce = simple_compute(&d, REDUCE, s!("CSDepthHierarchyReduce"));
    let resolve = compute(
        &d,
        RESOLVE,
        s!("CSSsrTemporal"),
        &[
            "FreshReflection",
            "CurrentHit",
            "CurrentDepth",
            "CurrentNormal",
            "CurrentMaterial",
            "MotionStatus",
            "PreviousReflection",
            "PreviousHit",
            "PreviousDepth",
            "PreviousNormal",
            "PreviousMaterial",
        ],
        &["ResolvedReflection", "Diagnostic"],
        Some(64),
    );
    let compose = compute(
        &d,
        COMPOSE,
        s!("CSSsrComposite"),
        &["LinearBase", "OwnedMaterial", "ResolvedReflection"],
        &["Composite"],
        None,
    );
    let geometry_cb = [Some(constants(&d, &[W, H, 0, 0]))];
    let trace_cb = [Some(constants(&d, &trace_wire()))];
    let resolve_cb = [Some(constants(&d, &resolve_wire(false)))];
    let geometry = |plan| {
        PassRecipe::ReflectionGeometry(GraphicsRecipe {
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
        PassRecipe::ReflectionTrace(r(COLD, 20, &trace, &trace_cb)),
        PassRecipe::ReflectionResolve(r(COLD, 30, &resolve, &resolve_cb)),
        PassRecipe::ReflectionComposite(r(COLD, 40, &compose, &[])),
        geometry(HIZ),
        PassRecipe::DepthHierarchySeed(level(1, &seed)),
        PassRecipe::DepthHierarchyReduce(level(2, &reduce)),
        PassRecipe::DepthHierarchyReduce(level(3, &reduce)),
        PassRecipe::ReflectionHierarchyTrace(SsrHierarchyRecipe {
            plan: HIZ,
            pass: PassId(20),
            shader: &hiz,
            controls: &controls,
        }),
        PassRecipe::ReflectionResolve(r(HIZ, 30, &resolve, &resolve_cb)),
        PassRecipe::ReflectionComposite(r(HIZ, 40, &compose, &[])),
    ];
    let plans = || vec![plan(OFF, false), plan(COLD, false), hiz_plan(layout)];
    let mut wrong = recipes;
    wrong[7] = PassRecipe::DepthHierarchyReduce(DepthHierarchyRecipe {
        pass: PassId(13),
        ..level(2, &reduce)
    });
    assert!(unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &wrong) }.is_err());
    let mut warm = recipes.to_vec();
    warm.extend([
        geometry(WARM),
        PassRecipe::ReflectionTrace(r(WARM, 20, &trace, &trace_cb)),
        PassRecipe::ReflectionResolve(r(WARM, 31, &resolve, &resolve_cb)),
        PassRecipe::ReflectionComposite(r(WARM, 40, &compose, &[])),
    ]);
    let mut mixed = plans();
    mixed.push(plan(WARM, false));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, mixed, &warm) },
        Err(GraphError::InvalidRecipe(WARM, PassId(31)))
    ));
    // G05 spatial was qualified only for the original full-resolution trace.
    // The actual Hi-Z route cannot be accidentally admitted by matching
    // resolved/hit/geometry shapes alone.
    let spatial = compute(
        &d,
        include_str!("../../../../shaders/ssr/ssr_spatial_cs.hlsl"),
        s!("CSSsrSpatial"),
        &[
            "ResolvedReflection",
            "CurrentHit",
            "CurrentDepth",
            "CurrentNormal",
            "CurrentMaterial",
        ],
        &["SpatialReflection"],
        None,
    );
    let mut spatial_recipes = recipes[4..].to_vec();
    spatial_recipes.push(PassRecipe::ReflectionSpatial(r(HIZ, 35, &spatial, &[])));
    let before_spatial = state(&c);
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                epoch,
                vec![hiz_plan_with_spatial(layout, true)],
                &spatial_recipes,
            )
        },
        Err(GraphError::InvalidRecipe(HIZ, PassId(35)))
    ));
    assert_eq!(state(&c), before_spatial);
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &recipes) }.unwrap();
    assert!(matches!(
        unsafe { graph.create_profiler(&[HIZ], 1) },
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
    let mut work = SsrHierarchyWork {
        projection,
        tan_half_fov: TAN,
        distance_m: 8.,
        thickness_m: 0.25,
        strength: 1.,
        quality: SsrHierarchyQuality::Balanced,
    };
    // Same owned D32/MRT chart, same exact old quality/control bytes and shader
    // stages. Compare every bit for fresh hit+color, cold resolve and consumer.
    let mut skipped_total = 0u32;
    let mut probes_total = 0u32;
    for (index, (quality, clear)) in [
        (SsrHierarchyQuality::Low, 0),
        (SsrHierarchyQuality::Balanced, 1),
        (SsrHierarchyQuality::High, 0),
    ]
    .into_iter()
    .enumerate()
    {
        work.quality = quality;
        let mut wire = trace_wire();
        wire[10] = quality.steps();
        update(&c, trace_cb[0].as_ref().unwrap(), &wire);
        update(&c, geometry_cb[0].as_ref().unwrap(), &[W, H, 0, clear]);
        let submission = index as u64 * 2 + 1;
        let bs = bindings(graph.plan(COLD).unwrap(), epoch, submission, &base, ts, 0);
        let baseline =
            unsafe { graph.execute_frame(COLD, epoch, submission, Some(&arena), &bs) }.unwrap();
        let out = baseline.exports().next().unwrap();
        unsafe {
            c.CopyResource(&consumer.texture, out.texture());
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
        let expected = [ts[11], ts[6], ts[8], ts[12], ts[13], ts[0], ts[2], ts[4]].map(|t| {
            let channels = if t == ts[0] { 1 } else { 4 };
            read_floats(&d, &c, texture(&arena, t), channels)
                .into_iter()
                .map(f32::to_bits)
                .collect::<Vec<_>>()
        });
        let expected_consumer = four(&d, &c, &consumer.texture);
        assert!(
            expected[1]
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[3] == 1f32.to_bits())
        );
        assert!(expected[1].as_chunks::<4>().0.iter().any(|p| p[3] == 0));
        if clear == 1 {
            assert!(expected[5].contains(&1f32.to_bits()));
        }
        assert_eq!(state(&c), before);
        let submission = submission + 1;
        let bs = bindings_with_extra(
            graph.plan(HIZ).unwrap(),
            epoch,
            submission,
            &base,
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
        assert_eq!(
            unsafe {
                graph.prepare_ssr_hierarchy(
                    HIZ,
                    epoch,
                    submission,
                    SsrHierarchyWork {
                        strength: f32::NAN,
                        ..work
                    },
                )
            },
            Err(SsrHierarchyError::InvalidWork)
        );
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            before_work
        );
        unsafe { graph.prepare_ssr_hierarchy(HIZ, epoch, submission, work) }.unwrap();
        let mut bad = bs.clone();
        bad.iter_mut()
            .find(|b| b.id == ResourceId(16))
            .unwrap()
            .source = Source::Arena { ticket: extra[0].1 };
        assert!(
            unsafe { graph.execute_frame(HIZ, epoch, submission, Some(&arena), &bad) }.is_err()
        );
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
        assert_eq!(
            four(&d, &c, &consumer.texture)
                .into_iter()
                .map(|p| p.map(f32::to_bits))
                .collect::<Vec<_>>(),
            expected_consumer
                .into_iter()
                .map(|p| p.map(f32::to_bits))
                .collect::<Vec<_>>()
        );
        for (t, want) in [ts[11], ts[6], ts[8], ts[12], ts[13], ts[0], ts[2], ts[4]]
            .into_iter()
            .zip(expected)
        {
            let channels = if t == ts[0] { 1 } else { 4 };
            let got = read_floats(&d, &c, texture(&arena, t), channels)
                .into_iter()
                .map(f32::to_bits)
                .collect::<Vec<_>>();
            assert_eq!(got, want, "exact old/new chart bits for {quality:?}");
        }
        let counts = four(&d, &c, texture(&arena, extra[3].1));
        for [skipped, probes, loads, reserved] in counts {
            assert!(skipped >= 0. && skipped <= quality.steps() as f32 && skipped % 2. == 0.);
            assert!(probes >= 0. && probes <= 3. * quality.steps() as f32 && probes.fract() == 0.);
            assert!(
                loads >= 0.
                    && loads + skipped <= (quality.steps() + 7) as f32
                    && loads.fract() == 0.
            );
            assert_eq!(reserved.to_bits(), 0);
            if skipped > 0. {
                assert!(probes > 0. && loads > 0.);
            }
            skipped_total += skipped as u32;
            probes_total += probes as u32;
        }
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            (before_work.0 + 6, before_work.1 + 1)
        );
        assert_eq!(
            unsafe { graph.prepare_ssr_hierarchy(HIZ, epoch, submission, work) },
            Err(SsrHierarchyError::Depth(
                DepthHierarchyControlError::Logical(ExecutionError::NonMonotonicSubmission)
            ))
        );
        assert_eq!(state(&c), before);
        assert_eq!(four(&d, &c, &base.texture), pixels);
    }
    assert!(
        skipped_total > 0 && probes_total > 0,
        "actual nonvacuous omitted D32 loads"
    );
    let previous = four(&d, &c, texture(&arena, extra[3].1));
    let bs = bindings(graph.plan(OFF).unwrap(), epoch, 7, &base, ts, 0);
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
    writeln!(stdout,"OWNED_SSR_HIERARCHY_OK omitted_d32_loads={skipped_total} hierarchy_probes={probes_total} paired_routes=3").unwrap();
    stdout.flush().unwrap();
}
