//! Exact old AO and joint diffuse composition bytecode over one owned shared
//! producer. Actual private intermediate readback, no displayed effect export.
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
fn layered_plan(which: PlanId, warm: bool) -> CheckedExecutionPlan {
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
    let passes = [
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
    let export = [ResourceId(0)]; // original only: internal layered source prerequisite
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
                        ticket: ts[usize::from(id.0 - 4)],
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
    let descriptors: Vec<_> = (4..=20)
        .map(|id| match id {
            4 => depth,
            5..=8 => color,
            _ => storage,
        })
        .collect();
    let Configured::Allocated(set) = arena.configure(&descriptors).unwrap() else {
        panic!()
    };
    let ts: [_; 17] = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let tex = |rid: u16| texture(&arena, ts[usize::from(rid - 4)]);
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
    let recipes = [
        PassRecipe::SharedSurfaceGeometry(graphics),
        PassRecipe::AmbientOcclusionGather(r(20, &ao, &ao_cb)),
        PassRecipe::AmbientOcclusionResolve(r(30, &ao_resolve, &ar_cb)),
        PassRecipe::LayeredAmbientComposite(r(40, &ao_compose, &[])),
        PassRecipe::DiffuseGather(r(50, &gather, &gi_cb)),
        PassRecipe::DiffuseResolve(r(60, &resolve, &dr_cb)),
        PassRecipe::LayeredDiffuseComposite(r(70, &compose, &[])),
    ];
    let plans = || vec![layered_plan(OFF, false), layered_plan(LAYER, false)];
    let mut bad = recipes;
    bad[3] = PassRecipe::AmbientOcclusionComposite(r(40, &ao_compose, &[]));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) },
        Err(GraphError::InvalidRecipe(LAYER, PassId(40)))
    ));
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(&c, epoch, vec![layered_plan(LAYER, true)], &recipes)
        },
        Err(GraphError::InvalidRecipe(LAYER, PassId(40)))
    ));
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
    bad.iter_mut()
        .find(|b| b.id == ResourceId(20))
        .unwrap()
        .source = Source::Arena { ticket: ts[15] };
    assert!(matches!(
        unsafe { graph.execute_frame(LAYER, epoch, 1, Some(&arena), &bad) },
        Err(GraphError::Logical(ExecutionError::Aliased(..)))
    ));
    assert_eq!((graph.issued_draws(), graph.issued_dispatches()), (0, 0));
    let receipt = unsafe { graph.execute_frame(LAYER, epoch, 1, Some(&arena), &bs) }.unwrap();
    assert!(!receipt.logical().bypass());
    assert_eq!(
        receipt.logical().exports().next().unwrap().origin(),
        ExportOrigin::OriginalInput
    );
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!((graph.issued_draws(), graph.issued_dispatches()), (1, 6));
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
    assert_eq!((graph.issued_draws(), graph.issued_dispatches()), (1, 6));
    assert_eq!(four_at(19), adjusted);
    assert_eq!(four_at(20), layered);
    assert_eq!(state(&c), before);
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout,"OWNED_LAYERED_COLOR_OK ao_changed={ao_changed} new_indirect_changed={indirect_changed} both={both} internal_pair=1 original_only=1 applied_effects=0").unwrap();
    stdout.flush().unwrap();
}
