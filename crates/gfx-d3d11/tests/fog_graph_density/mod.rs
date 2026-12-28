//! One real local density participating-medium route in the existing native G07 fixture.
use super::*;
use gge_gfx_d3d11::graph_executor::{
    FogDensityConstants, FogDensityControlError, FogDensityNativeInput, FogDensityRecipe,
};
use gge_shader_pack::{
    ao,
    fog::{self, density},
    weather_light as wl,
};
const LOCAL: PassId = PassId(20);
fn density_plan(id: PlanId) -> CheckedExecutionPlan {
    let domains = [
        Domain::SceneLinearRec709,
        Domain::FogBackground,
        Domain::FogBackDepth,
        Domain::FogFrontLayer,
        Domain::FogFrontDepth,
        Domain::FogSurfaceMask,
        Domain::FogDensityBaselineColor,
        Domain::FogDensityBaselineOptical,
        Domain::FogDensityBaselineSamples,
        Domain::SceneLinearRec709,
        Domain::FogDensityDiagnostic,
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
    let local_reads = [ports[6], ports[7], ports[8], ports[0], ports[1], ports[3]];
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
            name: "owned current local density medium",
            reads: &local_reads,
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
fn density_plans() -> Vec<CheckedExecutionPlan> {
    vec![density_plan(OFF), density_plan(ON)]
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
// Keep large native receipt temporaries out of the parent sequential fixture's
// debug stack. Exact current owner/identity and refusals stay in the same thread.
#[inline(never)]
fn rejected(
    graph: &mut GraphExecutor<'_>,
    ep: GraphEpoch,
    submission: u64,
    arena: &OwnedResources,
    rows: &[NativeBinding<'_>],
) {
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, submission, Some(arena), rows) },
        Err(GraphError::InvalidFogDensityControls(ON, LOCAL))
    ));
}
#[inline(never)]
fn dispatch(
    graph: &mut GraphExecutor<'_>,
    ep: GraphEpoch,
    submission: u64,
    arena: &OwnedResources,
    rows: &[NativeBinding<'_>],
    expected: &ID3D11Texture2D,
) {
    let receipt = unsafe {
        graph
            .execute_frame(ON, ep, submission, Some(arena), rows)
            .unwrap()
    };
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(expected)
    );
}
#[inline(never)]
pub(super) fn exercise(d: &ID3D11Device, c: &ID3D11DeviceContext, volume: &ID3D11ComputeShader) {
    let before = snapshot(c);
    let shader = shader_for_fields(
        d,
        include_bytes!("../../../../shaders/fog/fog_local_density_cs.hlsl"),
        s!("CSFogLocalDensity"),
        &[
            "OldFogColor",
            "OldOptical",
            "OldSamples",
            "Original",
            "Background",
            "FrontLayer",
        ],
        &["DensityColor", "DensityDiagnostic"],
        &[s!("DensityCenterRadius"), s!("PeakDensity")],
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
    let controls = unsafe { FogDensityConstants::new(c, ep, EXTENT).unwrap() };
    let other = unsafe { FogDensityConstants::new(c, ep, EXTENT).unwrap() };
    let recipes = |baseline| {
        [
            PassRecipe::FogDensityBaseline(FogDensityRecipe {
                plan: ON,
                pass: PASS,
                shader: volume,
                constants: baseline,
            }),
            PassRecipe::FogDensityApply(FogDensityRecipe {
                plan: ON,
                pass: LOCAL,
                shader: &shader,
                constants: &controls,
            }),
        ]
    };
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, ep, density_plans(), &recipes(&other)) },
        Err(GraphError::InvalidRecipe(ON, LOCAL))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(c, ep, density_plans(), &recipes(&controls)).unwrap()
    };
    assert!(unsafe { graph.create_profiler(&[ON], 1) }.is_err());
    let mut rival = unsafe {
        GraphExecutor::attach_mixed(c, ep, density_plans(), &recipes(&controls)).unwrap()
    };
    let mut planner = fog::Planner::default();
    let mut chart = chart();
    // An actual partial layer inside the local sphere; another has the
    // complete local interval behind its near transparent endpoint.
    chart[2].front_depth = encoded(7.);
    chart[8].front_depth = encoded(2.);
    chart[8].front = [0.75, 0.25, 0.125, 0.5];
    chart[8].mask = [2., 1., 1., 0.];
    chart[8].original = [0.5, 0.375, 0.4375, chart[8].background[3]];
    // One centered bright/dark source toward the same known effective L.
    chart[7].background = [0., 64., 0.25, -0.];
    chart[7].original = chart[7].background;
    let sphere = density::Density {
        center: [0., 0., 8.],
        radius: 4.,
        peak: 0.12,
    };
    for (submission, sphere) in [
        (1, sphere),
        (
            2,
            density::Density {
                center: [0., 0., 2.],
                radius: 1.5,
                ..sphere
            },
        ),
        (
            3,
            density::Density {
                center: [0., 0., 80.],
                radius: 2.,
                ..sphere
            },
        ),
        (
            4,
            density::Density {
                center: [0.99, 0., 6.],
                radius: 1.,
                ..sphere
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
        let density::Action::Local(work) =
            density::select(global, Some(sphere), Some(proof)).unwrap()
        else {
            panic!("actual local source")
        };
        assert_eq!(&work.constants()[..128], &global_work.constants());
        assert_eq!(
            density::select(global, Some(density::Density { peak: 0., ..sphere }), None).unwrap(),
            density::Action::Fog(global_work)
        );
        assert_eq!(
            density::select(
                global,
                Some(density::Density {
                    peak: f32::from_bits(0x80000001),
                    ..sphere
                }),
                Some(proof)
            ),
            Err(fog::Error::InvalidSettings)
        );
        if submission == 1 {
            let mut sr_only = Sources::from_values(d, ep, submission, chart);
            let back = chart.map(|p| p.back);
            let t = texture(
                d,
                back.as_ptr().cast(),
                DXGI_FORMAT_R32_TYPELESS,
                D3D11_BIND_SHADER_RESOURCE.0 as u32,
                W * 4,
            );
            let mut srv = None;
            unsafe {
                d.CreateShaderResourceView(
                    &t,
                    Some(&D3D11_SHADER_RESOURCE_VIEW_DESC {
                        Format: DXGI_FORMAT_R32_FLOAT,
                        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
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
            sr_only.inputs[2] = Input {
                texture: t,
                srv: srv.unwrap(),
            };
            let sr_proof = evidence(&sr_only, frame.weather.geometry.stamp);
            let density::Action::Local(sr_work) =
                density::select(global, Some(sphere), Some(sr_proof)).unwrap()
            else {
                panic!("typed current SRV-only refusal case");
            };
            let sr_native = sr_only.inputs.each_ref().map(|v| FogDensityNativeInput {
                texture: &v.texture,
                srv: &v.srv,
            });
            assert_eq!(
                unsafe { other.update(c, ep, submission, sr_work, sr_native) },
                Err(FogDensityControlError::InvalidInputs)
            );
        }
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
        rejected(&mut graph, ep, submission, &arena, &rows);
        let native = source.inputs.each_ref().map(|v| FogDensityNativeInput {
            texture: &v.texture,
            srv: &v.srv,
        });
        unsafe {
            controls.update(c, ep, submission, work, native).unwrap();
        }
        let other_source = Sources::from_values(d, ep, submission, chart);
        let wrong = bindings(graph.plan(ON).unwrap(), &other_source, &arena, set);
        rejected(&mut graph, ep, submission, &arena, &wrong);
        let mut alias = rows.clone();
        let base = alias.iter().find(|r| r.id == ResourceId(0)).unwrap().source;
        alias
            .iter_mut()
            .find(|r| r.id == ResourceId(1))
            .unwrap()
            .source = base;
        rejected(&mut graph, ep, submission, &arena, &alias);
        dispatch(
            &mut graph,
            ep,
            submission,
            &arena,
            &rows,
            output_at(&arena, set, 3),
        );
        let rb = bindings(rival.plan(ON).unwrap(), &source, &arena, set);
        rejected(&mut rival, ep, submission, &arena, &rb);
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
            let want = density::evaluate(work, px, pixel, old[1][i], old[2][i]).unwrap();
            let composed = density::compose(old[0][i], want);
            for k in 0..4 {
                close(old[0][i][k], base.color[k], 3e-4);
                close(old[1][i][k], base.optical[k], 3e-4);
                close(old[2][i][k], base.diagnostic[k], 3e-5);
                close(result[i][k], composed[k], 6e-4);
                close(diag[i][k], want.diagnostic[k], 3e-4);
                if k < 3 {
                    assert!((0. ..=64.).contains(&result[i][k]));
                }
            }
            assert_eq!(result[i][3].to_bits(), old[0][i][3].to_bits());
            if want.delta == [0.; 3] {
                exact(&result[i..=i], &old[0][i..=i]);
            } else if result[i] != old[0][i] {
                changed += 1;
            }
            if diag[i][3] == 1. {
                assert!((0. ..=38.40001).contains(&diag[i][0]));
                assert!((0. ..=38.40001).contains(&diag[i][1]));
                if diag[i][2] == 0. {
                    assert_eq!(diag[i][1], 0.);
                } else if diag[i][2] == 1. {
                    assert_eq!(diag[i][0], 0.);
                } else {
                    assert!(diag[i][1] <= diag[i][0]);
                }
            }
        }
        match submission {
            1 => {
                assert!(changed > 0);
                assert!(diag[2][0] > diag[2][1] && diag[2][1] > 0. && diag[2][2] == 0.5);
                assert!(diag[8][0] > 0. && diag[8][1] == 0. && diag[8][2] == 0.5);
                assert_eq!(diag[3], [0.; 4]);
                exact(&result[3..=3], &old[0][3..=3]);
                assert!(result[7][0] > old[0][7][0] && result[7][1] < old[0][7][1]);
                assert_eq!(result[7][3].to_bits(), (-0.0f32).to_bits());
            }
            2 => {
                assert!(changed > 0);
                assert!(diag[3][1] > 0. && diag[3][0] == 0. && diag[3][2] == 1.);
            }
            3 => {
                assert_eq!(changed, 0);
                assert!(diag.iter().all(|v| *v == [0.; 4]));
                exact(&result, &old[0]);
            }
            4 => {
                assert!(diag[7][0] > 0. && diag[7][0] < 0.001);
                assert!(result[7][1] < old[0][7][1]);
            }
            _ => unreachable!(),
        }
        source.verify(d, c);
        planner.commit(global_work).unwrap();
        assert_eq!(snapshot(c), before);
    }
    // Zero local source deliberately runs the unmodified old fog path, not
    // the local graph or Original; whole-fog OFF is the only Original route.
    let source = Sources::from_values(d, ep, 5, chart);
    let f = make_frame(ep, 5);
    let proof = evidence(&source, f.weather.geometry.stamp);
    let g = planner.plan(true, f, Some(proof)).unwrap();
    let density::Action::Fog(work) = density::select(g, None, None).unwrap() else {
        panic!("literal old route")
    };
    unsafe {
        old_controls.update(c, ep, 5, &work.constants()).unwrap();
        old_graph
            .execute_frame(
                ON,
                ep,
                5,
                Some(&old_arena),
                &source.bindings(&old_arena, old_set),
            )
            .unwrap();
    }
    planner.commit(work).unwrap();
    assert_eq!(old_graph.issued_dispatches(), 5);
    assert_eq!(graph.issued_dispatches(), 8);
    let off_source = Sources::from_values(d, ep, 6, chart);
    let off = planner.plan(false, make_frame(ep, 6), None).unwrap();
    assert_eq!(
        density::select(off, Some(sphere), None).unwrap(),
        density::Action::Original
    );
    let old_local_output = read_at(d, c, &arena, set, 3);
    let off_rows = [off_source.input(0)];
    let receipt = unsafe { graph.execute_frame(OFF, ep, 6, None, &off_rows).unwrap() };
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&off_source.inputs[0].texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (8, 0));
    exact(&read_at(d, c, &arena, set, 3), &old_local_output);
    assert_eq!(snapshot(c), before);
}
