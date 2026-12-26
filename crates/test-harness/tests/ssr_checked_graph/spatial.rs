//! A presentation-only companion within the existing mandatory real SSR
//! native test. Exact same geometry, original trace/resolve/composite shaders
//! and all-pixel independent trace/history oracle.
use super::*;
use gge_shader_pack::{Layout, offline_manifest, verify_ssr_spatial_owned_bundle};
use std::io::Write;

const SPATIAL: Shape = Shape {
    domain: Domain::ReflectionSpatialSignal,
    ..SIGNAL
};
const FILTER: PassId = PassId(35);
const OUT: ResourceId = ResourceId(15);
fn spatial_plan(which: PlanId, fault: u8) -> CheckedExecutionPlan {
    let v = Variant::new(which.0).unwrap();
    let mut decl = DECL.to_vec();
    let mut history = HISTORY.to_vec();
    decl.push(resource(OUT.0, SPATIAL, Storage::Retained));
    if fault == 1 {
        decl.extend([
            resource(16, SIGNAL, Storage::Retained),
            resource(17, HIT, Storage::NextHistory),
            resource(18, HIT, Storage::PreviousHistory { backing: 106 }),
        ]);
        history.push(HistoryLink {
            key: HistoryKey(6),
            previous: ResourceId(18),
            next: ResourceId(17),
        });
    }
    if fault == 3 {
        decl.push(resource(19, HDR, Storage::Input { backing: 107 }));
    }
    let geo = [
        port(2, NORMAL),
        port(3, MOTION),
        port(4, MATERIAL),
        port(1, DEPTH),
    ];
    let trace_r = [
        port(1, DEPTH),
        port(2, NORMAL),
        port(4, MATERIAL),
        port(0, HDR),
    ];
    let trace_w = [port(5, SIGNAL), port(6, HIT)];
    let foreign = [port(16, SIGNAL), port(17, HIT)];
    let resolve_r = [
        port(5, SIGNAL),
        port(6, HIT),
        port(1, DEPTH),
        port(2, NORMAL),
        port(4, MATERIAL),
        port(3, MOTION),
        port(10, SIGNAL),
        port(11, HIT),
        port(12, DEPTH),
        port(13, NORMAL),
        port(14, MATERIAL),
    ];
    let resolve_w = [port(7, SIGNAL), port(8, DIAG)];
    let spatial_r = [
        port(7, SIGNAL),
        port(if fault == 1 { 17 } else { 6 }, HIT),
        port(1, DEPTH),
        port(2, NORMAL),
        port(4, MATERIAL),
    ];
    let spatial_w = [port(OUT.0, SPATIAL)];
    let compose_r = [
        port(if fault == 3 { 19 } else { 0 }, HDR),
        port(4, MATERIAL),
        if fault == 2 {
            port(7, SIGNAL)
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
        pass(20, "current SSR trace", &trace_r, &trace_w);
        if fault == 1 {
            pass(21, "different current trace", &trace_r, &foreign);
        }
        pass(
            if which == COLD { 30 } else { 31 },
            "current SSR resolve",
            &resolve_r[..if which == COLD { 5 } else { 11 }],
            &resolve_w,
        );
        pass(
            FILTER.0,
            "roughness spatial presentation",
            &spatial_r,
            &spatial_w,
        );
        pass(40, "same original SSR composite", &compose_r, &compose_w);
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
            history: &history,
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}

struct Current<'a> {
    depth: &'a [f32],
    normal: &'a [[f32; 4]],
    material: &'a [[f32; 4]],
    hit: &'a [[f32; 4]],
    signal: &'a [[f32; 4]],
}
// Independent f64 reference over actual verified current native raw signals,
// discrete receiver/hit geometry and exact material. Old trace oracle below
// independently proves every actual current ray/hit and miss before acceptance.
fn oracle(i: usize, c: &Current<'_>) -> [f64; 4] {
    let a = c.signal[i].map(f64::from);
    if a[3] <= 0. || c.hit[i][3] != 1. {
        return [0.; 4];
    }
    let rough = f64::from(c.material[i][0]);
    if rough <= 0.125 {
        return a;
    }
    let hit = hid(c.hit[i]);
    let x = (i % W as usize) as i32;
    let y = (i / W as usize) as i32;
    let near = |a: usize, b: usize| {
        (a % W as usize).abs_diff(b % W as usize) <= 2
            && (a / W as usize).abs_diff(b / W as usize) <= 2
    };
    let same_material =
        |a: usize, b: usize| c.material[a].map(f32::to_bits) == c.material[b].map(f32::to_bits);
    let same_depth = |a: usize, b: usize| c.depth[a].to_bits() == c.depth[b].to_bits();
    let same_normal = |a: usize, b: usize| {
        c.normal[a][..3]
            .iter()
            .zip(c.normal[b])
            .map(|(x, y)| f64::from(*x) * f64::from(y))
            .sum::<f64>()
            >= 0.98
    };
    let mut sum = [4. * a[0], 4. * a[1], 4. * a[2]];
    let mut total = 4.;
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
            if c.signal[j][3] <= 0. || c.hit[j][3] != 1. {
                continue;
            }
            let qhit = hid(c.hit[j]);
            if qhit == j
                || !near(hit, qhit)
                || !same_depth(i, j)
                || !same_depth(hit, qhit)
                || !same_material(i, j)
                || !same_material(hit, qhit)
                || !same_normal(i, j)
                || !same_normal(hit, qhit)
                || c.hit[i][2].to_bits() != c.hit[j][2].to_bits()
            {
                continue;
            }
            let k = f64::from((2 - dx.abs()) * (2 - dy.abs())) * f64::from(c.signal[j][3]);
            for (sum, rgb) in sum.iter_mut().zip(c.signal[j]) {
                *sum += k * f64::from(rgb);
            }
            total += k;
        }
    }
    let amount = 0.5 * ((rough - 0.125) / 0.775).clamp(0., 1.);
    std::array::from_fn(|k| {
        if k == 3 {
            a[3]
        } else {
            (1. - amount) * a[k] + amount * sum[k] / total
        }
    })
}

pub(super) fn run(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    base: &Input,
    original: &[PassRecipe<'_>],
) {
    let src = include_str!("../../../../shaders/ssr/ssr_spatial_cs.hlsl");
    let include = "#include \"ssr_common.hlsli\"";
    assert_eq!(src.matches(include).count(), 1);
    let bytes = compile_native(
        &src.replacen(include, COMMON, 1),
        s!("CSSsrSpatial"),
        s!("cs_5_0"),
    );
    let dir = tempfile::tempdir().unwrap();
    let layout = Layout::SsrSpatialOwnedLab;
    std::fs::File::create_new(dir.path().join(layout.specs()[0].file))
        .unwrap()
        .write_all(&bytes)
        .unwrap();
    let manifest = offline_manifest(dir.path(), layout).unwrap();
    std::fs::File::create_new(dir.path().join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let verified = verify_ssr_spatial_owned_bundle(dir.path()).unwrap();
    assert_eq!(&*verified, bytes);
    let shader = compute_bytes(
        d,
        &verified,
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
    let filter = |plan| {
        PassRecipe::ReflectionSpatial(ComputeRecipe {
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
            depth, depth, color, color, color, color, storage, storage, storage, storage, color,
            storage, storage, storage, storage, storage,
        ])
        .unwrap()
    else {
        panic!()
    };
    let ts: [Ticket; 14] = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let spatial = arena.ticket(set, 14).unwrap();
    let consumer = arena.ticket(set, 15).unwrap();
    let epoch = GraphEpoch {
        device_owner: 92,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let PassRecipe::ReflectionTrace(trace) = original[1] else {
        panic!()
    };
    let mut bad = original[..4].to_vec();
    bad.extend([
        filter(COLD),
        PassRecipe::ReflectionTrace(ComputeRecipe {
            pass: PassId(21),
            ..trace
        }),
    ]);
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, epoch, vec![spatial_plan(COLD, 1)], &bad) },
        Err(GraphError::InvalidRecipe(COLD, FILTER))
    ));
    bad.pop();
    for (fault, denied) in [(2, FILTER), (3, PassId(40))] {
        assert!(
            matches!(unsafe{GraphExecutor::attach_mixed(c,epoch,vec![spatial_plan(COLD,fault)],&bad)},Err(GraphError::InvalidRecipe(COLD,p))if p==denied)
        );
    }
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
    let PassRecipe::ReflectionGeometry(geometry) = original[0] else {
        panic!()
    };
    let PassRecipe::ReflectionResolve(resolve) = original[2] else {
        panic!()
    };
    let before = state(c);
    let charts = [base_chart(false), base_chart(true)];
    let mut previous: Option<Observed> = None;
    let mut changed = 0usize;
    for (submission, which, current, variant) in [(1, COLD, 0, 0), (2, WARM, 1, 0), (3, WARM, 0, 1)]
    {
        let pixels = &charts[usize::from(submission > 1)];
        upload(c, &base.texture, pixels);
        update(
            c,
            geometry.pixel_constants[0].as_ref().unwrap(),
            &[W, H, variant, 0],
        );
        update(c, trace.constants[0].as_ref().unwrap(), &trace_wire());
        update(
            c,
            resolve.constants[0].as_ref().unwrap(),
            &resolve_wire(which == WARM),
        );
        let old = bindings(&plan(which, false), epoch, submission, base, ts, current);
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
        let out = receipt.exports().next().unwrap();
        assert_eq!(receipt.exports().len(), 1);
        assert_eq!(id(out.texture()), id(texture(&arena, ts[13])));
        assert_ne!(id(out.texture()), id(texture(&arena, consumer)));
        unsafe {
            c.CopyResource(texture(&arena, consumer), out.texture());
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
        assert_eq!(
            four(d, c, texture(&arena, consumer)),
            four(d, c, texture(&arena, ts[13]))
        );
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            (submission * 4, submission)
        );
        assert_eq!(state(c), before);
        let filtered = four(d, c, texture(&arena, spatial));
        let observed = check_frame_steps_spatial(
            d,
            c,
            &arena,
            ts,
            current,
            variant,
            pixels,
            previous.as_ref(),
            32,
            Some(&filtered),
        );
        let actual = Current {
            depth: &observed.depth,
            normal: &observed.normal,
            material: &observed.material,
            hit: &observed.hit,
            signal: &observed.resolved,
        };
        for (i, p) in filtered.iter().enumerate() {
            let expected = oracle(i, &actual);
            close(*p, expected, 3e-5);
            assert_eq!(p[3].to_bits(), observed.resolved[i][3].to_bits());
            if observed.resolved[i][3] == 0. {
                assert_eq!(*p, [0.; 4]);
            }
            for k in 0..3 {
                if (expected[k] - f64::from(observed.resolved[i][k])).abs() > 1e-4 {
                    assert!((p[k] - observed.resolved[i][k]).abs() > 5e-5);
                    changed += 1;
                }
            }
        }
        assert_eq!(four(d, c, &base.texture), *pixels);
        previous = Some(observed);
    }
    assert!(
        changed > 0,
        "actual rough receiver nearby visible reflection changes"
    );
    let before_spatial = four(d, c, texture(&arena, spatial));
    let before_out = four(d, c, texture(&arena, ts[13]));
    let off = bindings(&plan(OFF, false), epoch, 4, base, ts, 0);
    let r = unsafe { graph.execute_frame(OFF, epoch, 4, None, &off) }.unwrap();
    assert!(r.logical().bypass());
    assert_eq!(id(r.exports().next().unwrap().texture()), id(&base.texture));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (12, 3));
    assert_eq!(four(d, c, texture(&arena, spatial)), before_spatial);
    assert_eq!(four(d, c, texture(&arena, ts[13])), before_out);
    assert_eq!(state(c), before);
    drop(graph);
    // Actual D32 from the just-observed graph geometry, distinct synthetic
    // diagnostic signal/mask uploads after its receipt is retired.
    direct_edges(d, c, &shader, &arena, ts[0], spatial);
}

fn direct_edges(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    shader: &ID3D11ComputeShader,
    arena: &OwnedResources,
    depth: Ticket,
    spatial: Ticket,
) {
    use gge_gfx_d3d11::pass_state::{Bindings, Compute, PassOutcome, PassScope, Range, Shader};
    let empty = vec![[0.; 4]; PIXELS];
    let inputs = [
        input(d, &empty),
        input(d, &empty),
        input(d, &empty),
        input(d, &empty),
    ];
    let NativeView::Depth {
        srv: depth_view, ..
    } = arena.view(depth).unwrap().native
    else {
        panic!()
    };
    let NativeView::Texture { uav: Some(uav), .. } = arena.view(spatial).unwrap().native else {
        panic!()
    };
    let reads = [
        Some(inputs[0].srv.clone()),
        Some(inputs[1].srv.clone()),
        Some(depth_view.clone()),
        Some(inputs[2].srv.clone()),
        Some(inputs[3].srv.clone()),
    ];
    let writes = [Some(uav.clone())];
    let dep = read_floats(d, c, texture(arena, depth), 1);
    let i = (W * 20 + 15) as usize;
    let j = i + 1;
    let a = (W * 15 + 15) as usize;
    let b = a + 1;
    let other = b + W as usize;
    assert_eq!(dep[i].to_bits(), dep[j].to_bits());
    assert_eq!(dep[a].to_bits(), dep[b].to_bits());
    assert_ne!(dep[a].to_bits(), dep[other].to_bits());
    let metric = z64(dep[a]) as f32;
    let hit = |k: usize| [(k % W as usize) as f32, (k / W as usize) as f32, metric, 1.];
    let before = state(c);
    let mut moderate = 0.;
    let tiny = f32::from_bits(1);
    for case in 0..9 {
        let (mut signal, mut hits, mut normal, mut material) =
            (empty.clone(), empty.clone(), empty.clone(), empty.clone());
        let rough = if case == 0 {
            0.125
        } else if case == 2 {
            0.8
        } else {
            0.45
        };
        signal[i] = [0.3, -0.0, tiny, 0.8];
        signal[j] = [0.8, -0.0, tiny, 0.7];
        hits[i] = hit(a);
        hits[j] = hit(b);
        normal[i] = [0., 1., 0., 1.];
        normal[j] = normal[i];
        normal[a] = [0., 0., -1., 1.];
        normal[b] = normal[a];
        normal[other] = normal[a];
        material[i] = [rough, 0.6, 1., 0.];
        material[j] = material[i];
        material[a] = [0.95, 0., 1., 0.];
        material[b] = material[a];
        material[other] = material[a];
        match case {
            3 => material[b] = [0.8, 0., 1., 0.], // coplanar valid different hit material
            4 => hits[j] = hit(other), // nearby different actual D32, even matching claimed metric z
            5 => normal[b] = [1., 0., 0., 1.], // valid different hit surface normal
            6 => {
                signal[i] = [0.; 4];
                hits[i] = [0.; 4];
            } // never create a new reflection
            7 => hits[i] = hit(i),     // malformed self-hit despite positive current signal
            8 => material[j][3] = tiny, // raw malformed reserved neighbor lane
            _ => {}
        }
        for (input, raw) in inputs.iter().zip([&signal, &hits, &normal, &material]) {
            upload(c, &input.texture, raw);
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
        match case {
            1 | 2 => {
                close(
                    observed,
                    oracle(
                        i,
                        &Current {
                            depth: &dep,
                            normal: &normal,
                            material: &material,
                            hit: &hits,
                            signal: &signal,
                        },
                    ),
                    2e-5,
                );
                assert_eq!(
                    observed.map(f32::to_bits)[1..],
                    signal[i].map(f32::to_bits)[1..]
                );
                if case == 1 {
                    assert!(observed[0] > 0.31);
                    moderate = observed[0];
                } else {
                    assert!(observed[0] > moderate + 0.01);
                }
            }
            6 | 7 => assert_eq!(observed, [0.; 4]),
            _ => assert_eq!(
                observed.map(f32::to_bits),
                signal[i].map(f32::to_bits),
                "raw boundary case {case}"
            ),
        }
        assert_eq!(state(c), before);
    }
}
