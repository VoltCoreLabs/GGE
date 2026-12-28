//! Sequential actual owned authored spotlight within the existing named G10 fixture.
use super::*;
use gge_shader_pack::{ao, material, material::spotlight};
use std::io::Write;
const BASELINE: PassId = PassId(10);
const SPOT: PassId = PassId(20);
const VISIBILITY: Shape = Shape {
    domain: Domain::MaterialSpotlightVisibility,
    ..HDR
};
const OLD_SHAPES: [Shape; 4] = [
    Shape {
        domain: Domain::MaterialSpotlightBaselineColor,
        ..HDR
    },
    Shape {
        domain: Domain::MaterialSpotlightBaselineDirect,
        ..HDR
    },
    Shape {
        domain: Domain::MaterialSpotlightBaselineAmbient,
        ..HDR
    },
    Shape {
        domain: Domain::MaterialSpotlightBaselineDiagnostic,
        ..HDR
    },
];
fn route(which: PlanId) -> CheckedExecutionPlan {
    let mut decl = DECL[..8].to_vec();
    if which == ON {
        decl[0].shape.domain = Domain::MaterialSpotlightFreeOriginal;
        decl[5].shape.domain = Domain::MaterialSpotlightFreeDirect;
        decl[6].shape.domain = Domain::MaterialSpotlightFreeAmbient;
    }
    decl.push(resource(8, VISIBILITY, Storage::Input { backing: 108 }));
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
            id: SPOT,
            name: "actual owned current keyed spotlight",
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
fn pins<'a>(
    inputs: [&'a Input; 8],
    visibility: &'a Input,
) -> [MaterialSpotlightNativeInput<'a>; 9] {
    std::array::from_fn(|i| {
        let v = if i < 8 { inputs[i] } else { visibility };
        MaterialSpotlightNativeInput {
            texture: &v.texture,
            srv: &v.srv,
        }
    })
}
fn proof(
    frame: material::Frame,
    inputs: [&Input; 8],
    visibility: &Input,
    spot: spotlight::Spotlight,
) -> spotlight::Inputs {
    let base = material_proofs(frame, inputs);
    let known = |p: material::Proven, role| material::Proven { role, ..p };
    spotlight::Inputs {
        base,
        absence: Some(spotlight::SourceAbsence {
            key: spot.key,
            original: known(base.original, material::Role::SpotlightFreeOriginal),
            old_direct: known(base.old_direct, material::Role::SpotlightFreeDirect),
            old_ambient: known(base.old_ambient, material::Role::SpotlightFreeAmbient),
        }),
        visibility: Some(spotlight::SpotVisibility {
            source: spot,
            receiver: material::Proven {
                stamp: frame.geometry.stamp,
                role: material::Role::SpotlightVisibility,
                view: ao::View {
                    resource: NonZeroU64::new(id(&visibility.texture) as u64).unwrap(),
                    format: ao::Format::Float4,
                    extent: [W, H],
                    samples: 1,
                    mip: 0,
                    slice: 0,
                },
            },
        }),
    }
}
fn rows<'a>(
    inputs: [&'a Input; 8],
    visibility: &'a Input,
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
                let v = if q < 8 {
                    inputs[q as usize]
                } else {
                    visibility
                };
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
fn raw(a: &[[f32; 4]], b: &[[f32; 4]]) {
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
    }
}
fn source_position(i: usize, z: f32) -> [f64; 3] {
    [
        (2. * ((i % W as usize) as f64 + 0.5) / f64::from(W) - 1.)
            * f64::from(TAN[0])
            * f64::from(z),
        (1. - 2. * ((i / W as usize) as f64 + 0.5) / f64::from(H))
            * f64::from(TAN[1])
            * f64::from(z),
        f64::from(z),
    ]
}
fn authored(z: f32, spot: spotlight::Spotlight, case: u64) -> (Chart, Image) {
    let mut c = chart();
    let mut visibility = vec![[1., 0., 0., 1.]; PIXELS];
    // The entire authored original is built from known ordinary direct,
    // ambient and an unrelated residual. This keyed spotlight is absent.
    // The blocker is an explicit test-owned plane patch at z=1, not a
    // scene-color heuristic or claim that this shader casts shadows.
    for (i, vis) in visibility.iter_mut().enumerate() {
        c.base[i] = [0.8, 0.7, 0.6, c.base[i][3]];
        c.class[i] = if i % W as usize == 3 || i % W as usize == 2 {
            [2., 0.5, 1., 1.]
        } else {
            [1., 0.5, 0., 1.]
        };
        c.normal[i] = [0., 0., -1., 1.];
        c.albedo[i] = [0.7, 0.45, 0.3, 0.];
        c.old_direct[i] = [0.15, 0.12, 0.1, 0.];
        c.old_ambient[i] = [0.1, 0.08, 0.06, 0.];
        c.skin[i] = [0.; 4];
        if case == 1 {
            let p = source_position(i, z);
            let light = spot.position.map(f64::from);
            if p[2] > 1. && light[2] < 1. {
                let t = (1. - light[2]) / (p[2] - light[2]);
                let x = light[0] + (p[0] - light[0]) * t;
                let y = light[1] + (p[1] - light[1]) * t;
                if x.abs() < 0.15 && (0.3..0.6).contains(&y) {
                    *vis = [0., 0., 0., 1.];
                }
            }
        }
    }
    // A real centered conductor retains a raw tiny blue original and signed
    // zero alpha since both old and new blue targets are exactly zero there.
    let center = (W + W / 2) as usize;
    c.base[center] = [0.8, 0.7, f32::from_bits(1), -0.];
    c.albedo[center][2] = 0.;
    c.old_direct[center][2] = 0.;
    c.old_ambient[center][2] = 0.;
    if case == 1 {
        visibility[4][0] = 0.5; // explicit authored partial receiver visibility
        visibility[9][1] = f32::from_bits(1); // malformed reserved
        visibility[12][0] = f32::from_bits(0x80000001);
        c.class[17] = [3., 0.6, 0., 1.];
        c.skin[17] = [0.7, 0.4, 0.3, 0.6];
        c.normal[18] = [0., 0., 1., 1.]; // invalid old view-facing receiver
    }
    (c, visibility)
}
fn srv_only_depth(d: &ID3D11Device, depth: f32) -> Input {
    let values = [depth; PIXELS];
    let mut texture = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: W,
                Height: H,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R32_TYPELESS,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            },
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: values.as_ptr().cast(),
                SysMemPitch: W * 4,
                SysMemSlicePitch: 0,
            }),
            Some(&mut texture),
        )
        .unwrap();
    }
    let texture = texture.unwrap();
    let mut srv = None;
    unsafe {
        d.CreateShaderResourceView(
            &texture,
            Some(&D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32_FLOAT,
                ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_SRV {
                        MostDetailedMip: 0,
                        MipLevels: 1,
                    },
                },
            }),
            Some(&mut srv),
        )
        .unwrap();
    }
    Input {
        texture,
        srv: srv.unwrap(),
    }
}
#[inline(never)]
fn refused(
    graph: &mut GraphExecutor<'_>,
    ep: GraphEpoch,
    submission: u64,
    arena: &OwnedResources,
    rows: &[NativeBinding<'_>],
) {
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, submission, Some(arena), rows) },
        Err(GraphError::InvalidMaterialSpotlightControls(ON, SPOT))
    ));
}
#[inline(never)]
fn dispatch(
    graph: &mut GraphExecutor<'_>,
    ep: GraphEpoch,
    submission: u64,
    arena: &OwnedResources,
    rows: &[NativeBinding<'_>],
) {
    let receipt = unsafe {
        graph
            .execute_frame(ON, ep, submission, Some(arena), rows)
            .unwrap()
    };
    assert_eq!(receipt.exports().count(), 1);
}
#[inline(never)]
fn run_case(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    shader: &ID3D11ComputeShader,
    spot_shader: &ID3D11ComputeShader,
    case: u64,
    z: f32,
    spot: spotlight::Spotlight,
) {
    let (chart, visibility_values) = authored(z, spot, case);
    let depth_value = (1. - NEAR / z) / (1. - NEAR / FAR);
    let originals = [
        input(d, &chart.base),
        depth_input(d, c, depth_value),
        input(d, &chart.normal),
        input(d, &chart.class),
        input(d, &chart.albedo),
        input(d, &chart.old_direct),
        input(d, &chart.old_ambient),
        input(d, &chart.skin),
    ];
    let inputs = originals.each_ref();
    let visibility = input(d, &visibility_values);
    raw(&four(d, c, &visibility.texture), &visibility_values);
    assert!(
        read_floats(d, c, &inputs[1].texture, 1)
            .into_iter()
            .all(|v| v.to_bits() == depth_value.to_bits())
    );
    let mut arena = unsafe { OwnedResources::new(d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let storage = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let Configured::Allocated(set) = arena.configure(&[storage; 8]).unwrap() else {
        panic!("actual spotlight arena");
    };
    let ts: [Ticket; 8] = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let ep = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let submission = case * 2 - 1;
    let frame = material_frame(ep, submission, false);
    let evidence = proof(frame, inputs, &visibility, spot);
    let mut zero = spotlight::Planner::default();
    let base = zero
        .plan(
            true,
            frame,
            Some(spotlight::Inputs {
                base: evidence.base,
                absence: None,
                visibility: None,
            }),
            Some(spotlight::Spotlight {
                intensity: [-0.; 3],
                ..spot
            }),
        )
        .unwrap();
    let spotlight::Action::Base(base_work) = base else {
        panic!("zero intensity selects literal old material");
    };
    assert_eq!(base_work.constants(), constants(false));
    let old_controls = unsafe { MaterialConstants::new(c, ep, [W, H]).unwrap() };
    let old_recipe = [PassRecipe::MaterialLighting(MaterialRecipe {
        plan: ON,
        pass: BASELINE,
        shader,
        constants: &old_controls,
    })];
    let mut old_graph =
        unsafe { GraphExecutor::attach_mixed(c, ep, plans(), &old_recipe).unwrap() };
    let old_slots = std::array::from_fn(|i| ts[i]);
    let old_rows = bindings(
        old_graph.plan(ON).unwrap(),
        ep,
        submission,
        inputs,
        old_slots,
    );
    unsafe {
        old_controls
            .update(c, ep, submission, &base_work.constants())
            .unwrap();
    }
    dispatch(&mut old_graph, ep, submission, &arena, &old_rows);
    let old = observations(d, c, &arena, old_slots);
    assert_eq!(old_graph.issued_dispatches(), 1);
    zero.commit(base).unwrap();
    drop(old_graph);
    let holder = unsafe { MaterialSpotlightConstants::new(c, ep, [W, H]).unwrap() };
    let other = unsafe { MaterialSpotlightConstants::new(c, ep, [W, H]).unwrap() };
    let recipes = |old_holder| {
        [
            PassRecipe::MaterialSpotlightBaseline(MaterialSpotlightRecipe {
                plan: ON,
                pass: BASELINE,
                shader,
                constants: old_holder,
            }),
            PassRecipe::MaterialSpotlight(MaterialSpotlightRecipe {
                plan: ON,
                pass: SPOT,
                shader: spot_shader,
                constants: &holder,
            }),
        ]
    };
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, ep, routes(), &recipes(&other)) },
        Err(GraphError::InvalidRecipe(ON, SPOT))
    ));
    let mut graph =
        unsafe { GraphExecutor::attach_mixed(c, ep, routes(), &recipes(&holder)).unwrap() };
    assert!(unsafe { graph.create_profiler(&[ON], 2) }.is_err());
    if case == 1 {
        let mut wrong = evidence;
        wrong.absence.as_mut().unwrap().key = NonZeroU64::new(999).unwrap();
        assert_eq!(
            spotlight::Planner::default().plan(true, frame, Some(wrong), Some(spot)),
            Err(material::Error::StaleEvidence)
        );
        let mut wrong = evidence;
        wrong.absence.as_mut().unwrap().old_direct.view = wrong.base.old_ambient.view;
        assert_eq!(
            spotlight::Planner::default().plan(true, frame, Some(wrong), Some(spot)),
            Err(material::Error::StaleEvidence)
        );
        let mut wrong = evidence;
        wrong.visibility.as_mut().unwrap().source.position[0] = 0.1;
        assert_eq!(
            spotlight::Planner::default().plan(true, frame, Some(wrong), Some(spot)),
            Err(material::Error::StaleEvidence)
        );
        let mut wrong = evidence;
        wrong.visibility.as_mut().unwrap().receiver.view = wrong.base.albedo.view;
        assert_eq!(
            spotlight::Planner::default().plan(true, frame, Some(wrong), Some(spot)),
            Err(material::Error::Aliased)
        );
        let depth = srv_only_depth(d, depth_value);
        let mut sr_inputs = inputs;
        sr_inputs[1] = &depth;
        let sr_proof = proof(frame, sr_inputs, &visibility, spot);
        let spotlight::Action::Apply(sr_work) = spotlight::Planner::default()
            .plan(true, frame, Some(sr_proof), Some(spot))
            .unwrap()
        else {
            panic!("typed current SRV-only refusal case");
        };
        assert_eq!(
            unsafe { other.update(c, ep, submission, sr_work, pins(sr_inputs, &visibility)) },
            Err(MaterialSpotlightControlError::InvalidInputs)
        );
    }
    let mut planner = spotlight::Planner::default();
    let active = planner
        .plan(true, frame, Some(evidence), Some(spot))
        .unwrap();
    let spotlight::Action::Apply(work) = active else {
        panic!("active spotlight");
    };
    assert_eq!(&work.constants()[..80], &base_work.constants());
    let native = rows(inputs, &visibility, ep, submission, ts);
    refused(&mut graph, ep, submission, &arena, &native);
    unsafe {
        holder
            .update(c, ep, submission, work, pins(inputs, &visibility))
            .unwrap();
    }
    if case == 1 {
        let mut alias = native.clone();
        let existing = alias.iter().find(|r| r.id == ResourceId(4)).unwrap().source;
        alias
            .iter_mut()
            .find(|r| r.id == ResourceId(8))
            .unwrap()
            .source = existing;
        refused(&mut graph, ep, submission, &arena, &alias);
        let foreign = input(d, &visibility_values);
        let wrong = rows(inputs, &foreign, ep, submission, ts);
        refused(&mut graph, ep, submission, &arena, &wrong);
        let mut stale = native.clone();
        stale
            .iter_mut()
            .find(|r| r.id == ResourceId(8))
            .unwrap()
            .source = Source::Input {
            texture: &visibility.texture,
            srv: &visibility.srv,
            producer_epoch: ep,
            producer_submission: submission - 1,
        };
        refused(&mut graph, ep, submission, &arena, &stale);
    }
    assert_eq!(graph.issued_dispatches(), 0);
    dispatch(&mut graph, ep, submission, &arena, &native);
    refused(&mut graph, ep, submission, &arena, &native);
    let baseline = observations(d, c, &arena, old_slots);
    for (a, b) in baseline.iter().zip(&old) {
        raw(a, b);
    }
    let actual = observations(d, c, &arena, std::array::from_fn(|i| ts[4 + i]));
    raw(&old[2], &actual[2]);
    raw(&old[3], &actual[3]);
    let mut classes = [0usize; 2];
    let mut partial = 0usize;
    let mut near = 0usize;
    for (i, &vis) in visibility_values.iter().enumerate() {
        let p = material::Pixel {
            base: chart.base[i],
            depth: depth_value,
            normal: chart.normal[i],
            material: chart.class[i],
            albedo: chart.albedo[i],
            old_direct: chart.old_direct[i],
            old_ambient: chart.old_ambient[i],
            skin: chart.skin[i],
        };
        let px = [i as u32 % W, i as u32 / W];
        let reference =
            spotlight::evaluate(work, px, p, vis, std::array::from_fn(|k| old[k][i])).unwrap();
        for (k, want) in [reference.sample.color, reference.sample.direct]
            .into_iter()
            .enumerate()
        {
            for (j, wanted) in want.into_iter().enumerate() {
                assert!(
                    (f64::from(actual[k][i][j]) - wanted).abs() < 0.0006,
                    "case={case} pixel={i} target={k} lane={j} native={} oracle={wanted}",
                    actual[k][i][j]
                );
                if j < 3 {
                    assert!(actual[k][i][j] >= old[k][i][j] && actual[k][i][j] <= 64.);
                }
            }
            assert_eq!(actual[k][i][3].to_bits(), old[k][i][3].to_bits());
            // Blue has a raw-zero authored light coefficient.
            assert_eq!(actual[k][i][2].to_bits(), old[k][i][2].to_bits());
        }
        if reference.direct_addition == [0.; 3] {
            raw(&actual[0][i..=i], &old[0][i..=i]);
            raw(&actual[1][i..=i], &old[1][i..=i]);
        }
        if actual[1][i][0] > old[1][i][0] + 0.00001 {
            let q = old[3][i][0] as usize;
            assert!((1..=2).contains(&q));
            classes[q - 1] += 1;
            partial += usize::from(reference.cone_weight > 0. && reference.cone_weight < 1.);
            near += usize::from(reference.near_weight > 0. && reference.near_weight < 1.);
        }
    }
    let center = (W + W / 2) as usize;
    if case == 1 {
        assert!(classes.into_iter().all(|n| n > 0) && partial > 0);
        assert!(actual[0][center][0] > old[0][center][0]);
        assert_eq!(actual[0][center][2].to_bits(), 1);
        assert_eq!(actual[0][center][3].to_bits(), (-0.0f32).to_bits());
        for i in [0, 3, 9, 12, 17, 18] {
            raw(&actual[0][i..=i], &old[0][i..=i]);
            raw(&actual[1][i..=i], &old[1][i..=i]);
        }
        assert_eq!(visibility_values[3][0], 0.);
    } else if case == 2 {
        assert!(near > 0);
        raw(&actual[0][center..=center], &old[0][center..=center]);
    } else {
        assert_eq!(classes, [0; 2]);
        raw(&actual[0], &old[0]);
        raw(&actual[1], &old[1]);
    }
    planner.commit(active).unwrap();
    let off_submission = submission + 1;
    assert_eq!(
        planner.plan(
            false,
            material_frame(ep, off_submission, false),
            None,
            Some(spot)
        ),
        Ok(spotlight::Action::Original)
    );
    let off_rows = [NativeBinding {
        id: ResourceId(0),
        declared_backing: Some(100),
        source: Source::Input {
            texture: &inputs[0].texture,
            srv: &inputs[0].srv,
            producer_epoch: ep,
            producer_submission: off_submission,
        },
    }];
    let receipt = unsafe {
        graph
            .execute_frame(OFF, ep, off_submission, None, &off_rows)
            .unwrap()
    };
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&inputs[0].texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    assert!(planner.committed().is_none());
    writeln!(std::io::stdout().lock(),"PASS owned G10 spotlight WARP case={case} dielectric={} conductor={} partial_cone={partial} near_fade={near} raw_baseline=true optional_dispatches=2 off_dispatches=0 physical_GPU_timing=not_measured GTA=unverified",classes[0],classes[1]).unwrap();
}
#[inline(never)]
pub(super) fn run() {
    let (d, c) = device();
    let base = compile_native(SOURCE, s!("CSMaterialLighting"), s!("cs_5_0"));
    let local = compile_native(
        include_str!("../../../../shaders/material/material_spotlight_cs.hlsl"),
        s!("CSMaterialSpotlight"),
        s!("cs_5_0"),
    );
    // The exact two native programs go through the ordinary private
    // development bundle verifier, without a new dependency or public file.
    let layout = gge_shader_pack::Layout::MaterialSpotlightOwnedLab;
    let [old_spec, spot_spec] = layout.specs() else {
        panic!("exact spotlight pair");
    };
    struct Bundle(std::path::PathBuf, [&'static str; 2]);
    impl Drop for Bundle {
        fn drop(&mut self) {
            for name in self.1.into_iter().chain(["manifest.json"]) {
                let _ = std::fs::remove_file(self.0.join(name));
            }
            let _ = std::fs::remove_dir(&self.0);
        }
    }
    let root = std::env::temp_dir().join(format!(
        "gge-material-spotlight-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let bundle = Bundle(root, [old_spec.file, spot_spec.file]);
    std::fs::File::create_new(bundle.0.join(old_spec.file))
        .unwrap()
        .write_all(&base)
        .unwrap();
    std::fs::File::create_new(bundle.0.join(spot_spec.file))
        .unwrap()
        .write_all(&local)
        .unwrap();
    let manifest = gge_shader_pack::offline_manifest(&bundle.0, layout).unwrap();
    std::fs::File::create_new(bundle.0.join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let checked = gge_shader_pack::verify_material_spotlight_owned_bundle(&bundle.0).unwrap();
    assert_eq!(&*checked.baseline, &*base);
    assert_eq!(&*checked.spotlight, &*local);
    let (reflection, _) = reflection(&checked.spotlight);
    let cb = unsafe { reflection.GetConstantBufferByName(s!("MaterialSpotlight")) }.unwrap();
    let mut bd = D3D11_SHADER_BUFFER_DESC::default();
    unsafe {
        cb.GetDesc(&mut bd).unwrap();
    }
    assert_eq!((bd.Size, bd.Variables), (128, 8));
    for (i, name) in [
        s!("Projection"),
        s!("ToLightStrength"),
        s!("DirectRadiance"),
        s!("AmbientIrradiance"),
        s!("ExtentReserved"),
        s!("PositionRange"),
        s!("ForwardOuter"),
        s!("IntensityInner"),
    ]
    .into_iter()
    .enumerate()
    {
        let v = unsafe { cb.GetVariableByName(name) }.unwrap();
        let mut desc = D3D11_SHADER_VARIABLE_DESC::default();
        unsafe {
            v.GetDesc(&mut desc).unwrap();
        }
        assert_eq!((desc.StartOffset, desc.Size), (i as u32 * 16, 16));
    }
    let writes = [
        "MaterialColor",
        "DirectTarget",
        "AmbientTarget",
        "Diagnostic",
    ];
    let shader = compute_bytes(
        &d,
        &checked.baseline,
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
        &writes,
        Some(80),
    );
    let spotlight = compute_bytes(
        &d,
        &checked.spotlight,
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
            "OwnedSpotlightVisibility",
        ],
        &writes,
        Some(128),
    );
    let source = spotlight::Spotlight {
        key: NonZeroU64::new(1).unwrap(),
        position: [0.; 3],
        range: 6.,
        forward: [0., 0., 1.],
        outer_cos: 0.78,
        intensity: [3., 1., 0.],
        inner_cos: 0.95,
    };
    for (case, z, s) in [
        (1, 2., source),
        (
            2,
            0.6,
            spotlight::Spotlight {
                position: [0., 0., 0.4],
                outer_cos: 0.5,
                inner_cos: 0.8,
                ..source
            },
        ),
        (
            3,
            2.,
            spotlight::Spotlight {
                range: 1.,
                ..source
            },
        ),
        (
            4,
            2.,
            spotlight::Spotlight {
                forward: [0., 0., -1.],
                ..source
            },
        ),
        (
            5,
            2.,
            spotlight::Spotlight {
                position: [0., 0., 3.],
                forward: [0., 0., -1.],
                ..source
            },
        ),
    ] {
        run_case(
            &d,
            &c,
            &shader,
            &spotlight,
            case,
            z,
            spotlight::Spotlight {
                key: NonZeroU64::new(case).unwrap(),
                ..s
            },
        );
    }
}
