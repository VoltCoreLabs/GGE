//! Added real cloud self-shadow dispatch to the existing native sparse G08 fixture.
#[path = "multiple_scatter.rs"]
mod multiple_scatter_fixture;
use super::*;
use gge_gfx_d3d11::graph_executor::{
    CloudSelfShadowConstants, CloudSelfShadowNativeInputs, CloudSelfShadowRecipe,
};
use gge_shader_pack::{
    cloud::{Ray, Settings, self_shadow, temporal, weather},
    preview::{View, ViewFormat},
};
fn compile_self_shadow(d: &ID3D11Device) -> ID3D11ComputeShader {
    let source = include_bytes!("../../../../shaders/cloud/cloud_self_shadow_cs.hlsl");
    let entry = s!("CSCloudSelfShadow");
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("cloud_self_shadow_cs.hlsl"),
            None,
            None,
            entry,
            s!("cs_5_0"),
            D3DCOMPILE_ENABLE_STRICTNESS
                | D3DCOMPILE_OPTIMIZATION_LEVEL3
                | D3DCOMPILE_WARNINGS_ARE_ERRORS,
            0,
            &mut code,
            Some(&mut diagnostic),
        )
    };
    if let Err(e) = result {
        let detail = diagnostic.map(|b| unsafe {
            String::from_utf8_lossy(std::slice::from_raw_parts(
                b.GetBufferPointer().cast::<u8>(),
                b.GetBufferSize(),
            ))
            .into_owned()
        });
        panic!("actual self-shadow G08 FXC {entry:?}: {e:?} {detail:?}");
    }
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    let mut raw = std::ptr::null_mut();
    unsafe {
        D3DReflect(
            bytes.as_ptr().cast(),
            bytes.len(),
            &ID3D11ShaderReflection::IID,
            &mut raw,
        )
        .unwrap();
    }
    assert!(!raw.is_null());
    let reflection = unsafe { ID3D11ShaderReflection::from_raw(raw) };
    let mut desc = D3D11_SHADER_DESC::default();
    unsafe {
        reflection.GetDesc(&mut desc).unwrap();
    }
    let reads = [
        "Background",
        "RayDepth",
        "OldComposite",
        "OldScatterT",
        "OldGeometry",
    ];
    let writes = ["Composite", "ScatterT", "SelfShadowDiagnostic"];
    let cb_count = 1u32;
    assert_eq!(
        (desc.Version, desc.ConstantBuffers, desc.BoundResources),
        (
            0x0005_0050,
            cb_count,
            (reads.len() + writes.len()) as u32 + cb_count
        )
    );
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { reflection.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        64
    );
    assert_eq!([x, y, z], [8, 8, 1]);
    let mut seen = std::collections::HashSet::new();
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            reflection.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        assert_eq!(b.BindCount, 1);
        let name = unsafe { CStr::from_ptr(b.Name.as_ptr().cast()) }
            .to_str()
            .unwrap();
        assert!(seen.insert((b.Type.0, b.BindPoint)));
        match b.Type {
            D3D_SIT_CBUFFER => {
                assert_eq!(b.BindPoint, 0);
                assert_eq!(name, "CloudReference");
            }
            D3D_SIT_TEXTURE => {
                assert_eq!(name, reads[b.BindPoint as usize]);
                assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
                assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
            }
            D3D_SIT_UAV_RWTYPED => {
                assert_eq!(name, writes[b.BindPoint as usize]);
                assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
                assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
            }
            other => panic!("unexpected native cloud binding {other:?}"),
        }
    }
    {
        let (size, variables) = (160u32, 10u32);
        let cb = unsafe { reflection.GetConstantBufferByName(s!("CloudReference")) }.unwrap();
        let mut d = D3D11_SHADER_BUFFER_DESC::default();
        unsafe {
            cb.GetDesc(&mut d).unwrap();
        }
        assert_eq!((d.Size, d.Variables), (size, variables));
        for n in 0..variables {
            let v = unsafe { cb.GetVariableByIndex(n) }.unwrap();
            let mut vd = D3D11_SHADER_VARIABLE_DESC::default();
            unsafe {
                v.GetDesc(&mut vd).unwrap();
            }
            assert_eq!((vd.StartOffset, vd.Size), (n * 16, 16));
        }
    }
    let mut shader = None;
    unsafe {
        d.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut shader))
            .unwrap();
    }
    shader.unwrap()
}

const BASELINE: PassId = PassId(10);
const SHADOW_PASS: PassId = PassId(20);
fn route(id: PlanId) -> CheckedExecutionPlan {
    let resources = [
        Domain::SceneLinearRec709,
        Domain::CloudRayDepth,
        Domain::CloudSelfShadowBaselineColor,
        Domain::CloudSelfShadowBaselineScatterT,
        Domain::CloudSelfShadowBaselineGeometry,
        Domain::SceneLinearRec709,
        Domain::CloudSelfShadowScatterT,
        Domain::CloudSelfShadowDiagnostic,
    ]
    .map(shape)
    .into_iter()
    .enumerate()
    .map(|(i, shape)| Resource {
        id: ResourceId(i as u16),
        shape,
        storage: if i < 2 {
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
            id: BASELINE,
            name: "actual unchanged current native cloud baseline",
            reads: &ports[..2],
            writes: &ports[2..5],
            after: &[],
            variants: Variants::only(on),
        },
        Pass {
            id: SHADOW_PASS,
            name: "owned G08 cloud volumetric self-shadow",
            reads: &ports[..5],
            writes: &ports[5..],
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
        ([ResourceId(5)], Mode::Execute)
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
fn plans() -> Vec<CheckedExecutionPlan> {
    vec![route(OFF), route(ON)]
}

fn view(input: &Input) -> View {
    View {
        resource: NonZeroU64::new(identity(&input.texture) as u64).unwrap(),
        format: ViewFormat::Rgba32Float,
        extent: EXTENT,
        samples: 1,
        mip_level: 0,
        array_slice: 0,
    }
}
fn binding(input: &Input, id: u16, ep: GraphEpoch, submission: u64) -> NativeBinding<'_> {
    NativeBinding {
        id: ResourceId(id),
        declared_backing: Some(u64::from(id) + 11),
        source: Source::Input {
            texture: &input.texture,
            srv: &input.srv,
            producer_epoch: ep,
            producer_submission: submission,
        },
    }
}
fn bindings<'a>(
    plan: &CheckedExecutionPlan,
    inputs: [&'a Input; 2],
    arena: &OwnedResources,
    set: ResourceSet,
    ep: GraphEpoch,
    submission: u64,
) -> Vec<NativeBinding<'a>> {
    plan.resources()
        .iter()
        .map(|p| {
            let id = p.resource.id.0;
            if id < 2 {
                binding(inputs[id as usize], id, ep, submission)
            } else {
                NativeBinding {
                    id: ResourceId(id),
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: arena.ticket(set, usize::from(id - 2)).unwrap(),
                    },
                }
            }
        })
        .collect()
}
fn old_march(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    march: &ID3D11ComputeShader,
    inputs: [&Input; 2],
    wire: &[u8; 144],
) -> [Vec<[f32; 4]>; 3] {
    let out = std::array::from_fn::<_, 3, _>(|_| {
        color(d, &[[0.; 4]; COUNT], D3D11_BIND_UNORDERED_ACCESS.0 as u32)
    });
    let cb = buffer(d, 144, D3D11_BIND_CONSTANT_BUFFER.0 as u32, false);
    unsafe {
        c.UpdateSubresource(&cb, 0, None, wire.as_ptr().cast(), 0, 0);
    }
    let reads = inputs.map(|v| Some(v.srv.clone()));
    let writes = out.each_ref().map(|t| Some(uav(d, t)));
    let constants = [Some(cb)];
    let pass = Compute {
        shader: Shader {
            shader: march,
            classes: &[],
        },
        bindings: Bindings {
            constants: Range {
                start: 0,
                values: &constants,
            },
            reads: Range {
                start: 0,
                values: &reads,
            },
            samplers: Range::default(),
        },
        outputs: Range {
            start: 0,
            values: &writes,
        },
        groups: [1, 1, 1],
    };
    {
        let mut scope = unsafe { PassScope::attach(c).unwrap() };
        assert_eq!(
            unsafe { scope.with_compute(true, &pass, |op| op.dispatch()) },
            Ok(PassOutcome::Executed(()))
        );
    }
    out.each_ref().map(|v| read_color(d, c, &v.texture))
}
fn output_texture(arena: &OwnedResources, set: ResourceSet, slot: usize) -> &ID3D11Texture2D {
    let NativeView::Texture { texture, .. } =
        arena.view(arena.ticket(set, slot).unwrap()).unwrap().native
    else {
        panic!("actual self-shadow texture")
    };
    texture
}
fn observed_at(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    arena: &OwnedResources,
    set: ResourceSet,
    start: usize,
) -> [Vec<[f32; 4]>; 3] {
    std::array::from_fn(|i| read_color(d, c, output_texture(arena, set, start + i)))
}
#[inline(never)]
fn run_single(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    march: &ID3D11ComputeShader,
    sentinel: &Sentinel,
) {
    let mut arena = unsafe { OwnedResources::new(d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 6]).unwrap() else {
        panic!("self-shadow output arena")
    };
    let ep = epoch(set.generation());
    let shader = compile_self_shadow(d);
    let controls = unsafe { CloudSelfShadowConstants::new(c, ep, EXTENT).unwrap() };
    let recipes = |baseline_holder| {
        [
            PassRecipe::CloudSelfShadowBaseline(CloudSelfShadowRecipe {
                plan: ON,
                pass: BASELINE,
                shader: march,
                constants: baseline_holder,
            }),
            PassRecipe::CloudSelfShadow(CloudSelfShadowRecipe {
                plan: ON,
                pass: SHADOW_PASS,
                shader: &shader,
                constants: &controls,
            }),
        ]
    };
    let other = unsafe { CloudSelfShadowConstants::new(c, ep, EXTENT).unwrap() };
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, ep, plans(), &recipes(&other)) },
        Err(GraphError::InvalidRecipe(ON, SHADOW_PASS))
    ));
    let mut graph =
        unsafe { GraphExecutor::attach_mixed(c, ep, plans(), &recipes(&controls)).unwrap() };
    assert!(unsafe { graph.create_profiler(&[ON], 1) }.is_err());
    let mut rival =
        unsafe { GraphExecutor::attach_mixed(c, ep, plans(), &recipes(&controls)).unwrap() };

    let camera = temporal::Camera {
        origin: ORIGIN,
        right: [1., 0., 0.],
        up: [0., 0.8, -0.6],
        forward: [0., 0.6, 0.8],
        tan_half_fov: TAN,
    };
    let mut source = std::array::from_fn::<_, COUNT, _>(|i| [0.4 + i as f32 * 0.02, 0.6, 0.3, 0.5]);
    source[0][0] = f32::NAN;
    let mut rays = std::array::from_fn::<_, COUNT, _>(|i| {
        let r = camera.ray(EXTENT, [i as u32 % W, i as u32 / W]).unwrap();
        [r[0], r[1], r[2], 100000.]
    });
    rays[1] = [0., 0., 0., 100000.];
    rays[2][3] = 0.;
    rays[3][3] = 12.;
    let base = color(d, &source, 0);
    let ray = color(d, &rays, 0);
    let inputs = [&base, &ray];
    let wrong = color(d, &rays, 0);
    let params = weather::Parameters {
        cloud: Settings {
            origin: ORIGIN,
            time_seconds: 3.,
            box_min: LOW,
            box_max: HIGH,
            extinction_per_meter: EXTINCTION,
            variation: VARIATION,
            wind: [WIND[0], WIND[2]],
            noise_scale: SCALE,
            sun_direction: SUN,
            anisotropy: 0.,
            sun_radiance: [1., 0.5, 0.25],
            ambient: [0.125, 0.25, 0.375],
            steps: 32,
            seed: SEED,
        },
        weather: weather::Blend::endpoint(weather::Profile::Storm),
    };
    for (submission, light, direct) in [
        (1, self_shadow::LightQuality::High, true),
        (2, self_shadow::LightQuality::Low, true),
        (3, self_shadow::LightQuality::Low, false),
        (4, self_shadow::LightQuality::High, true),
    ] {
        let mut params = params;
        let opaque_shadow = submission == 4;
        if opaque_shadow {
            // Legitimate finite controls: the camera is inside a very dense
            // volume. Its first full-ray midpoint is already optically thick;
            // the actual forward light path is also opaque. Tiny positive
            // ambient is smaller than one ULP of the old direct scatter.
            params.cloud.box_min = [-100000.; 3];
            params.cloud.box_max = [100000.; 3];
            params.cloud.extinction_per_meter = 1.;
            params.cloud.variation = 0.;
            params.cloud.noise_scale = 1e-5;
            params.cloud.sun_radiance = [1000.; 3];
            params.cloud.ambient = [1e-8, 2e-8, 4e-8];
        }
        if !direct {
            params.cloud.sun_radiance = [0.; 3];
        }
        let current = temporal::CoveredFrame::full(temporal::Frame {
            generation: ep.resource_generation,
            sequence: submission,
            extent: EXTENT,
            camera,
            params,
            quality: temporal::Quality::Balanced,
            cut: false,
        });
        assert!(
            self_shadow::select(false, current, light, None)
                .unwrap()
                .is_none()
        );
        let empty = temporal::CoveredFrame {
            frame: current.frame,
            coverage: weather::CoverageScale::new(0.).unwrap(),
        };
        assert!(
            self_shadow::select(true, empty, light, None)
                .unwrap()
                .is_none()
        );
        let evidence = self_shadow::Inputs {
            generation: ep.resource_generation,
            submission,
            source: view(&base),
            rays: view(&ray),
        };
        let work = self_shadow::select(true, current, light, Some(evidence))
            .unwrap()
            .unwrap();
        let native = CloudSelfShadowNativeInputs {
            source: &base.texture,
            source_srv: &base.srv,
            rays: &ray.texture,
            rays_srv: &ray.srv,
        };
        let prefix = params.constants(EXTENT).unwrap();
        assert_eq!(&work.constants().unwrap()[..144], &prefix);
        let old = old_march(d, c, march, inputs, &prefix);
        sentinel.verify(d, c);
        let rows = bindings(graph.plan(ON).unwrap(), inputs, &arena, set, ep, submission);
        assert!(matches!(
            unsafe { graph.execute_frame(ON, ep, submission, Some(&arena), &rows) },
            Err(GraphError::InvalidCloudSelfShadowControls(ON, SHADOW_PASS))
        ));
        unsafe {
            controls.update(c, ep, submission, work, native).unwrap();
        }
        let foreign = bindings(
            graph.plan(ON).unwrap(),
            [&base, &wrong],
            &arena,
            set,
            ep,
            submission,
        );
        assert!(matches!(
            unsafe { graph.execute_frame(ON, ep, submission, Some(&arena), &foreign) },
            Err(GraphError::InvalidCloudSelfShadowControls(ON, SHADOW_PASS))
        ));
        let receipt = unsafe {
            graph
                .execute_frame(ON, ep, submission, Some(&arena), &rows)
                .unwrap()
        };
        assert_eq!(
            identity(receipt.exports().next().unwrap().texture()),
            identity(output_texture(&arena, set, 3))
        );
        let rb = bindings(rival.plan(ON).unwrap(), inputs, &arena, set, ep, submission);
        assert!(matches!(
            unsafe { rival.execute_frame(ON, ep, submission, Some(&arena), &rb) },
            Err(GraphError::InvalidCloudSelfShadowControls(ON, SHADOW_PASS))
        ));
        let baseline = observed_at(d, c, &arena, set, 0);
        exact_outputs(&baseline, &old);
        let actual = observed_at(d, c, &arena, set, 3);
        let mut positive = 0u32;
        for i in 0..COUNT {
            let r = Ray {
                direction: [rays[i][0], rays[i][1], rays[i][2]],
                opaque_distance: rays[i][3],
            };
            let want = self_shadow::pixel(work, r, source[i]).unwrap();
            for k in 0..4 {
                close(actual[0][i][k], want.sample.color[k], 3e-5);
                close(actual[2][i][k], want.diagnostic[k], 3e-5);
                if k < 3 {
                    close(actual[1][i][k], want.sample.scatter[k], 3e-5);
                    assert!(actual[1][i][k] <= old[1][i][k]);
                    assert!(
                        actual[1][i][k]
                            >= (actual[2][i][3] * params.cloud.ambient[k]).min(old[1][i][k])
                    );
                    assert!(actual[0][i][k] <= old[0][i][k]);
                }
            }
            close(actual[1][i][3], want.sample.transmittance, 3e-5);
            assert_eq!(actual[1][i][3].to_bits(), old[1][i][3].to_bits());
            assert_eq!(actual[0][i][3].to_bits(), old[0][i][3].to_bits());
            assert!(
                actual[2][i][0] <= 32. && actual[2][i][1] <= actual[2][i][0] * light.steps() as f32
            );
            assert!(actual[2][i][2] >= 0. && actual[2][i][2] <= actual[2][i][3]);
            if actual[2][i][2] > 0. {
                assert!(direct && actual[2][i][1] > 0. && actual[1][i][0] < old[1][i][0]);
                positive += 1;
            } else {
                exact(&actual[0][i..=i], &old[0][i..=i]);
                exact(&actual[1][i..=i], &old[1][i..=i]);
            }
            if !direct {
                assert_eq!(actual[2][i][1], 0.);
            }
            if opaque_shadow && i >= 4 {
                // A genuinely saturated current direct-loss sample retains the
                // raw positive ambient even though it was below a direct ULP.
                assert_eq!(actual[2][i], [32., light.steps() as f32, 1., 1.]);
                assert_eq!(actual[1][i][3].to_bits(), 0f32.to_bits());
                for k in 0..3 {
                    assert!(old[1][i][k] > 1.);
                    assert_eq!(actual[1][i][k].to_bits(), params.cloud.ambient[k].to_bits());
                    assert_eq!(actual[0][i][k].to_bits(), params.cloud.ambient[k].to_bits());
                }
            }
        }
        assert_eq!(positive > 0, direct);
        assert_eq!(actual[2][0..3], [[0.; 4]; 3]);
        assert!(actual[2][3][0] > 0.);
        sentinel.verify(d, c);
    }
    let off_rows = [binding(&base, 0, ep, 5)];
    let before_baseline = observed_at(d, c, &arena, set, 0);
    let before = observed_at(d, c, &arena, set, 3);
    let receipt = unsafe { graph.execute_frame(OFF, ep, 5, None, &off_rows).unwrap() };
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&base.texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (8, 0));
    exact_outputs(&observed_at(d, c, &arena, set, 0), &before_baseline);
    exact_outputs(&observed_at(d, c, &arena, set, 3), &before);
    exact(&read_color(d, c, &base.texture), &source);
    exact(&read_color(d, c, &ray.texture), &rays);
    sentinel.verify(d, c);
}

/// Keep the existing named native fixture and both large native helper
/// frames sequential, not nested, preserving the original single-shadow body.
pub(super) fn run(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    march: &ID3D11ComputeShader,
    sentinel: &Sentinel,
) {
    run_single(d, c, march, sentinel);
    multiple_scatter_fixture::run(d, c, march, sentinel);
}
