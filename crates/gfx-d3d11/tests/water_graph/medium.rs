//! Additional native medium work within the existing named G09 fixture.
use super::*;
use gge_gfx_d3d11::graph_executor::{
    WaterMediumConstants, WaterMediumControlError, WaterMediumNativeInput, WaterMediumRecipe,
};
use gge_shader_pack::{ao, water, weather_light::Weather};
fn shader_for_medium(d: &ID3D11Device) -> ID3D11ComputeShader {
    let source = include_bytes!("../../../../shaders/water/water_medium_cs.hlsl");
    let entry = s!("CSWaterMedium");
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("water_medium_cs.hlsl"),
            None,
            None::<&ID3DInclude>,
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
        panic!("actual FXC G09 compile {e:?} {detail:?}");
    }
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    assert!(!bytes.is_empty());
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
    assert_eq!(
        (desc.Version, desc.ConstantBuffers, desc.BoundResources),
        (0x0005_0050, 1, 14)
    );
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { reflection.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        64
    );
    assert_eq!([x, y, z], [8, 8, 1]);
    let reads = [
        "BaselineColor",
        "BaselineReflection",
        "BaselineTransmission",
        "BaselineDiagnostic",
        "Original",
        "BackgroundDepth",
        "BackgroundColor",
        "OwnedDetailFoam",
        "OwnedMaterial",
    ];
    let writes = [
        "WaterColor",
        "ReflectionHit",
        "TransmissionHit",
        "Diagnostic",
    ];
    let mut seen = vec![false; reads.len() + writes.len() + 1];
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            reflection.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        assert_eq!(b.BindCount, 1);
        let name = unsafe { CStr::from_ptr(b.Name.as_ptr().cast()) }
            .to_str()
            .unwrap();
        let index = match b.Type {
            D3D_SIT_CBUFFER => {
                assert_eq!((name, b.BindPoint), ("WaterMedium", 0));
                reads.len() + writes.len()
            }
            D3D_SIT_TEXTURE => {
                let j = b.BindPoint as usize;
                assert_eq!(name, reads[j]);
                assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
                assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
                j
            }
            D3D_SIT_UAV_RWTYPED => {
                let j = b.BindPoint as usize;
                assert_eq!(name, writes[j]);
                assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
                assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
                j + reads.len()
            }
            other => panic!("unexpected actual G09 shader binding {other:?}"),
        };
        assert!(!seen[index]);
        seen[index] = true;
    }
    assert!(seen.into_iter().all(|v| v));
    let cb = unsafe { reflection.GetConstantBufferByName(s!("WaterMedium")) }.unwrap();
    let mut bd = D3D11_SHADER_BUFFER_DESC::default();
    unsafe {
        cb.GetDesc(&mut bd).unwrap();
    }
    assert_eq!((bd.Size, bd.Variables), (128, 8));
    for (i, name) in [
        s!("Projection"),
        s!("Optics"),
        s!("Absorption"),
        s!("SunDirection"),
        s!("SunRadiance"),
        s!("ExtentSteps"),
        s!("Scattering"),
        s!("MediumSource"),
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
        let ty = unsafe { v.GetType().unwrap() };
        let mut td = D3D11_SHADER_TYPE_DESC::default();
        unsafe {
            ty.GetDesc(&mut td).unwrap();
        }
        assert_eq!(
            (
                td.Class,
                td.Type,
                td.Rows,
                td.Columns,
                td.Elements,
                td.Members
            ),
            (
                D3D_SVC_VECTOR,
                if i == 5 { D3D_SVT_UINT } else { D3D_SVT_FLOAT },
                1,
                4,
                0,
                0
            )
        );
    }
    let mut s = None;
    unsafe {
        d.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut s))
            .unwrap();
    }
    s.unwrap()
}

const MEDIUM_PASS: PassId = PassId(20);
fn plan(id: PlanId) -> CheckedExecutionPlan {
    let resources = [
        Domain::SceneLinearRec709,
        Domain::WaterSurfaceDepth,
        Domain::WaterSurfaceNormal,
        Domain::WaterMaterial,
        Domain::WaterDiffuseComponent,
        Domain::WaterBackgroundDepth,
        Domain::WaterBackgroundNormal,
        Domain::WaterBackgroundColor,
        Domain::WaterDetailFoam,
        Domain::WaterMediumBaselineColor,
        Domain::WaterMediumBaselineReflection,
        Domain::WaterMediumBaselineTransmission,
        Domain::WaterMediumBaselineDiagnostic,
        Domain::SceneLinearRec709,
        Domain::WaterReflectionHit,
        Domain::WaterTransmissionHit,
        Domain::WaterDiagnostic,
    ]
    .map(shape)
    .into_iter()
    .enumerate()
    .map(|(i, shape)| Resource {
        id: ResourceId(i as u16),
        shape,
        storage: if i < 9 {
            Storage::Input {
                backing: i as u64 + 11,
            }
        } else if i < 13 {
            Storage::Transient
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
    let reads = [9, 10, 11, 12, 0, 5, 7, 8, 3].map(|i| ports[i]);
    let on = Variant::new(1).unwrap();
    let variant = if id == OFF {
        Variant::new(0).unwrap()
    } else {
        on
    };
    let passes = [
        Pass {
            id: PASS,
            name: "literal native detail foam baseline",
            reads: &ports[..9],
            writes: &ports[9..13],
            after: &[],
            variants: Variants::only(on),
        },
        Pass {
            id: MEDIUM_PASS,
            name: "owned current dual-hit medium scattering",
            reads: &reads,
            writes: &ports[13..],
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
        ([ResourceId(13)], Mode::Execute)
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
    vec![plan(OFF), plan(ON)]
}
fn pins<'a>(src: &'a Sources, detail: &'a Input) -> [WaterMediumNativeInput<'a>; 9] {
    std::array::from_fn(|i| {
        let v = if i < 8 { &src.inputs[i] } else { detail };
        WaterMediumNativeInput {
            texture: &v.texture,
            srv: &v.srv,
        }
    })
}
fn proofs(src: &Sources, detail: &Input, frame: water::Frame) -> water::WaveInputs {
    water::WaveInputs {
        base: src.proofs(frame),
        detail: Some(water::Proven {
            stamp: frame.weather.geometry.stamp,
            role: water::Role::DetailFoam,
            view: ao::View {
                resource: NonZeroU64::new(identity(&detail.texture) as u64).unwrap(),
                format: ao::Format::Float4,
                extent: EXTENT,
                samples: 1,
                mip: 0,
                slice: 0,
            },
        }),
    }
}
fn rows<'a>(
    src: &'a Sources,
    detail: &'a Input,
    arena: &OwnedResources,
    set: ResourceSet,
) -> Vec<NativeBinding<'a>> {
    plan(ON)
        .resources()
        .iter()
        .map(|r| {
            let id = r.resource.id.0;
            if id < 8 {
                src.input(usize::from(id))
            } else if id == 8 {
                NativeBinding {
                    id: ResourceId(8),
                    declared_backing: Some(19),
                    source: Source::Input {
                        texture: &detail.texture,
                        srv: &detail.srv,
                        producer_epoch: src.epoch,
                        producer_submission: src.submission,
                    },
                }
            } else {
                NativeBinding {
                    id: ResourceId(id),
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: arena.ticket(set, usize::from(id - 9)).unwrap(),
                    },
                }
            }
        })
        .collect()
}
fn read_at(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    arena: &OwnedResources,
    set: ResourceSet,
    start: usize,
) -> [Vec<[f32; 4]>; 4] {
    std::array::from_fn(|i| {
        let NativeView::Texture { texture, .. } = arena
            .view(arena.ticket(set, start + i).unwrap())
            .unwrap()
            .native
        else {
            panic!("actual water medium texture")
        };
        read_color(d, c, texture)
    })
}
const SCATTER: [f32; 3] = [0.35, -0., 0.65];
const SOURCE: [f32; 3] = [2.5, 9., 0.];
const SETTINGS: water::MediumSettings = water::MediumSettings {
    scattering: SCATTER,
    source: SOURCE,
};
/// Independent f64 scattering math uses actual old native visible hit coordinates
/// and Fresnel, never infers geometry or reuses the new shader's colour.
fn verify_medium(
    src: &Sources,
    detail: &[[f32; 4]],
    baseline: &[Vec<[f32; 4]>; 4],
    actual: &[Vec<[f32; 4]>; 4],
) -> [usize; 4] {
    for (a, b) in actual[1..].iter().zip(&baseline[1..]) {
        exact(a, b);
    }
    let mut counts = [0; 4]; // changed red, attenuated blue, partial foam, full foam
    let at = |hit: [f32; 4]| &src.values[(hit[1] as usize) * W as usize + hit[0] as usize];
    for (i, p) in src.values.iter().enumerate() {
        let old = baseline[0][i];
        let val = actual[0][i];
        let diag = baseline[3][i];
        let mask = detail[i];
        assert_eq!(val[3].to_bits(), old[3].to_bits());
        assert_eq!(val[1].to_bits(), old[1].to_bits());
        if diag[0] != 3. || diag[3] != 1. || mask[3] == 1. {
            assert_eq!(val.map(f32::to_bits), old.map(f32::to_bits));
            counts[3] += usize::from(diag[0] == 3. && diag[3] == 1. && mask[3] == 1.);
            continue;
        }
        let rh = baseline[1][i];
        let th = baseline[2][i];
        let rc = at(rh).background_color;
        let tc = at(th).background_color;
        let f = f64::from(diag[1]);
        let coverage = f64::from(mask[3]);
        let n = mask[..3]
            .iter()
            .map(|&v| f64::from(v))
            .zip(SUN_DIRECTION.map(f64::from))
            .map(|(a, b)| a * b)
            .sum::<f64>()
            .max(0.);
        let foam = 0.78 / std::f64::consts::PI * n;
        for k in [0, 2] {
            let sigma = f64::from(ABSORPTION[k]) + f64::from(SCATTER[k]);
            let tau = sigma * f64::from(th[3]);
            let trans = (-tau).exp();
            let lit = f64::from(tc[k]) * trans
                + f64::from(SOURCE[k]) * f64::from(SCATTER[k]) / sigma * (-(-tau).exp_m1());
            let target = (f64::from(rc[k]) * f + lit * (1. - f)) * (1. - coverage)
                + coverage * foam * f64::from(SUN[k]);
            let expected =
                (f64::from(p.original[k]) + (target - f64::from(p.original[k]))).clamp(0., 64.);
            close(val[k], expected, 0.0004);
        }
        assert!(
            val[2] <= old[2],
            "out-scatter cannot brighten actual native old blue"
        );
        counts[0] += usize::from(val[0] > old[0] + 0.001);
        counts[1] += usize::from(val[2] < old[2] - 0.001);
        counts[2] += usize::from(coverage > 0. && coverage < 1. && val[2] < old[2] - 0.001);
    }
    counts
}
pub(super) fn run(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    src: &Sources,
    native_detail: &Input,
    detail: &[[f32; 4]],
    old: &[Vec<[f32; 4]>; 4],
    baseline_shader: &ID3D11ComputeShader,
) {
    let mut arena = unsafe { OwnedResources::new(d, NonZeroU64::new(262144).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 8]).unwrap() else {
        panic!("actual medium arena");
    };
    let ep = epoch(set.generation());
    assert_eq!(ep, src.epoch);
    let shader = shader_for_medium(d);
    let controls = unsafe { WaterMediumConstants::new(c, ep, EXTENT).unwrap() };
    let recipes = |old_holder| {
        [
            PassRecipe::WaterMediumBaseline(WaterMediumRecipe {
                plan: ON,
                pass: PASS,
                shader: baseline_shader,
                constants: old_holder,
            }),
            PassRecipe::WaterMedium(WaterMediumRecipe {
                plan: ON,
                pass: MEDIUM_PASS,
                shader: &shader,
                constants: &controls,
            }),
        ]
    };
    let foreign = unsafe { WaterMediumConstants::new(c, ep, EXTENT).unwrap() };
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, ep, plans(), &recipes(&foreign)) },
        Err(GraphError::InvalidRecipe(ON, MEDIUM_PASS))
    ));
    let mut graph =
        unsafe { GraphExecutor::attach_mixed(c, ep, plans(), &recipes(&controls)).unwrap() };
    assert!(unsafe { graph.create_profiler(&[ON], 2) }.is_err());
    let frame = src.owner_frame(1., Weather::Rain, water::Quality::Balanced, false);
    let proof = proofs(src, native_detail, frame);
    let mut zero = water::MediumPlanner::default();
    let base = zero
        .plan(
            true,
            frame,
            Some(proof),
            water::MediumSettings {
                scattering: [0., -0., 0.],
                source: [16.; 3],
            },
        )
        .unwrap();
    let water::MediumAction::Base(wave) = base else {
        panic!("zero sigma must select the literal old native v2");
    };
    assert_eq!(wave.constants(), super::controls(1., 0.75, 32));
    zero.commit(base).unwrap();
    let mut invalid = water::MediumPlanner::default();
    assert_eq!(
        invalid.plan(
            true,
            frame,
            Some(proof),
            water::MediumSettings {
                scattering: [-f32::from_bits(1), 0., 0.],
                source: [0.; 3]
            }
        ),
        Err(water::Error::InvalidSettings)
    );
    // Same typed current R32_FLOAT SRV over ordinary R32_TYPELESS is
    // insufficient if the native backing cannot actually serve as D32 depth.
    // Replace each depth role independently and provide its own exact proof.
    for index in [1, 5] {
        let values = if index == 1 {
            channel(&src.values, |p| p.surface_depth)
        } else {
            channel(&src.values, |p| p.background_depth)
        };
        let candidate = texture(
            d,
            values.as_ptr().cast(),
            DXGI_FORMAT_R32_TYPELESS,
            D3D11_BIND_SHADER_RESOURCE.0 as u32,
            W * 4,
        );
        let mut srv = None;
        unsafe {
            d.CreateShaderResourceView(
                &candidate,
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
        let candidate = Input {
            texture: candidate,
            srv: srv.unwrap(),
        };
        let mut changed = proof;
        let resource = NonZeroU64::new(identity(&candidate.texture) as u64).unwrap();
        if index == 1 {
            changed.base.surface_depth.view.resource = resource;
        } else {
            changed.base.background_depth.view.resource = resource;
        }
        let mut planner = water::MediumPlanner::default();
        let water::MediumAction::Apply(candidate_work) =
            planner.plan(true, frame, Some(changed), SETTINGS).unwrap()
        else {
            panic!("qualified typed depth evidence reaches native backing guard");
        };
        let mut candidate_pins = pins(src, native_detail);
        candidate_pins[index] = WaterMediumNativeInput {
            texture: &candidate.texture,
            srv: &candidate.srv,
        };
        let holder = unsafe { WaterMediumConstants::new(c, ep, EXTENT).unwrap() };
        assert_eq!(
            unsafe { holder.update(c, ep, src.submission, candidate_work, candidate_pins) },
            Err(WaterMediumControlError::InvalidInputs)
        );
    }
    let mut planner = water::MediumPlanner::default();
    let action = planner.plan(true, frame, Some(proof), SETTINGS).unwrap();
    let water::MediumAction::Apply(work) = action else {
        panic!("active medium")
    };
    assert_eq!(&work.constants()[..96], &wave.constants());
    let current = rows(src, native_detail, &arena, set);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, src.submission, Some(&arena), &current) },
        Err(GraphError::InvalidWaterMediumControls(ON, MEDIUM_PASS))
    ));
    unsafe {
        controls
            .update(c, ep, src.submission, work, pins(src, native_detail))
            .unwrap()
    };
    let mut alias = current.clone();
    let normal = alias.iter().find(|r| r.id == ResourceId(2)).unwrap().source;
    alias
        .iter_mut()
        .find(|r| r.id == ResourceId(8))
        .unwrap()
        .source = normal;
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, src.submission, Some(&arena), &alias) },
        Err(GraphError::InvalidWaterMediumControls(ON, MEDIUM_PASS))
    ));
    let mut stale = current.clone();
    stale
        .iter_mut()
        .find(|r| r.id == ResourceId(8))
        .unwrap()
        .source = Source::Input {
        texture: &native_detail.texture,
        srv: &native_detail.srv,
        producer_epoch: ep,
        producer_submission: src.submission - 1,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, src.submission, Some(&arena), &stale) },
        Err(GraphError::InvalidWaterMediumControls(ON, MEDIUM_PASS))
    ));
    assert_eq!(graph.issued_dispatches(), 0);
    {
        let receipt =
            unsafe { graph.execute_frame(ON, ep, src.submission, Some(&arena), &current) }.unwrap();
        assert_eq!(receipt.exports().count(), 1);
    }
    let baseline = read_at(d, c, &arena, set, 0);
    for (a, b) in baseline.iter().zip(old) {
        exact(a, b);
    }
    let actual = read_at(d, c, &arena, set, 4);
    let stats = verify_medium(src, detail, &baseline, &actual);
    assert!(stats[0] > 0 && stats[1] > 0 && stats[2] > 0);
    planner.commit(action).unwrap();
    assert_eq!(graph.issued_dispatches(), 2);
    // Actual old partial-foam hit guarantees the next explicit full coverage
    // remains inside the same authored shoreline clearance and ray geometry.
    let index = detail
        .iter()
        .enumerate()
        .find(|(i, v)| v[3] > 0. && baseline[3][*i][0] == 3. && baseline[3][*i][3] == 1.)
        .map(|(i, _)| i)
        .expect("actual qualified partial foam");
    let next = Sources::new(d, ep, src.submission + 1);
    let mut mask = heap_fixed(detail.iter().copied());
    mask[index][3] = 1.;
    let mask_tex = color(d, &mask, 0);
    exact(&read_color(d, c, &mask_tex.texture), &mask[..]);
    next.verify(d, c);
    let next_frame = next.owner_frame(1., Weather::Rain, water::Quality::Balanced, false);
    let action = planner
        .plan(
            true,
            next_frame,
            Some(proofs(&next, &mask_tex, next_frame)),
            SETTINGS,
        )
        .unwrap();
    let water::MediumAction::Apply(work) = action else {
        panic!("current full coverage active route")
    };
    unsafe {
        controls
            .update(c, ep, next.submission, work, pins(&next, &mask_tex))
            .unwrap()
    };
    let next_rows = rows(&next, &mask_tex, &arena, set);
    {
        let receipt =
            unsafe { graph.execute_frame(ON, ep, next.submission, Some(&arena), &next_rows) }
                .unwrap();
        assert_eq!(receipt.exports().count(), 1);
    }
    let base_full = read_at(d, c, &arena, set, 0);
    let full = read_at(d, c, &arena, set, 4);
    assert_eq!(base_full[3][index][0], 3.);
    assert_eq!(base_full[3][index][3], 1.);
    assert_eq!(
        full[0][index].map(f32::to_bits),
        base_full[0][index].map(f32::to_bits)
    );
    let next_stats = verify_medium(&next, &mask[..], &base_full, &full);
    assert!(next_stats[3] > 0);
    planner.commit(action).unwrap();
    let off_src = Sources::new(d, ep, next.submission + 1);
    let off_frame = off_src.owner_frame(0., Weather::Rain, water::Quality::Balanced, false);
    assert_eq!(
        planner.plan(false, off_frame, None, SETTINGS),
        Ok(water::MediumAction::Original)
    );
    let off_rows = [off_src.input(0)];
    let receipt =
        unsafe { graph.execute_frame(OFF, ep, off_src.submission, None, &off_rows) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&off_src.inputs[0].texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (4, 0));
    assert!(planner.committed().is_none());
    use std::io::Write;
    writeln!(std::io::stdout().lock(),"PASS owned G09 medium WARP actual_in_scatter={} out_scatter={} partial_foam={} full_foam={} old_native_raw=true off_dispatch=0 medium_dispatches=4 physical_GPU_timing=not_measured GTA=unverified",stats[0],stats[1],stats[2],next_stats[3]).unwrap();
}
