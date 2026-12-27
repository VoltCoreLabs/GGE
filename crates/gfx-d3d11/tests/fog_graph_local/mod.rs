//! One real local emissive participating-medium route in the existing native G07 fixture.
use super::*;
use gge_gfx_d3d11::graph_executor::{FogLocalConstants, FogLocalNativeInput, FogLocalRecipe};
use gge_shader_pack::{
    ao,
    fog::{self, local},
    weather_light as wl,
};
const LOCAL: PassId = PassId(20);
fn local_plan(id: PlanId) -> CheckedExecutionPlan {
    let domains = [
        Domain::SceneLinearRec709,
        Domain::FogBackground,
        Domain::FogBackDepth,
        Domain::FogFrontLayer,
        Domain::FogFrontDepth,
        Domain::FogSurfaceMask,
        Domain::FogLocalBaselineColor,
        Domain::FogLocalBaselineOptical,
        Domain::FogLocalBaselineSamples,
        Domain::SceneLinearRec709,
        Domain::FogLocalDiagnostic,
    ];
    let resources = domains
        .map(shape)
        .into_iter()
        .enumerate()
        .map(|(i, shape)| Resource {
            id: ResourceId(i as u16),
            shape,
            storage: if i < 6 {
                Storage::Input {
                    backing: i as u64 + 11,
                }
            } else {
                Storage::Retained
            },
        })
        .collect::<Vec<_>>();
    let ports = resources
        .iter()
        .map(|r| Port {
            id: r.id,
            expected: r.shape,
        })
        .collect::<Vec<_>>();
    let on = Variant::new(1).unwrap();
    let variant = if id == OFF {
        Variant::new(0).unwrap()
    } else {
        on
    };
    let passes = [
        Pass {
            id: PASS,
            name: "actual unchanged current native fog writer",
            reads: &ports[..6],
            writes: &ports[6..9],
            after: &[],
            variants: Variants::only(on),
        },
        Pass {
            id: LOCAL,
            name: "owned current local emissive medium",
            reads: &ports[6..9],
            writes: &ports[9..],
            after: &[],
            variants: Variants::only(on),
        },
    ];
    let (exports, mode) = if id == OFF {
        (
            [ResourceId(0)],
            Mode::Bypass {
                original: ResourceId(0),
            },
        )
    } else {
        ([ResourceId(9)], Mode::Execute)
    };
    let compiled = compile(&resources, &passes, &exports, variant).unwrap();
    CheckedExecutionPlan::new(
        id,
        mode,
        PlanSpec {
            resources: &resources,
            passes: &passes,
            exports: &exports,
            history: &[],
            variant,
        },
        &compiled,
    )
    .unwrap()
}
fn local_plans() -> Vec<CheckedExecutionPlan> {
    vec![local_plan(OFF), local_plan(ON)]
}
fn make_frame(ep: GraphEpoch, submission: u64) -> fog::Frame {
    let stamp = ao::Stamp {
        generation: NonZeroU64::new(ep.resource_generation).unwrap(),
        frame: NonZeroU64::new(submission).unwrap(),
        submission: NonZeroU64::new(submission).unwrap(),
    };
    fog::Frame {
        weather: wl::Frame {
            geometry: ao::Frame {
                stamp,
                extent: EXTENT,
                space: ao::Space::OwnedForwardPerspectiveFixedAxes,
                origin: [0.; 3],
                clock_ns: submission * wl::SECOND_NS,
                camera_cut: false,
                projection: ao::Projection {
                    near: NEAR,
                    far: FAR,
                    tan_half_fov: TAN,
                },
                settings: ao::Settings {
                    radius_m: 1.,
                    angular_bias: 0.1,
                    strength: 1.,
                    quality: ao::Quality::Low,
                },
            },
            solar_ns: 12 * 3600 * wl::SECOND_NS,
            target: Some(wl::Weather::Fog),
            duration_ns: wl::SECOND_NS,
        },
        settings: fog::Settings {
            density_scale: 1.,
            max_distance: MAX_DISTANCE,
            base_height: 0.5,
            anisotropy: 0.35,
            quality: fog::Quality::Balanced,
        },
        light: fog::Light {
            to_sun: [0., 0., 1.],
            direct: SUN,
            ambient: AMBIENT,
        },
    }
}
fn evidence(source: &Sources, stamp: ao::Stamp) -> fog::Inputs {
    let make = |i: usize, role, format| fog::Proven {
        stamp,
        role,
        view: ao::View {
            resource: NonZeroU64::new(identity(&source.inputs[i].texture) as u64).unwrap(),
            format,
            extent: EXTENT,
            samples: 1,
            mip: 0,
            slice: 0,
        },
    };
    use ao::Format::{DepthR32Float as D, Float4 as F};
    fog::Inputs {
        original: make(0, fog::Role::Original, F),
        background: make(1, fog::Role::Background, F),
        back_depth: make(2, fog::Role::BackDepth, D),
        front: make(3, fog::Role::Front, F),
        front_depth: make(4, fog::Role::FrontDepth, D),
        mask: make(5, fog::Role::Mask, F),
    }
}
fn bindings<'a>(
    plan: &CheckedExecutionPlan,
    source: &'a Sources,
    arena: &OwnedResources,
    set: ResourceSet,
) -> Vec<NativeBinding<'a>> {
    plan.resources()
        .iter()
        .map(|p| {
            let id = p.resource.id.0;
            if id < 6 {
                source.input(id as usize)
            } else {
                NativeBinding {
                    id: ResourceId(id),
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: arena.ticket(set, usize::from(id - 6)).unwrap(),
                    },
                }
            }
        })
        .collect()
}
fn output_at(arena: &OwnedResources, set: ResourceSet, slot: usize) -> &ID3D11Texture2D {
    let NativeView::Texture { texture, .. } =
        arena.view(arena.ticket(set, slot).unwrap()).unwrap().native
    else {
        panic!("actual local fog output")
    };
    texture
}
fn read_at(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    arena: &OwnedResources,
    set: ResourceSet,
    slot: usize,
) -> Vec<[f32; 4]> {
    read_color(d, c, output_at(arena, set, slot))
}
pub(super) fn exercise(d: &ID3D11Device, c: &ID3D11DeviceContext, volume: &ID3D11ComputeShader) {
    let before = snapshot(c);
    let shader = shader_for_layout(
        d,
        include_bytes!("../../../../shaders/fog/fog_local_emission_cs.hlsl"),
        s!("CSFogLocalEmission"),
        &["OldFogColor", "OldOptical", "OldSamples"],
        &["LocalFogColor", "LocalDiagnostic"],
        true,
    );
    let mut arena = unsafe { OwnedResources::new(d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 5]).unwrap() else {
        panic!("actual local fog targets")
    };
    let ep = epoch(set.generation());
    let mut old_arena = unsafe { OwnedResources::new(d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(old_set) = old_arena.configure(&[desc(); 3]).unwrap() else {
        panic!("actual old fog targets")
    };
    assert_eq!(set.generation(), old_set.generation());
    let old_controls = unsafe { FogConstants::new(c, ep, EXTENT).unwrap() };
    let old_recipe = PassRecipe::FogVolume(FogRecipe {
        plan: ON,
        pass: PASS,
        shader: volume,
        constants: &old_controls,
    });
    let mut old_graph =
        unsafe { GraphExecutor::attach_mixed(c, ep, plans(), &[old_recipe]).unwrap() };
    let controls = unsafe { FogLocalConstants::new(c, ep, EXTENT).unwrap() };
    let other = unsafe { FogLocalConstants::new(c, ep, EXTENT).unwrap() };
    let recipes = |baseline| {
        [
            PassRecipe::FogLocalBaseline(FogLocalRecipe {
                plan: ON,
                pass: PASS,
                shader: volume,
                constants: baseline,
            }),
            PassRecipe::FogLocalEmission(FogLocalRecipe {
                plan: ON,
                pass: LOCAL,
                shader: &shader,
                constants: &controls,
            }),
        ]
    };
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, ep, local_plans(), &recipes(&other)) },
        Err(GraphError::InvalidRecipe(ON, LOCAL))
    ));
    let mut graph =
        unsafe { GraphExecutor::attach_mixed(c, ep, local_plans(), &recipes(&controls)).unwrap() };
    assert!(unsafe { graph.create_profiler(&[ON], 1) }.is_err());
    let mut rival =
        unsafe { GraphExecutor::attach_mixed(c, ep, local_plans(), &recipes(&controls)).unwrap() };
    let mut planner = fog::Planner::default();
    let mut chart = chart();
    // A real partial front at z=7 cuts through the local sphere; the
    // existing fully covered pixel at z=4 cannot see the sphere behind it.
    chart[2].front_depth = encoded(7.);
    let emitter = local::Emitter {
        center: [0., 0., 8.],
        radius: 4.,
        radiance: [4., 2., 0.],
    };
    for (submission, emitter) in [
        (1, emitter),
        (
            2,
            local::Emitter {
                center: [0., 0., 80.],
                radius: 2.,
                ..emitter
            },
        ),
    ] {
        let source = Sources::from_values(d, ep, submission, chart);
        let frame = make_frame(ep, submission);
        let proof = evidence(&source, frame.weather.geometry.stamp);
        let global = planner.plan(true, frame, Some(proof)).unwrap();
        let fog::Action::Apply(global_work) = global else {
            panic!("actual fog selection")
        };
        let local::Action::Local(work) = local::select(global, Some(emitter), Some(proof)).unwrap()
        else {
            panic!("actual local source")
        };
        assert_eq!(&work.constants()[..128], &global_work.constants());
        assert_eq!(
            local::select(
                global,
                Some(local::Emitter {
                    radiance: [0.; 3],
                    ..emitter
                }),
                None
            )
            .unwrap(),
            local::Action::Fog(global_work)
        );
        assert_eq!(
            local::select(
                global,
                Some(local::Emitter {
                    radiance: [f32::from_bits(0x80000001), 0., 0.],
                    ..emitter
                }),
                Some(proof)
            ),
            Err(fog::Error::InvalidSettings)
        );
        let old_rows = source.bindings(&old_arena, old_set);
        unsafe {
            old_controls
                .update(c, ep, submission, &global_work.constants())
                .unwrap();
            old_graph
                .execute_frame(ON, ep, submission, Some(&old_arena), &old_rows)
                .unwrap();
        }
        let old = observed(d, c, &old_arena, old_set);
        let rows = bindings(graph.plan(ON).unwrap(), &source, &arena, set);
        assert!(matches!(
            unsafe { graph.execute_frame(ON, ep, submission, Some(&arena), &rows) },
            Err(GraphError::InvalidFogLocalControls(ON, LOCAL))
        ));
        let native = source.inputs.each_ref().map(|v| FogLocalNativeInput {
            texture: &v.texture,
            srv: &v.srv,
        });
        unsafe {
            controls.update(c, ep, submission, work, native).unwrap();
        }
        let other_source = Sources::from_values(d, ep, submission, chart);
        let wrong = bindings(graph.plan(ON).unwrap(), &other_source, &arena, set);
        assert!(matches!(
            unsafe { graph.execute_frame(ON, ep, submission, Some(&arena), &wrong) },
            Err(GraphError::InvalidFogLocalControls(ON, LOCAL))
        ));
        let receipt = unsafe {
            graph
                .execute_frame(ON, ep, submission, Some(&arena), &rows)
                .unwrap()
        };
        assert_eq!(
            identity(receipt.exports().next().unwrap().texture()),
            identity(output_at(&arena, set, 3))
        );
        let rb = bindings(rival.plan(ON).unwrap(), &source, &arena, set);
        assert!(matches!(
            unsafe { rival.execute_frame(ON, ep, submission, Some(&arena), &rb) },
            Err(GraphError::InvalidFogLocalControls(ON, LOCAL))
        ));
        for (i, v) in old.iter().enumerate() {
            exact(&read_at(d, c, &arena, set, i), v);
        }
        let result = read_at(d, c, &arena, set, 3);
        let diag = read_at(d, c, &arena, set, 4);
        let mut changed = 0usize;
        for (i, p) in chart.into_iter().enumerate() {
            let pixel = fog::Pixel {
                original: p.original,
                background: p.background,
                back_depth: p.back,
                front: p.front,
                front_depth: p.front_depth,
                mask: p.mask,
            };
            let px = [i as u32 % W, i as u32 / W];
            let base = fog::evaluate(global_work, px, pixel).unwrap();
            let want = local::evaluate(work, px, pixel).unwrap();
            let composed = local::compose(old[0][i], want);
            for k in 0..4 {
                close(old[0][i][k], base.color[k], 3e-4);
                close(old[1][i][k], base.optical[k], 3e-4);
                close(old[2][i][k], base.diagnostic[k], 3e-5);
                close(result[i][k], composed[k], 3e-4);
                close(diag[i][k], want.diagnostic[k], 3e-4);
                if k < 3 {
                    assert!(result[i][k] >= old[0][i][k] && result[i][k] <= 64.);
                }
            }
            assert_eq!(result[i][3].to_bits(), old[0][i][3].to_bits());
            assert_eq!(result[i][2].to_bits(), old[0][i][2].to_bits());
            if want.added == [0.; 3] {
                exact(&result[i..=i], &old[0][i..=i]);
            } else if result[i] != old[0][i] {
                changed += 1;
            }
            assert!(diag[i][0] <= 17.);
            if diag[i][0] > 0. {
                let far = if old[2][i][1] == 1. {
                    old[1][i][1]
                } else {
                    old[1][i][0]
                };
                assert!(diag[i][1] >= 0. && diag[i][2] <= far);
            }
        }
        if submission == 1 {
            assert!(changed > 0);
            assert_eq!(diag[2][0], 17.);
            assert_eq!(diag[3], [0.; 4]);
            exact(&result[3..=3], &old[0][3..=3]);
        } else {
            assert_eq!(changed, 0);
            assert!(diag.iter().all(|v| *v == [0.; 4]));
            exact(&result, &old[0]);
        }
        source.verify(d, c);
        planner.commit(global_work).unwrap();
        assert_eq!(snapshot(c), before);
    }
    // Zero local source deliberately runs the unmodified old fog path, not
    // the local graph or Original; whole-fog OFF is the only Original route.
    let source = Sources::from_values(d, ep, 3, chart);
    let f = make_frame(ep, 3);
    let proof = evidence(&source, f.weather.geometry.stamp);
    let g = planner.plan(true, f, Some(proof)).unwrap();
    let local::Action::Fog(work) = local::select(g, None, None).unwrap() else {
        panic!("literal old route")
    };
    unsafe {
        old_controls.update(c, ep, 3, &work.constants()).unwrap();
        old_graph
            .execute_frame(
                ON,
                ep,
                3,
                Some(&old_arena),
                &source.bindings(&old_arena, old_set),
            )
            .unwrap();
    }
    planner.commit(work).unwrap();
    assert_eq!(old_graph.issued_dispatches(), 3);
    assert_eq!(graph.issued_dispatches(), 4);
    let off_source = Sources::from_values(d, ep, 4, chart);
    let off = planner.plan(false, make_frame(ep, 4), None).unwrap();
    assert_eq!(
        local::select(off, Some(emitter), None).unwrap(),
        local::Action::Original
    );
    let old_local_output = read_at(d, c, &arena, set, 3);
    let receipt = unsafe {
        graph
            .execute_frame(OFF, ep, 4, None, &[off_source.input(0)])
            .unwrap()
    };
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&off_source.inputs[0].texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (4, 0));
    exact(&read_at(d, c, &arena, set, 3), &old_local_output);
    assert_eq!(snapshot(c), before);
}
