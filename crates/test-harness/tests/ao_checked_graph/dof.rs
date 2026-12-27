//! One actual optical route in the existing native AO fixture. Consume the
//! exact live current D32 producer before its owner advances the submission.
use super::*;
use gge_shader_pack::{
    Layout, ao, color_grade::Stage, dof, offline_manifest, verify_dof_owned_bundle,
};
use std::io::Write;
const LINEAR: Shape = Shape {
    domain: Domain::DisplayLinearRec709,
    ..HDR
};
fn route(which: PlanId) -> CheckedExecutionPlan {
    let v = Variant::new(which.0).unwrap();
    let decl = [
        resource(0, LINEAR, Storage::Input { backing: 100 }),
        resource(1, DEPTH, Storage::Input { backing: 101 }),
        resource(2, LINEAR, Storage::Retained),
    ];
    let read = [port(0, LINEAR), port(1, DEPTH)];
    let write = [port(2, LINEAR)];
    let active = [Pass {
        id: PassId(10),
        name: "actual current owned depth-aware defocus",
        reads: &read,
        writes: &write,
        after: &[],
        variants: Variants::only(Variant::new(1).unwrap()),
    }];
    let export = [if which == OFF {
        ResourceId(0)
    } else {
        ResourceId(2)
    }];
    let compiled = compile(&decl, &active, &export, v).unwrap();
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
            passes: &active,
            exports: &export,
            history: &[],
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}
fn chart() -> Vec<[f32; 4]> {
    (0..PIXELS)
        .map(|i| {
            let x = i % W as usize;
            let y = i / W as usize;
            let detail = ((3 * x + 5 * y) % 11) as f32 * 0.025;
            if y < 3 {
                [0.15, 0.3, 0.8, 0.75]
            } else if (12..=17).contains(&x) && (8..=18).contains(&y) {
                [
                    0.65 + detail,
                    0.12 + detail,
                    0.1,
                    if (x, y) == (14, 12) { -0.0 } else { 0.75 },
                ]
            } else if x >= 23 {
                [0.10 + detail, 0.55 + detail, 0.25, 0.75]
            } else {
                [0.28 + detail, 0.16, 0.66 - detail, 0.75]
            }
        })
        .collect()
}
fn bindings<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    inputs: DofNativeInputs<'a>,
    output: Ticket,
) -> Vec<NativeBinding<'a>> {
    plan.resources()
        .iter()
        .map(|r| {
            let (declared_backing, source) = match r.resource.id.0 {
                0 => (
                    Some(100),
                    Source::Input {
                        texture: inputs.source,
                        srv: inputs.source_srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                ),
                1 => (
                    Some(101),
                    Source::Input {
                        texture: inputs.depth,
                        srv: inputs.depth_srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                ),
                2 => (None, Source::Arena { ticket: output }),
                _ => panic!(),
            };
            NativeBinding {
                id: r.resource.id,
                declared_backing,
                source,
            }
        })
        .collect()
}
pub(super) struct Probe<'a> {
    pub epoch: GraphEpoch,
    pub submission: u64,
    pub current_depth: Ticket,
    pub wrong_depth: Ticket,
    pub output: Ticket,
    pub depth_pixels: &'a [f32],
}
pub(super) fn run(d: &ID3D11Device, c: &ID3D11DeviceContext, arena: &OwnedResources, p: Probe<'_>) {
    let before = state(c);
    let epoch = p.epoch;
    let submission = p.submission;
    let NativeView::Depth {
        texture: depth,
        srv: depth_srv,
        ..
    } = arena.view(p.current_depth).unwrap().native
    else {
        panic!("actual current native D32")
    };
    let NativeView::Depth {
        texture: wrong,
        srv: wrong_srv,
        ..
    } = arena.view(p.wrong_depth).unwrap().native
    else {
        panic!()
    };
    assert_eq!(read_floats(d, c, depth, 1).as_slice(), p.depth_pixels);
    let mut pixels = chart();
    let invalid = (5 * W + 5) as usize;
    pixels[invalid][0] = f32::NAN;
    // Explicit owner display chart produced for this same live D32 submission.
    let source = input(d, [0.; 4]);
    unsafe {
        c.UpdateSubresource(&source.texture, 0, None, pixels.as_ptr().cast(), W * 16, 0);
    }
    let inputs = DofNativeInputs {
        source: &source.texture,
        source_srv: &source.srv,
        depth,
        depth_srv,
    };
    let source_raw = || {
        four(d, c, &source.texture)
            .iter()
            .copied()
            .map(|v| v.map(f32::to_bits))
            .collect::<Vec<_>>()
    };
    let original_raw: Vec<_> = pixels
        .iter()
        .copied()
        .map(|v| v.map(f32::to_bits))
        .collect();
    assert_eq!(source_raw(), original_raw);
    let stamp = ao::Stamp {
        generation: NonZeroU64::new(epoch.resource_generation).unwrap(),
        frame: NonZeroU64::new(submission).unwrap(),
        submission: NonZeroU64::new(submission).unwrap(),
    };
    let projection = ao::Projection {
        near: NEAR,
        far: FAR,
        tan_half_fov: TAN,
    };
    let settings = dof::Settings {
        focus_m: 4.,
        scale_px_m: 96.,
        max_radius_px: 6,
    };
    assert!(
        dof::select(false, projection, settings, stamp, None)
            .unwrap()
            .is_none()
    );
    assert!(
        dof::select(
            true,
            projection,
            dof::Settings {
                scale_px_m: -0.0,
                ..settings
            },
            stamp,
            None
        )
        .unwrap()
        .is_none()
    );
    // Actual OFF-only family has no shader/optional depth/control/output.
    let mut bypass =
        unsafe { GraphExecutor::attach_mixed(c, epoch, vec![route(OFF)], &[]) }.unwrap();
    let original = bindings(
        bypass.plan(OFF).unwrap(),
        epoch,
        submission,
        inputs,
        p.output,
    );
    let off = unsafe { bypass.execute_frame(OFF, epoch, submission, None, &original) }.unwrap();
    assert!(off.logical().bypass());
    assert_eq!(
        id(off.exports().next().unwrap().texture()),
        id(&source.texture)
    );
    assert_eq!((bypass.issued_dispatches(), bypass.issued_draws()), (0, 0));
    assert_eq!(source_raw(), original_raw);
    let prove = |t: &ID3D11Texture2D, format| ao::View {
        resource: NonZeroU64::new(u64::try_from(id(t)).unwrap()).unwrap(),
        format,
        extent: [W, H],
        samples: 1,
        mip: 0,
        slice: 0,
    };
    let evidence = dof::Evidence {
        stamp,
        display: prove(&source.texture, ao::Format::Float4),
        depth: prove(depth, ao::Format::DepthR32Float),
        stage: Stage::OwnedPostToneMapDisplayLinearRec709,
    };
    let work = dof::select(true, projection, settings, stamp, Some(evidence))
        .unwrap()
        .unwrap();
    let src = include_str!("../../../../shaders/post/owned_dof_cs.hlsl");
    let bytes = compile_native(src, s!("CSDepthOfField"), s!("cs_5_0"));
    let dir = tempfile::tempdir().unwrap();
    let layout = Layout::DofOwnedLab;
    std::fs::File::create_new(dir.path().join(layout.specs()[0].file))
        .unwrap()
        .write_all(&bytes)
        .unwrap();
    let manifest = offline_manifest(dir.path(), layout).unwrap();
    std::fs::File::create_new(dir.path().join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let checked = verify_dof_owned_bundle(dir.path()).unwrap();
    assert_eq!(&*checked, bytes);
    let shader = compute_bytes(
        d,
        &checked,
        &["LinearSource", "DeviceDepth"],
        &["Composite"],
        Some(48),
    );
    let controls = unsafe { DofConstants::new(c, epoch, [W, H]) }.unwrap();
    let recipes = [PassRecipe::DepthOfField(DofRecipe {
        plan: COLD,
        pass: PassId(10),
        shader: &shader,
        constants: &controls,
    })];
    let plans = || vec![route(OFF), route(COLD)];
    let mut graph = unsafe { GraphExecutor::attach_mixed(c, epoch, plans(), &recipes) }.unwrap();
    let mut rival = unsafe { GraphExecutor::attach_mixed(c, epoch, plans(), &recipes) }.unwrap();
    assert!(unsafe { graph.create_profiler(&[COLD], 1) }.is_err());
    let native = bindings(
        graph.plan(COLD).unwrap(),
        epoch,
        submission,
        inputs,
        p.output,
    );
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, epoch, submission, Some(arena), &native) },
        Err(GraphError::InvalidDofControls(COLD, PassId(10)))
    ));
    unsafe {
        controls.update(c, epoch, submission, work, inputs).unwrap();
    }
    let bad = bindings(
        graph.plan(COLD).unwrap(),
        epoch,
        submission,
        DofNativeInputs {
            depth: wrong,
            depth_srv: wrong_srv,
            ..inputs
        },
        p.output,
    );
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, epoch, submission, Some(arena), &bad) },
        Err(GraphError::InvalidDofControls(COLD, PassId(10)))
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
    assert_eq!(state(c), before);
    let receipt =
        unsafe { graph.execute_frame(COLD, epoch, submission, Some(arena), &native) }.unwrap();
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(texture(arena, p.output))
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (1, 0));
    let other = bindings(
        rival.plan(COLD).unwrap(),
        epoch,
        submission,
        inputs,
        p.output,
    );
    assert!(matches!(
        unsafe { rival.execute_frame(COLD, epoch, submission, Some(arena), &other) },
        Err(GraphError::InvalidDofControls(COLD, PassId(10)))
    ));
    assert_eq!(rival.issued_dispatches(), 0);
    let output = four(d, c, texture(arena, p.output));
    let (mut near_changed, mut far_changed, mut focused, mut sky) = (0, 0, 0, 0);
    let mut witness = None;
    for i in 0..PIXELS {
        let pixel = [(i % W as usize) as u32, (i / W as usize) as u32];
        let want = dof::pixel(work, pixel, &pixels, p.depth_pixels).unwrap();
        close(output[i], want.color, 4e-5);
        if i == invalid {
            assert_eq!(output[i], [0.; 4]);
            continue;
        }
        assert_eq!(output[i][3].to_bits(), pixels[i][3].to_bits());
        let changed = output[i].map(f32::to_bits) != pixels[i].map(f32::to_bits);
        if want.accepted == 0 || p.depth_pixels[i].to_bits() == 1f32.to_bits() {
            assert!(!changed);
        }
        if p.depth_pixels[i].to_bits() == 1f32.to_bits() {
            sky += 1;
        } else if want.signed_coc.abs() < 1. && pixels[i][3] != 0. {
            focused += 1;
            assert!(!changed);
        }
        if changed {
            assert!(want.accepted > 0);
            if want.signed_coc > 1. {
                near_changed += 1;
                assert!(output[i][0] >= 0.65);
                witness.get_or_insert(i);
            } else if want.signed_coc < -1. {
                far_changed += 1;
                assert!(output[i][0] <= 0.36);
            } else {
                panic!("changed focused receiver");
            }
        }
    }
    assert!(near_changed > 0 && far_changed > 0 && focused > 0 && sky > 0);
    // Diagnostic CPU-only invalid-depth mutation of actually defocused native
    // receiver. Its real D32 resource is never altered or retagged.
    let i = witness.expect("actual positive near defocus");
    let mut malformed = p.depth_pixels.to_vec();
    malformed[i] = f32::NAN;
    let want = dof::pixel(
        work,
        [(i % W as usize) as u32, (i / W as usize) as u32],
        &pixels,
        &malformed,
    )
    .unwrap();
    assert_eq!(want.accepted, 0);
    assert_eq!(
        want.color.map(|x| (x as f32).to_bits()),
        pixels[i].map(f32::to_bits)
    );
    assert_eq!(source_raw(), original_raw);
    assert_eq!(read_floats(d, c, depth, 1).as_slice(), p.depth_pixels);
    assert_eq!(state(c), before);
}
