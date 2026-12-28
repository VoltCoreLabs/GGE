//! Sequential actual native environment presentation using the same existing
//! floor/wall geometry, old SSR programs and independently authored radiance.
use super::*;
use gge_shader_pack::{
    Layout, ao, offline_manifest, ssr, verify_ssr_environment_owned_bundle,
    verify_ssr_fresnel_owned_bundle,
};
use std::io::Write;
const OPTICAL: Shape = Shape {
    domain: Domain::ReflectionOpticalF0,
    ..HDR
};
const REFERENCE: Shape = Shape {
    domain: Domain::ReflectionEnvironmentReference,
    ..HDR
};
fn route(which: PlanId) -> CheckedExecutionPlan {
    let v = Variant::new(which.0).unwrap();
    let mut decl = DECL.to_vec();
    decl.push(resource(16, OPTICAL, Storage::Input { backing: 107 }));
    decl.push(resource(17, REFERENCE, Storage::Retained));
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
    let reference_r = [
        port(0, HDR),
        port(4, MATERIAL),
        port(7, SIGNAL),
        port(1, DEPTH),
        port(2, NORMAL),
        port(16, OPTICAL),
        port(6, HIT),
    ];
    let reference_w = [port(17, REFERENCE)];
    let mut compose_r = reference_r.to_vec();
    compose_r.push(port(17, REFERENCE));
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
        pass(20, "same current SSR trace", &trace_r, &trace_w);
        pass(
            if which == COLD { 30 } else { 31 },
            "same current unweighted SSR resolve",
            &resolve_r[..if which == COLD { 5 } else { 11 }],
            &resolve_w,
        );
        pass(
            40,
            "actual current old Fresnel reference",
            &reference_r,
            &reference_w,
        );
        pass(
            41,
            "current authored environment presentation",
            &compose_r,
            &compose_w,
        );
    }
    let export = [if which == OFF {
        ResourceId(0)
    } else {
        ResourceId(9)
    }];
    let compiled = compile(&decl, &passes, &export, v).unwrap();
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
            exports: &export,
            history: &HISTORY,
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}
fn work(
    epoch: GraphEpoch,
    submission: u64,
    arena: &OwnedResources,
    ts: [Ticket; 14],
    cur: usize,
    base: &Input,
    prior: Option<ssr::Frame>,
) -> ssr::Work {
    let stamp = ao::Stamp {
        generation: NonZeroU64::new(epoch.resource_generation).unwrap(),
        frame: NonZeroU64::new(submission).unwrap(),
        submission: NonZeroU64::new(submission).unwrap(),
    };
    let frame = ssr::Frame {
        geometry: ao::Frame {
            stamp,
            extent: [W, H],
            space: ao::Space::OwnedForwardPerspectiveFixedAxes,
            origin: [0.; 3],
            clock_ns: submission * 16_666_667,
            camera_cut: false,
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
        },
        settings: ssr::Settings {
            distance_m: 8.,
            thickness_m: 0.25,
            strength: 1.,
            quality: ssr::Quality::Balanced,
        },
    };
    let prove = |role, format, t: &ID3D11Texture2D| ssr::Proven {
        stamp,
        role,
        view: ao::View {
            resource: NonZeroU64::new(id(t) as u64).unwrap(),
            format,
            extent: [W, H],
            samples: 1,
            mip: 0,
            slice: 0,
        },
    };
    let inputs = ssr::Inputs {
        depth: prove(
            ssr::Role::Depth,
            ao::Format::DepthR32Float,
            texture(arena, ts[cur]),
        ),
        normal: prove(
            ssr::Role::WorldNormal,
            ao::Format::Float4,
            texture(arena, ts[2 + cur]),
        ),
        material: prove(
            ssr::Role::Material,
            ao::Format::Float4,
            texture(arena, ts[4 + cur]),
        ),
        base: prove(ssr::Role::LinearBase, ao::Format::Float4, &base.texture),
        motion: Some(prove(
            ssr::Role::Motion,
            ao::Format::Float4,
            texture(arena, ts[10]),
        )),
    };
    let ssr::Action::Trace(work) = ssr::select(true, frame, Some(inputs), prior).unwrap() else {
        panic!("actual current native SSR work")
    };
    work
}
fn checked_program(
    d: &ID3D11Device,
    layout: Layout,
    source: &str,
    entry: PCSTR,
    reads: &[&str],
    size: u32,
) -> ID3D11ComputeShader {
    let bytes = compile_native(
        &source.replacen("#include \"ssr_common.hlsli\"", COMMON, 1),
        entry,
        s!("cs_5_0"),
    );
    let dir = tempfile::tempdir().unwrap();
    std::fs::File::create_new(dir.path().join(layout.specs()[0].file))
        .unwrap()
        .write_all(&bytes)
        .unwrap();
    let manifest = offline_manifest(dir.path(), layout).unwrap();
    std::fs::File::create_new(dir.path().join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let checked = match layout {
        Layout::SsrFresnelOwnedLab => verify_ssr_fresnel_owned_bundle(dir.path()).unwrap(),
        Layout::SsrEnvironmentOwnedLab => verify_ssr_environment_owned_bundle(dir.path()).unwrap(),
        _ => panic!("only distinct exact native optical/current environment packs"),
    };
    assert_eq!(&*checked, bytes);
    compute_bytes(d, &checked, reads, &["Composite"], Some(size))
}
#[inline(never)]
pub(super) fn run(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    base: &Input,
    original: &[PassRecipe<'_>],
) {
    let old_source = include_str!("../../../../shaders/ssr/ssr_fresnel_composite_cs.hlsl");
    let new_source = include_str!("../../../../shaders/ssr/ssr_environment_composite_cs.hlsl");
    let reads = [
        "LinearBase",
        "OwnedMaterial",
        "ResolvedReflection",
        "CurrentDepth",
        "CurrentNormal",
        "OpticalF0",
        "CurrentHit",
    ];
    let reference = checked_program(
        d,
        Layout::SsrFresnelOwnedLab,
        old_source,
        s!("CSSsrFresnelComposite"),
        &reads,
        48,
    );
    let mut env_reads = reads.to_vec();
    env_reads.push("FresnelReference");
    let environment = checked_program(
        d,
        Layout::SsrEnvironmentOwnedLab,
        new_source,
        s!("CSSsrEnvironmentComposite"),
        &env_reads,
        160,
    );
    let PassRecipe::ReflectionGeometry(geometry) = original[0] else {
        panic!()
    };
    let PassRecipe::ReflectionTrace(trace) = original[1] else {
        panic!()
    };
    let PassRecipe::ReflectionResolve(resolve) = original[2] else {
        panic!()
    };
    // Exact binary roughness=.5 gives q=.25 in the authored central
    // floor chart. Same actual depth/normal/motion/geometry shader body.
    let old_material = "o.material=floorSurface?float4(.2f,.6f,1,0):float4(.95f,0,1,0);";
    assert_eq!(GEOMETRY.matches(old_material).count(), 1);
    let authored_material = "bool reflectiveWall=(uint(position.x)%8u)<2u; o.material=(floorSurface||reflectiveWall)?float4(.5f,.6f,1,0):float4(.95f,0,1,0);";
    // Actual reflective wall strips point back toward the camera and can
    // have no supported SSR hit; the remaining wall stays explicitly matte.
    let geo = geo_shader_source(d, &GEOMETRY.replace(old_material, authored_material));
    update(
        c,
        geometry.pixel_constants[0].as_ref().unwrap(),
        &[W, H, 0, 0],
    );
    let depth = ResourceDesc::Depth {
        width: W,
        height: H,
        format: DepthFormat::D32Float,
    };
    let color_desc = ResourceDesc::Texture {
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
    let mut arena = unsafe { OwnedResources::new(d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena
        .configure(&[
            depth, depth, color_desc, color_desc, color_desc, color_desc, storage, storage,
            storage, storage, color_desc, storage, storage, storage, storage,
        ])
        .unwrap()
    else {
        panic!()
    };
    let ts = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let reference_ticket = arena.ticket(set, 14).unwrap();
    let extra = [(ResourceId(17), reference_ticket)];
    let epoch = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let controls = unsafe { SsrEnvironmentConstants::new(c, epoch, [W, H]).unwrap() };
    let recipes = |which| {
        [
            PassRecipe::ReflectionGeometry(GraphicsRecipe {
                plan: which,
                pixel: &geo,
                ..geometry
            }),
            PassRecipe::ReflectionEnvironmentTrace(SsrEnvironmentRecipe {
                plan: which,
                pass: PassId(20),
                shader: trace.shader,
                constants: &controls,
            }),
            PassRecipe::ReflectionEnvironmentResolve(SsrEnvironmentRecipe {
                plan: which,
                pass: if which == COLD {
                    PassId(30)
                } else {
                    PassId(31)
                },
                shader: resolve.shader,
                constants: &controls,
            }),
            PassRecipe::ReflectionEnvironmentReference(SsrEnvironmentRecipe {
                plan: which,
                pass: PassId(40),
                shader: &reference,
                constants: &controls,
            }),
            PassRecipe::ReflectionEnvironmentComposite(SsrEnvironmentRecipe {
                plan: which,
                pass: PassId(41),
                shader: &environment,
                constants: &controls,
            }),
        ]
    };
    let registered = [recipes(COLD), recipes(WARM)].concat();
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(
            c,
            epoch,
            vec![route(OFF), route(COLD), route(WARM)],
            &registered,
        )
        .unwrap()
    };
    assert!(unsafe { graph.create_profiler(&[COLD, WARM], 1) }.is_err());
    let native_before = state(c);
    // Explicit known optics. Multiple positive actual directions, zero and
    // malformed F0, without inferring material/environment from base color.
    let f0_pixels: Vec<[f32; 4]> = (0..PIXELS)
        .map(|i| match i % (W as usize) {
            3 => [0.; 4],
            4 => [0.3, f32::from_bits(0x8000_0001), 0.3, 1.],
            _ => [0.3, 0.2, 0.1, 1.],
        })
        .collect();
    let f0 = input(d, &f0_pixels);
    let settings = ssr::environment::Settings {
        axes: [
            [4., 1., 0.5],
            [0.2, 3., 0.7],
            [1., 0.4, 6.],
            [6., 0.1, 0.2],
            [0.5, 5., 1.],
            [2., 0.3, 4.],
        ],
        strength: 0.75,
    };
    let source = four(d, c, &base.texture);
    let mut prior = None;
    let mut previous_signal = None;
    for (submission, which, cur) in [(1, COLD, 0), (2, WARM, 1)] {
        let selected = work(epoch, submission, &arena, ts, cur, base, prior);
        assert!(
            matches!(ssr::environment::select(ssr::Action::Trace(selected),ssr::environment::Settings{strength:0.,..settings}).unwrap(),
            ssr::environment::Action::Fresnel(old) if old==selected)
        );
        assert!(matches!(
            ssr::environment::select(ssr::Action::Original, settings).unwrap(),
            ssr::environment::Action::Original
        ));
        let ssr::environment::Action::Environment(work) =
            ssr::environment::select(ssr::Action::Trace(selected), settings).unwrap()
        else {
            panic!()
        };
        let rows = bindings_with_optical(
            graph.plan(which).unwrap(),
            epoch,
            submission,
            base,
            ts,
            cur,
            &extra,
            Some(&f0),
        );
        assert!(
            matches!(unsafe{graph.execute_frame(which,epoch,submission,Some(&arena),&rows)},Err(GraphError::InvalidSsrEnvironmentControls(p,PassId(41)))if p==which)
        );
        let pins = [
            SsrEnvironmentNativeInput {
                texture: &base.texture,
                srv: &base.srv,
            },
            SsrEnvironmentNativeInput {
                texture: &f0.texture,
                srv: &f0.srv,
            },
        ];
        unsafe {
            controls.update(c, epoch, submission, work, pins).unwrap();
        }
        if which == COLD {
            let mut aliased = rows.clone();
            let original = aliased
                .iter()
                .find(|r| r.id == ResourceId(0))
                .unwrap()
                .source;
            aliased
                .iter_mut()
                .find(|r| r.id == ResourceId(16))
                .unwrap()
                .source = original;
            assert!(matches!(
                unsafe { graph.execute_frame(which, epoch, submission, Some(&arena), &aliased) },
                Err(GraphError::InvalidSsrEnvironmentControls(COLD, PassId(41)))
            ));
            assert_eq!(graph.issued_dispatches(), 0);
        }
        let receipt =
            unsafe { graph.execute_frame(which, epoch, submission, Some(&arena), &rows) }.unwrap();
        assert_eq!(
            id(receipt.exports().next().unwrap().texture()),
            id(texture(&arena, ts[13]))
        );
        assert_eq!(state(c), native_before);
        let depths = read_floats(d, c, texture(&arena, ts[cur]), 1);
        let normals = four(d, c, texture(&arena, ts[2 + cur]));
        let materials = four(d, c, texture(&arena, ts[4 + cur]));
        let hit = four(d, c, texture(&arena, ts[6 + cur]));
        let fresh = four(d, c, texture(&arena, ts[11]));
        let signal = four(d, c, texture(&arena, ts[8 + cur]));
        let old = four(d, c, texture(&arena, reference_ticket));
        let output = four(d, c, texture(&arena, ts[13]));
        if let Some(previous) = &previous_signal {
            assert_eq!(&four(d, c, texture(&arena, ts[8])), previous);
            assert!(
                four(d, c, texture(&arena, ts[12]))
                    .iter()
                    .any(|v| v[0] == 0.625)
            );
        } else {
            assert_eq!(signal, fresh);
            previous_signal = Some(signal.clone());
        }
        let image = ssr::fresnel::Image {
            base: &source,
            material: &materials,
            reflection: &signal,
            depth: &depths,
            normals: &normals,
            optical_f0: &f0_pixels,
            hit: &hit,
        };
        let (mut centered, mut edge, mut miss, mut invalid, mut changed) = (0, 0, 0, 0, 0);
        let mut min_env = 64f64;
        let mut max_env = 0f64;
        let mut actual_miss = None;
        for i in 0..PIXELS {
            assert_eq!(signal[i][3].to_bits(), fresh[i][3].to_bits());
            let p = [i as u32 % W, i as u32 / W];
            let oracle_old = ssr::fresnel::composite(work.ssr().current(), p, image).unwrap();
            close(old[i], oracle_old.color, 3e-5);
            let oracle = ssr::environment::composite(work, p, image, &old).unwrap();
            close(output[i], oracle.color, 5e-5);
            assert_eq!(output[i][3].to_bits(), source[i][3].to_bits());
            if oracle.weight.iter().all(|v| *v == 0.) {
                assert_eq!(output[i].map(f32::to_bits), old[i].map(f32::to_bits));
                if oracle_old.no_v.is_some() && signal[i][3].to_bits() == 0.25f32.to_bits() {
                    centered += 1;
                }
                if p[0] == 3 || p[0] == 4 || materials[i][0] >= 0.9 {
                    invalid += 1;
                }
            } else {
                min_env = min_env.min(oracle.radiance[0]);
                max_env = max_env.max(oracle.radiance[0]);
                if oracle.miss {
                    miss += 1;
                    actual_miss.get_or_insert(i);
                    assert_eq!(old[i].map(f32::to_bits), source[i].map(f32::to_bits));
                } else {
                    edge += 1;
                    assert!(signal[i][3] > 0. && signal[i][3] < 0.25);
                }
                if output[i].map(f32::to_bits) != old[i].map(f32::to_bits) {
                    changed += 1;
                }
            }
        }
        assert!(
            centered > 0
                && edge > 0
                && miss > 0
                && invalid > 0
                && changed > 0
                && max_env - min_env > 0.01,
            "actual directional environment witnesses centered={centered} edge={edge} miss={miss} invalid={invalid} changed={changed}"
        );
        // Oracle-only inconsistent nonzero hit/signal must not masquerade
        // as a canonical raw +0 missing estimate. Actual native graph
        // already requires real current trace/resolve writers.
        let i = actual_miss.unwrap();
        let mut malformed = hit.clone();
        malformed[i][3] = f32::from_bits(0x8000_0000);
        let bad = ssr::environment::composite(
            work,
            [i as u32 % W, i as u32 / W],
            ssr::fresnel::Image {
                hit: &malformed,
                ..image
            },
            &old,
        )
        .unwrap();
        assert_eq!(bad.weight, [0.; 3]);
        assert_eq!(
            bad.color.map(|x| (x as f32).to_bits()),
            old[i].map(f32::to_bits)
        );
        prior = Some(work.ssr().current());
        println!(
            "owned SSR environment actual native centered={centered} edge={edge} miss={miss} invalid={invalid} changed={changed}"
        );
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (8, 2));
    let off = bindings_with_optical(graph.plan(OFF).unwrap(), epoch, 3, base, ts, 0, &[], None);
    let receipt = unsafe { graph.execute_frame(OFF, epoch, 3, None, &off) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (8, 2));
    assert_eq!(four(d, c, &base.texture), source);
    assert_eq!(state(c), native_before);
}
