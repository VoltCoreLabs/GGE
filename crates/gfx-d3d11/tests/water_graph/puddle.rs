//! Actual G09 baseline, current native G05 trace and wet-land puddle
//! composition in the existing named native fixture, separate current owner.
use super::*;
use gge_gfx_d3d11::graph_executor::{
    WaterPuddleConstants, WaterPuddleControlError, WaterPuddleNativeInput, WaterPuddleRecipe,
};
use gge_shader_pack::{
    Layout, ao, offline_manifest, ssr, verify_water_puddle_owned_bundle,
    water::{self, puddle},
    weather_light::Weather,
};
use std::io::Write;
use windows::core::PCSTR;
const TRACE_PASS: PassId = PassId(20);
const COMPOSE_PASS: PassId = PassId(30);
const SETTINGS: puddle::Settings = puddle::Settings {
    max_distance: MAX_DISTANCE,
    thickness: THICKNESS,
    strength: 1.,
};
const DRY: usize = 18 * W as usize + 5;
const BAD_FILM: usize = DRY + 1;
const ZERO_FILM: usize = DRY + 2;
const BAD_ROUGH: usize = DRY + 3;
const TINY: usize = DRY + 5;
const ROUNDED: usize = TINY + W as usize;
const CAP: usize = DRY + 6;
const MISS: usize = 4 * W as usize + 20;
const EDGE: usize = 18 * W as usize + W as usize - 1;
const COMMON: &str = include_str!("../../../../shaders/ssr/ssr_common.hlsli");

fn compile_source(source: &[u8], name: PCSTR, entry: PCSTR) -> Vec<u8> {
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            name,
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
        panic!("actual FXC puddle {e:?} {detail:?}");
    }
    let code = code.unwrap();
    unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    }
    .to_vec()
}
fn expand(source: &str, include: &str) -> String {
    assert_eq!(source.matches(include).count(), 1);
    let expanded = source.replacen(include, COMMON, 1);
    assert!(!expanded.contains("#include"));
    expanded
}
struct Bundle(std::path::PathBuf);
impl Drop for Bundle {
    fn drop(&mut self) {
        for name in Layout::WaterPuddleOwnedLab
            .specs()
            .iter()
            .map(|s| s.file)
            .chain(std::iter::once("manifest.json"))
        {
            let _ = std::fs::remove_file(self.0.join(name));
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}
fn pack() -> gge_shader_pack::WaterPuddleOwnedPack {
    let trace = expand(
        include_str!("../../../../shaders/ssr/ssr_trace_cs.hlsl"),
        "#include \"ssr_common.hlsli\"",
    );
    let compose = expand(
        include_str!("../../../../shaders/water/water_puddle_cs.hlsl"),
        "#include \"../ssr/ssr_common.hlsli\"",
    );
    let bytes = [
        compile_source(
            DETAIL_HLSL,
            s!("water_detail_foam_cs.hlsl"),
            s!("CSWaterDetailFoam"),
        ),
        compile_source(trace.as_bytes(), s!("ssr_trace_cs.hlsl"), s!("CSSsrTrace")),
        compile_source(
            compose.as_bytes(),
            s!("water_puddle_cs.hlsl"),
            s!("CSWaterPuddle"),
        ),
    ];
    let path = std::env::temp_dir().join(format!(
        "gge-puddle-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&path).unwrap();
    let bundle = Bundle(path);
    for (spec, blob) in Layout::WaterPuddleOwnedLab.specs().iter().zip(&bytes) {
        std::fs::File::create_new(bundle.0.join(spec.file))
            .unwrap()
            .write_all(blob)
            .unwrap();
    }
    let manifest = offline_manifest(&bundle.0, Layout::WaterPuddleOwnedLab).unwrap();
    std::fs::File::create_new(bundle.0.join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let result = verify_water_puddle_owned_bundle(&bundle.0).unwrap();
    for (actual, expected) in [
        result.baseline.as_ref(),
        result.trace.as_ref(),
        result.compose.as_ref(),
    ]
    .into_iter()
    .zip(&bytes)
    {
        assert_eq!(actual, expected);
    }
    result
}
fn reflected_shader(
    d: &ID3D11Device,
    bytes: &[u8],
    cb_name: &str,
    fields: &[(&str, bool)],
    reads: &[&str],
    writes: &[&str],
) -> ID3D11ComputeShader {
    let mut raw = std::ptr::null_mut();
    unsafe {
        D3DReflect(
            bytes.as_ptr().cast(),
            bytes.len(),
            &ID3D11ShaderReflection::IID,
            &mut raw,
        )
        .unwrap()
    };
    assert!(!raw.is_null());
    let reflection = unsafe { ID3D11ShaderReflection::from_raw(raw) };
    let mut desc = D3D11_SHADER_DESC::default();
    unsafe { reflection.GetDesc(&mut desc).unwrap() };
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
    let mut seen = vec![false; reads.len() + writes.len() + 1];
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe { reflection.GetResourceBindingDesc(i, &mut b).unwrap() };
        assert_eq!(b.BindCount, 1);
        let name = unsafe { CStr::from_ptr(b.Name.as_ptr().cast()) }
            .to_str()
            .unwrap();
        let index = match b.Type {
            D3D_SIT_CBUFFER => {
                assert_eq!((name, b.BindPoint), (cb_name, 0));
                reads.len() + writes.len()
            }
            D3D_SIT_TEXTURE | D3D_SIT_UAV_RWTYPED => {
                let slot = b.BindPoint as usize;
                assert_eq!(
                    (b.Dimension, b.ReturnType),
                    (D3D_SRV_DIMENSION_TEXTURE2D, D3D_RETURN_TYPE_FLOAT)
                );
                if b.Type == D3D_SIT_TEXTURE {
                    assert_eq!(name, reads[slot]);
                    slot
                } else {
                    assert_eq!(name, writes[slot]);
                    reads.len() + slot
                }
            }
            other => panic!("unexpected actual puddle shader binding {other:?}"),
        };
        assert!(!seen[index]);
        seen[index] = true;
    }
    assert!(seen.into_iter().all(|v| v));
    let name = std::ffi::CString::new(cb_name).unwrap();
    let cb = unsafe { reflection.GetConstantBufferByName(PCSTR(name.as_ptr().cast())) }.unwrap();
    let mut bd = D3D11_SHADER_BUFFER_DESC::default();
    unsafe { cb.GetDesc(&mut bd).unwrap() };
    assert_eq!(
        (bd.Size, bd.Variables),
        ((fields.len() * 16) as u32, fields.len() as u32)
    );
    for (i, (name, is_uint)) in fields.iter().copied().enumerate() {
        let name = std::ffi::CString::new(name).unwrap();
        let v = unsafe { cb.GetVariableByName(PCSTR(name.as_ptr().cast())) }.unwrap();
        let mut desc = D3D11_SHADER_VARIABLE_DESC::default();
        unsafe { v.GetDesc(&mut desc).unwrap() };
        assert_eq!((desc.StartOffset, desc.Size), (i as u32 * 16, 16));
        let ty = unsafe { v.GetType().unwrap() };
        let mut td = D3D11_SHADER_TYPE_DESC::default();
        unsafe { ty.GetDesc(&mut td).unwrap() };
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
                if is_uint { D3D_SVT_UINT } else { D3D_SVT_FLOAT },
                1,
                4,
                0,
                0
            )
        );
    }
    let mut shader = None;
    unsafe {
        d.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut shader))
            .unwrap()
    };
    shader.unwrap()
}
fn plan(id: PlanId) -> CheckedExecutionPlan {
    let domains = [
        Domain::SceneLinearRec709,
        Domain::WaterSurfaceDepth,
        Domain::WaterSurfaceNormal,
        Domain::WaterMaterial,
        Domain::WaterDiffuseComponent,
        Domain::WaterBackgroundDepth,
        Domain::WaterBackgroundNormal,
        Domain::WaterBackgroundColor,
        Domain::WaterDetailFoam,
        Domain::WaterPuddleReflectionMaterial,
        Domain::WaterPuddleFilm,
        Domain::WaterPuddleBaselineColor,
        Domain::WaterPuddleBaselineReflection,
        Domain::WaterPuddleBaselineTransmission,
        Domain::WaterPuddleBaselineDiagnostic,
        Domain::WaterPuddleFreshReflection,
        Domain::WaterPuddleHit,
        Domain::SceneLinearRec709,
        Domain::WaterReflectionHit,
        Domain::WaterTransmissionHit,
        Domain::WaterDiagnostic,
    ];
    let decl: [Resource; 21] = std::array::from_fn(|i| Resource {
        id: ResourceId(i as u16),
        shape: shape(domains[i]),
        storage: if i < 11 {
            Storage::Input {
                backing: 11 + i as u64,
            }
        } else if i < 17 {
            Storage::Transient
        } else {
            Storage::Retained
        },
    });
    let ports = decl.map(|r| Port {
        id: r.id,
        expected: r.shape,
    });
    let trace_reads = [5, 6, 9, 7].map(|i| ports[i]);
    let compose_reads =
        [11, 12, 13, 14, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 15, 16].map(|i| ports[i]);
    let variants = Variants::only(Variant::new(1).unwrap());
    let variant = Variant::new(id.0).unwrap();
    let passes = [
        Pass {
            id: PASS,
            name: "literal native G09 detail foam baseline",
            reads: &ports[..9],
            writes: &ports[11..15],
            after: &[],
            variants,
        },
        Pass {
            id: TRACE_PASS,
            name: "literal native current G05 reflection trace",
            reads: &trace_reads,
            writes: &ports[15..17],
            after: &[PASS],
            variants,
        },
        Pass {
            id: COMPOSE_PASS,
            name: "owned puddle film known diffuse replacement",
            reads: &compose_reads,
            writes: &ports[17..],
            after: &[TRACE_PASS],
            variants,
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
        ([ResourceId(17)], Mode::Execute)
    };
    let compiled = compile(&decl, &passes, &exports, variant).unwrap();
    CheckedExecutionPlan::new(
        id,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports: &exports,
            history: &[],
            variant,
        },
        &compiled,
    )
    .unwrap()
}
fn scene(d: &ID3D11Device, ep: GraphEpoch) -> Sources {
    // Use the existing explicit water chart for the class3 strip. The
    // remainder is an actual opaque front-facing floor and wall chart
    // visible in both native D32 source views, not an inferred puddle.
    let mut values = chart();
    for (i, p) in values.iter_mut().enumerate() {
        let x = i % W as usize;
        let y = i / W as usize;
        // A central two-column actual water strip retains the existing
        // separate front/back native chart for non-vacuous class3 parity.
        if x < 3 || (13..=14).contains(&x) {
            continue;
        }
        let [_, ry] = ray_xy(i);
        let floor = ry < 0. && -0.75 / ry < 6.;
        let z = if floor { (-0.75 / ry) as f32 } else { 6. };
        let n = if floor {
            [0., 1., 0., 1.]
        } else {
            [0., 0., -1., 1.]
        };
        let mut rgb = if floor {
            [0.65, 0.75, 0.5, -0.]
        } else {
            [1.8 + x as f32 / 64., 0.04 + y as f32 / 256., 0.6, 0.75]
        };
        let wet = (floor && i != DRY) || i == MISS;
        let mut diffuse = if wet && floor {
            [0.2, 0.6, 0.25, 0.]
        } else if wet {
            [0.125, 0.025, 0.25, 0.]
        } else {
            [0.; 4]
        };
        if i == TINY {
            rgb[0] = f32::MIN_POSITIVE;
            diffuse[0] = f32::MIN_POSITIVE;
            // G keeps its ordinary original. The old wet darkening is
            // subnormal even though the retained diffuse proxy is normal.
            diffuse[1] = 2. * f32::MIN_POSITIVE;
        }
        if i == ROUNDED {
            // Normal positive darkening, too small to change the old raw
            // normal original in the known zero-sun fixture.
            diffuse[0] = 1e-8;
        }
        if i == CAP {
            rgb[0] = 64.;
            diffuse[0] = 2. * f32::MIN_POSITIVE;
        }
        *p = Pixel {
            original: rgb,
            surface_depth: encoded(z),
            surface_normal: n,
            material: if wet {
                [2., 0.75, 0.55, 1.]
            } else {
                [1., 0., 0., 1.]
            },
            diffuse,
            background_depth: encoded(z),
            background_normal: n,
            background_color: rgb,
            kind: if wet { Kind::Wet } else { Kind::Dry },
        };
    }
    let inputs = [
        color(d, &channel(&values, |p| p.original), 0),
        depth(d, &channel(&values, |p| p.surface_depth)),
        color(d, &channel(&values, |p| p.surface_normal), 0),
        color(d, &channel(&values, |p| p.material), 0),
        color(d, &channel(&values, |p| p.diffuse), 0),
        depth(d, &channel(&values, |p| p.background_depth)),
        color(d, &channel(&values, |p| p.background_normal), 0),
        color(d, &channel(&values, |p| p.background_color), 0),
    ];
    Sources {
        values,
        inputs,
        epoch: ep,
        submission: 1,
    }
}
fn view(input: &Input) -> ao::View {
    ao::View {
        resource: NonZeroU64::new(identity(&input.texture) as u64).unwrap(),
        format: ao::Format::Float4,
        extent: EXTENT,
        samples: 1,
        mip: 0,
        slice: 0,
    }
}
fn proofs(
    src: &Sources,
    frame: water::Frame,
    detail: &Input,
    material: &Input,
    film: &Input,
) -> (water::WaveInputs, puddle::FilmInputs) {
    let stamp = frame.weather.geometry.stamp;
    let base = src.proofs(frame);
    let p = |v, role| puddle::Proven {
        stamp,
        role,
        view: v,
    };
    (
        water::WaveInputs {
            base,
            detail: Some(water::Proven {
                stamp,
                role: water::Role::DetailFoam,
                view: view(detail),
            }),
        },
        puddle::FilmInputs {
            reflection_material: p(
                view(material),
                puddle::Role::CurrentPuddleReflectionMaterial,
            ),
            film: p(view(film), puddle::Role::CurrentPuddleFilm),
            original_without_puddle: p(base.original.view, puddle::Role::OriginalWithoutPuddleSsr),
            diffuse_without_puddle: p(
                base.diffuse.view,
                puddle::Role::KnownDiffuseWithoutPuddleSsr,
            ),
            opaque_without_puddle: p(
                base.background_color.view,
                puddle::Role::OpaqueHitSourceWithoutPuddleSsr,
            ),
        },
    )
}
fn pins<'a>(src: &'a Sources, extra: [&'a Input; 3]) -> [WaterPuddleNativeInput<'a>; 11] {
    std::array::from_fn(|i| {
        let v = if i < 8 { &src.inputs[i] } else { extra[i - 8] };
        WaterPuddleNativeInput {
            texture: &v.texture,
            srv: &v.srv,
        }
    })
}
fn rows<'a>(
    src: &'a Sources,
    extra: [&'a Input; 3],
    arena: &OwnedResources,
    set: ResourceSet,
) -> Vec<NativeBinding<'a>> {
    plan(ON)
        .resources()
        .iter()
        .map(|r| {
            let id = usize::from(r.resource.id.0);
            if id < 8 {
                src.input(id)
            } else if id < 11 {
                let v = extra[id - 8];
                NativeBinding {
                    id: r.resource.id,
                    declared_backing: Some(11 + id as u64),
                    source: Source::Input {
                        texture: &v.texture,
                        srv: &v.srv,
                        producer_epoch: src.epoch,
                        producer_submission: src.submission,
                    },
                }
            } else {
                NativeBinding {
                    id: r.resource.id,
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: arena.ticket(set, id - 11).unwrap(),
                    },
                }
            }
        })
        .collect()
}
fn output(arena: &OwnedResources, set: ResourceSet, i: usize) -> &ID3D11Texture2D {
    match arena.view(arena.ticket(set, i).unwrap()).unwrap().native {
        NativeView::Texture { texture, .. } => texture,
        _ => panic!("actual puddle output"),
    }
}
#[inline(never)]
pub(super) fn run() {
    let (d, c) = device();
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 10]).unwrap() else {
        panic!("puddle arena");
    };
    let ep = epoch(set.generation());
    let src = scene(&d, ep);
    src.verify(&d, &c);
    let detail_pixels = solid([0.; 4]);
    let material = heap_fixed(src.values.iter().map(|p| {
        if p.surface_normal[1] == 1. && p.material[0] != 3. || p.kind == Kind::Wet {
            [0.5, 0.8, 1., 0.]
        } else {
            [0.95, 0., 1., 0.]
        }
    }));
    let mut films = solid([0.8, 0.5, 0., 1.]);
    films[BAD_FILM][3] = 0.;
    films[ZERO_FILM][0] = 0.;
    films[BAD_ROUGH][1] = 0.3;
    let detail = color(&d, &detail_pixels, 0);
    let native_material = color(&d, &material, 0);
    let native_film = color(&d, &films, 0);
    for (native, pixels) in [
        (&detail, &detail_pixels),
        (&native_material, &material),
        (&native_film, &films),
    ] {
        exact(&read_color(&d, &c, &native.texture), &pixels[..]);
    }
    let extra = [&detail, &native_material, &native_film];
    let verified = pack();
    let old_fields = [
        ("Projection", false),
        ("Optics", false),
        ("Absorption", false),
        ("SunDirection", false),
        ("SunRadiance", false),
        ("ExtentSteps", true),
    ];
    let old_reads = [
        "Original",
        "SurfaceDepth",
        "SurfaceNormal",
        "OwnedMaterial",
        "OwnedDiffuse",
        "BackgroundDepth",
        "BackgroundNormal",
        "BackgroundColor",
        "OwnedDetailFoam",
    ];
    let water_writes = [
        "WaterColor",
        "ReflectionHit",
        "TransmissionHit",
        "Diagnostic",
    ];
    let baseline = reflected_shader(
        &d,
        &verified.baseline,
        "WaterWetness",
        &old_fields,
        &old_reads,
        &water_writes,
    );
    let trace = reflected_shader(
        &d,
        &verified.trace,
        "SsrFrame",
        &[
            ("Projection", false),
            ("Metric", false),
            ("ExtentSteps", true),
        ],
        &["DeviceDepth", "WorldNormal", "OwnedMaterial", "LinearBase"],
        &["FreshReflection", "CurrentHit"],
    );
    let mut compose_fields = old_fields.to_vec();
    compose_fields.extend([
        ("TraceProjection", false),
        ("TraceMetric", false),
        ("TraceExtentSteps", true),
    ]);
    let compose_reads = [
        "OldColor",
        "OldReflection",
        "OldTransmission",
        "OldDiagnostic",
        "Original",
        "SurfaceDepth",
        "SurfaceNormal",
        "OwnedMaterial",
        "OwnedDiffuse",
        "BackgroundDepth",
        "BackgroundNormal",
        "BackgroundColor",
        "OwnedDetailFoam",
        "FilmMaterial",
        "PuddleFilm",
        "FreshReflection",
        "CurrentHit",
    ];
    let shader = reflected_shader(
        &d,
        &verified.compose,
        "WaterPuddle",
        &compose_fields,
        &compose_reads,
        &water_writes,
    );
    let holder = unsafe { WaterPuddleConstants::new(&c, ep, EXTENT).unwrap() };
    let recipes = [
        PassRecipe::WaterPuddleBaseline(WaterPuddleRecipe {
            plan: ON,
            pass: PASS,
            shader: &baseline,
            constants: &holder,
        }),
        PassRecipe::WaterPuddleTrace(WaterPuddleRecipe {
            plan: ON,
            pass: TRACE_PASS,
            shader: &trace,
            constants: &holder,
        }),
        PassRecipe::WaterPuddle(WaterPuddleRecipe {
            plan: ON,
            pass: COMPOSE_PASS,
            shader: &shader,
            constants: &holder,
        }),
    ];
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(&c, ep, vec![plan(OFF), plan(ON)], &recipes).unwrap()
    };
    assert!(unsafe { graph.create_profiler(&[ON], 3) }.is_err());
    let mut frame = src.owner_frame(1., Weather::Rain, water::Quality::Balanced, false);
    // Zero known sun: the old positive wetness changes only its authored
    // diffuse here; the colored actual opaque wall remains the ray source.
    frame.light.radiance = [0.; 3];
    let (wave, film) = proofs(&src, frame, &detail, &native_material, &native_film);
    let mut zero = puddle::Planner::default();
    assert!(matches!(
        zero.plan(
            true,
            frame,
            Some(wave),
            None,
            puddle::Settings {
                strength: -0.,
                ..SETTINGS
            }
        ),
        Ok(puddle::Action::Base(_))
    ));
    let mut refused = puddle::Planner::default();
    let mut wrong_proof = film;
    wrong_proof.opaque_without_puddle.view = film.original_without_puddle.view;
    assert_eq!(
        refused.plan(true, frame, Some(wave), Some(wrong_proof), SETTINGS),
        Err(water::Error::StaleEvidence)
    );
    // Actual typed current R32_FLOAT SRV without a D32-capable backing
    // must not enter this new private holder.
    let values = channel(&src.values, |p| p.background_depth);
    let no_dsv = texture(
        &d,
        values.as_ptr().cast(),
        DXGI_FORMAT_R32_TYPELESS,
        D3D11_BIND_SHADER_RESOURCE.0 as u32,
        W * 4,
    );
    let mut no_dsv_srv = None;
    unsafe {
        d.CreateShaderResourceView(
            &no_dsv,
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
            Some(&mut no_dsv_srv),
        )
        .unwrap();
    }
    let no_dsv = Input {
        texture: no_dsv,
        srv: no_dsv_srv.unwrap(),
    };
    let mut bad_wave = wave;
    bad_wave.base.background_depth.view.resource =
        NonZeroU64::new(identity(&no_dsv.texture) as u64).unwrap();
    let mut bad = puddle::Planner::default();
    let puddle::Action::Apply(bad_work) = bad
        .plan(true, frame, Some(bad_wave), Some(film), SETTINGS)
        .unwrap()
    else {
        panic!("native D32 guard work");
    };
    let mut bad_pins = pins(&src, extra);
    bad_pins[5] = WaterPuddleNativeInput {
        texture: &no_dsv.texture,
        srv: &no_dsv.srv,
    };
    let bad_holder = unsafe { WaterPuddleConstants::new(&c, ep, EXTENT).unwrap() };
    assert_eq!(
        unsafe { bad_holder.update(&c, ep, 1, bad_work, bad_pins) },
        Err(WaterPuddleControlError::InvalidInputs)
    );
    let mut planner = puddle::Planner::default();
    let action = planner
        .plan(true, frame, Some(wave), Some(film), SETTINGS)
        .unwrap();
    let puddle::Action::Apply(work) = action else {
        panic!("active wet film");
    };
    let ssr_frame = ssr::Frame {
        geometry: frame.weather.geometry,
        settings: ssr::Settings {
            distance_m: SETTINGS.max_distance,
            thickness_m: SETTINGS.thickness,
            strength: SETTINGS.strength,
            quality: ssr::Quality::Balanced,
        },
    };
    assert_eq!(work.trace_constants(), ssr_frame.trace_constants().unwrap());
    assert_eq!(&work.constants()[..96], &work.wave().constants());
    let native = rows(&src, extra, &arena, set);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 1, Some(&arena), &native) },
        Err(GraphError::InvalidWaterPuddleControls(ON, COMPOSE_PASS))
    ));
    unsafe { holder.update(&c, ep, 1, work, pins(&src, extra)).unwrap() };
    let mut alias = native.clone();
    let wrong = alias.iter().find(|r| r.id == ResourceId(9)).unwrap().source;
    alias
        .iter_mut()
        .find(|r| r.id == ResourceId(10))
        .unwrap()
        .source = wrong;
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 1, Some(&arena), &alias) },
        Err(GraphError::InvalidWaterPuddleControls(ON, COMPOSE_PASS))
    ));
    let mut stale = native.clone();
    stale
        .iter_mut()
        .find(|r| r.id == ResourceId(10))
        .unwrap()
        .source = Source::Input {
        texture: &native_film.texture,
        srv: &native_film.srv,
        producer_epoch: ep,
        producer_submission: 0,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 1, Some(&arena), &stale) },
        Err(GraphError::InvalidWaterPuddleControls(ON, COMPOSE_PASS))
    ));
    assert_eq!(graph.issued_dispatches(), 0);
    let before = sentinel(&d, &c, &baseline);
    {
        let receipt = unsafe {
            graph
                .execute_frame(ON, ep, 1, Some(&arena), &native)
                .unwrap()
        };
        assert_eq!(
            identity(receipt.exports().next().unwrap().texture()),
            identity(output(&arena, set, 6))
        );
    }
    assert_eq!(snapshot(&c), before);
    let [
        old,
        rr,
        tr,
        diag,
        reflected,
        hit,
        final_color,
        final_rr,
        final_tr,
        final_diag,
    ]: [Vec<[f32; 4]>; 10] = std::array::from_fn(|i| read_color(&d, &c, output(&arena, set, i)));
    exact(&rr, &final_rr);
    exact(&tr, &final_tr);
    exact(&diag, &final_diag);
    let depth = channel(&src.values, |p| p.background_depth);
    let normals = channel(&src.values, |p| p.background_normal);
    let back = channel(&src.values, |p| p.background_color);
    let surface = ssr::Surface {
        depth: &depth[..],
        normals: &normals[..],
        materials: &material[..],
        base: &back[..],
    };
    let mut stats = [0usize; 7]; // gain, loss, miss, edge, wet, water, independent trace comparisons
    for (i, p) in src.values.iter().enumerate() {
        let xy = [i as u32 % W, i as u32 / W];
        let wet = diag[i][0].to_bits() == 2f32.to_bits() && diag[i][3].to_bits() == 1f32.to_bits();
        assert_eq!(final_color[i][3].to_bits(), old[i][3].to_bits());
        if wet {
            stats[4] += 1;
            let a = f64::from(diag[i][1]);
            assert!((a - f64::from(work.wave().wetness() * p.material[1])).abs() < 1e-7);
            for k in 0..3 {
                let change = -0.35 * a * f64::from(p.diffuse[k]);
                let value = if change.abs() < f64::from(f32::MIN_POSITIVE) {
                    f64::from(p.original[k])
                } else {
                    (f64::from(p.original[k]) + change).clamp(0., 64.)
                };
                close(old[i][k], value, 0.00006);
            }
        }
        let current = hit[i][3].to_bits() == 1f32.to_bits() && reflected[i][3] > 0.;
        if wet && !current {
            stats[2] += 1;
        }
        if diag[i][0].to_bits() == 3f32.to_bits() {
            stats[5] += 1;
        }
        if current {
            let target = (hit[i][1] as usize) * W as usize + hit[i][0] as usize;
            assert!(target < COUNT && target != i);
            assert_eq!(
                reflected[i][..3]
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>(),
                back[target][..3]
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>()
            );
        }
        // Compare actual old G05 trace with its existing independent f64
        // ray oracle on stable interior floor-to-wall rows. No conditional
        // omission of a native miss in this positive authored chart.
        if (16..=19).contains(&xy[0]) && (16..=22).contains(&xy[1]) {
            let reference = ssr::trace(ssr_frame, xy, surface).unwrap();
            assert!(current);
            assert_eq!(reference.hit[3], 1.);
            assert_eq!(
                [f64::from(hit[i][0]), f64::from(hit[i][1])],
                [reference.hit[0], reference.hit[1]]
            );
            for (a, b) in reflected[i].into_iter().zip(reference.color) {
                close(a, b, 0.0002);
            }
            close(hit[i][2], reference.hit[2], 0.0002);
            stats[6] += 1;
        }
        if !wet || !current || [DRY, BAD_FILM, ZERO_FILM, BAD_ROUGH].contains(&i) {
            assert_eq!(final_color[i].map(f32::to_bits), old[i].map(f32::to_bits));
            continue;
        }
        let [rx, ry] = ray_xy(i);
        let length = (rx * rx + ry * ry + 1.).sqrt();
        let facing = (f64::from(p.surface_normal[0]) * rx
            + f64::from(p.surface_normal[1]) * ry
            + f64::from(p.surface_normal[2]))
            / length;
        let f0 = ((1.333f64 - 1.) / (1.333 + 1.)).powi(2);
        let fresnel = f0 + (1. - f0) * (1. + facing).powi(5);
        let weight = f64::from(films[i][0])
            * f64::from(diag[i][1])
            * f64::from(material[i][1])
            * f64::from(reflected[i][3])
            * fresnel;
        for k in 0..3 {
            let old_lane = f64::from(old[i][k]);
            let darkening = 0.35 * f64::from(diag[i][1]) * f64::from(p.diffuse[k]);
            let known = f64::from(p.diffuse[k]) * (1. - 0.35 * f64::from(diag[i][1]));
            if darkening < f64::from(f32::MIN_POSITIVE)
                || known < f64::from(f32::MIN_POSITIVE)
                || known > old_lane
                || old[i][k].to_bits() == 64f32.to_bits()
                || old[i][k].to_bits() == p.original[k].to_bits()
            {
                assert_eq!(final_color[i][k].to_bits(), old[i][k].to_bits());
                continue;
            }
            let expected =
                (old_lane + weight * (f64::from(reflected[i][k]) - known)).clamp(0., 64.);
            close(final_color[i][k], expected, 0.00008);
            stats[0] += usize::from(final_color[i][k] > old[i][k]);
            stats[1] += usize::from(final_color[i][k] < old[i][k]);
        }
        if i == EDGE {
            assert!(reflected[i][3] > 0. && reflected[i][3] < 0.1);
            stats[3] += 1;
        }
    }
    assert!(stats.into_iter().all(|n| n > 0), "{stats:?}");
    for i in [DRY, BAD_FILM, ZERO_FILM, BAD_ROUGH] {
        assert!(hit[i][3] == 1. && reflected[i][3] > 0.);
        assert_eq!(final_color[i].map(f32::to_bits), old[i].map(f32::to_bits));
        assert_eq!(
            diag[i][0].to_bits(),
            if i == DRY { 0u32 } else { 2f32.to_bits() }
        );
    }
    assert!(hit[TINY][3] == 1. && reflected[TINY][3] > 0. && diag[TINY][0] == 2.);
    let min_normal = f64::from(f32::MIN_POSITIVE);
    let tiny_dark = 0.35 * f64::from(diag[TINY][1]) * f64::from(src.values[TINY].diffuse[1]);
    let tiny_retained = f64::from(src.values[TINY].diffuse[1]) - tiny_dark;
    assert!(tiny_dark > 0. && tiny_dark < min_normal && tiny_retained > min_normal);
    for k in [0, 1] {
        assert_eq!(
            old[TINY][k].to_bits(),
            src.values[TINY].original[k].to_bits()
        );
        assert_eq!(final_color[TINY][k].to_bits(), old[TINY][k].to_bits());
    }
    assert!(final_color[TINY][2] > old[TINY][2]);
    assert!(hit[ROUNDED][3] == 1. && reflected[ROUNDED][3] > 0. && diag[ROUNDED][0] == 2.);
    let rounded_dark =
        0.35 * f64::from(diag[ROUNDED][1]) * f64::from(src.values[ROUNDED].diffuse[0]);
    let original = src.values[ROUNDED].original[0];
    assert!(rounded_dark >= min_normal);
    assert_eq!(
        ((f64::from(original) - rounded_dark) as f32).to_bits(),
        original.to_bits()
    );
    assert_eq!(old[ROUNDED][0].to_bits(), original.to_bits());
    assert_eq!(final_color[ROUNDED][0].to_bits(), old[ROUNDED][0].to_bits());
    assert!(final_color[ROUNDED][2] > old[ROUNDED][2]);
    assert!(hit[CAP][3] == 1. && old[CAP][0] == 64.);
    assert_eq!(final_color[CAP][0].to_bits(), old[CAP][0].to_bits());
    assert_eq!(hit[MISS], [0.; 4]);
    assert_eq!(
        final_color[MISS].map(f32::to_bits),
        old[MISS].map(f32::to_bits)
    );
    planner.commit(action).unwrap();
    let mut next = frame;
    next.weather.geometry.stamp.submission = NonZeroU64::new(2).unwrap();
    next.weather.geometry.stamp.frame = NonZeroU64::new(2).unwrap();
    assert_eq!(
        planner.plan(false, next, None, None, SETTINGS),
        Ok(puddle::Action::Original)
    );
    let off = [NativeBinding {
        id: ResourceId(0),
        declared_backing: Some(11),
        source: Source::Input {
            texture: &src.inputs[0].texture,
            srv: &src.inputs[0].srv,
            producer_epoch: ep,
            producer_submission: 2,
        },
    }];
    let receipt = unsafe { graph.execute_frame(OFF, ep, 2, None, &off).unwrap() };
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&src.inputs[0].texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (3, 0));
    assert!(planner.committed().is_none());
    assert_eq!(snapshot(&c), before);
    exact(&read_color(&d, &c, output(&arena, set, 6)), &final_color);
    src.verify(&d, &c);
    writeln!(std::io::stdout().lock(),"PASS owned G09 puddle SSR WARP gain={} loss={} miss={} edge={} wet={} water={} independent_trace={} raw_water_receipts=true active_dispatches=3 off_dispatches=0 physical_GPU_timing=not_measured GTA=unverified",
        stats[0],stats[1],stats[2],stats[3],stats[4],stats[5],stats[6]).unwrap();
}
