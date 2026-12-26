//! Reuse the mandatory original actual AO graph/native shaders and all-pixel
//! independent geometry, gather, temporal and composite checks. No new test
//! target, no changes to the old unfiltered result or stored history.
use super::*;
use gge_shader_pack::{Layout, offline_manifest, verify_ao_spatial_owned_bundle};
use std::io::Write;

const SPATIAL: Shape = Shape {
    domain: Domain::AmbientOcclusionSpatialFactor,
    ..AO
};
const FILTER: PassId = PassId(35);
const OUT: ResourceId = ResourceId(13);

fn spatial_plan(which: PlanId, fault: u8) -> CheckedExecutionPlan {
    let v = Variant::new(which.0).unwrap();
    let mut decl = DECL.to_vec();
    decl.push(resource(OUT.0, SPATIAL, Storage::Retained));
    if fault == 1 {
        decl.extend([
            resource(14, AO, Storage::Retained),
            resource(15, POSITION, Storage::Retained),
        ]);
    }
    let geo = [port(3, NORMAL), port(4, MOTION), port(2, DEPTH)];
    let gather_r = [port(2, DEPTH), port(3, NORMAL)];
    let gather_w = [port(5, AO), port(6, POSITION)];
    let foreign_w = [port(14, AO), port(15, POSITION)];
    let resolve_r = [
        port(5, AO),
        port(6, POSITION),
        port(3, NORMAL),
        port(4, MOTION),
        port(12, AO),
        port(10, DEPTH),
        port(11, NORMAL),
    ];
    let resolve_w = [port(7, AO), port(8, DIAG)];
    let spatial_r = [
        port(7, AO),
        port(if fault == 1 { 15 } else { 6 }, POSITION),
        port(3, NORMAL),
    ];
    let spatial_w = [port(OUT.0, SPATIAL)];
    let compose_r = [
        port(0, HDR),
        port(1, AMBIENT),
        if fault == 2 {
            port(7, AO)
        } else {
            spatial_w[0]
        },
    ];
    let compose_w = [port(9, HDR)];
    let mut passes = Vec::new();
    let mut pass = |id, name, reads, writes| {
        passes.push(Pass {
            id: PassId(id),
            name,
            reads,
            writes,
            after: &[],
            variants: Variants::only(v),
        })
    };
    if which != OFF {
        pass(10, "owned geometry", &[], &geo);
        pass(20, "current AO gather", &gather_r, &gather_w);
        if fault == 1 {
            pass(
                21,
                "different current position writer",
                &gather_r,
                &foreign_w,
            );
        }
        pass(
            if which == COLD { 30 } else { 31 },
            "current AO resolve",
            &resolve_r[..if which == COLD { 3 } else { 7 }],
            &resolve_w,
        );
        pass(FILTER.0, "presentation spatial AO", &spatial_r, &spatial_w);
        pass(40, "actual ambient-only composite", &compose_r, &compose_w);
    }
    let exports = [if which == OFF {
        ResourceId(0)
    } else {
        ResourceId(9)
    }];
    let compiled = compile(&decl, &passes, &exports, v).unwrap();
    CheckedExecutionPlan::new(
        which,
        if which == OFF {
            Mode::Bypass {
                original: ResourceId(0),
            }
        } else {
            Mode::Execute
        },
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports: &exports,
            history: &HISTORY,
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}

// Independent f64 product of compact metric bilateral kernels. Only actual
// verified current AO and current metric position/normal bytes are sampled.
// A 4-weight center and 50% blend bound smoothing to the current neighbourhood.
fn oracle(i: usize, ao: &[[f32; 4]], position: &[[f32; 4]], normal: &[[f32; 4]]) -> f64 {
    let center = ao[i];
    if center[2] != 1.
        || center[0] == 1.
        || center[1] == 0.
        || position[i][3] != 1.
        || normal[i][3] != 1.
    {
        return f64::from(center[0]);
    }
    let p = position[i].map(f64::from);
    let n = normal[i].map(f64::from);
    let axial_limit = (0.02 * p[2]).clamp(0.025, 0.1);
    let dot = |a: [f64; 3], b: [f64; 4]| a.into_iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let x = (i % W as usize) as i32;
    let y = (i / W as usize) as i32;
    let mut numerator = 4. * f64::from(center[0]);
    let mut denominator = 4.;
    for dy in -1..=1i32 {
        for dx in -1..=1i32 {
            if dx == 0 && dy == 0 {
                continue;
            }
            let (qx, qy) = (x + dx, y + dy);
            if qx < 0 || qy < 0 || qx >= W as i32 || qy >= H as i32 {
                continue;
            }
            let j = (qy * W as i32 + qx) as usize;
            if ao[j][2] != 1. || ao[j][1] == 0. || position[j][3] != 1. || normal[j][3] != 1. {
                continue;
            }
            let q = position[j].map(f64::from);
            let qn = normal[j].map(f64::from);
            let delta: [f64; 3] = std::array::from_fn(|k| q[k] - p[k]);
            let plane = dot(delta, n).abs().max(dot(delta, qn).abs());
            let d2 = delta.into_iter().map(|x| x * x).sum::<f64>();
            let cosine = n[..3].iter().zip(qn).map(|(x, y)| x * y).sum::<f64>();
            let weights = [
                1. - delta[2].abs() / axial_limit,
                1. - d2 / 0.25,
                1. - plane / 0.025,
                (cosine - 0.95) / 0.05,
            ];
            let k = f64::from((2 - dx.abs()) * (2 - dy.abs()))
                * weights
                    .into_iter()
                    .map(|w| w.clamp(0., 1.))
                    .product::<f64>();
            numerator += k * f64::from(ao[j][0]);
            denominator += k;
        }
    }
    (f64::from(center[0]) + numerator / denominator) * 0.5
}

pub(super) fn run(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    base: &Input,
    ambient: &Input,
    original: &[PassRecipe<'_>],
) {
    let src = include_str!("../../../../shaders/ao/ao_spatial_cs.hlsl");
    let include = "#include \"ao_common.hlsli\"";
    assert_eq!(src.matches(include).count(), 1);
    let bytes = compile_native(
        &src.replacen(include, COMMON, 1),
        s!("CSAoSpatial"),
        s!("cs_5_0"),
    );
    let dir = tempfile::tempdir().unwrap();
    std::fs::File::create_new(dir.path().join(Layout::AoSpatialOwnedLab.specs()[0].file))
        .unwrap()
        .write_all(&bytes)
        .unwrap();
    let manifest = offline_manifest(dir.path(), Layout::AoSpatialOwnedLab).unwrap();
    std::fs::File::create_new(dir.path().join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let verified = verify_ao_spatial_owned_bundle(dir.path()).unwrap();
    assert_eq!(&*verified, bytes);
    let shader = compute_bytes(
        d,
        &verified,
        &["ResolvedAo", "CurrentPosition", "CurrentNormal"],
        &["SpatialAo"],
        None,
    );
    let filter = |plan| {
        PassRecipe::AmbientOcclusionSpatial(ComputeRecipe {
            plan,
            pass: FILTER,
            shader: &shader,
            classes: &[],
            constants: &[],
            samplers: &[],
            threads: [8, 8],
        })
    };
    let mut recipes = original.to_vec();
    recipes.extend([filter(COLD), filter(WARM)]);
    let depth = ResourceDesc::Depth {
        width: W,
        height: H,
        format: DepthFormat::D32Float,
    };
    let tex = |role| ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role,
    };
    let (color, storage) = (tex(TextureRole::Color), tex(TextureRole::Storage));
    let mut arena = unsafe { OwnedResources::new(d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena
        .configure(&[
            depth, depth, color, color, storage, storage, color, storage, storage, storage,
            storage, storage, storage,
        ])
        .unwrap()
    else {
        panic!()
    };
    let ts: [Ticket; 11] = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let spatial = arena.ticket(set, 11).unwrap();
    let consumer = arena.ticket(set, 12).unwrap();
    let epoch = GraphEpoch {
        device_owner: 91,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let PassRecipe::AmbientOcclusionGather(gather) = original[1] else {
        panic!()
    };
    let mut bad = original[..4].to_vec();
    bad.extend([
        filter(COLD),
        PassRecipe::AmbientOcclusionGather(ComputeRecipe {
            pass: PassId(21),
            ..gather
        }),
    ]);
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, epoch, vec![spatial_plan(COLD, 1)], &bad) },
        Err(GraphError::InvalidRecipe(COLD, FILTER))
    ));
    bad.pop();
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, epoch, vec![spatial_plan(COLD, 2)], &bad) },
        Err(GraphError::InvalidRecipe(COLD, FILTER))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(
            c,
            epoch,
            [OFF, COLD, WARM]
                .into_iter()
                .map(|p| spatial_plan(p, 0))
                .collect(),
            &recipes,
        )
    }
    .unwrap();
    assert!(matches!(
        unsafe { graph.create_profiler(&[COLD, WARM], 1) },
        Err(ProfileError::UnsupportedRecipe(COLD, FILTER))
    ));
    let PassRecipe::Fullscreen(geometry) = original[0] else {
        panic!()
    };
    let PassRecipe::AmbientOcclusionResolve(resolve) = original[2] else {
        panic!()
    };
    let before = state(c);
    let pristine = four(d, c, &base.texture);
    let ambient_pristine = four(d, c, &ambient.texture);
    let mut previous: Option<Observed> = None;
    let mut changed = 0usize;
    for (submission, which, current, variant) in [(1, COLD, 0, 0), (2, WARM, 1, 0), (3, WARM, 0, 1)]
    {
        update(
            c,
            geometry.pixel_constants[0].as_ref().unwrap(),
            &[W, H, variant, 0],
        );
        update(
            c,
            resolve.constants[0].as_ref().unwrap(),
            &resolve_wire(which == WARM),
        );
        let old = bindings(&plan(which), epoch, submission, base, ambient, ts, current);
        let native = graph
            .plan(which)
            .unwrap()
            .resources()
            .iter()
            .map(|r| {
                if r.resource.id == OUT {
                    NativeBinding {
                        id: OUT,
                        declared_backing: None,
                        source: Source::Arena { ticket: spatial },
                    }
                } else {
                    *old.iter().find(|b| b.id == r.resource.id).unwrap()
                }
            })
            .collect::<Vec<_>>();
        let receipt =
            unsafe { graph.execute_frame(which, epoch, submission, Some(&arena), &native) }
                .unwrap();
        assert_eq!(receipt.logical().submission(), submission);
        let output = receipt.exports().next().unwrap();
        assert_eq!(receipt.exports().len(), 1);
        assert_eq!(id(output.texture()), id(texture(&arena, ts[10])));
        assert_ne!(id(output.texture()), id(texture(&arena, consumer)));
        unsafe {
            c.CopyResource(texture(&arena, consumer), output.texture());
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
        assert_eq!(
            four(d, c, texture(&arena, consumer)),
            four(d, c, texture(&arena, ts[10]))
        );
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            (submission * 4, submission)
        );
        assert_eq!(state(c), before);
        let filtered = four(d, c, texture(&arena, spatial));
        let ao = four(d, c, texture(&arena, ts[4 + current]));
        let positions = four(d, c, texture(&arena, ts[8]));
        let normals = four(d, c, texture(&arena, ts[2 + current]));
        for i in 0..PIXELS {
            let expected = oracle(i, &ao, &positions, &normals);
            assert!(
                filtered[i][0].is_finite() && (f64::from(filtered[i][0]) - expected).abs() < 2e-5,
                "actual spatial pixel {i}: {:?}, expected {expected}",
                filtered[i]
            );
            assert_eq!(
                filtered[i].map(f32::to_bits)[1..],
                ao[i].map(f32::to_bits)[1..],
                "center metadata pixel {i}"
            );
            if ao[i][0] == 1. || ao[i][1] == 0. || ao[i][2] != 1. {
                assert_eq!(filtered[i].map(f32::to_bits), ao[i].map(f32::to_bits));
            }
            if (expected - f64::from(ao[i][0])).abs() > 1e-4 {
                assert!((filtered[i][0] - ao[i][0]).abs() > 5e-5);
                changed += 1;
            }
        }
        let current_observed = check_frame_strength_filtered(
            d,
            c,
            &arena,
            ts,
            current,
            AoFrameOracle {
                palette: (variant, COLOR, LIGHT, STRENGTH),
                spatial: Some(&filtered),
            },
            previous.as_ref(),
        );
        if submission == 2 {
            assert_eq!(
                current_observed.ao,
                previous.as_ref().unwrap().ao,
                "unfiltered predecessor must remain the actual temporal history"
            );
        }
        assert_eq!(four(d, c, &base.texture), pristine);
        assert_eq!(four(d, c, &ambient.texture), ambient_pristine);
        previous = Some(current_observed);
    }
    assert!(changed > 0, "actual spatially changed supported contact AO");
    let before_spatial = four(d, c, texture(&arena, spatial));
    let before_out = four(d, c, texture(&arena, ts[10]));
    let off = bindings(&plan(OFF), epoch, 4, base, ambient, ts, 0);
    let r = unsafe { graph.execute_frame(OFF, epoch, 4, None, &off) }.unwrap();
    assert!(r.logical().bypass());
    assert_eq!(id(r.exports().next().unwrap().texture()), id(&base.texture));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (12, 3));
    assert_eq!(four(d, c, texture(&arena, spatial)), before_spatial);
    assert_eq!(four(d, c, texture(&arena, ts[10])), before_out);
    assert_eq!(state(c), before);
    drop(graph);
    // Positive-conditioned defensive shader probes. These intentionally
    // malformed uploads are not graph frame receipts.
    direct_edges(d, c, &shader, &arena, spatial);
}

fn direct_edges(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    shader: &ID3D11ComputeShader,
    arena: &OwnedResources,
    spatial: Ticket,
) {
    use gge_gfx_d3d11::pass_state::{Bindings, Compute, PassOutcome, PassScope, Range, Shader};
    let inputs = [input(d, [0.; 4]), input(d, [0.; 4]), input(d, [0.; 4])];
    let reads = inputs.each_ref().map(|i| Some(i.srv.clone()));
    let NativeView::Texture { uav: Some(uav), .. } = arena.view(spatial).unwrap().native else {
        panic!()
    };
    let writes = [Some(uav.clone())];
    let i = (W * 12 + 15) as usize;
    let j = i + 1;
    let before = state(c);
    for case in 0..6 {
        let mut ao = vec![[1., 0., 0., 0.]; PIXELS];
        let mut p = vec![[0.; 4]; PIXELS];
        let mut n = vec![[0.; 4]; PIXELS];
        ao[i] = [0.55, 8., 1., 0.];
        ao[j] = [0.85, 8., 1., 0.];
        p[i] = [0., 0., 3., 1.];
        p[j] = [0.1, 0., 3., 1.];
        n[i] = [0., 0., -1., 1.];
        n[j] = n[i];
        match case {
            1 => n[j] = [1., 0., 0., 1.], // valid normal discontinuity, same actual metric depth
            2 => p[j][2] = 3.1,           // separate metric surface, same valid normal
            3 => ao[j][3] = f32::from_bits(1), // FTZ must not admit malformed reserved lane
            4 => p[i][3] = 0.,            // invalid center
            5 => ao[i][0] = 1.,           // never create a new occluded receiver
            _ => {}
        }
        for (input, raw) in inputs.iter().zip([&ao, &p, &n]) {
            unsafe {
                c.UpdateSubresource(&input.texture, 0, None, raw.as_ptr().cast(), W * 16, 0);
            }
        }
        let pass = Compute {
            shader: Shader {
                shader,
                classes: &[],
            },
            bindings: Bindings {
                constants: Range {
                    start: 0,
                    values: &[],
                },
                reads: Range {
                    start: 0,
                    values: &reads,
                },
                samplers: Range {
                    start: 0,
                    values: &[],
                },
            },
            outputs: Range {
                start: 0,
                values: &writes,
            },
            groups: [W.div_ceil(8), H.div_ceil(8), 1],
        };
        {
            let mut scope = unsafe { PassScope::attach(c) }.unwrap();
            assert_eq!(
                unsafe { scope.with_compute(true, &pass, |work| work.dispatch()) }.unwrap(),
                PassOutcome::Executed(())
            );
        }
        let observed = four(d, c, texture(arena, spatial))[i];
        if case == 0 {
            assert!(observed[0] > 0.58);
            assert!((f64::from(observed[0]) - oracle(i, &ao, &p, &n)).abs() < 2e-5);
            assert_eq!(observed[1..], ao[i][1..]);
        } else if case == 4 {
            assert_eq!(observed, [1., 0., 0., 0.]);
        } else {
            assert_eq!(
                observed.map(f32::to_bits),
                ao[i].map(f32::to_bits),
                "qualified boundary case {case}"
            );
        }
        assert_eq!(state(c), before);
    }
}
