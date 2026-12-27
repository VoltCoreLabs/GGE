//! One actual owned display-linear bounded detail fixture. Shares exact existing
//! native graph WARP/F4/state and reviewed grade compiler/consumer helpers.
use super::color_grade::{GRADE_SHAPE, consume, exact, proof, verified_program};
use super::*;
use gge_gfx_d3d11::graph_executor::{
    SHARPEN_CONSTANT_BYTES, SharpenConstants, SharpenControlError, SharpenRecipe,
};
use gge_shader_pack::{
    Layout,
    preview::{FrameKey, View, ViewFormat},
    sharpen as effect, verify_sharpen_owned_bundle,
};
const ON: PlanId = PlanId(20);
const PASS: PassId = PassId(20);
const HLSL_SHARPEN: &[u8] = include_bytes!("../../../../shaders/post/owned_sharpen_cs.hlsl");
fn sharpen_plan(active: bool, shape: Shape) -> CheckedExecutionPlan {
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
    let v = Variant::new(u8::from(active)).unwrap();
    let passes = [Pass {
        id: PASS,
        name: "owned display-linear sharpen",
        reads: &ports[..1],
        writes: &ports[1..],
        after: &[],
        variants: Variants::only(Variant::new(1).unwrap()),
    }];
    let exports = [ResourceId(u16::from(active))];
    let compiled = compile(&resources, &passes, &exports, v).unwrap();
    CheckedExecutionPlan::new(
        if active { ON } else { OFF },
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
fn compiled(d: &ID3D11Device) -> ID3D11ComputeShader {
    let bytes = verified_program(
        HLSL_SHARPEN,
        s!("gge-owned-sharpen.hlsl"),
        s!("CSOwnedSharpen"),
        Layout::SharpenOwnedLab,
        "sharpen",
        verify_sharpen_owned_bundle,
    );
    let mut raw = std::ptr::null_mut();
    unsafe {
        D3DReflect(
            bytes.as_ptr().cast(),
            bytes.len(),
            &ID3D11ShaderReflection::IID,
            &mut raw,
        )
        .unwrap()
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
            .GetConstantBufferByName(s!("SharpenConstants"))
            .unwrap()
    };
    let mut info = D3D11_SHADER_BUFFER_DESC::default();
    unsafe { cb.GetDesc(&mut info).unwrap() }
    assert_eq!(
        (info.Size, info.Variables),
        (SHARPEN_CONSTANT_BYTES as u32, 2)
    );
    for (name, offset, ty) in [
        (s!("ThresholdStrengthReserved"), 0, D3D_SVT_FLOAT),
        (s!("ExtentReserved"), 16, D3D_SVT_UINT),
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
        (s!("SharpenConstants"), D3D_SIT_CBUFFER),
        (s!("DisplayLinear"), D3D_SIT_TEXTURE),
        (s!("SharpenedLinear"), D3D_SIT_UAV_RWTYPED),
    ] {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            reflection
                .GetResourceBindingDescByName(name, &mut b)
                .unwrap()
        }
        assert_eq!((b.Type, b.BindPoint, b.BindCount), (ty, 0, 1));
        if ty != D3D_SIT_CBUFFER {
            assert_eq!(
                (b.Dimension, b.ReturnType),
                (D3D_SRV_DIMENSION_TEXTURE2D, D3D_RETURN_TYPE_FLOAT)
            );
        }
    }
    let mut result = None;
    unsafe {
        d.CreateComputeShader(&bytes, None::<&ID3D11ClassLinkage>, Some(&mut result))
            .unwrap()
    };
    result.unwrap()
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Chart {
    Midtone,
    HardStep,
    Flat,
    LowContrast,
    Malformed,
    GamutLimit,
    ContrastCap,
}
fn chart(case: Chart) -> [[f32; 4]; (W * H) as usize] {
    std::array::from_fn(|i| {
        let x = i % W as usize;
        let v = match case {
            Chart::HardStep => {
                if x < 2 {
                    0.2
                } else {
                    0.8
                }
            }
            Chart::LowContrast => 0.3 + x as f32 * 0.01,
            Chart::ContrastCap => {
                if i == 6 {
                    0.65
                } else if i == 0 {
                    0.9
                } else {
                    0.1
                }
            }
            _ => [0.10, 0.52, 0.62, 0.88, 0.94][x],
        };
        let [r, g, b] = match case {
            Chart::Flat => [-0., 0.2, f32::from_bits(1)],
            Chart::GamutLimit => match x {
                0 => [0.1; 3],
                1 => [1., 0.4, 0.4],
                2 => [0.8; 3],
                3 => [0.9; 3],
                _ => [0.94; 3],
            },
            Chart::ContrastCap => [v; 3],
            _ => [v - 0.05, v, v + 0.05],
        };
        let alpha = if i == 6 { -0. } else { (i % 8) as f32 / 8. };
        if case == Chart::Malformed && i == 1 {
            [f32::from_bits(0x8000_0001), g, b, alpha]
        } else if case == Chart::Malformed && i == 8 {
            [r, g, b, -0.01]
        } else {
            [r, g, b, alpha]
        }
    })
}
fn valid(p: [f32; 4]) -> bool {
    p.into_iter().all(|v| {
        let bits = v.to_bits();
        let m = bits & 0x7fff_ffff;
        (bits & 0x8000_0000 == 0 || m == 0) && m <= 1f32.to_bits()
    })
}
fn luma(p: [f32; 4]) -> f64 {
    [p[0], p[1], p[2]]
        .into_iter()
        .map(f64::from)
        .zip([0.2126, 0.7152, 0.0722])
        .map(|(x, w)| x * w)
        .sum::<f64>()
        .clamp(0., 1.)
}
// Independent f64 explicit nine-weight sum and interval intersection.
// No actual shader output enters the desired delta or its admission.
fn reference(
    pixels: &[[f32; 4]],
    i: usize,
    controls: effect::Controls,
) -> Option<([f64; 3], f64, f64, f64)> {
    let (w, h) = (W as usize, H as usize);
    let (x, y) = (i % w, i / w);
    if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
        return None;
    }
    let neighborhood: [[f32; 4]; 9] =
        std::array::from_fn(|k| pixels[(y - 1 + k / 3) * w + x - 1 + k % 3]);
    if !neighborhood.into_iter().all(valid) {
        return None;
    }
    let l = neighborhood.map(luma);
    let lo = l.into_iter().fold(1., f64::min);
    let hi = l.into_iter().fold(0., f64::max);
    let contrast = hi - lo;
    let (t, s) = controls.parameters();
    let (t, s) = (f64::from(t), f64::from(s));
    if contrast <= t {
        return None;
    }
    let lowpass = l
        .into_iter()
        .zip([1., 2., 1., 2., 4., 2., 1., 2., 1.])
        .map(|(v, w)| v * w / 16.)
        .sum::<f64>();
    let original = [pixels[i][0], pixels[i][1], pixels[i][2]].map(f64::from);
    let min_rgb = original.into_iter().fold(1., f64::min);
    let max_rgb = original.into_iter().fold(0., f64::max);
    let cap = contrast / 8.;
    let requested = (l[4] - lowpass) * s * ((contrast - t) / t).min(1.);
    let lower = [lo - l[4], -cap, -min_rgb]
        .into_iter()
        .fold(f64::NEG_INFINITY, f64::max);
    let upper = [hi - l[4], cap, 1. - max_rgb]
        .into_iter()
        .fold(f64::INFINITY, f64::min);
    let delta = requested.clamp(lower, upper);
    if delta.abs() < f64::from(f32::MIN_POSITIVE) {
        return None;
    }
    Some((original.map(|c| c + delta), delta, lo, hi))
}
#[test]
fn actual_owned_sharpen_bounded_midtone_and_raw_anti_halo() {
    let (d, c) = device();
    let ep = epoch(1);
    let original = texture(&d);
    let consumer = texture(&d);
    let midtone = chart(Chart::Midtone);
    upload(&c, &original, &midtone);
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
    let mut off = unsafe {
        GraphExecutor::attach_mixed(&c, ep, vec![sharpen_plan(false, GRADE_SHAPE)], &[]).unwrap()
    };
    for (i, (enabled, params)) in [
        (false, None),
        (
            true,
            Some(effect::Controls::new(0.125, f32::from_bits(1)).unwrap()),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let n = i as u64 + 1;
        assert_eq!(
            effect::select(enabled, params, frame(n), source, None),
            Ok(effect::Action::Original)
        );
        let inputs = [binding(n)];
        let receipt = unsafe { off.execute_frame(OFF, ep, n, None, &inputs).unwrap() };
        assert!(receipt.logical().bypass());
        consume(&d, &c, &receipt, &consumer, &original.texture);
        assert!(exact(&read(&d, &c, &consumer.texture), &midtone));
        assert_eq!((off.issued_dispatches(), off.issued_draws()), (0, 0));
    }
    drop(off);
    let cs = compiled(&d);
    let controls = unsafe { SharpenConstants::new(&c, ep, [W, H]).unwrap() };
    let generic = PassRecipe::Compute(ComputeRecipe {
        plan: ON,
        pass: PASS,
        shader: &cs,
        classes: &[],
        constants: &[],
        samplers: &[],
        threads: [8, 8],
    });
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(&c, ep, vec![sharpen_plan(true, GRADE_SHAPE)], &[generic])
        },
        Err(GraphError::InvalidRecipe(..))
    ));
    let recipe = PassRecipe::DisplaySharpen(SharpenRecipe {
        plan: ON,
        pass: PASS,
        shader: &cs,
        constants: &controls,
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, ep, vec![sharpen_plan(true, SHAPE)], &[recipe]) },
        Err(GraphError::InvalidRecipe(..))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(&c, ep, vec![sharpen_plan(true, GRADE_SHAPE)], &[recipe])
            .unwrap()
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
    let before = state(&c);
    let params = effect::Controls::new(0.125, 0.5).unwrap();
    let witness = (W + 1) as usize;
    let mut positive_detail = false;
    for (i, case) in [
        Chart::Midtone,
        Chart::HardStep,
        Chart::Flat,
        Chart::LowContrast,
        Chart::Malformed,
        Chart::GamutLimit,
        Chart::ContrastCap,
    ]
    .into_iter()
    .enumerate()
    {
        let pixels = chart(case);
        upload(&c, &original, &pixels);
        let n = i as u64 + 3;
        let f = frame(n);
        let effect::Action::Apply(work) =
            effect::select(true, Some(params), f, source, Some(proof(f, source))).unwrap()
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
            unsafe { graph.execute_frame(ON, ep, n, Some(&a), &inputs) },
            Err(GraphError::InvalidSharpenControls(..))
        ));
        if i == 0 {
            let mut bad = work.wire();
            bad[4..8].copy_from_slice(&0.75f32.to_bits().to_le_bytes());
            assert_eq!(
                unsafe { controls.update(&c, ep, n - 1, &bad) },
                Err(SharpenControlError::InvalidControls)
            );
        }
        unsafe { controls.update(&c, ep, n, &work.wire()).unwrap() };
        let receipt = unsafe { graph.execute_frame(ON, ep, n, Some(&a), &inputs).unwrap() };
        consume(&d, &c, &receipt, &consumer, arena_texture(&a, ticket).0);
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            (i as u64 + 1, 0)
        );
        assert_eq!(state(&c), before);
        let out = read(&d, &c, &consumer.texture);
        let mut changed = 0;
        for (k, (&v, &p)) in out.iter().zip(&pixels).enumerate() {
            assert_eq!(
                v[3].to_bits(),
                p[3].to_bits(),
                "raw alpha {case:?} pixel{k}"
            );
            if let Some((want, delta, lo, hi)) = reference(&pixels, k, params) {
                assert!(
                    v[..3]
                        .iter()
                        .zip(want)
                        .all(|(&got, next)| (0.0..=1.).contains(&got)
                            && (f64::from(got) - next).abs() < 2e-6),
                    "sharpen {case:?} pixel{k}: {v:?} vs {want:?}"
                );
                assert!(
                    v[..3]
                        .iter()
                        .zip(&p[..3])
                        .all(
                            |(&got, &original)| (f64::from(got) - f64::from(original) - delta)
                                .abs()
                                < 2e-6
                        ),
                    "non-neutral offset"
                );
                assert!(
                    luma(v) >= lo - 2e-6 && luma(v) <= hi + 2e-6,
                    "luma overshoot"
                );
                if v[..3] != p[..3] {
                    changed += 1;
                }
            } else {
                assert_eq!(
                    v.map(f32::to_bits),
                    p.map(f32::to_bits),
                    "raw bypass {case:?} pixel{k}"
                );
            }
        }
        match case {
            Chart::Midtone => {
                assert!(changed >= 2);
                positive_detail = out[witness][1] > pixels[witness][1];
                assert!(positive_detail && out[witness + 1][1] < pixels[witness + 1][1]);
            }
            Chart::Malformed => {
                assert!(positive_detail);
                assert_eq!(
                    out[witness].map(f32::to_bits),
                    pixels[witness].map(f32::to_bits)
                );
            }
            Chart::GamutLimit => {
                // Positive requested high-pass is genuinely present on the
                // repeated-row midtone, but red=1 gives zero upper headroom.
                let y = luma(pixels[witness]);
                assert!(y > (luma(pixels[witness - 1]) + 2. * y + luma(pixels[witness + 1])) / 4.);
                assert_eq!(pixels[witness][0], 1.);
                assert_eq!(
                    out[witness].map(f32::to_bits),
                    pixels[witness].map(f32::to_bits)
                );
            }
            Chart::ContrastCap => {
                assert!(changed > 0);
                assert!((f64::from(out[witness][1]) - 0.75).abs() < 2e-6);
            }
            _ => assert!(exact(&out, &pixels)),
        }
        assert!(exact(&read(&d, &c, &original.texture), &pixels));
    }
    unsafe { d.GetDeviceRemovedReason().unwrap() };
}
