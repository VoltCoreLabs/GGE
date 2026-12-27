//! One additional real route inside the existing native cloud graph fixture.
use super::*;
use gge_shader_pack::cloud::{reduced, temporal};
const HALF: [u32; 2] = [W.div_ceil(2), H.div_ceil(2)];
const TAU: Shape = Shape {
    width: HALF[0],
    height: HALF[1],
    domain: Domain::CloudReducedTau,
    ..HDR
};
const DIAGNOSTIC: Shape = Shape {
    domain: Domain::CloudReducedDiagnostic,
    ..HDR
};
const COMMON: &str = include_str!("../../../../shaders/cloud/cloud_reduced_common.hlsli");
const COARSE: &str = include_str!("../../../../shaders/cloud/cloud_reduced_march_cs.hlsl");
const COMPOSE: &str = include_str!("../../../../shaders/cloud/cloud_reduced_compose_cs.hlsl");

fn route(which: PlanId, alternate: bool) -> CheckedExecutionPlan {
    let v = |n| Variant::new(n).unwrap();
    let active = Variants::only(v(1));
    let mut decl = vec![
        resource(0, HDR, Storage::Input { backing: 100 }),
        resource(1, RAYS, Storage::Input { backing: 101 }),
        resource(2, TAU, Storage::Retained),
        resource(3, HDR, Storage::Retained),
        resource(4, DIAGNOSTIC, Storage::Retained),
    ];
    if alternate {
        decl.push(resource(5, RAYS, Storage::Input { backing: 102 }));
    }
    let march_read = [port(1, RAYS)];
    let march_write = [port(2, TAU)];
    let compose_read = [
        port(0, HDR),
        port(if alternate { 5 } else { 1 }, RAYS),
        port(2, TAU),
    ];
    let compose_write = [port(3, HDR), port(4, DIAGNOSTIC)];
    let passes = [
        Pass {
            id: PassId(10),
            name: "actual complete 2x2 current sky optical scratch",
            reads: &march_read,
            writes: &march_write,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(20),
            name: "actual full ray spatial or fresh full fallback",
            reads: &compose_read,
            writes: &compose_write,
            after: &[],
            variants: active,
        },
    ];
    let (mode, export): (_, &[_]) = if which == OFF {
        (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &[ResourceId(0)],
        )
    } else {
        (Mode::Execute, &[ResourceId(3)])
    };
    let compiled = compile(&decl, &passes, export, v(which.0)).unwrap();
    CheckedExecutionPlan::new(
        which,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports: export,
            history: &[],
            variant: v(which.0),
        },
        &compiled,
    )
    .unwrap()
}
fn bindings<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    inputs: [&'a Input; 2],
    ts: [Ticket; 3],
) -> Vec<NativeBinding<'a>> {
    plan.resources()
        .iter()
        .map(|p| {
            let (declared_backing, source) = match p.resource.id.0 {
                x @ 0..=1 => (
                    Some(100 + u64::from(x)),
                    Source::Input {
                        texture: &inputs[x as usize].texture,
                        srv: &inputs[x as usize].srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                ),
                x @ 2..=4 => (
                    None,
                    Source::Arena {
                        ticket: ts[(x - 2) as usize],
                    },
                ),
                _ => panic!(),
            };
            NativeBinding {
                id: p.resource.id,
                declared_backing,
                source,
            }
        })
        .collect()
}
pub(super) struct Probe<'a> {
    pub inputs: [&'a Input; 2],
    pub source: &'a Image,
    pub rays: &'a Image,
    pub camera: CloudCamera,
    pub params: Parameters,
    pub old: &'a Observation,
}
pub(super) fn run(d: &ID3D11Device, c: &ID3D11DeviceContext, p: Probe<'_>) {
    let expand = |s: &str| s.replacen("#include \"cloud_reduced_common.hlsli\"", COMMON, 1);
    let march = compute(
        d,
        &expand(COARSE),
        s!("CSCloudReducedMarch"),
        &["RayDepth"],
        &["CoarseTau"],
        Some(192),
    );
    let compose = compute(
        d,
        &expand(COMPOSE),
        s!("CSCloudReducedCompose"),
        &["Background", "RayDepth", "CoarseTau"],
        &["Composite", "ReducedDiagnostic"],
        Some(192),
    );
    let storage = |width, height| ResourceDesc::Texture {
        width,
        height,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let mut arena = unsafe { OwnedResources::new(d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena
        .configure(&[storage(HALF[0], HALF[1]), storage(W, H), storage(W, H)])
        .unwrap()
    else {
        panic!()
    };
    let ts = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let epoch = GraphEpoch {
        device_owner: 91,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let controls = unsafe { CloudReducedConstants::new(c, epoch, [W, H]).unwrap() };
    let independent = unsafe { CloudReducedConstants::new(c, epoch, [W, H]).unwrap() };
    let recipes = |holder| {
        [
            PassRecipe::CloudReducedMarch(CloudReducedRecipe {
                plan: COLD,
                pass: PassId(10),
                shader: &march,
                constants: &controls,
            }),
            PassRecipe::CloudReducedCompose(CloudReducedRecipe {
                plan: COLD,
                pass: PassId(20),
                shader: &compose,
                constants: holder,
            }),
        ]
    };
    let plans = || vec![route(OFF, false), route(COLD, false)];
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, epoch, plans(), &recipes(&independent)) },
        Err(GraphError::InvalidRecipe(COLD, PassId(20)))
    ));
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(c, epoch, vec![route(COLD, true)], &recipes(&controls))
        },
        Err(GraphError::InvalidRecipe(COLD, PassId(20)))
    ));
    let mut graph =
        unsafe { GraphExecutor::attach_mixed(c, epoch, plans(), &recipes(&controls)).unwrap() };
    let mut rival =
        unsafe { GraphExecutor::attach_mixed(c, epoch, plans(), &recipes(&controls)).unwrap() };
    assert!(unsafe { graph.create_profiler(&[COLD], 1) }.is_err());
    let b = bindings(graph.plan(COLD).unwrap(), epoch, 1, p.inputs, ts);
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, epoch, 1, Some(&arena), &b) },
        Err(GraphError::InvalidCloudReducedControls(COLD, PassId(20)))
    ));
    assert_eq!(graph.issued_dispatches(), 0);
    let current = temporal::CoveredFrame::full(temporal::Frame {
        generation: epoch.resource_generation,
        sequence: 1,
        extent: [W, H],
        camera: temporal::Camera {
            origin: p.camera.origin,
            right: p.camera.right,
            up: p.camera.up,
            forward: p.camera.forward,
            tan_half_fov: p.camera.tan_half_fov,
        },
        params: p.params,
        quality: temporal::Quality::Balanced,
        cut: false,
    });
    let work = reduced::select(true, current).unwrap().unwrap();
    assert_eq!(work.half_extent(), HALF);
    assert_eq!(
        &work.constants().unwrap()[..144],
        &p.params.constants([W, H]).unwrap()
    );
    assert!(reduced::select(false, current).unwrap().is_none());
    unsafe {
        controls.update(c, epoch, 1, work).unwrap();
    }
    let mut alias = b.clone();
    alias
        .iter_mut()
        .find(|r| r.id == ResourceId(4))
        .unwrap()
        .source = Source::Arena { ticket: ts[1] };
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, epoch, 1, Some(&arena), &alias) },
        Err(GraphError::Logical(ExecutionError::Aliased(..)))
    ));
    assert_eq!(graph.issued_dispatches(), 0);
    let receipt = unsafe { graph.execute_frame(COLD, epoch, 1, Some(&arena), &b) }.unwrap();
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(texture(&arena, ts[1]))
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    let rb = bindings(rival.plan(COLD).unwrap(), epoch, 1, p.inputs, ts);
    assert!(matches!(
        unsafe { rival.execute_frame(COLD, epoch, 1, Some(&arena), &rb) },
        Err(GraphError::InvalidCloudReducedControls(COLD, PassId(20)))
    ));
    assert_eq!(rival.issued_dispatches(), 0);
    let raw_rays: Vec<_> = p
        .rays
        .iter()
        .map(|r| Ray {
            direction: [r[0], r[1], r[2]],
            opaque_distance: r[3],
        })
        .collect();
    let tile_count = (HALF[0] * HALF[1]) as usize;
    let expected: Vec<_> = (0..tile_count)
        .map(|i| {
            reduced::coarse(
                work,
                [(i % HALF[0] as usize) as u32, (i / HALF[0] as usize) as u32],
                &raw_rays,
            )
            .unwrap()
        })
        .collect();
    let coarse = read_floats_extent(d, c, texture(&arena, ts[0]), 4, HALF)
        .as_chunks::<4>()
        .0
        .to_vec();
    let output = four(d, c, texture(&arena, ts[1]));
    let diag = four(d, c, texture(&arena, ts[2]));
    let mut coarse_steps = 0u32;
    for (i, (a, want)) in coarse.iter().zip(&expected).enumerate() {
        for (k, v) in want.iter().enumerate() {
            near(a[k], *v, if k == 0 { 3e-5 } else { 2e-4 }, "coarse", i, k);
        }
        assert_eq!(a[3], want[3] as f32);
        coarse_steps += a[3] as u32;
        if i % HALF[0] as usize == HALF[0] as usize - 1
            || i / HALF[0] as usize == HALF[1] as usize - 1
        {
            assert_eq!(*a, [0.; 4]);
        }
    }
    let (mut reduced_pixels, mut fallback_pixels, mut original_pixels, mut full_steps) =
        (0u32, 0u32, 0u32, 0u32);
    let mut optical_change = 0;
    for i in 0..PIXELS {
        let pixel = [(i % W as usize) as u32, (i / W as usize) as u32];
        let want = reduced::pixel(work, pixel, raw_rays[i], p.source[i], &expected).unwrap();
        for k in 0..4 {
            near(output[i][k], want.color[k], 3e-5, "full spatial", i, k);
            near(
                diag[i][k],
                want.diagnostic[k],
                3e-5,
                "route diagnostic",
                i,
                k,
            );
        }
        assert_eq!(output[i][3].to_bits(), p.source[i][3].to_bits());
        assert_eq!(diag[i][2], want.diagnostic[2] as f32);
        assert_eq!(diag[i][3], want.diagnostic[3] as f32);
        full_steps += diag[i][3] as u32;
        match diag[i][2] {
            0. => {
                original_pixels += 1;
                assert_eq!(output[i].map(f32::to_bits), p.source[i].map(f32::to_bits));
            }
            1. => {
                reduced_pixels += 1;
                assert_eq!(raw_rays[i].opaque_distance.to_bits(), SKY.to_bits());
                optical_change +=
                    u32::from(output[i].map(f32::to_bits) != p.old.march[i].map(f32::to_bits));
            }
            2. => {
                fallback_pixels += 1;
                assert_eq!(
                    output[i].map(f32::to_bits),
                    p.old.march[i].map(f32::to_bits)
                );
            }
            _ => panic!("invalid native reduced route code"),
        }
        if raw_rays[i].opaque_distance != SKY || pixel[0] == W - 1 || pixel[1] == H - 1 {
            assert_ne!(diag[i][2], 1.);
        }
    }
    assert!(
        coarse_steps > 0
            && reduced_pixels > 0
            && fallback_pixels > 0
            && original_pixels > 0
            && optical_change > 0
    );
    assert_eq!(full_steps, fallback_pixels * p.params.cloud.steps);
    // One compact second actual frame: a malformed source is finite zero,
    // a malformed ray is original and invalidates its whole coarse cell.
    let mut malformed_source = p.source.to_vec();
    let mut malformed_rays = p.rays.to_vec();
    let bad_source = (3 * W + 5) as usize;
    let bad_ray = (4 * W + 6) as usize;
    malformed_source[bad_source][0] = f32::NAN;
    malformed_rays[bad_ray] = [0., 0., 0., SKY];
    let bad_base = input(d, &malformed_source);
    let bad_rays = input(d, &malformed_rays);
    let second = temporal::CoveredFrame {
        frame: temporal::Frame {
            sequence: 2,
            ..current.frame
        },
        ..current
    };
    unsafe {
        controls
            .update(c, epoch, 2, reduced::select(true, second).unwrap().unwrap())
            .unwrap();
    }
    let next = bindings(
        graph.plan(COLD).unwrap(),
        epoch,
        2,
        [&bad_base, &bad_rays],
        ts,
    );
    unsafe { graph.execute_frame(COLD, epoch, 2, Some(&arena), &next) }.unwrap();
    let final_color = four(d, c, texture(&arena, ts[1]));
    let final_diag = four(d, c, texture(&arena, ts[2]));
    assert_eq!(final_color[bad_source], [0.; 4]);
    assert_eq!(final_diag[bad_source], [0., 1., 0., 0.]);
    assert_eq!(
        final_color[bad_ray].map(f32::to_bits),
        p.source[bad_ray].map(f32::to_bits)
    );
    assert_eq!(final_diag[bad_ray], [0., 1., 0., 0.]);
    assert_ne!(final_diag[bad_ray + 1][2], 1.);
    let invalid_tile = read_floats_extent(d, c, texture(&arena, ts[0]), 4, HALF)
        .as_chunks::<4>()
        .0[(2 * HALF[0] + 3) as usize];
    assert_eq!(invalid_tile, [0.; 4]);
    let off = bindings(graph.plan(OFF).unwrap(), epoch, 3, p.inputs, ts);
    let receipt = unsafe { graph.execute_frame(OFF, epoch, 3, None, &off) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&p.inputs[0].texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (4, 0));
    assert_eq!(four(d, c, texture(&arena, ts[1])), final_color);
    assert_eq!(four(d, c, &p.inputs[0].texture), *p.source);
    assert_eq!(four(d, c, &p.inputs[1].texture), *p.rays);
    println!(
        "OWNED_CLOUD_REDUCED WARP coarse_midpoints={coarse_steps} fallback_midpoints={full_steps} reduced={reduced_pixels} fallback={fallback_pixels} original={original_pixels}"
    );
}
