//! Additional real owned skin diffusion within the existing named G10 fixture.
use super::*;
use gge_shader_pack::{ao, material};
const BASELINE: PassId = PassId(10);
const DIFFUSE: PassId = PassId(20);
const RADIUS: f32 = 0.35;
const Z: f32 = 0.6;
const REGION: Shape = Shape {
    domain: Domain::MaterialSkinRegion,
    ..HDR
};
const OLD_SHAPES: [Shape; 4] = [
    Shape {
        domain: Domain::SkinDiffusionBaselineColor,
        ..HDR
    },
    Shape {
        domain: Domain::SkinDiffusionBaselineDirect,
        ..HDR
    },
    Shape {
        domain: Domain::SkinDiffusionBaselineAmbient,
        ..HDR
    },
    Shape {
        domain: Domain::SkinDiffusionBaselineDiagnostic,
        ..HDR
    },
];
fn route(which: PlanId) -> CheckedExecutionPlan {
    let mut decl = DECL[..8].to_vec();
    decl.push(resource(8, REGION, Storage::Input { backing: 108 }));
    for (i, s) in OLD_SHAPES.into_iter().enumerate() {
        decl.push(resource(9 + i as u16, s, Storage::Transient));
    }
    for (i, s) in [HDR, DIRECT_TARGET, AMBIENT_TARGET, DIAG]
        .into_iter()
        .enumerate()
    {
        decl.push(resource(13 + i as u16, s, Storage::Retained));
    }
    let ports = decl
        .iter()
        .map(|r| Port {
            id: r.id,
            expected: r.shape,
        })
        .collect::<Vec<_>>();
    let reads = [9, 10, 11, 12, 0, 1, 2, 3, 4, 7, 8].map(|i| ports[i]);
    let v = Variant::new(which.0).unwrap();
    let on = Variant::new(1).unwrap();
    let passes = [
        Pass {
            id: BASELINE,
            name: "actual unchanged current native material baseline",
            reads: &ports[..8],
            writes: &ports[9..13],
            after: &[],
            variants: Variants::only(on),
        },
        Pass {
            id: DIFFUSE,
            name: "owned current same-region skin diffusion",
            reads: &reads,
            writes: &ports[13..],
            after: &[],
            variants: Variants::only(on),
        },
    ];
    let (exports, mode) = if which == OFF {
        (
            [ResourceId(0)],
            Mode::Bypass {
                original: ResourceId(0),
            },
        )
    } else {
        ([ResourceId(13)], Mode::Execute)
    };
    let compiled = compile(&decl, &passes, &exports, v).unwrap();
    CheckedExecutionPlan::new(
        which,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports: &exports,
            history: &[],
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}
fn routes() -> Vec<CheckedExecutionPlan> {
    vec![route(OFF), route(ON)]
}
fn pins<'a>(inputs: [&'a Input; 8], region: &'a Input) -> [SkinDiffusionNativeInput<'a>; 9] {
    std::array::from_fn(|i| {
        let v = if i < 8 { inputs[i] } else { region };
        SkinDiffusionNativeInput {
            texture: &v.texture,
            srv: &v.srv,
        }
    })
}
fn proof(
    frame: material::Frame,
    inputs: [&Input; 8],
    region: &Input,
) -> material::SkinDiffusionInputs {
    material::SkinDiffusionInputs {
        base: material_proofs(frame, inputs),
        region: Some(material::Proven {
            stamp: frame.geometry.stamp,
            role: material::Role::SkinRegion,
            view: ao::View {
                resource: NonZeroU64::new(id(&region.texture) as u64).unwrap(),
                format: ao::Format::Float4,
                extent: [W, H],
                samples: 1,
                mip: 0,
                slice: 0,
            },
        }),
    }
}
fn rows<'a>(
    inputs: [&'a Input; 8],
    region: &'a Input,
    epoch: GraphEpoch,
    submission: u64,
    ts: [Ticket; 8],
) -> Vec<NativeBinding<'a>> {
    route(ON)
        .resources()
        .iter()
        .map(|r| {
            let q = r.resource.id.0;
            if q <= 8 {
                let v = if q < 8 { inputs[q as usize] } else { region };
                NativeBinding {
                    id: ResourceId(q),
                    declared_backing: Some(100 + u64::from(q)),
                    source: Source::Input {
                        texture: &v.texture,
                        srv: &v.srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                }
            } else {
                NativeBinding {
                    id: ResourceId(q),
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: ts[usize::from(q - 9)],
                    },
                }
            }
        })
        .collect()
}
fn raw(a: &Image, b: &Image) {
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
    }
}
fn authored() -> (Chart, Image) {
    let mut chart = chart();
    let mut regions = vec![[0.; 4]; PIXELS];
    for (i, r) in regions.iter_mut().enumerate() {
        let x = i % W as usize;
        let y = i / W as usize;
        if (1..=4).contains(&x) {
            chart.base[i] = [0.8, 0.6, 0.5, chart.base[i][3]];
            chart.class[i] = [3., 0.6, 0., 1.];
            chart.skin[i] = [0.8, 0., 0.3, 0.65];
            let red = match (x, y) {
                (1, 1) => 0.88,
                (1, _) => 0.12,
                (2, _) => 0.25,
                (3, _) => 0.96,
                _ => 0.74,
            };
            chart.albedo[i] = [red, 0.4, 0.35, 0.];
            chart.old_direct[i] = [0.15, 0.15, 0.1, 0.];
            chart.old_ambient[i] = [0.1, 0.1, 0.1, 0.];
            *r = [if x <= 2 { 7. } else { 8. }, 0., 0., 1.];
            if (x, y) == (1, 2) {
                chart.skin[i][3] = 0.2;
            } // same ID, distinct profile
            if (x, y) == (4, 2) {
                chart.normal[i] = [0.6, 0., -0.8, 1.];
            } // wrong plane normal
            if (x, y) == (3, 2) {
                r[1] = 0.1;
            } // malformed explicit reserved field
        }
        if x == 5 {
            *r = [8., 0., 0., 1.];
        } // positive region alone cannot turn dielectric into skin.
    }
    (chart, regions)
}
#[derive(Clone, Copy)]
struct Sample {
    point: [f64; 3],
    normal: [f64; 3],
    profile: [u32; 4],
    roughness: u32,
    region: u32,
    share: [f64; 3],
}
fn reference_sample(
    i: usize,
    chart: &Chart,
    region: &Image,
    old: &[Image; 4],
    native_depth: f32,
) -> Option<Sample> {
    let r = region[i];
    if old[3][i][0] != 3.
        || old[3][i][3] != 1.
        || !(1. ..=65535.).contains(&r[0])
        || r[0] != r[0].floor()
        || r[1].to_bits() & 0x7fff_ffff != 0
        || r[2].to_bits() & 0x7fff_ffff != 0
        || r[3].to_bits() != 1f32.to_bits()
    {
        return None;
    }
    let z =
        f64::from(NEAR) / (1. - f64::from(native_depth) * (1. - f64::from(NEAR) / f64::from(FAR)));
    let x = i % W as usize;
    let y = i / W as usize;
    let point = [
        (2. * (x as f64 + 0.5) / f64::from(W) - 1.) * f64::from(TAN[0]) * z,
        (1. - 2. * (y as f64 + 0.5) / f64::from(H)) * f64::from(TAN[1]) * z,
        z,
    ];
    let n = chart.normal[i];
    let normal = [n[0], n[1], n[2]].map(f64::from);
    let view = unit(point.map(|x| -x));
    let light = [0., 0., -1.];
    let nl = dot(normal, light).clamp(-1., 1.);
    let nv = dot(normal, view).min(1.);
    assert!(
        (f64::from(old[3][i][1]) - nl).abs() < 0.0001
            && (f64::from(old[3][i][2]) - nv).abs() < 0.0001
    );
    let half: [f64; 3] = std::array::from_fn(|k| view[k] + light[k]);
    let vh = if nl > 0. && dot(half, half).sqrt() > 1e-9 {
        dot(view, unit(half)).clamp(0., 1.)
    } else {
        1.
    };
    let kd = 1. - (0.04 + 0.96 * (1. - vh).powi(5));
    let skin = chart.skin[i];
    let share = std::array::from_fn(|k| {
        (kd * f64::from(chart.albedo[i][k]) / std::f64::consts::PI
            * 0.5
            * f64::from(skin[3])
            * f64::from(skin[k])
            * nl.abs()
            * f64::from(DIRECT_LIGHT[k]))
        .clamp(0., f64::from(old[1][i][k]))
    });
    Some(Sample {
        point,
        normal,
        profile: skin.map(f32::to_bits),
        roughness: chart.class[i][1].to_bits(),
        region: r[0] as u32,
        share,
    })
}
fn verify_diffusion(
    chart: &Chart,
    region: &Image,
    old: &[Image; 4],
    actual: &[Image; 4],
    native_depth: f32,
) -> [usize; 5] {
    raw(&old[2], &actual[2]);
    raw(&old[3], &actual[3]);
    let samples: [Option<Sample>; PIXELS] =
        std::array::from_fn(|i| reference_sample(i, chart, region, old, native_depth));
    let mut stats = [0; 5]; // spread gain/loss, incompatible region, profile, no support
    for (i, center) in samples.iter().copied().enumerate() {
        assert_eq!(old[0][i][3].to_bits(), actual[0][i][3].to_bits());
        assert_eq!(old[1][i][3].to_bits(), actual[1][i][3].to_bits());
        let Some(center) = center else {
            assert_eq!(old[0][i].map(f32::to_bits), actual[0][i].map(f32::to_bits));
            assert_eq!(old[1][i].map(f32::to_bits), actual[1][i].map(f32::to_bits));
            continue;
        };
        let cx = (i % W as usize) as i32;
        let cy = (i / W as usize) as i32;
        let mut weight = 4.;
        let mut sum = center.share.map(|v| v * weight);
        for oy in -1i32..=1 {
            for ox in -1i32..=1 {
                if ox == 0 && oy == 0 {
                    continue;
                }
                let (x, y) = (cx + ox, cy + oy);
                if !(0..W as i32).contains(&x) || !(0..H as i32).contains(&y) {
                    continue;
                }
                let Some(tap) = samples[(y as usize) * W as usize + x as usize] else {
                    continue;
                };
                let displacement = std::array::from_fn(|k| tap.point[k] - center.point[k]);
                let distance2 = dot(displacement, displacement);
                let plane = 0.015f64.min(0.1 * f64::from(RADIUS));
                if distance2 == 0.
                    || distance2 > f64::from(RADIUS).powi(2)
                    || dot(center.normal, tap.normal) < 0.98
                    || dot(center.normal, displacement).abs() > plane
                    || dot(tap.normal, displacement).abs() > plane
                {
                    continue;
                }
                if tap.region != center.region {
                    stats[2] += usize::from((tap.share[0] - center.share[0]).abs() > 0.0001);
                    continue;
                }
                if tap.profile != center.profile || tap.roughness != center.roughness {
                    stats[3] += 1;
                    continue;
                }
                let w = if ox == 0 || oy == 0 { 2. } else { 1. };
                weight += w;
                for (value, tap) in sum.iter_mut().zip(tap.share) {
                    *value += w * tap;
                }
            }
        }
        if weight == 4. {
            assert_eq!(old[0][i].map(f32::to_bits), actual[0][i].map(f32::to_bits));
            assert_eq!(old[1][i].map(f32::to_bits), actual[1][i].map(f32::to_bits));
            stats[4] += 1;
            continue;
        }
        for (k, value) in sum.into_iter().enumerate() {
            let before = f64::from(old[1][i][k]);
            let target = (before + value / weight - center.share[k]).clamp(0., 64.);
            let expected =
                (f64::from(old[0][i][k]) + f64::from(STRENGTH) * (target - before)).clamp(0., 64.);
            assert!((f64::from(actual[1][i][k]) - target).abs() < 0.0004);
            assert!((f64::from(actual[0][i][k]) - expected).abs() < 0.0004);
        }
        // Every authorized test skin profile has exactly zero green share.
        assert_eq!(old[1][i][1].to_bits(), actual[1][i][1].to_bits());
        assert_eq!(old[0][i][1].to_bits(), actual[0][i][1].to_bits());
        stats[0] += usize::from(actual[1][i][0] > old[1][i][0] + 0.0005);
        stats[1] += usize::from(actual[1][i][0] < old[1][i][0] - 0.0005);
    }
    stats
}
pub(super) fn run() {
    let (d, c) = device();
    let (chart, region_values) = authored();
    let depth_value = (1. - NEAR / Z) / (1. - NEAR / FAR);
    let originals = [
        input(&d, &chart.base),
        depth_input(&d, &c, depth_value),
        input(&d, &chart.normal),
        input(&d, &chart.class),
        input(&d, &chart.albedo),
        input(&d, &chart.old_direct),
        input(&d, &chart.old_ambient),
        input(&d, &chart.skin),
    ];
    let inputs = originals.each_ref();
    let region = input(&d, &region_values);
    raw(&four(&d, &c, &region.texture), &region_values);
    assert!(
        read_floats(&d, &c, &inputs[1].texture, 1)
            .into_iter()
            .all(|v| v.to_bits() == depth_value.to_bits())
    );
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let storage = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let Configured::Allocated(set) = arena.configure(&[storage; 8]).unwrap() else {
        panic!("actual skin diffusion arena");
    };
    let ts: [Ticket; 8] = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let ep = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let shader = compute(
        &d,
        SOURCE,
        s!("CSMaterialLighting"),
        &[
            "Original",
            "DeviceDepth",
            "WorldNormal",
            "OwnedMaterial",
            "OwnedAlbedo",
            "OwnedOldDirect",
            "OwnedOldAmbient",
            "OwnedSkinProfile",
        ],
        &[
            "MaterialColor",
            "DirectTarget",
            "AmbientTarget",
            "Diagnostic",
        ],
        Some(80),
    );
    let diffusion = compute(
        &d,
        include_str!("../../../../shaders/material/skin_diffusion_cs.hlsl"),
        s!("CSSkinDiffusion"),
        &[
            "BaselineColor",
            "BaselineDirect",
            "BaselineAmbient",
            "BaselineDiagnostic",
            "Original",
            "DeviceDepth",
            "WorldNormal",
            "OwnedMaterial",
            "OwnedAlbedo",
            "OwnedSkinProfile",
            "OwnedSkinRegion",
        ],
        &[
            "MaterialColor",
            "DirectTarget",
            "AmbientTarget",
            "Diagnostic",
        ],
        Some(96),
    );
    let frame = material_frame(ep, 1, false);
    let evidence = proof(frame, inputs, &region);
    // Actual standalone unchanged v1 comparator on these same current
    // authored native textures, then the closed pair with the same shader.
    let mut zero = material::SkinDiffusionPlanner::default();
    let base = zero
        .plan(
            true,
            frame,
            Some(material::SkinDiffusionInputs {
                base: evidence.base,
                region: None,
            }),
            -0.,
        )
        .unwrap();
    let material::SkinDiffusionAction::Base(work) = base else {
        panic!("zero radius must select literal old material");
    };
    assert_eq!(work.constants(), constants(false));
    let old_controls = unsafe { MaterialConstants::new(&c, ep, [W, H]).unwrap() };
    let old_recipe = [PassRecipe::MaterialLighting(MaterialRecipe {
        plan: ON,
        pass: BASELINE,
        shader: &shader,
        constants: &old_controls,
    })];
    let mut old_graph =
        unsafe { GraphExecutor::attach_mixed(&c, ep, plans(), &old_recipe).unwrap() };
    let old_slots = std::array::from_fn(|i| ts[i]);
    let old_rows = bindings(old_graph.plan(ON).unwrap(), ep, 1, inputs, old_slots);
    unsafe { old_controls.update(&c, ep, 1, &work.constants()).unwrap() };
    {
        let receipt = unsafe {
            old_graph
                .execute_frame(ON, ep, 1, Some(&arena), &old_rows)
                .unwrap()
        };
        assert_eq!(receipt.exports().count(), 1);
    }
    let old = observations(&d, &c, &arena, old_slots);
    assert_eq!(old_graph.issued_dispatches(), 1);
    zero.commit(base).unwrap();
    drop(old_graph);
    let holder = unsafe { SkinDiffusionConstants::new(&c, ep, [W, H]).unwrap() };
    let other = unsafe { SkinDiffusionConstants::new(&c, ep, [W, H]).unwrap() };
    let recipes = |old_holder| {
        [
            PassRecipe::SkinDiffusionBaseline(SkinDiffusionRecipe {
                plan: ON,
                pass: BASELINE,
                shader: &shader,
                constants: old_holder,
            }),
            PassRecipe::SkinDiffusion(SkinDiffusionRecipe {
                plan: ON,
                pass: DIFFUSE,
                shader: &diffusion,
                constants: &holder,
            }),
        ]
    };
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, ep, routes(), &recipes(&other)) },
        Err(GraphError::InvalidRecipe(ON, DIFFUSE))
    ));
    let mut graph =
        unsafe { GraphExecutor::attach_mixed(&c, ep, routes(), &recipes(&holder)).unwrap() };
    assert!(unsafe { graph.create_profiler(&[ON], 2) }.is_err());
    let mut invalid = material::SkinDiffusionPlanner::default();
    let mut wrong = evidence;
    wrong.region.as_mut().unwrap().view.resource = evidence.base.albedo.view.resource;
    assert_eq!(
        invalid.plan(true, frame, Some(wrong), RADIUS),
        Err(material::Error::Aliased)
    );
    let mut planner = material::SkinDiffusionPlanner::default();
    let active = planner.plan(true, frame, Some(evidence), RADIUS).unwrap();
    let material::SkinDiffusionAction::Apply(work) = active else {
        panic!("active diffusion");
    };
    let native = rows(inputs, &region, ep, 1, ts);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 1, Some(&arena), &native) },
        Err(GraphError::InvalidSkinDiffusionControls(ON, DIFFUSE))
    ));
    unsafe {
        holder
            .update(&c, ep, 1, work, pins(inputs, &region))
            .unwrap()
    };
    let mut alias = native.clone();
    let existing = alias.iter().find(|r| r.id == ResourceId(4)).unwrap().source;
    alias
        .iter_mut()
        .find(|r| r.id == ResourceId(8))
        .unwrap()
        .source = existing;
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 1, Some(&arena), &alias) },
        Err(GraphError::InvalidSkinDiffusionControls(ON, DIFFUSE))
    ));
    let mut stale = native.clone();
    stale
        .iter_mut()
        .find(|r| r.id == ResourceId(8))
        .unwrap()
        .source = Source::Input {
        texture: &region.texture,
        srv: &region.srv,
        producer_epoch: ep,
        producer_submission: 0,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 1, Some(&arena), &stale) },
        Err(GraphError::InvalidSkinDiffusionControls(ON, DIFFUSE))
    ));
    assert_eq!(graph.issued_dispatches(), 0);
    {
        let receipt = unsafe {
            graph
                .execute_frame(ON, ep, 1, Some(&arena), &native)
                .unwrap()
        };
        assert_eq!(receipt.exports().count(), 1);
    }
    let baseline = observations(&d, &c, &arena, old_slots);
    for (a, b) in baseline.iter().zip(&old) {
        raw(a, b);
    }
    let actual = observations(&d, &c, &arena, std::array::from_fn(|i| ts[4 + i]));
    let counts = verify_diffusion(&chart, &region_values, &baseline, &actual, depth_value);
    assert!(
        counts.into_iter().all(|n| n > 0),
        "nonvacuous skin spreading and boundary/profile/no-support {counts:?}"
    );
    planner.commit(active).unwrap();
    let off_frame = material_frame(ep, 2, false);
    assert_eq!(
        planner.plan(false, off_frame, None, RADIUS),
        Ok(material::SkinDiffusionAction::Original)
    );
    let off_rows = [NativeBinding {
        id: ResourceId(0),
        declared_backing: Some(100),
        source: Source::Input {
            texture: &inputs[0].texture,
            srv: &inputs[0].srv,
            producer_epoch: ep,
            producer_submission: 2,
        },
    }];
    let receipt = unsafe { graph.execute_frame(OFF, ep, 2, None, &off_rows).unwrap() };
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&inputs[0].texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    assert!(planner.committed().is_none());
    use std::io::Write;
    writeln!(std::io::stdout().lock(),"PASS owned G10 skin diffusion WARP gain={} loss={} region_edges={} profile_edges={} no_support={} raw_baseline=true optional_dispatches=2 off_dispatches=0 physical_GPU_timing=not_measured GTA=unverified",counts[0],counts[1],counts[2],counts[3],counts[4]).unwrap();
}
