//! Same named native G07 fixture, with an odd real source chart and the
//! original full shader as the exact fallback oracle.
use super::*;
use gge_gfx_d3d11::graph_executor::{FogReducedRecipe, ProfileError};

const REDUCED: PlanId = PlanId(2);
const SEED: PassId = PassId(10);
const RESOLVE: PassId = PassId(20);
const HALF: [u32; 2] = [W.div_ceil(2), H.div_ceil(2)];
const SIGMA: f32 = 0.05;
const STEPS: u32 = 16;
const REDUCED_HLSL: &str = include_str!("../../../../shaders/fog/fog_reduced_cs.hlsl");

fn shaders(d: &ID3D11Device) -> [ID3D11ComputeShader; 2] {
    // The test-only source supplies exactly the on-disk source include; no
    // external includes or runtime FXC. The entry and full fallback are exact.
    let full = std::str::from_utf8(HLSL).unwrap();
    let include = "#include \"fog_volume_cs.hlsl\"\n";
    assert_eq!(REDUCED_HLSL.matches(include).count(), 1);
    let fallback = full
        .split_once("void CSFogVolume(uint3 id:SV_DispatchThreadID)\n")
        .unwrap()
        .1;
    assert!(
        REDUCED_HLSL
            .split_once("void fullFallback(uint3 id)\n")
            .unwrap()
            .1
            .starts_with(fallback)
    );
    let source = REDUCED_HLSL.replacen(include, full, 1);
    let mut resolve_reads = FOG_READS.to_vec();
    resolve_reads.extend(["ReducedOptical", "ReducedKey"]);
    [
        shader_for(
            d,
            source.as_bytes(),
            s!("CSFogReducedSeed"),
            &FOG_READS,
            &FOG_WRITES[..2],
        ),
        shader_for(
            d,
            source.as_bytes(),
            s!("CSFogReducedResolve"),
            &resolve_reads,
            &FOG_WRITES,
        ),
    ]
}

fn reduced_plan(crossed_source: bool) -> CheckedExecutionPlan {
    let domains = [
        Domain::SceneLinearRec709,
        Domain::FogBackground,
        Domain::FogBackDepth,
        Domain::FogFrontLayer,
        Domain::FogFrontDepth,
        Domain::FogSurfaceMask,
        Domain::FogReducedHalfOptical,
        Domain::FogReducedHalfKey,
        Domain::SceneLinearRec709,
        Domain::FogReducedOpticalDiagnostic,
        Domain::FogReducedSampleDiagnostic,
    ];
    let mut declarations = domains
        .into_iter()
        .enumerate()
        .map(|(i, domain)| {
            let mut shape = shape(domain);
            if matches!(i, 6 | 7) {
                [shape.width, shape.height] = HALF;
            }
            Resource {
                id: ResourceId(i as u16),
                shape,
                storage: if i < 6 {
                    Storage::Input {
                        backing: i as u64 + 11,
                    }
                } else {
                    Storage::Retained
                },
            }
        })
        .collect::<Vec<_>>();
    if crossed_source {
        declarations.push(Resource {
            id: ResourceId(11),
            shape: declarations[0].shape,
            storage: Storage::Input { backing: 50 },
        });
    }
    let port = |i: usize| Port {
        id: declarations[i].id,
        expected: declarations[i].shape,
    };
    let sources = std::array::from_fn::<_, 6, _>(port);
    let halves = [port(6), port(7)];
    let mut reads = (0..8).map(port).collect::<Vec<_>>();
    if crossed_source {
        reads[0] = port(11);
    }
    let writes = [port(8), port(9), port(10)];
    let selected = Variant::new(1).unwrap();
    let passes = [
        Pass {
            id: SEED,
            name: "owned current G07 half optical seed",
            reads: &sources,
            writes: &halves,
            after: &[],
            variants: Variants::only(selected),
        },
        Pass {
            id: RESOLVE,
            name: "owned current G07 full guarded resolve",
            reads: &reads,
            writes: &writes,
            after: &[],
            variants: Variants::only(selected),
        },
    ];
    let exports = [ResourceId(8)];
    let compiled = compile(&declarations, &passes, &exports, selected).unwrap();
    CheckedExecutionPlan::new(
        REDUCED,
        Mode::Execute,
        PlanSpec {
            resources: &declarations,
            passes: &passes,
            exports: &exports,
            history: &[],
            variant: selected,
        },
        &compiled,
    )
    .unwrap()
}

fn chart_values() -> [Pixel; COUNT] {
    let mixed = chart();
    std::array::from_fn(|i| {
        let x = i % W as usize;
        let y = i / W as usize;
        // Exact eligible no-front tiles on the left and odd known-sky edge.
        // Another opaque tile has one raw depth ULP difference across the seam.
        let sky = x == 4;
        let color = [0.25 + i as f32 / 64., 0.5, 0.75, (2 + i) as f32 / 32.];
        if y == 2 && x == 2 {
            return mixed[2]; // genuine front layer with partial coverage
        }
        if y == 2 && x == 3 {
            return mixed[4]; // explicit invalid class, safe raw-original fallback
        }
        Pixel {
            original: color,
            background: color,
            back: if sky {
                1.
            } else {
                f32::from_bits(encoded(10.).to_bits() + u32::from(x >= 2))
            },
            front: [0.; 4],
            front_depth: 1.,
            mask: [if sky { 2. } else { 1. }, 0., 1., 0.],
            valid: true,
            base_valid: true,
        }
    })
}
fn pixel_key(p: &Pixel) -> Option<(u32, u32)> {
    // This fixture authors its admitted columns, front row and invalid pixel.
    (p.valid && p.mask[1] == 0.).then_some((p.back.to_bits(), p.mask[0] as u32))
}

fn full_distance(p: &Pixel, x: u32, y: u32) -> f64 {
    let xf = ((f64::from(x) + 0.5) * 2. / f64::from(W) - 1.) * f64::from(TAN[0]);
    let yf = (1. - (f64::from(y) + 0.5) * 2. / f64::from(H)) * f64::from(TAN[1]);
    let z = f64::from(NEAR) / (1. - f64::from(p.back) * (1. - f64::from(NEAR) / f64::from(FAR)));
    if p.mask[0] == 2. {
        f64::from(MAX_DISTANCE)
    } else {
        (z * (1. + xf * xf + yf * yf).sqrt()).min(f64::from(MAX_DISTANCE))
    }
}
fn optical(p: &Pixel, x: u32, y: u32) -> [f64; 4] {
    // Independent homogeneous, isotropic closed form, not a copy of the
    // GPU midpoint integrator. Only recalculates the actually sampled ray.
    let trans = (-f64::from(SIGMA) * full_distance(p, x, y)).exp();
    std::array::from_fn(|i| {
        if i == 3 {
            trans
        } else {
            f64::from(TINT[i])
                * (f64::from(AMBIENT[i]) + f64::from(SUN[i]) / (4. * std::f64::consts::PI))
                * (1. - trans)
        }
    })
}
fn rgba(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    size: [u32; 2],
) -> Vec<[f32; 4]> {
    read_words_extent(d, c, texture, DXGI_FORMAT_R32G32B32A32_FLOAT, 4, size)
        .as_chunks::<4>()
        .0
        .iter()
        .map(|a| a.map(f32::from_bits))
        .collect()
}
fn oracle_reduced(
    values: &[Pixel; COUNT],
    half: &[Vec<[f32; 4]>; 2],
    full: &[Vec<[f32; 4]>; 3],
    seen: &[Vec<[f32; 4]>; 3],
) {
    let at = |x, y| &values[(y * W + x) as usize];
    let mut expected = Vec::new();
    for j in 0..HALF[1] {
        for i in 0..HALF[0] {
            let x = 2 * i;
            let y = 2 * j;
            let key = pixel_key(at(x, y));
            let qualified = key.filter(|key| {
                (y..(y + 2).min(H))
                    .all(|yy| (x..(x + 2).min(W)).all(|xx| pixel_key(at(xx, yy)) == Some(*key)))
            });
            let index = expected.len();
            if let Some((depth, class)) = qualified {
                let integrated = optical(at(x, y), x, y);
                for (v, e) in half[0][index].into_iter().zip(integrated) {
                    close(v, e, 3e-4);
                }
                assert_eq!(
                    half[1][index],
                    [
                        (depth & 65_535) as f32,
                        (depth >> 16) as f32,
                        class as f32,
                        STEPS as f32
                    ]
                );
                expected.push(Some(((depth, class), integrated)));
            } else {
                assert_eq!(half[0][index], [0.; 4]);
                assert_eq!(half[1][index], [0.; 4]);
                expected.push(None);
            }
        }
    }
    let (mut reused, mut fallback, mut distinct) = (0, 0, 0);
    for y in 0..H {
        for x in 0..W {
            let p = at(x, y);
            let mut weights = [0.; 4];
            let key = pixel_key(p);
            let mut use_half = key.is_some();
            for (dy, wy) in [2 - y % 2, y % 2].into_iter().enumerate() {
                for (dx, wx) in [2 - x % 2, x % 2].into_iter().enumerate() {
                    let w = wx * wy;
                    if w == 0 {
                        continue;
                    }
                    let xi = (x / 2 + dx as u32).min(HALF[0] - 1);
                    let yi = (y / 2 + dy as u32).min(HALF[1] - 1);
                    match expected[(yi * HALF[0] + xi) as usize] {
                        Some((k, o)) if Some(k) == key => {
                            for (a, v) in weights.iter_mut().zip(o) {
                                *a += v * f64::from(w) / 4.;
                            }
                        }
                        _ => use_half = false,
                    }
                }
            }
            let index = (y * W + x) as usize;
            if !use_half {
                fallback += 1;
                for (a, b) in seen.iter().zip(full) {
                    assert_eq!(a[index].map(f32::to_bits), b[index].map(f32::to_bits));
                }
                continue;
            }
            reused += 1;
            if (seen[0][index][0] - full[0][index][0]).abs() > 0.0001 {
                distinct += 1;
            }
            let [r, g, b, t] = weights;
            for (k, v) in [r, g, b].into_iter().enumerate() {
                close(seen[0][index][k], f64::from(p.original[k]) * t + v, 4e-4);
            }
            assert_eq!(seen[0][index][3].to_bits(), p.original[3].to_bits());
            close(seen[1][index][0], full_distance(p, x, y), 2e-3);
            close(seen[1][index][2], t, 3e-4);
            assert_eq!([seen[1][index][1], seen[1][index][3]], [0., 1.]);
            assert_eq!(seen[2][index], [0., 0., 1., 1.]);
        }
    }
    assert!(reused > 0 && fallback > 0 && distinct > 0);
    let baseline: f32 = full[2].iter().map(|r| r[0]).sum();
    let seed: f32 = half[1].iter().map(|r| r[3]).sum();
    let remaining: f32 = seen[2].iter().map(|r| r[0]).sum();
    assert!(seed > 0. && remaining > 0. && seed + remaining < baseline);
}

pub(super) fn exercise(d: &ID3D11Device, c: &ID3D11DeviceContext, volume: &ID3D11ComputeShader) {
    let [seed, resolve] = shaders(d);
    let desc_half = ResourceDesc::Texture {
        width: HALF[0],
        height: HALF[1],
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let mut arena = unsafe { OwnedResources::new(d, NonZeroU64::new(65_536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena
        .configure(&[desc_half, desc_half, desc(), desc(), desc()])
        .unwrap()
    else {
        panic!("actual private G07 half and full fields");
    };
    let ep = epoch(set.generation());
    let control = unsafe { FogConstants::new(c, ep, EXTENT).unwrap() };
    let seed_recipe = FogReducedRecipe {
        plan: REDUCED,
        pass: SEED,
        shader: &seed,
        constants: &control,
    };
    let resolve_recipe = FogReducedRecipe {
        pass: RESOLVE,
        shader: &resolve,
        ..seed_recipe
    };
    let recipes = [
        PassRecipe::FogReducedSeed(seed_recipe),
        PassRecipe::FogReducedResolve(resolve_recipe),
    ];
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, ep, vec![reduced_plan(true)], &recipes) },
        Err(GraphError::InvalidRecipe(REDUCED, SEED))
    ));
    let other = unsafe { FogConstants::new(c, ep, EXTENT).unwrap() };
    let wrong = [
        recipes[0],
        PassRecipe::FogReducedResolve(FogReducedRecipe {
            constants: &other,
            ..resolve_recipe
        }),
    ];
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, ep, vec![reduced_plan(false)], &wrong) },
        Err(GraphError::InvalidRecipe(REDUCED, SEED))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(
            c,
            ep,
            vec![plan(OFF, Mutation::None), reduced_plan(false)],
            &recipes,
        )
        .unwrap()
    };
    assert!(matches!(
        unsafe { graph.create_profiler(&[OFF, REDUCED], 1) },
        Err(ProfileError::UnsupportedRecipe(REDUCED, SEED))
    ));
    let source = Sources::from_values(d, ep, 1, chart_values());
    let bindings = |id_end: usize, first: usize| {
        let mut rows = (0..6).map(|id| source.input(id)).collect::<Vec<_>>();
        rows.extend((6..id_end).map(|i| NativeBinding {
            id: ResourceId(i as u16),
            declared_backing: None,
            source: Source::Arena {
                ticket: arena.ticket(set, first + i - 6).unwrap(),
            },
        }));
        rows
    };
    let texture = |i: usize| match arena.view(arena.ticket(set, i).unwrap()).unwrap().native {
        NativeView::Texture { texture, .. } => texture,
        _ => panic!("actual G07 private textures"),
    };
    let seen_full = || std::array::from_fn(|i| read_color(d, c, texture(i + 2)));
    let state = snapshot(c);
    let rows = bindings(11, 0);
    assert!(matches!(
        unsafe { graph.execute_frame(REDUCED, ep, 1, Some(&arena), &rows) },
        Err(GraphError::InvalidFogControls(REDUCED, SEED))
    ));
    unsafe {
        control.update(c, ep, 1, &controls(SIGMA, STEPS)).unwrap();
    }
    let mut stale = rows.clone();
    stale[0].source = Source::Input {
        texture: &source.inputs[0].texture,
        srv: &source.inputs[0].srv,
        producer_epoch: ep,
        producer_submission: 0,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(REDUCED, ep, 1, Some(&arena), &stale) },
        Err(GraphError::ForeignEpoch(ResourceId(0)))
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
    assert_eq!(snapshot(c), state);

    let mut full = unsafe {
        GraphExecutor::attach_mixed(
            c,
            ep,
            vec![plan(ON, Mutation::None)],
            &[PassRecipe::FogVolume(FogRecipe {
                plan: ON,
                pass: PASS,
                shader: volume,
                constants: &control,
            })],
        )
        .unwrap()
    };
    let baseline_rows = bindings(9, 2);
    let old = unsafe { full.execute_frame(ON, ep, 1, Some(&arena), &baseline_rows) }.unwrap();
    assert_eq!(
        identity(old.exports().next().unwrap().texture()),
        identity(texture(2))
    );
    assert_eq!((full.issued_dispatches(), full.issued_draws()), (1, 0));
    let baseline = seen_full();
    oracle(&source.values, &baseline, SIGMA, STEPS);
    assert_eq!(snapshot(c), state);

    let distinct = profiled_single::consumer(d, EXTENT);
    let result = unsafe { graph.execute_frame(REDUCED, ep, 1, Some(&arena), &rows) }.unwrap();
    assert_eq!(result.exports().len(), 1);
    let selected = result.exports().next().unwrap();
    assert_eq!(selected.receipt().origin(), ExportOrigin::DeclaredWrite);
    assert_eq!(identity(selected.texture()), identity(texture(2)));
    assert_ne!(identity(selected.texture()), identity(&distinct));
    unsafe {
        c.CopyResource(&distinct, selected.texture());
        c.Flush();
        d.GetDeviceRemovedReason().unwrap();
    }
    let reduced = seen_full();
    exact(&read_color(d, c, &distinct), &reduced[0]);
    let half = std::array::from_fn(|i| rgba(d, c, texture(i), HALF));
    oracle_reduced(&source.values, &half, &baseline, &reduced);
    source.verify(d, c);
    assert_eq!(snapshot(c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));

    let next = Sources::from_values(d, ep, 2, chart_values());
    let original = [next.input(0)];
    let off = unsafe { graph.execute_frame(OFF, ep, 2, None, &original) }.unwrap();
    assert_eq!(
        off.exports().next().unwrap().receipt().origin(),
        ExportOrigin::OriginalInput
    );
    assert_eq!(
        identity(off.exports().next().unwrap().texture()),
        identity(&next.inputs[0].texture)
    );
    assert_eq!(seen_full(), reduced);
    assert_eq!(std::array::from_fn(|i| rgba(d, c, texture(i), HALF)), half);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    assert_eq!(snapshot(c), state);
}
