//! Reuse the native graph's existing WARP device, exact F4 resources, state
//! observer and readback. Test-only compiler; no renderer SDK invocation.
use super::*;
use gge_gfx_d3d11::graph_executor::{
    COLOR_GRADE_CONSTANT_BYTES, ColorGradeConstants, ColorGradeControlError, ColorGradeRecipe,
};
use gge_shader_pack::{
    Layout, color_grade as grade, offline_manifest,
    preview::{FrameKey, View, ViewFormat},
    verify_color_grade_owned_bundle,
};
use std::{ffi::CStr, fs, io::Write as _, path::PathBuf};
#[path = "lens_optics.rs"]
mod lens_optics_fixture;

const GRADE: PlanId = PlanId(17);
const PASS: PassId = PassId(17);
pub(super) const GRADE_SHAPE: Shape = Shape {
    domain: Domain::DisplayLinearRec709,
    ..SHAPE
};
const HLSL_GRADE: &[u8] = include_bytes!("../../../../shaders/post/owned_color_grade_cs.hlsl");
fn grade_plan(active: bool, shape: Shape) -> CheckedExecutionPlan {
    let v = Variant::new(u8::from(active)).unwrap();
    let resources = [
        Resource {
            id: ResourceId(0),
            shape,
            storage: Storage::Input { backing: 10 },
        },
        Resource {
            id: ResourceId(1),
            shape,
            storage: Storage::Retained,
        },
    ];
    let ports = resources.map(|r| Port {
        id: r.id,
        expected: r.shape,
    });
    let passes = [Pass {
        id: PASS,
        name: "owned display-linear grade",
        reads: &ports[..1],
        writes: &ports[1..],
        after: &[],
        variants: Variants::only(Variant::new(1).unwrap()),
    }];
    let exports = [ResourceId(u16::from(active))];
    let compiled = compile(&resources, &passes, &exports, v).unwrap();
    CheckedExecutionPlan::new(
        if active { GRADE } else { OFF },
        if active {
            Mode::Execute
        } else {
            Mode::Bypass {
                original: ResourceId(0),
            }
        },
        PlanSpec {
            resources: &resources,
            passes: &passes,
            exports: &exports,
            history: &[],
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}
// Shared by the two actual owned display-linear fixtures. Each caller still
// supplies the exact source, entry, closed layout and named bundle verifier.
pub(super) fn verified_program(
    source: &[u8],
    source_name: PCSTR,
    entry: PCSTR,
    layout: Layout,
    prefix: &str,
    verify: fn(&std::path::Path) -> Result<Box<[u8]>, gge_shader_pack::PackError>,
) -> Box<[u8]> {
    let (mut code, mut diagnostic) = (None, None);
    if let Err(e) = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            source_name,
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
    } {
        let detail = diagnostic.map(|b| unsafe {
            String::from_utf8_lossy(std::slice::from_raw_parts(
                b.GetBufferPointer().cast::<u8>(),
                b.GetBufferSize(),
            ))
            .into_owned()
        });
        panic!("actual owned {prefix} SM5 compile {e:?} {detail:?}");
    }
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    // Fresh, test-owned directory, the identical bytes used for manifest
    // verification, actual reflection and native CreateComputeShader.
    struct Bundle(PathBuf, &'static str);
    impl Drop for Bundle {
        fn drop(&mut self) {
            for name in [self.1, "manifest.json"] {
                let _ = fs::remove_file(self.0.join(name));
            }
            let _ = fs::remove_dir(&self.0);
        }
    }
    let path = std::env::temp_dir().join(format!(
        "gge-{prefix}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&path).unwrap();
    let [spec] = layout.specs() else {
        panic!("exactly one program")
    };
    let bundle = Bundle(path, spec.file);
    fs::File::create_new(bundle.0.join(spec.file))
        .unwrap()
        .write_all(bytes)
        .unwrap();
    let manifest = offline_manifest(&bundle.0, layout).unwrap();
    fs::File::create_new(bundle.0.join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let verified = verify(&bundle.0).unwrap();
    assert_eq!(&*verified, bytes);

    verified
}
fn compiled_verified(d: &ID3D11Device) -> ID3D11ComputeShader {
    let verified = verified_program(
        HLSL_GRADE,
        s!("gge-owned-color-grade.hlsl"),
        s!("CSOwnedColorGrade"),
        Layout::ColorGradeOwnedLab,
        "color-grade",
        verify_color_grade_owned_bundle,
    );
    let mut raw = std::ptr::null_mut();
    unsafe {
        D3DReflect(
            verified.as_ptr().cast(),
            verified.len(),
            &ID3D11ShaderReflection::IID,
            &mut raw,
        )
        .unwrap();
    }
    assert!(!raw.is_null());
    let reflection = unsafe { ID3D11ShaderReflection::from_raw(raw) };
    let mut desc = D3D11_SHADER_DESC::default();
    unsafe { reflection.GetDesc(&mut desc).unwrap() }
    assert_eq!(
        (desc.Version, desc.ConstantBuffers, desc.BoundResources),
        (0x0005_0050, 1, 3)
    );
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { reflection.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        64
    );
    assert_eq!([x, y, z], [8, 8, 1]);
    let cb = unsafe {
        reflection
            .GetConstantBufferByName(s!("GradeConstants"))
            .unwrap()
    };
    let mut info = D3D11_SHADER_BUFFER_DESC::default();
    unsafe { cb.GetDesc(&mut info).unwrap() }
    assert_eq!(
        (info.Size, info.Variables),
        (COLOR_GRADE_CONSTANT_BYTES as u32, 3)
    );
    for (name, offset, ty) in [
        (s!("GainsSaturation"), 0, D3D_SVT_FLOAT),
        (s!("ContrastReserved"), 16, D3D_SVT_FLOAT),
        (s!("ExtentReserved"), 32, D3D_SVT_UINT),
    ] {
        let member = unsafe { cb.GetVariableByName(name).unwrap() };
        let mut v = D3D11_SHADER_VARIABLE_DESC::default();
        let mut t = D3D11_SHADER_TYPE_DESC::default();
        unsafe {
            member.GetDesc(&mut v).unwrap();
            member.GetType().unwrap().GetDesc(&mut t).unwrap();
        }
        assert_eq!(
            (v.StartOffset, v.Size, t.Class, t.Type, t.Rows, t.Columns),
            (offset, 16, D3D_SVC_VECTOR, ty, 1, 4)
        );
    }
    for (name, ty) in [
        (c"GradeConstants", D3D_SIT_CBUFFER),
        (c"DisplayLinear", D3D_SIT_TEXTURE),
        (c"GradedLinear", D3D_SIT_UAV_RWTYPED),
    ] {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            reflection
                .GetResourceBindingDescByName(PCSTR(name.as_ptr().cast()), &mut b)
                .unwrap();
        }
        assert_eq!((b.Type, b.BindPoint, b.BindCount), (ty, 0, 1));
        assert_eq!(unsafe { CStr::from_ptr(b.Name.as_ptr().cast()) }, name);
        if ty != D3D_SIT_CBUFFER {
            assert_eq!(
                (b.Dimension, b.ReturnType),
                (D3D_SRV_DIMENSION_TEXTURE2D, D3D_RETURN_TYPE_FLOAT)
            );
        }
    }
    let mut shader = None;
    unsafe {
        d.CreateComputeShader(&verified, None::<&ID3D11ClassLinkage>, Some(&mut shader))
            .unwrap()
    }
    shader.unwrap()
}
// Independent f64 recomputation: common-scale intersection of the chroma ray
// with all three unit-gamut interval constraints. Never reads shader output.
fn oracle(p: [f32; 4], controls: grade::Controls) -> [f64; 4] {
    let (gains, sat, contrast) = controls.parameters();
    let mut rgb: [f64; 3] = std::array::from_fn(|i| f64::from(p[i]) * f64::from(gains[i]));
    let m = rgb.into_iter().fold(1., f64::max);
    rgb.iter_mut().for_each(|c| *c /= m);
    let y: f64 = rgb
        .into_iter()
        .zip([0.2126, 0.7152, 0.0722])
        .map(|(value, weight)| value * weight)
        .sum();
    let y2 = y + (f64::from(contrast) - 1.) * (6. * y * y - 4. * y * y * y - 2. * y);
    let chroma = rgb.map(|c| (c - y) * f64::from(sat));
    let scale = chroma
        .into_iter()
        .filter(|&v| v != 0.)
        .map(|v| if v > 0. { (1. - y2) / v } else { -y2 / v })
        .fold(1., f64::min);
    [
        y2 + scale * chroma[0],
        y2 + scale * chroma[1],
        y2 + scale * chroma[2],
        f64::from(p[3]),
    ]
}
pub(super) fn exact(a: &[[f32; 4]], b: &[[f32; 4]]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits))
}
pub(super) fn consume(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    receipt: &gge_gfx_d3d11::graph_executor::NativeFrameReceipt<'_>,
    consumer: &Tex,
    expected_backing: &ID3D11Texture2D,
) {
    let mut exports = receipt.exports();
    let output = exports.next().unwrap();
    assert!(exports.next().is_none());
    assert_eq!(identity(output.texture()), identity(expected_backing));
    assert_ne!(identity(output.texture()), identity(&consumer.texture));
    unsafe {
        c.CopyResource(&consumer.texture, output.texture());
        c.Flush();
        d.GetDeviceRemovedReason().unwrap();
    }
}
pub(super) fn proof(frame: FrameKey, source: View) -> grade::Evidence {
    grade::Evidence {
        frame,
        source,
        stage: grade::Stage::OwnedPostToneMapDisplayLinearRec709,
    }
}
pub(super) fn chart() -> [[f32; 4]; (W * H) as usize] {
    [
        [0., 0., 0., -0.],
        [1., 1., 1., 1.],
        [0.5, 0.5, 0.5, 0.7],
        [0.1, 0.1, 0.1, 0.3],
        [0.85, 0.85, 0.85, 0.9],
        [1., 0., 0., 0.2],
        [0., 1., 0., 0.4],
        [0., 0., 1., 0.6],
        [0.9, 0.45, 0.05, 0.8],
        [0.17, 0.63, 0.95, 0.1],
        [0.6, 0.95, 0.6, 0.35],
        [f32::from_bits(1), 0.2, 0.95, 0.],
        [-f32::from_bits(1), 0.3, 0.5, 0.25],
        [0.8, 1.001, 0.4, 0.75],
        [0.6, 0.2, 0.4, -0.01],
    ]
}
#[test]
fn actual_owned_grade_verified_graph_raw_identity_and_gamut() {
    run_owned_grade();
    lens_optics_fixture::exercise();
}

#[inline(never)]
fn run_owned_grade() {
    // The test-only x64 caller's DAZ/FTZ mode must not change raw control
    // admission. Keep the shader-pack's forbid(unsafe_code) intact. FXSAVE
    // reports the CPU's writable MXCSR mask; never set unsupported bits.
    #[repr(align(16))]
    struct FxState([u8; 512]);
    let mut fx = FxState([0; 512]);
    unsafe {
        std::arch::asm!("fxsave [{}]", in(reg) fx.0.as_mut_ptr(), options(nostack, preserves_flags));
    }
    let saved = u32::from_le_bytes(fx.0[24..28].try_into().unwrap());
    let writable = u32::from_le_bytes(fx.0[28..32].try_into().unwrap());
    if writable & 0x8040 == 0x8040 {
        struct Restore(u32);
        impl Drop for Restore {
            fn drop(&mut self) {
                unsafe {
                    std::arch::asm!("ldmxcsr [{}]", in(reg) &self.0, options(nostack, preserves_flags))
                }
            }
        }
        let restore = Restore(saved);
        let mode = saved | 0x8040;
        unsafe { std::arch::asm!("ldmxcsr [{}]", in(reg) &mode, options(nostack, preserves_flags)) }
        let results = [
            0x8000_0001u32,
            0x807f_ffff,
            0x8000_0000,
            1,
            0x007f_ffff,
            0x0080_0000,
        ]
        .map(|bits| {
            grade::Controls::new([1.; 3], f32::from_bits(std::hint::black_box(bits)), 1.)
                .map(|p| p.parameters().1.to_bits())
        });
        drop(restore);
        assert_eq!(
            results,
            [
                Err(grade::Refusal::Controls),
                Err(grade::Refusal::Controls),
                Ok(0),
                Ok(0),
                Ok(0),
                Ok(0x0080_0000)
            ]
        );
    }
    let (d, c) = device();
    let ep = epoch(1);
    let original = texture(&d);
    let consumer = texture(&d);
    let chart = chart();
    assert_eq!(chart.len(), (W * H) as usize);
    upload(&c, &original, &chart);
    let source = View {
        resource: NonZeroU64::new(identity(&original.texture) as u64).unwrap(),
        format: ViewFormat::Rgba32Float,
        extent: [W, H],
        samples: 1,
        mip_level: 0,
        array_slice: 0,
    };
    let frame = |n| FrameKey {
        device_generation: NonZeroU64::new(ep.device_generation).unwrap(),
        frame_id: NonZeroU64::new(n).unwrap(),
    };
    let binding = |n| NativeBinding {
        id: ResourceId(0),
        declared_backing: Some(10),
        source: Source::Input {
            texture: &original.texture,
            srv: &original.srv,
            producer_epoch: ep,
            producer_submission: n,
        },
    };
    // Cold OFF and neutral literally take the original, before any grade shader,
    // native CB or arena exists. Only the distinct consumer copy is required.
    let mut off = unsafe {
        GraphExecutor::attach_mixed(&c, ep, vec![grade_plan(false, GRADE_SHAPE)], &[]).unwrap()
    };
    for (i, (enabled, params)) in [(false, None), (true, Some(grade::Controls::NEUTRAL))]
        .into_iter()
        .enumerate()
    {
        let n = i as u64 + 1;
        assert_eq!(
            grade::select(enabled, params, frame(n), source, None),
            Ok(grade::Action::Original)
        );
        let bindings = [binding(n)];
        let receipt = unsafe { off.execute_frame(OFF, ep, n, None, &bindings).unwrap() };
        assert!(receipt.logical().bypass());
        consume(&d, &c, &receipt, &consumer, &original.texture);
        assert!(exact(&read(&d, &c, &consumer.texture), &chart));
        assert_eq!((off.issued_dispatches(), off.issued_draws()), (0, 0));
    }
    drop(off);

    let cs = compiled_verified(&d);
    let controls = unsafe { ColorGradeConstants::new(&c, ep, [W, H]).unwrap() };
    let generic = PassRecipe::Compute(ComputeRecipe {
        plan: GRADE,
        pass: PASS,
        shader: &cs,
        classes: &[],
        constants: &[],
        samplers: &[],
        threads: [8, 8],
    });
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(&c, ep, vec![grade_plan(true, GRADE_SHAPE)], &[generic])
        },
        Err(GraphError::InvalidRecipe(..))
    ));
    let recipe = PassRecipe::DisplayColorGrade(ColorGradeRecipe {
        plan: GRADE,
        pass: PASS,
        shader: &cs,
        constants: &controls,
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, ep, vec![grade_plan(true, SHAPE)], &[recipe]) },
        Err(GraphError::InvalidRecipe(..))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(&c, ep, vec![grade_plan(true, GRADE_SHAPE)], &[recipe]).unwrap()
    };
    let mut a = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = a
        .configure(&[ResourceDesc::Texture {
            width: W,
            height: H,
            format: TextureFormat::Rgba32Float,
            role: TextureRole::Storage,
        }])
        .unwrap()
    else {
        panic!()
    };
    let ticket = a.ticket(set, 0).unwrap();
    let target = arena_texture(&a, ticket).0;
    let before = state(&c);
    let mut changed = 0;
    for (i, params) in [
        grade::Controls::new([1.5, 0.8, 0.55], 1.7, 1.4).unwrap(),
        grade::Controls::new([1.; 3], 0., 0.5).unwrap(),
        grade::Controls::new([0.5, 2., 1.], 2., 1.5).unwrap(),
    ]
    .into_iter()
    .enumerate()
    {
        let n = i as u64 + 3;
        let f = frame(n);
        let grade::Action::Grade(work) =
            grade::select(true, Some(params), f, source, Some(proof(f, source))).unwrap()
        else {
            panic!()
        };
        assert_eq!((work.source(), work.frame()), (source, f));
        let inputs = [
            binding(n),
            NativeBinding {
                id: ResourceId(1),
                declared_backing: None,
                source: Source::Arena { ticket },
            },
        ];
        assert!(matches!(
            unsafe { graph.execute_frame(GRADE, ep, n, Some(&a), &inputs) },
            Err(GraphError::InvalidColorGradeControls(..))
        ));
        if i == 0 {
            let mut bad = work.wire();
            bad[32..36].copy_from_slice(&(W + 1).to_le_bytes());
            assert_eq!(
                unsafe { controls.update(&c, ep, n - 1, &bad) },
                Err(ColorGradeControlError::InvalidControls)
            );
        }
        unsafe { controls.update(&c, ep, n, &work.wire()).unwrap() };
        let receipt = unsafe {
            graph
                .execute_frame(GRADE, ep, n, Some(&a), &inputs)
                .unwrap()
        };
        consume(&d, &c, &receipt, &consumer, target);
        assert_eq!(graph.issued_dispatches(), i as u64 + 1);
        assert_eq!(state(&c), before);
        let out = read(&d, &c, &consumer.texture);
        for (k, (&p, &v)) in chart.iter().zip(&out).enumerate() {
            if k >= 12 {
                assert_eq!(
                    p.map(f32::to_bits),
                    v.map(f32::to_bits),
                    "raw malformed fallback {k}"
                );
                continue;
            }
            assert_eq!(p[3].to_bits(), v[3].to_bits(), "raw alpha {k}");
            let expected = oracle(p, params);
            for (got, want) in v[..3].iter().zip(expected) {
                assert!(
                    (0.0..=1.).contains(got) && (f64::from(*got) - want).abs() < 2e-6,
                    "grade pixel {k}: {v:?} vs {expected:?}"
                );
            }
            if v[..3] != p[..3] {
                changed += 1;
            }
            if i == 1 {
                assert!((v[0] - v[1]).abs() < 1e-6 && (v[1] - v[2]).abs() < 1e-6);
            }
        }
    }
    assert!(changed > 15);
    assert!(exact(&read(&d, &c, &original.texture), &chart));
    unsafe { d.GetDeviceRemovedReason().unwrap() };
}
