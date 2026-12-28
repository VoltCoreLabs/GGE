//! One actual native shared D32/MRT draw and the three original qualified
//! independent readers. No combined radiance composition or effect export.
use super::*;
use gge_shader_pack::{ao, ssr};
const SHARED: PlanId = PlanId(3);
const MAT: Shape = Shape {
    domain: Domain::ReflectionMaterial,
    ..HDR
};
const AO: Shape = Shape {
    domain: Domain::AmbientOcclusionFactor,
    ..HDR
};
const POS: Shape = Shape {
    domain: Domain::MetricViewPosition,
    ..HDR
};
const REFL: Shape = Shape {
    domain: Domain::ReflectionSignal,
    ..HDR
};
const HIT: Shape = Shape {
    domain: Domain::ReflectionHit,
    ..HDR
};
const AO_COMMON: &str = include_str!("../../../../shaders/ao/ao_common.hlsli");
const AO_GATHER: &str = include_str!("../../../../shaders/ao/ao_reconstruct_cs.hlsl");
const SSR_COMMON: &str = include_str!("../../../../shaders/ssr/ssr_common.hlsli");
const SSR_TRACE: &str = include_str!("../../../../shaders/ssr/ssr_trace_cs.hlsl");
const SHARED_GEOMETRY: &str =
    include_str!("../../../../shaders/scene/shared_surface_geometry_ps.hlsl");

fn shared_plan(which: PlanId, swapped: bool) -> CheckedExecutionPlan {
    let v = Variant::new(which.0).unwrap();
    // Five next-history objects have exactly one declared previous pair each.
    // The D32/normal pair is the same logical source for ALL three readers.
    let mut decl = vec![
        resource(0, HDR, Storage::Input { backing: 100 }),
        resource(1, DIRECT, Storage::Input { backing: 101 }),
        resource(2, APERTURE, Storage::Input { backing: 102 }),
        resource(3, DEPTH, Storage::NextHistory),
        resource(4, NORMAL, Storage::NextHistory),
        resource(5, MOTION, Storage::Retained),
        resource(6, ALBEDO, Storage::NextHistory),
        resource(7, MAT, Storage::NextHistory),
        resource(8, AO, Storage::Retained),
        resource(9, POS, Storage::Retained),
        resource(10, REFL, Storage::Retained),
        resource(11, HIT, Storage::NextHistory),
        resource(12, BOUNCE, Storage::Retained),
        resource(13, SKY, Storage::Retained),
        resource(14, GATHER_DIAG, Storage::Retained),
    ];
    let history: [HistoryLink; 5] = std::array::from_fn(|i| {
        let next = [3, 4, 6, 7, 11][i];
        let shape = decl[next].shape;
        let old = 15 + i as u16;
        decl.push(resource(
            old,
            shape,
            Storage::PreviousHistory {
                backing: 103 + i as u64,
            },
        ));
        HistoryLink {
            key: HistoryKey(i as u16 + 1),
            previous: ResourceId(old),
            next: ResourceId(next as u16),
        }
    });
    let mut geometry = [
        port(4, NORMAL),
        port(5, MOTION),
        port(7, MAT),
        port(6, ALBEDO),
        port(3, DEPTH),
    ];
    if swapped {
        geometry.swap(2, 3);
    }
    let ao_read = [port(3, DEPTH), port(4, NORMAL)];
    let ao_write = [port(8, AO), port(9, POS)];
    let ssr_read = [port(3, DEPTH), port(4, NORMAL), port(7, MAT), port(0, HDR)];
    let ssr_write = [port(10, REFL), port(11, HIT)];
    let gi_read = [
        port(3, DEPTH),
        port(4, NORMAL),
        port(1, DIRECT),
        port(6, ALBEDO),
        port(2, APERTURE),
    ];
    let gi_write = [port(12, BOUNCE), port(13, SKY), port(14, GATHER_DIAG)];
    let pass = |id, name, reads, writes| Pass {
        id: PassId(id),
        name,
        reads,
        writes,
        after: &[],
        variants: Variants::only(Variant::new(SHARED.0).unwrap()),
    };
    let passes = [
        pass(10, "one exact native shared surface", &[], &geometry),
        pass(20, "original AO gather", &ao_read, &ao_write),
        pass(30, "original SSR trace", &ssr_read, &ssr_write),
        pass(40, "original joint diffuse gather", &gi_read, &gi_write),
    ];
    let export = [ResourceId(0)]; // original only: this is a source qualification graph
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
fn borrowed<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    inputs: [&'a Input; 3],
    ts: &[Ticket],
) -> Vec<NativeBinding<'a>> {
    plan.resources()
        .iter()
        .map(|p| {
            let id = p.resource.id;
            let (declared_backing, source) = if id.0 < 3 {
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
                        ticket: ts[usize::from(id.0 - 3)],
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
fn om_state(c: &ID3D11DeviceContext) -> ([usize; 8], usize) {
    let mut rtvs: [Option<ID3D11RenderTargetView>; 8] = std::array::from_fn(|_| None);
    let mut depth = None;
    unsafe {
        c.OMGetRenderTargets(Some(&mut rtvs), Some(&mut depth));
    }
    (
        rtvs.each_ref().map(|v| v.as_ref().map_or(0, id)),
        depth.as_ref().map_or(0, id),
    )
}
fn words(bytes: [u8; 48]) -> [u32; 12] {
    std::array::from_fn(|i| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap()))
}
#[test]
fn actual_owned_one_surface_producer_shared_by_original_ao_ssr_diffuse_readers() {
    gge_shader_pack::verify_fullscreen_slices(META, VS, PS).unwrap();
    let (d, c) = device();
    let initial = chart(false);
    let base = input(&d, &initial.base);
    let direct = input(&d, &initial.direct);
    let aperture = input(&d, &initial.aperture);
    let inputs = [&base, &direct, &aperture];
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
    let Configured::Allocated(set) = arena
        .configure(&[
            depth, color, color, color, color, storage, storage, storage, storage, storage,
            storage, storage, color, depth,
        ])
        .unwrap()
    else {
        panic!()
    };
    let ts: [_; 14] = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let tex = |rid: u16| texture(&arena, ts[usize::from(rid - 3)]);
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
    let ssr_frame = ssr::Frame {
        geometry: frame,
        settings: ssr::Settings {
            distance_m: 8.,
            thickness_m: 0.25,
            strength: 1.,
            quality: ssr::Quality::Balanced,
        },
    };
    let mut vs = None;
    unsafe {
        d.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
            .unwrap()
    };
    let vs = vs.unwrap();
    // Compile the actual reviewed literal with strict native FXC and use the
    // exact verified in-memory bytes, never reopen a verified shader path.
    let shared_bundle = tempfile::tempdir().unwrap();
    let shared_bytes = compile_native(SHARED_GEOMETRY, s!("PSOwnedGeometry"), s!("ps_5_0"));
    let layout = gge_shader_pack::Layout::SharedSurfaceOwnedLab;
    std::fs::write(
        shared_bundle.path().join(layout.specs()[0].file),
        &shared_bytes,
    )
    .unwrap();
    let manifest = gge_shader_pack::offline_manifest(shared_bundle.path(), layout).unwrap();
    std::fs::write(shared_bundle.path().join("manifest.json"), manifest).unwrap();
    let verified =
        gge_shader_pack::verify_shared_surface_owned_bundle(shared_bundle.path()).unwrap();
    assert_eq!(&*verified, shared_bytes.as_slice());
    let geo = geo_shader_bytes_with(&d, &verified, 4, true);
    let ao = compute_with_common(
        &d,
        AO_GATHER,
        ("#include \"ao_common.hlsli\"", AO_COMMON),
        s!("CSAoReconstruct"),
        &["DeviceDepth", "WorldNormal"],
        &["FreshAo", "ViewPosition"],
        Some(48),
    );
    let ssr = compute_with_common(
        &d,
        SSR_TRACE,
        ("#include \"ssr_common.hlsli\"", SSR_COMMON),
        s!("CSSsrTrace"),
        &["DeviceDepth", "WorldNormal", "OwnedMaterial", "LinearBase"],
        &["FreshReflection", "CurrentHit"],
        Some(48),
    );
    let gi = compute(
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
    let geometry_cb = [Some(constants(&d, &[W, H, 0, 0]))];
    let ao_cb = [Some(constants(
        &d,
        &words(frame.march_constants().unwrap()),
    ))];
    let ssr_cb = [Some(constants(
        &d,
        &words(ssr_frame.trace_constants().unwrap()),
    ))];
    let gi_cb = [Some(constants(&d, &gather_wire(3)))];
    let graphics = GraphicsRecipe {
        plan: SHARED,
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
        plan: SHARED,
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
        PassRecipe::ReflectionTrace(r(30, &ssr, &ssr_cb)),
        PassRecipe::DiffuseGather(r(40, &gi, &gi_cb)),
    ];
    let plans = || vec![shared_plan(OFF, false), shared_plan(SHARED, false)];
    // Native source cannot be retagged as either ordinary fullscreen or
    // one old effect-specific producer. Real output order is checked too.
    let mut bad = recipes;
    bad[0] = PassRecipe::Fullscreen(graphics);
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) },
        Err(GraphError::InvalidRecipe(SHARED, PassId(10)))
    ));
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(&c, epoch, vec![shared_plan(SHARED, true)], &recipes)
        },
        Err(GraphError::InvalidRecipe(SHARED, PassId(10)))
    ));
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &recipes) }.unwrap();
    let NativeView::Texture { rtv: Some(rtv), .. } = arena.view(ts[12]).unwrap().native else {
        panic!()
    };
    let NativeView::Depth { dsv, .. } = arena.view(ts[13]).unwrap().native else {
        panic!()
    };
    unsafe {
        c.PSSetShader(&geo, None);
        c.CSSetShader(&gi, None);
        let old: [Option<ID3D11ShaderResourceView>; 11] =
            std::array::from_fn(|_| Some(host.srv.clone()));
        c.CSSetShaderResources(0, Some(&old));
        c.OMSetRenderTargets(Some(&[Some(rtv.clone())]), dsv);
    }
    let before = (state(&c), om_state(&c));
    let bs = borrowed(graph.plan(SHARED).unwrap(), epoch, 1, inputs, &ts);
    let mut bad = bs.clone();
    bad.iter_mut()
        .find(|b| b.id == ResourceId(6))
        .unwrap()
        .source = Source::Arena { ticket: ts[4] }; // actual same-format material backing is NOT albedo
    assert!(matches!(
        unsafe { graph.execute_frame(SHARED, epoch, 1, Some(&arena), &bad) },
        Err(GraphError::Logical(ExecutionError::Aliased(..)))
    ));
    assert_eq!((graph.issued_draws(), graph.issued_dispatches()), (0, 0));
    let receipt = unsafe { graph.execute_frame(SHARED, epoch, 1, Some(&arena), &bs) }.unwrap();
    assert!(!receipt.logical().bypass());
    assert_eq!(receipt.logical().submission(), 1);
    // Source-only graph: no synthetic radiance composition or applied-effect
    // claim. All three native readers completed against the one actual draw.
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!(
        receipt.logical().exports().next().unwrap().origin(),
        ExportOrigin::OriginalInput
    );
    assert_eq!((graph.issued_draws(), graph.issued_dispatches()), (1, 3));
    assert_eq!((state(&c), om_state(&c)), before);
    let depth = read_floats(&d, &c, tex(3), 1);
    let normal = four_at(4);
    let motion = four_at(5);
    let albedo = four_at(6);
    let material = four_at(7);
    let mut native_ids = [3, 4, 5, 6, 7].map(|rid| id(tex(rid)));
    native_ids.sort_unstable();
    assert!(native_ids.windows(2).all(|p| p[0] != p[1]));
    let ao_pixels = four_at(8);
    let pos = four_at(9);
    let reflection = four_at(10);
    let hit = four_at(11);
    let bounce = four_at(12);
    let sky = four_at(13);
    let diag = four_at(14);
    let surface = Surface {
        depth: &depth,
        normal: &normal,
        albedo: &albedo,
        chart: &initial,
    };
    let (mut ao_positive, mut hits, mut bounce_positive, mut sky_positive, mut blocked) =
        (0, 0, 0, 0, 0);
    for i in 0..PIXELS {
        let (kind, z) = geometry(i);
        let (n, a, m) = match kind {
            Kind::Floor => ([0., 1., 0., 1.], [0.5, 0.625, 0.75, 1.], [0.2, 0.6, 1., 0.]),
            Kind::Wall => (
                [0., 0., -1., 1.],
                [0.625, 0.5, 0.375, 1.],
                [0.95, 0., 1., 0.],
            ),
            Kind::Aperture => ([0.; 4], [0.; 4], [0.; 4]),
        };
        assert_eq!((normal[i], albedo[i], material[i]), (n, a, m));
        if kind == Kind::Aperture {
            assert_eq!(depth[i], 1.);
            assert_eq!(motion[i], [0.; 4]);
        } else {
            assert!((z64(depth[i]) - z).abs() < 3e-4);
            assert_eq!(motion[i], [0., 0., 1., 4.]);
        }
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
        close(ao_pixels[i], expected.ao(), 3e-4);
        close(pos[i], expected.point, 3e-4);
        ao_positive += u32::from(ao_pixels[i][0] < 0.999);
        // Original SSR shader itself was already independently ray-oracle
        // qualified. Here verify actual discrete hit backing/material/depth
        // and exact source color on the DIFFERENT shared chart.
        if hit[i][3] == 0. {
            assert_eq!(hit[i], [0.; 4]);
            assert_eq!(reflection[i], [0.; 4]);
        } else {
            assert_eq!(kind, Kind::Floor);
            assert_eq!(hit[i][3], 1.);
            assert!(hit[i][0] >= 0. && hit[i][0] < W as f32 && hit[i][0].fract() == 0.);
            assert!(hit[i][1] >= 0. && hit[i][1] < H as f32 && hit[i][1].fract() == 0.);
            let j = hit[i][1] as usize * W as usize + hit[i][0] as usize;
            assert_ne!(i, j);
            assert!(depth[j] < 1.);
            assert!((f64::from(hit[i][2]) - z64(depth[j])).abs() < 3e-4);
            assert_eq!(reflection[i][..3], initial.base[j][..3]);
            assert!(reflection[i][3] > 0. && reflection[i][3] <= 1.);
            hits += 1;
        }
        let (want, gd) = gather_oracle(i, &surface, 3, [8, 2]);
        close(bounce[i], want[0], 2e-4);
        close(sky[i], want[1], 2e-4);
        assert_eq!(diag[i], gd.map(|v| v as f32));
        bounce_positive += u32::from(lit(bounce[i]));
        sky_positive += u32::from(lit(sky[i]));
        blocked += diag[i][2] as u32;
    }
    assert!(
        ao_positive > 0 && hits > 0 && bounce_positive > 0 && sky_positive > 0 && blocked > 0,
        "actual independent reader work"
    );
    assert_eq!(four(&d, &c, &base.texture), initial.base);
    assert_eq!(four(&d, &c, &direct.texture), initial.direct);
    assert_eq!(four(&d, &c, &aperture.texture), initial.aperture);
    let off = borrowed(graph.plan(OFF).unwrap(), epoch, 2, inputs, &ts);
    let receipt = unsafe { graph.execute_frame(OFF, epoch, 2, None, &off) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!((graph.issued_draws(), graph.issued_dispatches()), (1, 3));
    assert_eq!((state(&c), om_state(&c)), before);
    assert_eq!(read_floats(&d, &c, tex(3), 1), depth);
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout,"OWNED_SHARED_SURFACE_OK geometry_draws=1 original_readers=3 ao_dark={ao_positive} reflection_hits={hits} bounce_pixels={bounce_positive} sky_pixels={sky_positive} blocked={blocked} composed_effects=0").unwrap();
    stdout.flush().unwrap();
}

#[path = "layered_color.rs"]
mod layered_color;
