//! One additional real optical composition route in the existing native SSR
//! fixture; original geometry and compiled/reflected trace/resolve reused.
use super::*;
use gge_shader_pack::{Layout, ao, offline_manifest, ssr, verify_ssr_fresnel_owned_bundle};
use std::io::Write;
const OPTICAL: Shape = Shape {
    domain: Domain::ReflectionOpticalF0,
    ..HDR
};
fn route(which: PlanId, alternate: bool) -> CheckedExecutionPlan {
    let v = Variant::new(which.0).unwrap();
    let mut decl = DECL.to_vec();
    decl.push(resource(16, OPTICAL, Storage::Input { backing: 107 }));
    if alternate {
        decl.push(resource(15, HDR, Storage::Input { backing: 106 }));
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
    let compose_r = [
        port(if alternate { 15 } else { 0 }, HDR),
        port(4, MATERIAL),
        port(7, SIGNAL),
        port(1, DEPTH),
        port(2, NORMAL),
        port(16, OPTICAL),
        port(6, HIT),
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
        pass(20, "same current SSR trace", &trace_r, &trace_w);
        pass(
            if which == COLD { 30 } else { 31 },
            "same current unweighted SSR resolve",
            &resolve_r[..if which == COLD { 5 } else { 11 }],
            &resolve_w,
        );
        pass(
            40,
            "actual current explicit optical Fresnel presentation",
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
fn optical(raised: bool) -> Vec<[f32; 4]> {
    (0..PIXELS)
        .map(|i| match (i % W as usize) % 6 {
            0 | 4 => [if raised { 0.08 } else { 0.04 }, 0.04, 0.04, 1.],
            1 => [0.8, 0.4, 0.15, 1.],
            2 => [0., 0., 0., 1.],
            3 => [0.2, f32::from_bits(0x8000_0001), 0.2, 1.],
            _ => [0.2, 0.2, f32::from_bits(1), 1.],
        })
        .collect()
}
fn make_work(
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
            resource: NonZeroU64::new(u64::try_from(id(t)).unwrap()).unwrap(),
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
        panic!("actual current SSR work")
    };
    work
}
// Diagnostic oracle-only mutation of a genuinely qualified current native
// receiver. No native resource or graph is retagged. The exact raw rejection
// must survive the x64 caller's supported DAZ/FTZ mode as well.
fn reserved_witness(frame: ssr::Frame, image: ssr::fresnel::Image<'_>, i: usize) {
    let pixel = [(i % W as usize) as u32, (i / W as usize) as u32];
    let expected = ssr::fresnel::composite(frame, pixel, image).unwrap();
    assert!(expected.no_v.is_some());
    let check = || {
        let mut material = image.material.to_vec();
        for bits in [1u32, 0x8000_0001, 0x8000_0000] {
            material[i][3] = std::hint::black_box(f32::from_bits(bits));
            let got = ssr::fresnel::composite(
                frame,
                pixel,
                ssr::fresnel::Image {
                    material: &material,
                    ..image
                },
            )
            .unwrap();
            if bits & 0x7fff_ffff != 0 {
                assert!(got.no_v.is_none());
                assert_eq!(
                    got.color.map(|v| (v as f32).to_bits()),
                    image.base[i].map(f32::to_bits)
                );
            } else {
                assert_eq!(got, expected);
            }
        }
    };
    check();
    #[repr(align(16))]
    struct FxState([u8; 512]);
    let mut fx = FxState([0; 512]);
    unsafe {
        std::arch::asm!("fxsave [{}]",in(reg) fx.0.as_mut_ptr(),options(nostack,preserves_flags));
    }
    let saved = u32::from_le_bytes(fx.0[24..28].try_into().unwrap());
    let writable = u32::from_le_bytes(fx.0[28..32].try_into().unwrap());
    if writable & 0x8040 == 0x8040 {
        struct Restore(u32);
        impl Drop for Restore {
            fn drop(&mut self) {
                unsafe {
                    std::arch::asm!("ldmxcsr [{}]",in(reg) &self.0,options(nostack,preserves_flags));
                }
            }
        }
        let restore = Restore(saved);
        let mode = saved | 0x8040;
        unsafe {
            std::arch::asm!("ldmxcsr [{}]",in(reg) &mode,options(nostack,preserves_flags));
        }
        check();
        drop(restore);
    }
}
pub(super) fn run(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    base: &Input,
    original: &[PassRecipe<'_>],
) {
    let shader_src = include_str!("../../../../shaders/ssr/ssr_fresnel_composite_cs.hlsl");
    let bytes = compile_native(
        &shader_src.replacen("#include \"ssr_common.hlsli\"", COMMON, 1),
        s!("CSSsrFresnelComposite"),
        s!("cs_5_0"),
    );
    let dir = tempfile::tempdir().unwrap();
    let layout = Layout::SsrFresnelOwnedLab;
    std::fs::File::create_new(dir.path().join(layout.specs()[0].file))
        .unwrap()
        .write_all(&bytes)
        .unwrap();
    let manifest = offline_manifest(dir.path(), layout).unwrap();
    std::fs::File::create_new(dir.path().join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let checked = verify_ssr_fresnel_owned_bundle(dir.path()).unwrap();
    assert_eq!(&*checked, bytes);
    let compose = compute_bytes(
        d,
        &checked,
        &[
            "LinearBase",
            "OwnedMaterial",
            "ResolvedReflection",
            "CurrentDepth",
            "CurrentNormal",
            "OpticalF0",
            "CurrentHit",
        ],
        &["Composite"],
        Some(48),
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
    let mut arena = unsafe { OwnedResources::new(d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena
        .configure(&[
            depth, depth, color, color, color, color, storage, storage, storage, storage, color,
            storage, storage, storage,
        ])
        .unwrap()
    else {
        panic!()
    };
    let ts = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let epoch = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let controls = unsafe { SsrFresnelConstants::new(c, epoch, [W, H]).unwrap() };
    let independent = unsafe { SsrFresnelConstants::new(c, epoch, [W, H]).unwrap() };
    let route_recipes = |holder| {
        [
            PassRecipe::ReflectionGeometry(GraphicsRecipe {
                plan: COLD,
                ..geometry
            }),
            PassRecipe::ReflectionFresnelTrace(SsrFresnelRecipe {
                plan: COLD,
                pass: PassId(20),
                shader: trace.shader,
                constants: &controls,
            }),
            PassRecipe::ReflectionFresnelResolve(SsrFresnelRecipe {
                plan: COLD,
                pass: PassId(30),
                shader: resolve.shader,
                constants: &controls,
            }),
            PassRecipe::ReflectionFresnelComposite(SsrFresnelRecipe {
                plan: COLD,
                pass: PassId(40),
                shader: &compose,
                constants: holder,
            }),
            PassRecipe::ReflectionGeometry(GraphicsRecipe {
                plan: WARM,
                ..geometry
            }),
            PassRecipe::ReflectionFresnelTrace(SsrFresnelRecipe {
                plan: WARM,
                pass: PassId(20),
                shader: trace.shader,
                constants: &controls,
            }),
            PassRecipe::ReflectionFresnelResolve(SsrFresnelRecipe {
                plan: WARM,
                pass: PassId(31),
                shader: resolve.shader,
                constants: &controls,
            }),
            PassRecipe::ReflectionFresnelComposite(SsrFresnelRecipe {
                plan: WARM,
                pass: PassId(40),
                shader: &compose,
                constants: holder,
            }),
        ]
    };
    let plans = || vec![route(OFF, false), route(COLD, false), route(WARM, false)];
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, epoch, plans(), &route_recipes(&independent)) },
        Err(GraphError::InvalidRecipe(COLD, PassId(40)))
    ));
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                c,
                epoch,
                vec![route(COLD, true)],
                &route_recipes(&controls)[..4],
            )
        },
        Err(GraphError::InvalidRecipe(COLD, PassId(40)))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(c, epoch, plans(), &route_recipes(&controls)).unwrap()
    };
    let mut rival = unsafe {
        GraphExecutor::attach_mixed(c, epoch, plans(), &route_recipes(&controls)).unwrap()
    };
    assert!(unsafe { graph.create_profiler(&[COLD, WARM], 1) }.is_err());
    let before = state(c);
    let source = four(d, c, &base.texture);
    let f0_pixels = optical(false);
    let f0 = input(d, &f0_pixels);
    let f0_warm = optical(true);
    let warm_input = input(d, &f0_warm);
    let mut old_frame = None;
    let mut old_signal: Option<Vec<[f32; 4]>> = None;
    for (submission, which, cur, f0_input, f0_pixels) in [
        (1, COLD, 0, &f0, &f0_pixels),
        (2, WARM, 1, &warm_input, &f0_warm),
    ] {
        let b = bindings_with_optical(
            graph.plan(which).unwrap(),
            epoch,
            submission,
            base,
            ts,
            cur,
            &[],
            Some(f0_input),
        );
        assert!(
            matches!(unsafe{graph.execute_frame(which,epoch,submission,Some(&arena),&b)},Err(GraphError::InvalidSsrFresnelControls(p)) if p==which)
        );
        let work = make_work(epoch, submission, &arena, ts, cur, base, old_frame);
        assert_eq!(work.prior().is_some(), which == WARM);
        if which == WARM {
            assert!(matches!(
                unsafe { independent.update(c, epoch, submission, work) },
                Err(SsrFresnelControlError::InvalidControls)
            ));
        }
        unsafe {
            controls.update(c, epoch, submission, work).unwrap();
        }
        if which == COLD {
            let mut alias = b.clone();
            let source = alias
                .iter()
                .find(|r| r.id == ResourceId(0))
                .expect("actual original input binding")
                .source;
            alias
                .iter_mut()
                .find(|r| r.id == ResourceId(16))
                .unwrap()
                .source = source;
            assert!(matches!(
                unsafe { graph.execute_frame(which, epoch, submission, Some(&arena), &alias) },
                Err(GraphError::Logical(ExecutionError::Aliased(
                    ResourceId(16),
                    ResourceId(0)
                )))
            ));
            assert_eq!(graph.issued_dispatches(), 0);
        } else {
            let other = bindings_with_optical(
                rival.plan(WARM).unwrap(),
                epoch,
                submission,
                base,
                ts,
                cur,
                &[],
                Some(f0_input),
            );
            assert!(matches!(
                unsafe { rival.execute_frame(WARM, epoch, submission, Some(&arena), &other) },
                Err(GraphError::InvalidSsrFresnelControls(WARM))
            ));
        }
        let receipt =
            unsafe { graph.execute_frame(which, epoch, submission, Some(&arena), &b) }.unwrap();
        assert_eq!(
            id(receipt.exports().next().unwrap().texture()),
            id(texture(&arena, ts[13]))
        );
        assert_eq!(state(c), before);
        let depths = read_floats(d, c, texture(&arena, ts[cur]), 1);
        let normals = four(d, c, texture(&arena, ts[2 + cur]));
        let materials = four(d, c, texture(&arena, ts[4 + cur]));
        let hit = four(d, c, texture(&arena, ts[6 + cur]));
        let fresh = four(d, c, texture(&arena, ts[11]));
        let signal = four(d, c, texture(&arena, ts[8 + cur]));
        let output = four(d, c, texture(&arena, ts[13]));
        let diag = four(d, c, texture(&arena, ts[12]));
        if let Some(old) = old_signal.as_ref() {
            assert_eq!(four(d, c, texture(&arena, ts[8])), *old);
            assert!(diag.iter().any(|v| v[0] == 0.625));
        } else {
            assert_eq!(signal, fresh);
            old_signal = Some(signal.clone());
        }
        let image = ssr::fresnel::Image {
            base: &source,
            material: &materials,
            reflection: &signal,
            depth: &depths,
            normals: &normals,
            optical_f0: f0_pixels,
            hit: &hit,
        };
        let (mut dielectric, mut conductor, mut zero, mut malformed, mut misses, mut matte) =
            (0, 0, 0, 0, 0, 0);
        let (mut min_angle, mut max_angle) = (1f64, 0f64);
        let mut qualified = None;
        for i in 0..PIXELS {
            close(signal[i], fresh[i].map(f64::from), 3e-5);
            assert_eq!(signal[i][3].to_bits(), fresh[i][3].to_bits());
            let p = [(i % W as usize) as u32, (i / W as usize) as u32];
            let oracle = ssr::fresnel::composite(work.current(), p, image).unwrap();
            close(output[i], oracle.color, 3e-5);
            assert_eq!(output[i][3].to_bits(), source[i][3].to_bits());
            if let Some(no_v) = oracle.no_v {
                qualified.get_or_insert(i);
                min_angle = min_angle.min(no_v);
                max_angle = max_angle.max(no_v);
                assert!(output[i].map(f32::to_bits) != source[i].map(f32::to_bits));
                if p[0] % 6 == 1 {
                    conductor += 1;
                } else {
                    dielectric += 1;
                }
            } else {
                assert_eq!(output[i].map(f32::to_bits), source[i].map(f32::to_bits));
                if signal[i][3] > 0. {
                    match p[0] % 6 {
                        2 => zero += 1,
                        3 | 5 => malformed += 1,
                        _ => {}
                    }
                } else {
                    misses += 1;
                }
                if materials[i][0] >= 0.9 {
                    matte += 1;
                }
            }
        }
        assert!(
            dielectric > 0
                && conductor > 0
                && zero > 0
                && malformed > 0
                && misses > 0
                && matte > 0
                && max_angle - min_angle > 0.02
        );
        if which == COLD {
            reserved_witness(
                work.current(),
                image,
                qualified.expect("actual positive current receiver"),
            );
        }
        let actual_f0 = four(d, c, &f0_input.texture);
        assert!(
            actual_f0
                .iter()
                .zip(f0_pixels)
                .all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits))
        );
        old_frame = Some(work.current());
    }
    // A compact actual malformed base pixel retains the original finite
    // diagnostic zero rather than becoming an apparently valid reflection.
    let mut malformed = source.clone();
    malformed[0][0] = f32::NAN;
    let bad_base = input(d, &malformed);
    let work = make_work(epoch, 3, &arena, ts, 0, &bad_base, None);
    unsafe {
        controls.update(c, epoch, 3, work).unwrap();
    }
    let bad = bindings_with_optical(
        graph.plan(COLD).unwrap(),
        epoch,
        3,
        &bad_base,
        ts,
        0,
        &[],
        Some(&f0),
    );
    unsafe { graph.execute_frame(COLD, epoch, 3, Some(&arena), &bad) }.unwrap();
    assert_eq!(four(d, c, texture(&arena, ts[13]))[0], [0.; 4]);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (9, 3));
    assert_eq!(rival.issued_dispatches(), 0);
    let off = bindings_with_optical(graph.plan(OFF).unwrap(), epoch, 4, base, ts, 0, &[], None);
    let receipt = unsafe { graph.execute_frame(OFF, epoch, 4, None, &off) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (9, 3));
    assert_eq!(four(d, c, &base.texture), source);
    assert_eq!(state(c), before);
}
