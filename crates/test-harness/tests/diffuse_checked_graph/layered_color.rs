//! Exact old AO and joint diffuse composition bytecode over one owned shared
//! producer. Original-only prerequisite and dependent actual final reflected
//! HDR consumer, using the same fixture rather than another setup.
use super::*;
use gge_shader_pack::diffuse;
const LAYER: PlanId = PlanId(4);
const AMBIENT: Shape = Shape {
    domain: Domain::DiffuseAmbient,
    ..HDR
};
const AO_DIAG: Shape = Shape {
    domain: Domain::AmbientOcclusionDiagnostic,
    ..HDR
};
const ADJUSTED: Shape = Shape {
    domain: Domain::AmbientAdjustedLinear,
    ..HDR
};
const LAYERED: Shape = Shape {
    domain: Domain::AoDiffuseLinear,
    ..HDR
};
const AO_RESOLVE: &str = include_str!("../../../../shaders/ao/ao_temporal_cs.hlsl");
const AO_COMPOSE: &str = include_str!("../../../../shaders/ao/ao_ambient_composite_cs.hlsl");
const SSR_RESOLVE: &str = include_str!("../../../../shaders/ssr/ssr_temporal_cs.hlsl");
const SSR_COMPOSE: &str = include_str!("../../../../shaders/ssr/ssr_composite_cs.hlsl");
const SSR_DIAG: Shape = Shape {
    domain: Domain::ReflectionDiagnostic,
    ..HDR
};
fn layered_plan(which: PlanId, warm: bool, reflection: bool) -> CheckedExecutionPlan {
    plan_with_export(which, warm, reflection, reflection)
}
fn plan_with_export(
    which: PlanId,
    warm: bool,
    reflection: bool,
    final_export: bool,
) -> CheckedExecutionPlan {
    let v = Variant::new(which.0).unwrap();
    let mut decl = vec![
        resource(0, HDR, Storage::Input { backing: 100 }),
        resource(1, DIRECT, Storage::Input { backing: 101 }),
        resource(2, APERTURE, Storage::Input { backing: 102 }),
        resource(3, AMBIENT, Storage::Input { backing: 103 }),
        resource(4, DEPTH, Storage::NextHistory),
        resource(5, NORMAL, Storage::NextHistory),
        resource(6, MOTION, Storage::Retained),
        resource(7, MAT, Storage::NextHistory),
        resource(8, ALBEDO, Storage::NextHistory),
        resource(9, AO, Storage::Retained),
        resource(10, POS, Storage::Retained),
        resource(11, AO, Storage::NextHistory),
        resource(12, AO_DIAG, Storage::Retained),
        resource(13, BOUNCE, Storage::Retained),
        resource(14, SKY, Storage::Retained),
        resource(15, GATHER_DIAG, Storage::Retained),
        resource(16, BOUNCE, Storage::NextHistory),
        resource(17, SKY, Storage::NextHistory),
        resource(18, TEMP_DIAG, Storage::Retained),
        resource(19, ADJUSTED, Storage::Retained),
        resource(20, LAYERED, Storage::Retained),
    ];
    let history: [HistoryLink; 7] = std::array::from_fn(|i| {
        let next = [4, 5, 7, 8, 11, 16, 17][i];
        let previous = 21 + i as u16;
        decl.push(resource(
            previous,
            decl[next].shape,
            Storage::PreviousHistory {
                backing: 104 + i as u64,
            },
        ));
        HistoryLink {
            key: HistoryKey(i as u16 + 1),
            previous: ResourceId(previous),
            next: ResourceId(next as u16),
        }
    });
    let mut history = history.to_vec();
    if reflection {
        decl.extend([
            resource(28, REFL, Storage::Retained),
            resource(29, HIT, Storage::NextHistory),
            resource(30, REFL, Storage::NextHistory),
            resource(31, SSR_DIAG, Storage::Retained),
            resource(32, HDR, Storage::Retained),
            resource(33, HIT, Storage::PreviousHistory { backing: 111 }),
            resource(34, REFL, Storage::PreviousHistory { backing: 112 }),
        ]);
        history.extend([
            HistoryLink {
                key: HistoryKey(8),
                previous: ResourceId(33),
                next: ResourceId(29),
            },
            HistoryLink {
                key: HistoryKey(9),
                previous: ResourceId(34),
                next: ResourceId(30),
            },
        ]);
    }
    let geo = [
        port(5, NORMAL),
        port(6, MOTION),
        port(7, MAT),
        port(8, ALBEDO),
        port(4, DEPTH),
    ];
    let ag = [port(4, DEPTH), port(5, NORMAL)];
    let agw = [port(9, AO), port(10, POS)];
    let ar = [port(9, AO), port(10, POS), port(5, NORMAL)];
    let ar_warm = [
        ar[0],
        ar[1],
        ar[2],
        port(6, MOTION),
        port(25, AO),
        port(21, DEPTH),
        port(22, NORMAL),
    ];
    let arw = [port(11, AO), port(12, AO_DIAG)];
    let ac = [port(0, HDR), port(3, AMBIENT), port(11, AO)];
    let acw = [port(19, ADJUSTED)];
    let dg = [
        port(4, DEPTH),
        port(5, NORMAL),
        port(1, DIRECT),
        port(8, ALBEDO),
        port(2, APERTURE),
    ];
    let dgw = [port(13, BOUNCE), port(14, SKY), port(15, GATHER_DIAG)];
    let dr = [
        port(13, BOUNCE),
        port(14, SKY),
        port(4, DEPTH),
        port(5, NORMAL),
        port(8, ALBEDO),
    ];
    let drw = [port(16, BOUNCE), port(17, SKY), port(18, TEMP_DIAG)];
    let dc = [port(19, ADJUSTED), port(16, BOUNCE), port(17, SKY)];
    let dcw = [port(20, LAYERED)];
    let pass = |id, name, reads, writes| Pass {
        id: PassId(id),
        name,
        reads,
        writes,
        after: &[],
        variants: Variants::only(Variant::new(LAYER.0).unwrap()),
    };
    let rt = [
        port(4, DEPTH),
        port(5, NORMAL),
        port(7, MAT),
        port(20, LAYERED),
    ];
    let rtw = [port(28, REFL), port(29, HIT)];
    let rr = [
        port(28, REFL),
        port(29, HIT),
        port(4, DEPTH),
        port(5, NORMAL),
        port(7, MAT),
    ];
    let rrw = [port(30, REFL), port(31, SSR_DIAG)];
    let rc = [port(20, LAYERED), port(7, MAT), port(30, REFL)];
    let rcw = [port(32, HDR)];
    let mut passes = vec![
        pass(10, "one actual shared geometry", &[], &geo),
        pass(20, "original AO gather", &ag, &agw),
        pass(
            30,
            "original AO resolve",
            if warm { &ar_warm[..] } else { &ar },
            &arw,
        ),
        pass(40, "ambient-only AO layer", &ac, &acw),
        pass(50, "original joint gather", &dg, &dgw),
        pass(60, "original cold joint resolve", &dr, &drw),
        pass(70, "joint additions over exact AO layer", &dc, &dcw),
    ];
    if reflection {
        passes.extend([
            pass(
                80,
                "actual original SSR trace over exact current layered source",
                &rt,
                &rtw,
            ),
            pass(90, "actual cold SSR resolve", &rr, &rrw),
            pass(
                100,
                "actual final trace-matched layered reflection composite",
                &rc,
                &rcw,
            ),
        ]);
    }
    let export = [ResourceId(if reflection && final_export && which != OFF {
        32
    } else {
        0
    })];
    let compiled = compile(&decl, &passes, &export, v).unwrap();
    let mode = if which == OFF {
        Mode::Bypass {
            original: ResourceId(0),
        }
    } else {
        Mode::Execute
    };
    CheckedExecutionPlan::new(
        which,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports: &export,
            history: &history,
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}
fn arena_index(id: u16) -> usize {
    if id >= 28 {
        17 + usize::from(id - 28)
    } else {
        usize::from(id - 4)
    }
}
fn bindings<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    inputs: [&'a Input; 4],
    ts: &[Ticket],
) -> Vec<NativeBinding<'a>> {
    plan.resources()
        .iter()
        .map(|p| {
            let id = p.resource.id;
            let (declared_backing, source) = if id.0 < 4 {
                let input = inputs[usize::from(id.0)];
                (
                    Some(100 + u64::from(id.0)),
                    Source::Input {
                        texture: &input.texture,
                        srv: &input.srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                )
            } else {
                (
                    None,
                    Source::Arena {
                        ticket: ts[arena_index(id.0)],
                    },
                )
            };
            NativeBinding {
                id,
                declared_backing,
                source,
            }
        })
        .collect()
}
#[test]
fn actual_owned_ambient_only_then_joint_diffuse_preserves_original_source_and_alpha() {
    run_layered(false);
}
#[test]
fn actual_owned_layered_reflection_traces_exact_internal_source_and_consumes_final_hdr() {
    run_layered(true);
}
fn run_layered(reflection: bool) {
    // The intermediates are closed native graph roles, not an external HDR
    // input or result. No new general import/export/history permission.
    for shape in [ADJUSTED, LAYERED] {
        let v = Variant::new(0).unwrap();
        let id = ResourceId(0);
        for storage in [
            Storage::Input { backing: 1 },
            Storage::NextHistory,
            Storage::PreviousHistory { backing: 2 },
            Storage::ExternalOutput { backing: 3 },
        ] {
            assert_eq!(
                compile(&[resource(0, shape, storage)], &[], &[id], v),
                Err(PlanError::InternalOnly(id))
            );
        }
        assert_eq!(
            compile(&[resource(0, shape, Storage::Retained)], &[], &[id], v),
            Err(PlanError::InternalOnly(id))
        );
    }
    gge_shader_pack::verify_fullscreen_slices(META, VS, PS).unwrap();
    let (d, c) = device();
    let initial = chart(false);
    // Explicit actual authored decomposition: opaque base is DIRECT+0.125
    // local diffuse ambient; aperture has authored sky only. No new bounced
    // or skylight term is in this base. Never estimate from observed HDR.
    let ambient_pixels: Image = (0..PIXELS)
        .map(|i| {
            if geometry(i).0 == Kind::Aperture {
                [0.; 4]
            } else {
                [0.125, 0.125, 0.125, 0.]
            }
        })
        .collect();
    for (i, (base, ambient)) in initial.base.iter().zip(&ambient_pixels).enumerate() {
        assert!(base[..3].iter().all(
            |v| (0. ..=64.).contains(v) && (!v.is_sign_negative() || v.to_bits() == 0x80000000)
        ));
        assert!((0. ..=1.).contains(&base[3]) && ambient[3].to_bits() == 0);
        assert!(
            ambient[..3]
                .iter()
                .zip(base)
                .all(|(a, b)| (0. ..=*b).contains(a))
        );
        if geometry(i).0 != Kind::Aperture {
            for k in 0..3 {
                assert_eq!(
                    base[k].to_bits(),
                    (initial.direct[i][k] + ambient[k]).to_bits()
                );
            }
        } else {
            assert_eq!(ambient.map(f32::to_bits), [0; 4]);
            assert_eq!(base[..3], initial.aperture[i][..3]);
        }
    }
    let base = input(&d, &initial.base);
    let direct = input(&d, &initial.direct);
    let aperture = input(&d, &initial.aperture);
    let ambient = input(&d, &ambient_pixels);
    let sources = [&base, &direct, &aperture, &ambient];
    let host = input(&d, &vec![[0.25, 0.5, 0.75, 1.]; PIXELS]);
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
    let mut descriptors: Vec<_> = (4..=20)
        .map(|id| match id {
            4 => depth,
            5..=8 => color,
            _ => storage,
        })
        .collect();
    if reflection {
        descriptors.extend([storage; 5]);
    }
    let Configured::Allocated(set) = arena.configure(&descriptors).unwrap() else {
        panic!()
    };
    let ts: Vec<_> = (0..descriptors.len())
        .map(|i| arena.ticket(set, i).unwrap())
        .collect();
    let tex = |rid: u16| texture(&arena, ts[arena_index(rid)]);
    let four_at = |rid| four(&d, &c, tex(rid));
    let epoch = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let stamp = NonZeroU64::new(1).unwrap();
    let frame = ao::Frame {
        stamp: ao::Stamp {
            generation: NonZeroU64::new(set.generation()).unwrap(),
            frame: stamp,
            submission: stamp,
        },
        extent: [W, H],
        space: ao::Space::OwnedForwardPerspectiveFixedAxes,
        origin: [0.; 3],
        clock_ns: 1,
        camera_cut: false,
        projection: ao::Projection {
            near: NEAR,
            far: FAR,
            tan_half_fov: TAN,
        },
        settings: ao::Settings {
            radius_m: 1.4,
            angular_bias: 0.04,
            strength: 0.9,
            quality: ao::Quality::Balanced,
        },
    };
    let mut vs = None;
    unsafe {
        d.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
            .unwrap()
    };
    let vs = vs.unwrap();
    let geo = geo_shader_with(&d, SHARED_GEOMETRY, 4);
    let ac = |src, entry, reads, writes, cb| {
        compute_with_common(
            &d,
            src,
            ("#include \"ao_common.hlsli\"", AO_COMMON),
            entry,
            reads,
            writes,
            cb,
        )
    };
    let ao = ac(
        AO_GATHER,
        s!("CSAoReconstruct"),
        &["DeviceDepth", "WorldNormal"],
        &["FreshAo", "ViewPosition"],
        Some(48),
    );
    let ao_resolve = ac(
        AO_RESOLVE,
        s!("CSAoTemporal"),
        &[
            "FreshAo",
            "CurrentPosition",
            "CurrentNormal",
            "MotionStatus",
            "PreviousAo",
            "PreviousDepth",
            "PreviousNormal",
        ],
        &["ResolvedAo", "Diagnostic"],
        Some(64),
    );
    let ao_compose = ac(
        AO_COMPOSE,
        s!("CSAoAmbientComposite"),
        &["OriginalColor", "OwnedAmbient", "ResolvedAo"],
        &["Composite"],
        None,
    );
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
    let compose = compute(
        &d,
        COMPOSE,
        s!("CSDiffuseComposite"),
        &["LinearBase", "ResolvedBounce", "ResolvedSky"],
        &["Composite"],
        None,
    );
    let geometry_cb = [Some(constants(&d, &[W, H, 0, 0]))];
    let ao_cb = [Some(constants(
        &d,
        &words(frame.march_constants().unwrap()),
    ))];
    let mut ar_wire = resolve_wire(false, 3);
    ar_wire[7] = 0.75f32.to_bits();
    ar_wire[15] = 0;
    let ar_cb = [Some(constants(&d, &ar_wire))];
    let gi_cb = [Some(constants(&d, &gather_wire(3)))];
    let dr_cb = [Some(constants(&d, &resolve_wire(false, 3)))];
    let graphics = GraphicsRecipe {
        plan: LAYER,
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
    let r = |pass, shader, constants| ComputeRecipe {
        plan: LAYER,
        pass: PassId(pass),
        shader,
        classes: &[],
        constants,
        samplers: &[],
        threads: [8, 8],
    };
    let mut recipes = vec![
        PassRecipe::SharedSurfaceGeometry(graphics),
        PassRecipe::AmbientOcclusionGather(r(20, &ao, &ao_cb)),
        PassRecipe::AmbientOcclusionResolve(r(30, &ao_resolve, &ar_cb)),
        PassRecipe::LayeredAmbientComposite(r(40, &ao_compose, &[])),
        PassRecipe::DiffuseGather(r(50, &gather, &gi_cb)),
        PassRecipe::DiffuseResolve(r(60, &resolve, &dr_cb)),
        PassRecipe::LayeredDiffuseComposite(r(70, &compose, &[])),
    ];
    // Only the dependent final test creates/uses the old SSR programs.
    // The original-only fixture's shader and resource setup remains unchanged.
    let ssr_programs = reflection.then(|| {
        let cs = |src, entry, reads, writes, cb| {
            compute_with_common(
                &d,
                src,
                ("#include \"ssr_common.hlsli\"", SSR_COMMON),
                entry,
                reads,
                writes,
                cb,
            )
        };
        let trace = cs(
            SSR_TRACE,
            s!("CSSsrTrace"),
            &["DeviceDepth", "WorldNormal", "OwnedMaterial", "LinearBase"],
            &["FreshReflection", "CurrentHit"],
            Some(48),
        );
        let resolve = cs(
            SSR_RESOLVE,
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
        let composite = cs(
            SSR_COMPOSE,
            s!("CSSsrComposite"),
            &["LinearBase", "OwnedMaterial", "ResolvedReflection"],
            &["Composite"],
            None,
        );
        let cfg = ssr::Frame {
            geometry: frame,
            settings: ssr::Settings {
                distance_m: 8.,
                thickness_m: 0.25,
                strength: 1.,
                quality: ssr::Quality::Balanced,
            },
        };
        let trace_cb = [Some(constants(&d, &words(cfg.trace_constants().unwrap())))];
        let mut wire = resolve_wire(false, 3);
        wire[15] = 0;
        let resolve_cb = [Some(constants(&d, &wire))];
        let consumer = input(&d, &vec![[0.; 4]; PIXELS]);
        (trace, resolve, composite, trace_cb, resolve_cb, consumer)
    });
    if let Some((trace, resolve, composite, trace_cb, resolve_cb, _)) = &ssr_programs {
        recipes.extend([
            PassRecipe::LayeredReflectionTrace(r(80, trace, trace_cb)),
            PassRecipe::ReflectionResolve(r(90, resolve, resolve_cb)),
            PassRecipe::LayeredReflectionComposite(r(100, composite, &[])),
        ]);
    }
    let plans = || {
        vec![
            layered_plan(OFF, false, reflection),
            layered_plan(LAYER, false, reflection),
        ]
    };
    let mut bad = recipes.clone();
    bad[3] = PassRecipe::AmbientOcclusionComposite(r(40, &ao_compose, &[]));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) },
        Err(GraphError::InvalidRecipe(LAYER, PassId(40)))
    ));
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                epoch,
                vec![layered_plan(LAYER, true, reflection)],
                &recipes,
            )
        },
        Err(GraphError::InvalidRecipe(LAYER, PassId(40)))
    ));
    if let Some((trace, _, composite, trace_cb, _, _)) = &ssr_programs {
        // Old generic scene input/output labels cannot retag the internal layer.
        let mut old_trace = recipes.clone();
        old_trace[7] = PassRecipe::ReflectionTrace(r(80, trace, trace_cb));
        assert!(matches!(
            unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &old_trace) },
            Err(GraphError::InvalidRecipe(LAYER, PassId(80)))
        ));
        // A genuine final layer must be the sole declared result; an active
        // final recipe cannot hide behind an original-only export.
        assert!(matches!(
            unsafe {
                GraphExecutor::attach_mixed(
                    &c,
                    epoch,
                    vec![plan_with_export(LAYER, false, true, false)],
                    &recipes,
                )
            },
            Err(GraphError::InvalidRecipe(LAYER, PassId(100)))
        ));
        let mut old_composite = recipes.clone();
        old_composite[9] = PassRecipe::ReflectionComposite(r(100, composite, &[]));
        assert!(matches!(
            unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &old_composite) },
            Err(GraphError::InvalidRecipe(LAYER, PassId(100)))
        ));
    }
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &recipes) }.unwrap();
    assert!(matches!(
        unsafe { graph.create_selected_profiler(&[LAYER], 1, &[SelectedEffect::G02]) },
        Err(ProfileError::UnsupportedRecipe(LAYER, PassId(40)))
    ));
    unsafe {
        c.PSSetShader(&geo, None);
        c.CSSetShader(&compose, None);
        let old: [Option<ID3D11ShaderResourceView>; 11] =
            std::array::from_fn(|_| Some(host.srv.clone()));
        c.CSSetShaderResources(0, Some(&old));
    }
    let before = state(&c);
    let bs = bindings(graph.plan(LAYER).unwrap(), epoch, 1, sources, &ts);
    let mut bad = bs.clone();
    // Original-only candidate keeps its exact old ambient/diffuse alias
    // negative; final candidate proves its actual HDR cannot alias the layer.
    let (target, aliased) = if reflection { (32, 20) } else { (20, 19) };
    bad.iter_mut()
        .find(|b| b.id == ResourceId(target))
        .unwrap()
        .source = Source::Arena {
        ticket: ts[arena_index(aliased)],
    };
    assert!(matches!(
        unsafe { graph.execute_frame(LAYER, epoch, 1, Some(&arena), &bad) },
        Err(GraphError::Logical(ExecutionError::Aliased(..)))
    ));
    assert_eq!((graph.issued_draws(), graph.issued_dispatches()), (0, 0));
    let receipt = unsafe { graph.execute_frame(LAYER, epoch, 1, Some(&arena), &bs) }.unwrap();
    assert!(!receipt.logical().bypass());
    let expected_work = (1, if reflection { 9 } else { 6 });
    if let Some((_, _, _, _, _, consumer)) = &ssr_programs {
        let out = receipt.exports().next().unwrap();
        assert_eq!(
            receipt.logical().exports().next().unwrap().origin(),
            ExportOrigin::DeclaredWrite
        );
        assert_eq!(id(out.texture()), id(tex(32)));
        assert_ne!(id(out.texture()), id(tex(20)));
        assert_ne!(id(out.texture()), id(&base.texture));
        assert_ne!(id(out.texture()), id(&consumer.texture));
        // Explicit independent native consumer before accepting final pixels.
        unsafe {
            c.CopyResource(&consumer.texture, out.texture());
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
    } else {
        assert_eq!(
            receipt.logical().exports().next().unwrap().origin(),
            ExportOrigin::OriginalInput
        );
        assert_eq!(
            id(receipt.exports().next().unwrap().texture()),
            id(&base.texture)
        );
    }
    assert_eq!(
        (graph.issued_draws(), graph.issued_dispatches()),
        expected_work
    );
    assert_eq!(state(&c), before);
    let depth = read_floats(&d, &c, tex(4), 1);
    let normal = four_at(5);
    let albedo = four_at(8);
    let fresh_ao = four_at(9);
    let ao = four_at(11);
    let ao_diag = four_at(12);
    let fresh_b = four_at(13);
    let fresh_s = four_at(14);
    let gather_diag = four_at(15);
    let b = four_at(16);
    let s = four_at(17);
    let gi_diag = four_at(18);
    let adjusted = four_at(19);
    let layered = four_at(20);
    assert_ne!(id(tex(19)), id(tex(20)));
    assert_ne!(id(tex(19)), id(&base.texture));
    assert_ne!(id(tex(20)), id(&base.texture));
    let surface = Surface {
        depth: &depth,
        normal: &normal,
        albedo: &albedo,
        chart: &initial,
    };
    let (mut ao_changed, mut indirect_changed, mut both) = (0, 0, 0);
    for i in 0..PIXELS {
        let xy = [i as u32 % W, i as u32 / W];
        let expected = ao::reference(
            frame,
            xy,
            ao::Surface {
                depth: &depth,
                normals: &normal,
            },
        )
        .unwrap();
        close(fresh_ao[i], expected.ao(), 3e-4);
        assert_eq!(ao[i], fresh_ao[i]);
        assert_eq!(ao_diag[i], [0., -1., -1., 0.]);
        let (lanes, gd) = gather_oracle(i, &surface, 3, [8, 2]);
        close(fresh_b[i], lanes[0], 2e-4);
        close(fresh_s[i], lanes[1], 2e-4);
        assert_eq!(gather_diag[i], gd.map(|v| v as f32));
        assert_eq!(b[i], fresh_b[i]);
        assert_eq!(s[i], fresh_s[i]);
        assert_eq!(gi_diag[i], [-1., -1., 0., 0.]);
        let expected_ambient =
            ao::composite_reference(initial.base[i], ambient_pixels[i], ao[i]).unwrap();
        close(adjusted[i], expected_ambient, 3e-5);
        let expected_layer = diffuse::composite(adjusted[i], b[i], s[i]);
        close(layered[i], expected_layer, 3e-5);
        assert_eq!(adjusted[i][3].to_bits(), initial.base[i][3].to_bits());
        assert_eq!(layered[i][3].to_bits(), initial.base[i][3].to_bits());
        let dark = adjusted[i][..3] != initial.base[i][..3];
        let added = layered[i][..3] != adjusted[i][..3];
        ao_changed += u32::from(dark);
        indirect_changed += u32::from(added);
        both += u32::from(dark && added);
        if geometry(i).0 == Kind::Aperture {
            assert_eq!(
                layered[i].map(f32::to_bits),
                initial.base[i].map(f32::to_bits)
            );
        }
    }
    assert!(
        ao_changed > 0 && indirect_changed > 0 && both > 0,
        "actual ordered nonvacuous ambient attenuation plus new indirect"
    );
    let final_pixels=ssr_programs.as_ref().map(|(_,_,_,_,_,consumer)| {
        let material=four_at(7);
        let fresh=four_at(28);let hit=four_at(29);let resolved=four_at(30);let diag=four_at(31);let final_hdr=four_at(32);
        let mut hits=0u32;let mut reflected_layer=0u32;let mut changed=0u32;
        for i in 0..PIXELS {
            assert_eq!(diag[i],[0.,-1.,-1.,0.]);
            assert_eq!(resolved[i].map(f32::to_bits),fresh[i].map(f32::to_bits));
            if hit[i][3]==0. {
                assert_eq!(hit[i],[0.;4]);assert_eq!(fresh[i],[0.;4]);
                assert_eq!(final_hdr[i].map(f32::to_bits),layered[i].map(f32::to_bits));
            } else {
                assert_eq!(geometry(i).0,Kind::Floor);assert_eq!(hit[i][3],1.);
                assert!(hit[i][0]>=0. && hit[i][0]<W as f32 && hit[i][0].fract()==0.);
                assert!(hit[i][1]>=0. && hit[i][1]<H as f32 && hit[i][1].fract()==0.);
                let j=hit[i][1] as usize*W as usize+hit[i][0] as usize;
                assert_ne!(i,j);assert!(depth[j]<1.);
                assert!((f64::from(hit[i][2])-z64(depth[j])).abs()<3e-4);
                // No reflection feedback or an original-HDR rebinding: this
                // actual discrete hit reads the SAME current internal color.
                for k in 0..3 {
                    assert_eq!(fresh[i][k].to_bits(),layered[j][k].to_bits());
                }
                assert!(fresh[i][3]>0. && fresh[i][3]<=1.);
                hits+=1;reflected_layer+=u32::from(layered[j][..3]!=initial.base[j][..3]);
            }
            close(final_hdr[i],ssr::composite(layered[i],material[i],resolved[i]),4e-5);
            assert_eq!(final_hdr[i][3].to_bits(),initial.base[i][3].to_bits());
            changed+=u32::from(final_hdr[i][..3]!=layered[i][..3]);
        }
        assert!(hits>0 && reflected_layer>0 && changed>0,"actual reflection of current altered radiance");
        let consume=four(&d,&c,&consumer.texture);
        for (src,dst) in final_hdr.iter().zip(&consume) {
            assert_eq!(src.map(f32::to_bits),dst.map(f32::to_bits));
        }
        use std::io::Write;
        let mut stdout=std::io::stdout().lock();
        writeln!(stdout,"OWNED_LAYERED_REFLECTION_OK actual_hits={hits} altered_layer_hits={reflected_layer} final_changed={changed} native_consumer=1 applied_effects=0").unwrap();
        stdout.flush().unwrap();
        final_hdr
    });
    assert_eq!(four(&d, &c, &base.texture), initial.base);
    assert_eq!(four(&d, &c, &direct.texture), initial.direct);
    assert_eq!(four(&d, &c, &aperture.texture), initial.aperture);
    assert_eq!(four(&d, &c, &ambient.texture), ambient_pixels);
    let off = bindings(graph.plan(OFF).unwrap(), epoch, 2, sources, &ts);
    let receipt = unsafe { graph.execute_frame(OFF, epoch, 2, None, &off) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!(
        (graph.issued_draws(), graph.issued_dispatches()),
        expected_work
    );
    if let (Some(final_hdr), Some((_, _, _, _, _, consumer))) = (&final_pixels, &ssr_programs) {
        assert_eq!(four_at(32), *final_hdr);
        assert_eq!(four(&d, &c, &consumer.texture), *final_hdr);
    }
    assert_eq!(four_at(19), adjusted);
    assert_eq!(four_at(20), layered);
    assert_eq!(state(&c), before);
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout,"OWNED_LAYERED_COLOR_OK ao_changed={ao_changed} new_indirect_changed={indirect_changed} both={both} internal_pair=1 original_only={} applied_effects=0",u32::from(!reflection)).unwrap();
    stdout.flush().unwrap();
}
