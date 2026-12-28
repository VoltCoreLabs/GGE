//! Sequential actual native cloud redistribution in the existing sparse
//! WARP fixture. The old pair and source evidence are reused verbatim.
use super::*;
use gge_gfx_d3d11::graph_executor::{CloudMultipleScatterConstants, CloudMultipleScatterRecipe};
use gge_shader_pack::{
    Layout, cloud::multiple_scatter, offline_manifest, verify_cloud_multiple_scatter_owned_bundle,
};
use std::io::Write;
const MULTIPLE: PassId = PassId(30);
fn compile_multiple(d: &ID3D11Device) -> ID3D11ComputeShader {
    let source = include_bytes!("../../../../shaders/cloud/cloud_multiple_scatter_cs.hlsl");
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("cloud_multiple_scatter_cs.hlsl"),
            None,
            None,
            s!("CSCloudMultipleScatter"),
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
        panic!("actual multiple-scatter FXC {e:?} {detail:?}");
    }
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    let layout = Layout::CloudMultipleScatterOwnedLab;
    // Fresh test-owned directory, using the existing native fixture's
    // exclusive path and exact two-file nonrecursive cleanup pattern.
    struct Bundle(std::path::PathBuf, &'static str);
    impl Drop for Bundle {
        fn drop(&mut self) {
            for name in [self.1, "manifest.json"] {
                let _ = std::fs::remove_file(self.0.join(name));
            }
            let _ = std::fs::remove_dir(&self.0);
        }
    }
    let [spec] = layout.specs() else {
        panic!("exactly one program")
    };
    let path = std::env::temp_dir().join(format!(
        "gge-cloud-multiple-scatter-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&path).unwrap();
    let bundle = Bundle(path, spec.file);
    std::fs::File::create_new(bundle.0.join(spec.file))
        .unwrap()
        .write_all(bytes)
        .unwrap();
    let manifest = offline_manifest(&bundle.0, layout).unwrap();
    std::fs::File::create_new(bundle.0.join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let checked = verify_cloud_multiple_scatter_owned_bundle(&bundle.0).unwrap();
    assert_eq!(&*checked, bytes);
    let mut raw = std::ptr::null_mut();
    unsafe {
        D3DReflect(
            checked.as_ptr().cast(),
            checked.len(),
            &ID3D11ShaderReflection::IID,
            &mut raw,
        )
        .unwrap()
    };
    assert!(!raw.is_null());
    let reflection = unsafe { ID3D11ShaderReflection::from_raw(raw) };
    let mut desc = D3D11_SHADER_DESC::default();
    unsafe { reflection.GetDesc(&mut desc).unwrap() };
    let reads = [
        "Background",
        "RayDepth",
        "OldComposite",
        "OldScatterT",
        "OldGeometry",
        "SingleComposite",
        "SingleScatterT",
        "SelfShadowDiagnostic",
    ];
    let writes = ["Composite", "ScatterT"];
    assert_eq!(
        (desc.Version, desc.ConstantBuffers, desc.BoundResources),
        (0x0005_0050, 1, (reads.len() + writes.len() + 1) as u32)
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
        unsafe { reflection.GetResourceBindingDesc(i, &mut b).unwrap() };
        assert_eq!(b.BindCount, 1);
        let name = unsafe { CStr::from_ptr(b.Name.as_ptr().cast()) }
            .to_str()
            .unwrap();
        assert!(seen.insert((b.Type.0, b.BindPoint)));
        match b.Type {
            D3D_SIT_CBUFFER => assert_eq!((b.BindPoint, name), (0, "CloudReference")),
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
            other => panic!("actual cloud redistribution binding {other:?}"),
        }
    }
    let cb = unsafe { reflection.GetConstantBufferByName(s!("CloudReference")) }.unwrap();
    let mut b = D3D11_SHADER_BUFFER_DESC::default();
    unsafe { cb.GetDesc(&mut b).unwrap() };
    assert_eq!((b.Size, b.Variables), (176, 11));
    for n in 0..b.Variables {
        let v = unsafe { cb.GetVariableByIndex(n) }.unwrap();
        let mut vd = D3D11_SHADER_VARIABLE_DESC::default();
        unsafe { v.GetDesc(&mut vd).unwrap() };
        assert_eq!((vd.StartOffset, vd.Size), (n * 16, 16));
    }
    let mut shader = None;
    unsafe {
        d.CreateComputeShader(&checked, None::<&ID3D11ClassLinkage>, Some(&mut shader))
            .unwrap()
    };
    shader.unwrap()
}
fn route(id: PlanId) -> CheckedExecutionPlan {
    let resources = [
        Domain::SceneLinearRec709,
        Domain::CloudRayDepth,
        Domain::CloudSelfShadowBaselineColor,
        Domain::CloudSelfShadowBaselineScatterT,
        Domain::CloudSelfShadowBaselineGeometry,
        Domain::CloudMultipleScatterSingleColor,
        Domain::CloudMultipleScatterSingleScatterT,
        Domain::CloudMultipleScatterSingleDiagnostic,
        Domain::SceneLinearRec709,
        Domain::CloudMultipleScatterScatterT,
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
            name: "literal native current unshadowed cloud",
            reads: &ports[..2],
            writes: &ports[2..5],
            after: &[],
            variants: Variants::only(on),
        },
        Pass {
            id: SHADOW_PASS,
            name: "literal native current single shadow",
            reads: &ports[..5],
            writes: &ports[5..8],
            after: &[],
            variants: Variants::only(on),
        },
        Pass {
            id: MULTIPLE,
            name: "bounded current isotropic redistribution",
            reads: &ports[..8],
            writes: &ports[8..],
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
        ([ResourceId(8)], Mode::Execute)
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
#[inline(never)]
pub(super) fn run(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    march: &ID3D11ComputeShader,
    sentinel: &Sentinel,
) {
    let mut arena = unsafe { OwnedResources::new(d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 8]).unwrap() else {
        panic!("actual redistribution output arena")
    };
    let ep = epoch(set.generation());
    let shadow = compile_self_shadow(d);
    let mult = compile_multiple(d);
    let controls = unsafe { CloudMultipleScatterConstants::new(c, ep, EXTENT).unwrap() };
    let other = unsafe { CloudMultipleScatterConstants::new(c, ep, EXTENT).unwrap() };
    let recipes = |baseline_holder| {
        [
            PassRecipe::CloudMultipleScatterBaseline(CloudMultipleScatterRecipe {
                plan: ON,
                pass: BASELINE,
                shader: march,
                constants: baseline_holder,
            }),
            PassRecipe::CloudMultipleScatterSingle(CloudMultipleScatterRecipe {
                plan: ON,
                pass: SHADOW_PASS,
                shader: &shadow,
                constants: &controls,
            }),
            PassRecipe::CloudMultipleScatter(CloudMultipleScatterRecipe {
                plan: ON,
                pass: MULTIPLE,
                shader: &mult,
                constants: &controls,
            }),
        ]
    };
    let plans = || vec![route(OFF), route(ON)];
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, ep, plans(), &recipes(&other)) },
        Err(GraphError::InvalidRecipe(ON, MULTIPLE))
    ));
    let mut graph =
        unsafe { GraphExecutor::attach_mixed(c, ep, plans(), &recipes(&controls)).unwrap() };
    assert!(unsafe { graph.create_profiler(&[ON], 1) }.is_err());
    let camera = temporal::Camera {
        origin: ORIGIN,
        right: [1., 0., 0.],
        up: [0., 0.8, -0.6],
        forward: [0., 0.6, 0.8],
        tan_half_fov: TAN,
    };
    let mut source = std::array::from_fn::<_, COUNT, _>(|i| [0.4 + i as f32 * 0.02, 0.6, 0.3, 0.5]);
    source[0][0] = f32::NAN;
    source[5][3] = f32::from_bits(0x8000_0000);
    source[6][3] = f32::from_bits(1);
    let mut rays = std::array::from_fn::<_, COUNT, _>(|i| {
        let r = camera.ray(EXTENT, [i as u32 % W, i as u32 / W]).unwrap();
        [r[0], r[1], r[2], 100000.]
    });
    rays[1] = [0., 0., 0., 100000.];
    rays[2][3] = 0.;
    rays[3][3] = 12.;
    let base = color(d, &source, 0);
    let ray = color(d, &rays, 0);
    let wrong = color(d, &rays, 0);
    let inputs = [&base, &ray];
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
            sun_radiance: [1., 0.5, 0.],
            ambient: [0.125, 0.25, 0.375],
            steps: 32,
            seed: SEED,
        },
        weather: weather::Blend::endpoint(weather::Profile::Storm),
    };
    for (submission, light, direct) in [
        (1, self_shadow::LightQuality::Low, true),
        (2, self_shadow::LightQuality::High, false),
        (3, self_shadow::LightQuality::High, true),
    ] {
        let mut params = params;
        let opaque = submission == 3;
        if opaque {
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
        let evidence = self_shadow::Inputs {
            generation: ep.resource_generation,
            submission,
            source: view(&base),
            rays: view(&ray),
        };
        assert!(matches!(
            multiple_scatter::select(false, current, light, f32::NAN, None).unwrap(),
            multiple_scatter::Action::Original
        ));
        let empty = temporal::CoveredFrame {
            frame: current.frame,
            coverage: weather::CoverageScale::new(0.).unwrap(),
        };
        assert!(matches!(
            multiple_scatter::select(true, empty, light, 0.5, None).unwrap(),
            multiple_scatter::Action::Original
        ));
        let prior = self_shadow::select(true, current, light, Some(evidence))
            .unwrap()
            .unwrap();
        assert!(
            matches!(multiple_scatter::select(true,current,light,-0.,Some(evidence)).unwrap(),multiple_scatter::Action::SingleShadow(v)if v==prior)
        );
        let multiple_scatter::Action::Multiple(work) =
            multiple_scatter::select(true, current, light, 0.5, Some(evidence)).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            &work.constants().unwrap()[..160],
            &prior.constants().unwrap()
        );
        let native = CloudSelfShadowNativeInputs {
            source: &base.texture,
            source_srv: &base.srv,
            rays: &ray.texture,
            rays_srv: &ray.srv,
        };
        let prefix = params.constants(EXTENT).unwrap();
        let old = old_march(d, c, march, inputs, &prefix);
        sentinel.verify(d, c);
        let rows = bindings(graph.plan(ON).unwrap(), inputs, &arena, set, ep, submission);
        assert!(matches!(
            unsafe { graph.execute_frame(ON, ep, submission, Some(&arena), &rows) },
            Err(GraphError::InvalidCloudSelfShadowControls(ON, MULTIPLE))
        ));
        unsafe { controls.update(c, ep, submission, work, native).unwrap() };
        if submission == 1 {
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
                Err(GraphError::InvalidCloudSelfShadowControls(ON, MULTIPLE))
            ));
            assert_eq!(graph.issued_dispatches(), 0);
        }
        let receipt =
            unsafe { graph.execute_frame(ON, ep, submission, Some(&arena), &rows) }.unwrap();
        assert_eq!(
            identity(receipt.exports().next().unwrap().texture()),
            identity(output_texture(&arena, set, 6))
        );
        let first = observed_at(d, c, &arena, set, 0);
        exact_outputs(&first, &old);
        let single = observed_at(d, c, &arena, set, 3);
        let mult = [
            read_color(d, c, output_texture(&arena, set, 6)),
            read_color(d, c, output_texture(&arena, set, 7)),
        ];
        let mut positive = 0;
        let mut unchanged = 0;
        let mut no_room = 0;
        let mut no_sun_with_loss = 0;
        let mut malformed_witness = None;
        for i in 0..COUNT {
            let r = Ray {
                direction: [rays[i][0], rays[i][1], rays[i][2]],
                opaque_distance: rays[i][3],
            };
            let prior_expected = self_shadow::pixel(prior, r, source[i]).unwrap();
            let native = multiple_scatter::NativeReference {
                unshadowed_color: first[0][i],
                unshadowed_scatter_t: first[1][i],
                geometry: first[2][i],
                single_color: single[0][i],
                single_scatter_t: single[1][i],
                diagnostic: single[2][i],
            };
            let expected = multiple_scatter::pixel(work, r, source[i], native);
            for k in 0..4 {
                close(single[0][i][k], prior_expected.sample.color[k], 3e-5);
                close(single[2][i][k], prior_expected.diagnostic[k], 3e-5);
                close(mult[0][i][k], expected.color[k], 4e-5);
                close(mult[1][i][k], expected.scatter_t[k], 4e-5);
                if k < 3 {
                    close(single[1][i][k], prior_expected.sample.scatter[k], 3e-5);
                    assert!(mult[0][i][k] >= single[0][i][k] && mult[0][i][k] <= first[0][i][k]);
                    assert!(mult[1][i][k] >= single[1][i][k] && mult[1][i][k] <= first[1][i][k]);
                    if first[1][i][k] <= single[1][i][k] {
                        no_room += 1;
                    }
                    if params.cloud.sun_radiance[k] == 0. && single[2][i][2] > 0. {
                        no_sun_with_loss += 1;
                    }
                    if params.cloud.sun_radiance[k] == 0.
                        || single[2][i][2] == 0.
                        || first[1][i][k] <= single[1][i][k]
                    {
                        assert_eq!(mult[0][i][k].to_bits(), single[0][i][k].to_bits());
                        assert_eq!(mult[1][i][k].to_bits(), single[1][i][k].to_bits());
                        unchanged += 1;
                    } else if mult[1][i][k] > single[1][i][k] {
                        positive += 1;
                        malformed_witness.get_or_insert((r, source[i], native));
                    } else {
                        assert_eq!(mult[0][i][k].to_bits(), single[0][i][k].to_bits());
                        assert_eq!(mult[1][i][k].to_bits(), single[1][i][k].to_bits());
                    }
                }
            }
            close(single[1][i][3], prior_expected.sample.transmittance, 3e-5);
            assert_eq!(mult[1][i][3].to_bits(), single[1][i][3].to_bits());
            assert_eq!(mult[0][i][3].to_bits(), single[0][i][3].to_bits());
            assert_eq!(single[1][i][3].to_bits(), first[1][i][3].to_bits());
            assert_eq!(single[0][i][3].to_bits(), first[0][i][3].to_bits());
            if opaque && i >= 4 {
                assert_eq!(single[2][i], [32., light.steps() as f32, 1., 1.]);
                for k in 0..3 {
                    assert_eq!(single[1][i][k].to_bits(), params.cloud.ambient[k].to_bits());
                    assert!(mult[1][i][k] > single[1][i][k]);
                }
            }
        }
        assert_eq!(positive > 0, direct);
        assert!(unchanged > 0 && no_room > 0);
        if submission == 1 {
            assert!(no_sun_with_loss > 0);
        }
        if let Some((r, source, native)) = malformed_witness {
            // Impossible malformed native writer tuple: independent oracle-only
            // witnessed from actual current output, not falsely retagged input.
            let mut bad = native;
            bad.diagnostic[1] = 1.;
            let refused = multiple_scatter::pixel(work, r, source, bad);
            assert_eq!(refused.candidate, [0.; 3]);
            assert_eq!(
                refused.color.map(|x| (x as f32).to_bits()),
                native.single_color.map(f32::to_bits)
            );
            assert_eq!(
                refused.scatter_t.map(|x| (x as f32).to_bits()),
                native.single_scatter_t.map(f32::to_bits)
            );
            // Negative raw subnormal must never be treated as zero by the
            // nonnegative actual-output gate, regardless of FP comparison.
            let mut bad = native;
            bad.single_scatter_t[0] = f32::from_bits(0x8000_0001);
            let refused = multiple_scatter::pixel(work, r, source, bad);
            assert_eq!(refused.candidate, [0.; 3]);
        }
        sentinel.verify(d, c);
        println!(
            "owned cloud redistribution actual native positive={positive} raw_no_contribution={unchanged} no_room={no_room} zero_sun_with_loss={no_sun_with_loss}"
        );
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (9, 0));
    let before = [
        read_color(d, c, output_texture(&arena, set, 6)),
        read_color(d, c, output_texture(&arena, set, 7)),
    ];
    let off_rows = [binding(&base, 0, ep, 4)];
    let receipt = unsafe { graph.execute_frame(OFF, ep, 4, None, &off_rows) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&base.texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (9, 0));
    exact(
        &read_color(d, c, output_texture(&arena, set, 6)),
        &before[0],
    );
    exact(
        &read_color(d, c, output_texture(&arena, set, 7)),
        &before[1],
    );
    exact(&read_color(d, c, &base.texture), &source);
    exact(&read_color(d, c, &ray.texture), &rays);
    sentinel.verify(d, c);
}
