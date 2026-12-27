//! One actual owned display-linear spatial edge fixture. Shares exact existing
//! native graph WARP/F4/state and reviewed grade compiler/consumer helpers.
use super::color_grade::{GRADE_SHAPE, consume, exact, proof, verified_program};
use super::*;
use gge_gfx_d3d11::graph_executor::{
    SPATIAL_AA_CONSTANT_BYTES, SpatialAaConstants, SpatialAaControlError, SpatialAaRecipe,
};
use gge_shader_pack::{
    Layout,
    preview::{FrameKey, View, ViewFormat},
    spatial_aa as aa, verify_spatial_aa_owned_bundle,
};
const AA: PlanId = PlanId(20);
const PASS: PassId = PassId(20);
const HLSL_AA: &[u8] = include_bytes!("../../../../shaders/post/owned_spatial_aa_cs.hlsl");
fn aa_plan(active: bool, shape: Shape) -> CheckedExecutionPlan {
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
        name: "owned display-linear spatial edge",
        reads: &ports[..1],
        writes: &ports[1..],
        after: &[],
        variants: Variants::only(Variant::new(1).unwrap()),
    }];
    let exports = [ResourceId(u16::from(active))];
    let compiled = compile(&resources, &passes, &exports, v).unwrap();
    CheckedExecutionPlan::new(
        if active { AA } else { OFF },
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
        HLSL_AA,
        s!("gge-owned-spatial-aa.hlsl"),
        s!("CSOwnedSpatialAa"),
        Layout::SpatialAaOwnedLab,
        "spatial-aa",
        verify_spatial_aa_owned_bundle,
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
            .GetConstantBufferByName(s!("SpatialAaConstants"))
            .unwrap()
    };
    let mut info = D3D11_SHADER_BUFFER_DESC::default();
    unsafe { cb.GetDesc(&mut info).unwrap() }
    assert_eq!(
        (info.Size, info.Variables),
        (SPATIAL_AA_CONSTANT_BYTES as u32, 2)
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
        (s!("SpatialAaConstants"), D3D_SIT_CBUFFER),
        (s!("DisplayLinear"), D3D_SIT_TEXTURE),
        (s!("SmoothedLinear"), D3D_SIT_UAV_RWTYPED),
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
    Diagonal,
    ModerateDiagonal,
    Vertical,
    Flat,
    LowContrast,
    Isolated,
    Malformed,
}
fn chart(case: Chart) -> [[f32; 4]; (W * H) as usize] {
    std::array::from_fn(|i| {
        let (x, y) = (i as u32 % W, i as u32 / W);
        let diagonal = x > y;
        let (low, high) = match case {
            Chart::ModerateDiagonal => ([0.2, 0.2, 0.2], [0.38, 0.38, 0.38]),
            Chart::LowContrast => ([0.3, 0.31, 0.32], [0.33, 0.34, 0.35]),
            _ => ([-0., 0.08, 0.12], [-0., 0.78, 0.92]),
        };
        let bright = match case {
            Chart::Vertical => x >= 2,
            Chart::Isolated => x == 2 && y == 1,
            _ => diagonal,
        };
        let [r, g, b] = if case == Chart::Flat {
            [-0., 0.2, f32::from_bits(1)]
        } else if bright {
            high
        } else {
            low
        };
        let alpha = if i == 6 { -0. } else { (i % 8) as f32 / 8. };
        if case == Chart::Malformed && i == 1 {
            [f32::from_bits(0x8000_0001), g, b, alpha]
        } else {
            [r, g, b, alpha]
        }
    })
}
fn valid(p: [f32; 4]) -> bool {
    p.into_iter().all(|v| {
        let b = v.to_bits();
        let m = b & 0x7fff_ffff;
        (b & 0x8000_0000 == 0 || m == 0) && m <= 1f32.to_bits()
    })
}
// Independent f64 reference over the actual 3×3 authored neighborhood.
// Matrix gradient via weighted differences; final blend as convex weights.
fn reference(pixels: &[[f32; 4]], i: usize, controls: aa::Controls) -> Option<[f64; 3]> {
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
    let luma = neighborhood.map(|p| {
        [p[0], p[1], p[2]]
            .into_iter()
            .map(f64::from)
            .zip([0.2126, 0.7152, 0.0722])
            .map(|(x, w)| x * w)
            .sum::<f64>()
    });
    let contrast = luma.into_iter().fold(0., f64::max) - luma.into_iter().fold(1., f64::min);
    let (t, s) = controls.parameters();
    let (t, s) = (f64::from(t), f64::from(s));
    if contrast <= t {
        return None;
    }
    let gradient = [
        (0..3)
            .map(|r| [1., 2., 1.][r] * (luma[3 * r + 2] - luma[3 * r]))
            .sum::<f64>(),
        (0..3)
            .map(|c| [1., 2., 1.][c] * (luma[6 + c] - luma[c]))
            .sum::<f64>(),
    ];
    let normal = gradient.map(f64::abs);
    let small = normal[0].min(normal[1]);
    let large = normal[0].max(normal[1]);
    let axial = [luma[3], luma[5], luma[1], luma[7]];
    let axial_min = axial.into_iter().fold(1., f64::min);
    let axial_max = axial.into_iter().fold(0., f64::max);
    let cross = [axial[1] - axial[0], axial[3] - axial[2]];
    if small == 0.
        || small / large < 0.25
        || cross
            .iter()
            .zip(gradient)
            .any(|(&d, g)| d.abs() < t / 2. || d * g <= 0.)
        || !(axial_min..=axial_max).contains(&luma[4])
    {
        return None;
    }
    let sum = normal[0] + normal[1];
    let amount = s * (2. * small / sum) * ((contrast - t) / t).min(1.);
    let weights = [
        amount * normal[0] / (2. * sum),
        amount * normal[1] / (2. * sum),
    ];
    Some(std::array::from_fn(|k| {
        (1. - amount) * f64::from(neighborhood[4][k])
            + weights[0] * (f64::from(neighborhood[3][k]) + f64::from(neighborhood[5][k]))
            + weights[1] * (f64::from(neighborhood[1][k]) + f64::from(neighborhood[7][k]))
    }))
}
#[test]
fn actual_owned_spatial_aa_oblique_edge_and_raw_bypass() {
    let (d, c) = device();
    let ep = epoch(1);
    let original = texture(&d);
    let consumer = texture(&d);
    let diagonal = chart(Chart::Diagonal);
    upload(&c, &original, &diagonal);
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
        GraphExecutor::attach_mixed(&c, ep, vec![aa_plan(false, GRADE_SHAPE)], &[]).unwrap()
    };
    for (i, (enabled, params)) in [
        (false, None),
        (
            true,
            Some(aa::Controls::new(0.125, f32::from_bits(1)).unwrap()),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let n = i as u64 + 1;
        assert_eq!(
            aa::select(enabled, params, frame(n), source, None),
            Ok(aa::Action::Original)
        );
        let inputs = [binding(n)];
        let receipt = unsafe { off.execute_frame(OFF, ep, n, None, &inputs).unwrap() };
        assert!(receipt.logical().bypass());
        consume(&d, &c, &receipt, &consumer, &original.texture);
        assert!(exact(&read(&d, &c, &consumer.texture), &diagonal));
        assert_eq!((off.issued_dispatches(), off.issued_draws()), (0, 0));
    }
    drop(off);
    let cs = compiled(&d);
    let controls = unsafe { SpatialAaConstants::new(&c, ep, [W, H]).unwrap() };
    let generic = PassRecipe::Compute(ComputeRecipe {
        plan: AA,
        pass: PASS,
        shader: &cs,
        classes: &[],
        constants: &[],
        samplers: &[],
        threads: [8, 8],
    });
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(&c, ep, vec![aa_plan(true, GRADE_SHAPE)], &[generic])
        },
        Err(GraphError::InvalidRecipe(..))
    ));
    let recipe = PassRecipe::DisplaySpatialAa(SpatialAaRecipe {
        plan: AA,
        pass: PASS,
        shader: &cs,
        constants: &controls,
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, ep, vec![aa_plan(true, SHAPE)], &[recipe]) },
        Err(GraphError::InvalidRecipe(..))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(&c, ep, vec![aa_plan(true, GRADE_SHAPE)], &[recipe]).unwrap()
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
    let params = aa::Controls::new(0.125, 0.5).unwrap();
    let witness = (W + 1) as usize;
    let mut positive_edge = false;
    for (i, case) in [
        Chart::Diagonal,
        Chart::ModerateDiagonal,
        Chart::Vertical,
        Chart::Flat,
        Chart::LowContrast,
        Chart::Isolated,
        Chart::Malformed,
    ]
    .into_iter()
    .enumerate()
    {
        let pixels = chart(case);
        upload(&c, &original, &pixels);
        let n = i as u64 + 3;
        let f = frame(n);
        let aa::Action::Apply(work) =
            aa::select(true, Some(params), f, source, Some(proof(f, source))).unwrap()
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
            unsafe { graph.execute_frame(AA, ep, n, Some(&a), &inputs) },
            Err(GraphError::InvalidSpatialAaControls(..))
        ));
        if i == 0 {
            let mut bad = work.wire();
            bad[4..8].copy_from_slice(&0.75f32.to_bits().to_le_bytes());
            assert_eq!(
                unsafe { controls.update(&c, ep, n - 1, &bad) },
                Err(SpatialAaControlError::InvalidControls)
            );
        }
        unsafe { controls.update(&c, ep, n, &work.wire()).unwrap() };
        let receipt = unsafe { graph.execute_frame(AA, ep, n, Some(&a), &inputs).unwrap() };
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
            if let Some(want) = reference(&pixels, k, params) {
                assert!(
                    v[..3]
                        .iter()
                        .zip(want)
                        .all(|(&got, next)| (0.0..=1.).contains(&got)
                            && (f64::from(got) - next).abs() < 2e-6),
                    "AA {case:?} pixel{k}: {v:?} vs {want:?}"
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
            Chart::Diagonal => {
                assert!(changed >= 2);
                // Red is a constant raw signed-zero channel despite actual
                // positive G/B smoothing of the qualified oblique edge.
                assert!(
                    out.iter()
                        .zip(&pixels)
                        .all(|(v, p)| v[0].to_bits() == p[0].to_bits())
                );
                positive_edge = out[witness][..3] != pixels[witness][..3];
                assert!(positive_edge);
            }
            Chart::ModerateDiagonal => assert!(changed >= 2),
            Chart::Malformed => {
                assert!(positive_edge);
                assert_eq!(
                    out[witness].map(f32::to_bits),
                    pixels[witness].map(f32::to_bits)
                );
            }
            _ => assert!(exact(&out, &pixels)),
        }
        assert!(exact(&read(&d, &c, &original.texture), &pixels));
    }
    unsafe { d.GetDeviceRemovedReason().unwrap() };
}
