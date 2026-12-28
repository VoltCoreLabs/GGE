//! Sequential actual native explicitly sunless sky + authored solar disk.
//! No new named test, inferred source, physical calibration or game claim.
use super::*;
use gge_gfx_d3d11::graph_executor::{
    SolarDiskConstants, SolarDiskControlError, SolarDiskNativeInput, SolarDiskRecipe,
};
use gge_shader_pack::{
    Layout, offline_manifest, verify_weather_solar_disk_owned_bundle, weather_light::sun_disk,
};

const DISK: PassId = PassId(20);
fn compile_disk(d: &ID3D11Device) -> ID3D11ComputeShader {
    let source = include_bytes!("../../../../shaders/weather/weather_solar_disk_cs.hlsl");
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("weather_solar_disk_cs.hlsl"),
            None,
            None,
            s!("CSWeatherSolarDisk"),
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
        panic!("actual solar-disk FXC {e:?} {detail:?}");
    }
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    let layout = Layout::WeatherSolarDiskOwnedLab;
    // Existing native fixture pattern: fresh exclusive owned directory,
    // exact two fresh files and nonrecursive scoped cleanup.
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
        "gge-weather-solar-disk-{}-{}",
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
    let checked = verify_weather_solar_disk_owned_bundle(&bundle.0).unwrap();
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
        "LinearBase",
        "OwnedDirect",
        "OwnedAmbient",
        "OwnedBoundarySky",
        "SurfaceMask",
        "DeviceDepth",
        "OwnedSkyRay",
        "AtmosphereReference",
        "AtmosphereDiagnostic",
    ];
    let writes = ["WeatherColor"];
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
            D3D_SIT_CBUFFER => assert_eq!((b.BindPoint, name), (0, "WeatherLight")),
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
            other => panic!("actual solar disk binding {other:?}"),
        }
    }
    let cb = unsafe { reflection.GetConstantBufferByName(s!("WeatherLight")) }.unwrap();
    let mut b = D3D11_SHADER_BUFFER_DESC::default();
    unsafe { cb.GetDesc(&mut b).unwrap() };
    assert_eq!((b.Size, b.Variables), (144, 9));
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
        Domain::WeatherDirect,
        Domain::WeatherAmbient,
        Domain::WeatherSunlessBoundary,
        Domain::WeatherSurfaceMask,
        Domain::WeatherDeviceDepth,
        Domain::WeatherSolarDiskReferenceColor,
        Domain::WeatherSolarDiskReferenceDiagnostic,
        Domain::WeatherSkyRay,
        Domain::SceneLinearRec709,
    ]
    .map(shape)
    .into_iter()
    .enumerate()
    .map(|(i, shape)| Resource {
        id: ResourceId(i as u16),
        shape,
        storage: if i < 6 || i == 8 {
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
    let mut read = ports[..6].to_vec();
    read.push(ports[8]);
    let mut second = read.clone();
    second.extend_from_slice(&ports[6..8]);
    let on = Variant::new(1).unwrap();
    let variant = if id == OFF {
        Variant::new(0).unwrap()
    } else {
        on
    };
    let passes = [
        Pass {
            id: PASS,
            name: "literal native old atmosphere reference",
            reads: &read,
            writes: &ports[6..8],
            after: &[],
            variants: Variants::only(on),
        },
        Pass {
            id: DISK,
            name: "explicit current sunless sky disk",
            reads: &second,
            writes: &ports[9..10],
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
fn rows<'a>(
    plan: &CheckedExecutionPlan,
    source: &'a Sources,
    ray: &'a Input,
    arena: &OwnedResources,
    set: ResourceSet,
    ep: GraphEpoch,
    submission: u64,
) -> Vec<NativeBinding<'a>> {
    plan.resources()
        .iter()
        .map(|p| match p.resource.id.0 {
            i @ 0..=5 => source.input(i as usize, ep, submission),
            8 => NativeBinding {
                id: ResourceId(8),
                declared_backing: Some(19),
                source: Source::Input {
                    texture: &ray.texture,
                    srv: &ray.srv,
                    producer_epoch: ep,
                    producer_submission: submission,
                },
            },
            i @ 6..=7 => NativeBinding {
                id: ResourceId(i),
                declared_backing: None,
                source: Source::Arena {
                    ticket: arena.ticket(set, usize::from(i - 6)).unwrap(),
                },
            },
            9 => NativeBinding {
                id: ResourceId(9),
                declared_backing: None,
                source: Source::Arena {
                    ticket: arena.ticket(set, 2).unwrap(),
                },
            },
            _ => panic!("closed current disk resource"),
        })
        .collect()
}
fn output(arena: &OwnedResources, set: ResourceSet) -> &ID3D11Texture2D {
    match arena.view(arena.ticket(set, 2).unwrap()).unwrap().native {
        NativeView::Texture { texture, .. } => texture,
        _ => panic!("actual native disk output"),
    }
}
fn authored_ray(sun: [f32; 3], angle: f64, coverage: f32) -> [f32; 4] {
    // At night explicitly keep a valid upper-hemisphere sky ray, not a
    // malformed downward ray. Otherwise rotate the actual owned sun vector
    // about a horizontal tangent to preserve the visible sky hemisphere.
    if sun[1] < 0. {
        return [0., 1., 0., coverage];
    }
    let s = sun.map(f64::from);
    let length = s.iter().map(|x| x * x).sum::<f64>().sqrt();
    let s = s.map(|x| x / length);
    let horizontal = (s[0] * s[0] + s[2] * s[2]).sqrt();
    assert!(horizontal > 0.1);
    let tangent = [-s[2] / horizontal, 0., s[0] / horizontal];
    let (si, co) = angle.sin_cos();
    let v: [f32; 3] = std::array::from_fn(|i| (s[i] * co + tangent[i] * si) as f32);
    [v[0], v[1], v[2], coverage]
}
fn proof(old: wl::AtmosphereInputs) -> sun_disk::SunlessInputs {
    sun_disk::SunlessInputs {
        atmosphere: old,
        original: sun_disk::SunlessProof {
            stamp: old.base.base.stamp,
            role: sun_disk::SunlessRole::OriginalVisibleSkyAndResidual,
            view: old.base.base.view,
        },
        boundary: sun_disk::SunlessProof {
            stamp: old.base.sky.stamp,
            role: sun_disk::SunlessRole::BoundaryContribution,
            view: old.base.sky.view,
        },
    }
}
#[inline(never)]
pub(super) fn run() {
    let (d, c) = device();
    let mut values = chart();
    // Entire explicit original sky and its boundary contribution are authored
    // without any disk, including the independent additive residual.
    let boundary = Pixel {
        base: [0.6, 0.8, 1., 0.5],
        direct: [0.; 4],
        ambient: [0.; 4],
        sky: [0.12, 0.16, 0.25, 0.],
        mask: [0., 1., 1., 0.],
        depth: 1.,
        class: 2,
        base_valid: true,
    };
    for i in [1, 2, 5, 8, 9, 10] {
        values[i] = boundary;
    }
    values[9].base[3] = f32::from_bits(0x8000_0000);
    values[10].base[0] = 64.;
    let source = Sources::with_values(&d, values);
    source.verify(&d, &c);
    let mut arena = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 3]).unwrap() else {
        panic!()
    };
    let ep = epoch(set.generation());
    let (old_shader, _) = shader_for(&d, true);
    let shader = compile_disk(&d);
    let controls = unsafe { SolarDiskConstants::new(&c, ep, EXTENT).unwrap() };
    let other = unsafe { SolarDiskConstants::new(&c, ep, EXTENT).unwrap() };
    let recipes = |old_holder| {
        [
            PassRecipe::WeatherSolarDiskBaseline(SolarDiskRecipe {
                plan: ON,
                pass: PASS,
                shader: &old_shader,
                constants: old_holder,
            }),
            PassRecipe::WeatherSolarDisk(SolarDiskRecipe {
                plan: ON,
                pass: DISK,
                shader: &shader,
                constants: &controls,
            }),
        ]
    };
    let plans = || vec![route(OFF), route(ON)];
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, ep, plans(), &recipes(&other)) },
        Err(GraphError::InvalidRecipe(ON, DISK))
    ));
    let mut graph =
        unsafe { GraphExecutor::attach_mixed(&c, ep, plans(), &recipes(&controls)).unwrap() };
    assert!(unsafe { graph.create_profiler(&[ON], 1) }.is_err());
    let state = sentinel(&d, &c, &shader);
    unsafe {
        c.CSSetShaderResources(8, Some(&[Some(source.inputs[0].srv.clone())]));
    }
    let slot = || {
        let mut s = [None];
        unsafe {
            c.CSGetShaderResources(8, Some(&mut s));
        }
        s[0].as_ref().map(identity)
    };
    let before = slot();
    let mut planner = wl::AtmospherePlanner::default();
    let settings = sun_disk::Settings {
        radiance: [3., 1., 0.],
        angular_radius_rad: 0.01,
        edge_feather_rad: 0.002,
    };
    let mut prior_full = None;
    for (submission, clock, phase, density, near) in [
        (1, 1, SolarPhase::Day, 0., false),
        (2, 2, SolarPhase::Day, 1., false),
        (3, 202, SolarPhase::Sunset, 1., true),
        (4, 204, SolarPhase::Sunset, 1., false),
        (5, 404, SolarPhase::Night, 1., false),
    ] {
        let mut f = frame(
            ep,
            submission,
            clock,
            Intent {
                enabled: true,
                weather: Weather::Clear,
                phase,
            },
        );
        if near {
            f.solar_ns = (17 * 3600 + 58 * 60) * SECOND_NS;
        }
        let atmosphere = wl::AtmosphereSettings {
            to_sun: wl::authored_sun_direction(f.solar_ns).unwrap(),
            rayleigh_density: density,
            sun_irradiance: [3.1, 2.7, 2.2],
            mie_density: 0.65 * density,
            ambient_radiance: [0.25, 0.35, 0.55],
        };
        let center = authored_ray(atmosphere.to_sun, 0., 1.);
        let mut rays = [[0.; 4]; COUNT];
        rays[1] = center;
        rays[2] = authored_ray(
            atmosphere.to_sun,
            f64::from(settings.angular_radius_rad),
            1.,
        );
        rays[5] = authored_ray(
            atmosphere.to_sun,
            f64::from(settings.angular_radius_rad + 2. * settings.edge_feather_rad),
            1.,
        );
        rays[8] = authored_ray(atmosphere.to_sun, 0., 0.5);
        rays[10] = center;
        rays[0] = center; // geometry, forbidden disk
        rays[4] = center; // invalid D32 sky
        rays[13] = center; // overallocated boundary
        let ray = color(&d, &rays, 0);
        exact(&read_color(&d, &c, &ray.texture), &rays);
        let base = evidence_with_sky(
            &d,
            &source,
            &arena,
            set,
            f.geometry.stamp,
            Role::BoundarySky,
        );
        let old_inputs = wl::AtmosphereInputs {
            base,
            ray: wl::Proven {
                stamp: f.geometry.stamp,
                role: Role::SkyRay,
                view: native_view(&d, &ray.texture, &ray.srv, false),
            },
        };
        let action = planner
            .plan(true, f, Some(atmosphere), Some(old_inputs))
            .unwrap();
        let wl::AtmosphereAction::Apply(old_work) = action else {
            panic!("actual owned atmosphere")
        };
        let sunless = proof(old_inputs);
        assert!(
            matches!(sun_disk::select(action,sun_disk::Settings{radiance:[-0.;3],angular_radius_rad:f32::NAN,..settings},None).unwrap(),sun_disk::Action::Atmosphere(v)if v==old_work)
        );
        if submission == 1 {
            let mut wrong = sunless;
            wrong.original.role = sun_disk::SunlessRole::BoundaryContribution;
            assert_eq!(
                sun_disk::select(action, settings, Some(wrong)),
                Err(wl::Error::StaleEvidence)
            );
        }
        let sun_disk::Action::Disk(work) =
            sun_disk::select(action, settings, Some(sunless)).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            &work.constants().unwrap()[..112],
            &old_work.constants().unwrap()
        );
        let native = [
            &source.inputs[0],
            &source.inputs[1],
            &source.inputs[2],
            &source.inputs[3],
            &source.inputs[4],
            &source.inputs[5],
            &ray,
        ]
        .map(|v| SolarDiskNativeInput {
            texture: &v.texture,
            srv: &v.srv,
        });
        let rows = rows(
            graph.plan(ON).unwrap(),
            &source,
            &ray,
            &arena,
            set,
            ep,
            submission,
        );
        assert!(matches!(
            unsafe { graph.execute_frame(ON, ep, submission, Some(&arena), &rows) },
            Err(GraphError::InvalidSolarDiskControls(ON, DISK))
        ));
        unsafe { controls.update(&c, ep, submission, work, native).unwrap() };
        if submission == 1 {
            let mut alias = rows.clone();
            let original = alias.iter().find(|r| r.id == ResourceId(0)).unwrap().source;
            alias
                .iter_mut()
                .find(|r| r.id == ResourceId(8))
                .unwrap()
                .source = original;
            assert!(matches!(
                unsafe { graph.execute_frame(ON, ep, submission, Some(&arena), &alias) },
                Err(GraphError::InvalidSolarDiskControls(ON, DISK))
            ));
            assert_eq!(graph.issued_dispatches(), 0);
            // Real SRV-only typeless allocation is not the required D32
            // capable native owner source even with exact R32_FLOAT SRV.
            let tex = texture(
                &d,
                values.map(|p| p.depth).as_ptr().cast(),
                DXGI_FORMAT_R32_TYPELESS,
                D3D11_BIND_SHADER_RESOURCE.0 as u32,
                W * 4,
            );
            let mut srv = None;
            unsafe {
                d.CreateShaderResourceView(
                    &tex,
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
                .unwrap()
            };
            let srv = srv.unwrap();
            let mut wrong = old_inputs;
            wrong.base.depth.view = native_view(&d, &tex, &srv, true);
            let mut bad_planner = wl::AtmospherePlanner::default();
            let bad_action = bad_planner
                .plan(true, f, Some(atmosphere), Some(wrong))
                .unwrap();
            let sun_disk::Action::Disk(bad_work) =
                sun_disk::select(bad_action, settings, Some(proof(wrong))).unwrap()
            else {
                panic!()
            };
            let mut invalid = native;
            invalid[5] = SolarDiskNativeInput {
                texture: &tex,
                srv: &srv,
            };
            assert_eq!(
                unsafe { other.update(&c, ep, submission, bad_work, invalid) },
                Err(SolarDiskControlError::InvalidInputs)
            );
        }
        let receipt =
            unsafe { graph.execute_frame(ON, ep, submission, Some(&arena), &rows) }.unwrap();
        assert_eq!(
            identity(receipt.exports().next().unwrap().texture()),
            identity(output(&arena, set))
        );
        let old = observed(&d, &c, &arena, set);
        let actual = read_color(&d, &c, output(&arena, set));
        let mut positive = 0;
        let mut oracle_rows = Vec::new();
        for (i, p) in source.values.iter().enumerate() {
            let p = wl::Pixel {
                base: p.base,
                direct: p.direct,
                ambient: p.ambient,
                sky: p.sky,
                mask: p.mask,
                depth: p.depth,
            };
            let ref_expected = wl::apply_atmosphere(old_work, p, rays[i]);
            let changed = (0..3).any(|k| old[0][i][k].to_bits() != p.base[k].to_bits());
            assert_eq!(
                old[1][i],
                [
                    ref_expected.diagnostic[0] as f32,
                    ref_expected.diagnostic[1] as f32,
                    if ref_expected.diagnostic[0] == 0. {
                        0.
                    } else {
                        f32::from(u8::from(changed))
                    },
                    0.
                ]
            );
            for k in 0..4 {
                close(old[0][i][k], ref_expected.color[k], 0.0001);
            }
            let want = sun_disk::pixel(work, p, rays[i], old[0][i], old[1][i]);
            for k in 0..3 {
                close(actual[i][k], want.color[k], 0.0001);
                assert!(actual[i][k] >= old[0][i][k] && actual[i][k] <= 64.);
                if want.radiance_add[k] == 0. || actual[i][k] == old[0][i][k] {
                    assert_eq!(actual[i][k].to_bits(), old[0][i][k].to_bits());
                } else {
                    positive += 1;
                }
            }
            assert_eq!(actual[i][3].to_bits(), old[0][i][3].to_bits());
            oracle_rows.push(want);
        }
        if submission <= 3 {
            assert!(
                positive > 0
                    && oracle_rows[1].disk_mask > 0.999
                    && oracle_rows[2].disk_mask > 0.2
                    && oracle_rows[2].disk_mask < 0.8
            );
            assert_eq!(oracle_rows[5].radiance_add, [0.; 3]);
            assert_eq!(actual[5].map(f32::to_bits), old[0][5].map(f32::to_bits));
            assert!(
                (oracle_rows[8].radiance_add[0] * 2. - oracle_rows[1].radiance_add[0]).abs() < 1e-6
            );
            assert!(
                actual[1][0] > old[0][1][0]
                    && actual[2][0] > old[0][2][0]
                    && actual[8][0] > old[0][8][0]
            );
            if submission == 1 {
                assert_eq!(oracle_rows[1].transmittance, [1.; 3]);
                assert_eq!(actual[10][0].to_bits(), old[0][10][0].to_bits());
                prior_full = Some(oracle_rows[1].radiance_add[0]);
            } else if submission == 2 {
                assert!(oracle_rows[1].transmittance.iter().all(|v| *v < 1.));
                assert!(oracle_rows[1].radiance_add[0] < prior_full.unwrap());
            } else {
                assert!(oracle_rows[1].visibility > 0. && oracle_rows[1].visibility < 1.);
            }
        } else {
            assert_eq!(positive, 0);
            exact(&actual, &old[0]);
        }
        for i in [0, 4, 6, 9, 13] {
            assert_eq!(actual[i].map(f32::to_bits), old[0][i].map(f32::to_bits));
        }
        planner.commit(old_work).unwrap();
        assert_eq!(planner.committed(), Some(old_work));
        assert_eq!(snapshot(&c), state);
        assert_eq!(slot(), before);
        source.verify(&d, &c);
        println!(
            "owned solar disk actual native positive={positive} phase={phase:?} density={density}"
        );
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (10, 0));
    let retained = read_color(&d, &c, output(&arena, set));
    let disabled = frame(
        ep,
        6,
        405,
        Intent {
            enabled: false,
            weather: Weather::Clear,
            phase: SolarPhase::Night,
        },
    );
    let action = planner.plan(false, disabled, None, None).unwrap();
    assert!(matches!(
        sun_disk::select(
            action,
            sun_disk::Settings {
                radiance: [f32::NAN; 3],
                ..settings
            },
            None
        )
        .unwrap(),
        sun_disk::Action::Original
    ));
    let off_rows = [source.input(0, ep, 6)];
    let receipt = unsafe { graph.execute_frame(OFF, ep, 6, None, &off_rows) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&source.inputs[0].texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (10, 0));
    exact(&read_color(&d, &c, output(&arena, set)), &retained);
    assert_eq!(snapshot(&c), state);
    assert_eq!(slot(), before);
}
