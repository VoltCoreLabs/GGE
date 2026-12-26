//! One actual native explicit LUT fixture, reusing the display-linear grade
//! chart/verified program/consumer and existing graph native helpers.
use super::color_grade::{GRADE_SHAPE, chart, consume, exact, proof, verified_program};
use super::*;
use gge_gfx_d3d11::graph_executor::{ColorLutAtlas, ColorLutError, ColorLutRecipe};
use gge_shader_pack::{
    Layout, color_lut as lut,
    preview::{FrameKey, View, ViewFormat},
    verify_color_lut_owned_bundle,
};
use std::fmt::Write as _;

const LUT: PlanId = PlanId(18);
const PASS: PassId = PassId(18);
const HLSL_LUT: &[u8] = include_bytes!("../../../../shaders/post/owned_color_lut_cs.hlsl");
fn lut_plan(active: bool, shape: Shape, atlas_shape: Shape) -> CheckedExecutionPlan {
    let v = Variant::new(u8::from(active)).unwrap();
    let resources = [
        Resource {
            id: ResourceId(0),
            shape,
            storage: Storage::Input { backing: 10 },
        },
        Resource {
            id: ResourceId(1),
            shape: atlas_shape,
            storage: Storage::Input { backing: 11 },
        },
        Resource {
            id: ResourceId(2),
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
        name: "owned display-linear LUT",
        reads: &ports[..2],
        writes: &ports[2..],
        after: &[],
        variants: Variants::only(Variant::new(1).unwrap()),
    }];
    let exports = [ResourceId(if active { 2 } else { 0 })];
    let compiled = compile(&resources, &passes, &exports, v).unwrap();
    CheckedExecutionPlan::new(
        if active { LUT } else { OFF },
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
        HLSL_LUT,
        s!("gge-owned-color-lut.hlsl"),
        s!("CSOwnedColorLut"),
        Layout::ColorLutOwnedLab,
        "color-lut",
        verify_color_lut_owned_bundle,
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
        (0x0005_0050, 0, 3)
    );
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { reflection.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        64
    );
    assert_eq!([x, y, z], [8, 8, 1]);
    for (name, ty, slot) in [
        (s!("DisplayLinear"), D3D_SIT_TEXTURE, 0),
        (s!("LutAtlas"), D3D_SIT_TEXTURE, 1),
        (s!("LutLinear"), D3D_SIT_UAV_RWTYPED, 0),
    ] {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            reflection
                .GetResourceBindingDescByName(name, &mut b)
                .unwrap()
        }
        assert_eq!(
            (b.Type, b.BindPoint, b.BindCount, b.Dimension, b.ReturnType),
            (
                ty,
                slot,
                1,
                D3D_SRV_DIMENSION_TEXTURE2D,
                D3D_RETURN_TYPE_FLOAT
            )
        );
    }
    let mut result = None;
    unsafe {
        d.CreateComputeShader(&bytes, None::<&ID3D11ClassLinkage>, Some(&mut result))
            .unwrap()
    };
    result.unwrap()
}
// Explicit nonseparable/asymmetric authored node function. RGB axes have
// different dependencies and nonlinear samples, so wrong atlas ordering,
// nearest-only lookup and swapping interpolation axes are observable.
fn node(r: f64, g: f64, b: f64) -> [f64; 3] {
    [
        0.07 + 0.48 * r * r + 0.18 * g + 0.08 * b + 0.07 * r * b,
        0.06 + 0.42 * b * b + 0.22 * r + 0.11 * g + 0.08 * r * g,
        0.04 + 0.58 * g * g + 0.11 * b + 0.09 * r + 0.08 * g * b,
    ]
}
fn fixture_cube(edge: u32, identity: bool) -> lut::Lut {
    let mut text = format!(
        "TITLE \"Owned test chart\"\nLUT_3D_SIZE {edge}\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n"
    );
    let denom = f64::from(edge - 1);
    for b in 0..edge {
        for g in 0..edge {
            for r in 0..edge {
                let [r, g, b] = [r, g, b].map(|i| f64::from(i) / denom);
                let [x, y, z] = if identity { [r, g, b] } else { node(r, g, b) };
                writeln!(&mut text, "{x:.9} {y:.9} {z:.9}").unwrap();
            }
        }
    }
    lut::Lut::parse(text.as_bytes()).unwrap()
}
// Independent f64 barycentric product over all eight known lattice corners.
// The node oracle evaluates the authored chart, not uploaded/observed data.
fn oracle(rgb: [f32; 3], n: u32) -> [f64; 3] {
    let denominator = f64::from(n - 1);
    let u = rgb.map(|x| f64::from(x) * denominator);
    let origin = u.map(|x| (x.floor() as u32).min(n - 2));
    let t = std::array::from_fn::<_, 3, _>(|i| u[i] - f64::from(origin[i]));
    let mut result = [0.; 3];
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                let bits = [r, g, b];
                let weight = (0..3)
                    .map(|i| if bits[i] == 0 { 1. - t[i] } else { t[i] })
                    .product::<f64>();
                let [r, g, b] =
                    std::array::from_fn(|i| f64::from(origin[i] + bits[i]) / denominator);
                for (sum, v) in result.iter_mut().zip(node(r, g, b)) {
                    *sum += v * weight;
                }
            }
        }
    }
    result
}
#[test]
fn actual_owned_immutable_lut_trilinear_and_no_optional_identity() {
    let (d, c) = device();
    let ep = epoch(1);
    let original = texture(&d);
    let consumer = texture(&d);
    let chart = chart();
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
    let atlas_shape = Shape {
        width: 9,
        height: 3,
        samples: 1,
        format: Format::Rgba32Float,
        domain: Domain::DisplayLutAtlas,
    };
    let mut off = unsafe {
        GraphExecutor::attach_mixed(&c, ep, vec![lut_plan(false, GRADE_SHAPE, atlas_shape)], &[])
            .unwrap()
    };
    let identity_lut = fixture_cube(3, true);
    assert!(identity_lut.is_identity());
    assert!(matches!(
        unsafe { ColorLutAtlas::new(&d, ep, identity_lut.edge(), identity_lut.atlas_pixels()) },
        Err(ColorLutError::Identity)
    ));
    for (i, (enabled, selected)) in [
        (false, None),
        (
            true,
            Some((&identity_lut, lut::LutSpace::OwnedDisplayLinearRec709)),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let n = i as u64 + 1;
        assert!(matches!(
            lut::select(enabled, selected, frame(n), source, None),
            Ok(lut::Action::Original)
        ));
        let bindings = [binding(n)];
        let receipt = unsafe { off.execute_frame(OFF, ep, n, None, &bindings).unwrap() };
        assert!(receipt.logical().bypass());
        consume(&d, &c, &receipt, &consumer, &original.texture);
        assert!(exact(&read(&d, &c, &consumer.texture), &chart));
        assert_eq!((off.issued_dispatches(), off.issued_draws()), (0, 0));
    }
    drop(off);

    let lut = fixture_cube(3, false);
    let f = frame(3);
    let lut::Action::Apply(work) = lut::select(
        true,
        Some((&lut, lut::LutSpace::OwnedDisplayLinearRec709)),
        f,
        source,
        Some(proof(f, source)),
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!((work.source(), work.frame()), (source, f));
    let selected = work.lut();
    let mut bad = selected.atlas_pixels().to_vec();
    bad[0][0] = f32::from_bits(0x8000_0001);
    assert!(matches!(
        unsafe { ColorLutAtlas::new(&d, ep, selected.edge(), &bad) },
        Err(ColorLutError::Grid)
    ));
    let atlas =
        unsafe { ColorLutAtlas::new(&d, ep, selected.edge(), selected.atlas_pixels()).unwrap() };
    // Even an independently created identical numeric atlas is a different
    // native backing and must not substitute for the registered immutable one.
    let other =
        unsafe { ColorLutAtlas::new(&d, ep, selected.edge(), selected.atlas_pixels()).unwrap() };
    assert_eq!(atlas.shape(), atlas_shape);
    let cs = compiled(&d);
    let generic = PassRecipe::Compute(ComputeRecipe {
        plan: LUT,
        pass: PASS,
        shader: &cs,
        classes: &[],
        constants: &[],
        samplers: &[],
        threads: [8, 8],
    });
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                ep,
                vec![lut_plan(true, GRADE_SHAPE, atlas_shape)],
                &[generic],
            )
        },
        Err(GraphError::InvalidRecipe(..))
    ));
    let recipe = PassRecipe::DisplayColorLut(ColorLutRecipe {
        plan: LUT,
        pass: PASS,
        shader: &cs,
        atlas: &atlas,
    });
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(&c, ep, vec![lut_plan(true, SHAPE, atlas_shape)], &[recipe])
        },
        Err(GraphError::InvalidRecipe(..))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(
            &c,
            ep,
            vec![lut_plan(true, GRADE_SHAPE, atlas_shape)],
            &[recipe],
        )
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
    let out_binding = NativeBinding {
        id: ResourceId(2),
        declared_backing: None,
        source: Source::Arena { ticket },
    };
    let before = state(&c);
    for rejected in [
        other.binding(ResourceId(1), 11, 3).unwrap(),
        atlas.binding(ResourceId(1), 11, 2).unwrap(),
    ] {
        let rejected_bindings = [binding(3), rejected, out_binding];
        assert!(matches!(
            unsafe { graph.execute_frame(LUT, ep, 3, Some(&a), &rejected_bindings) },
            Err(GraphError::InvalidColorLutAtlas(..))
        ));
        assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
        assert_eq!(state(&c), before);
    }
    let bindings = [
        binding(3),
        atlas.binding(ResourceId(1), 11, 3).unwrap(),
        out_binding,
    ];
    let receipt = unsafe {
        graph
            .execute_frame(LUT, ep, 3, Some(&a), &bindings)
            .unwrap()
    };
    consume(&d, &c, &receipt, &consumer, arena_texture(&a, ticket).0);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (1, 0));
    assert_eq!(state(&c), before);
    let out = read(&d, &c, &consumer.texture);
    let mut changed = 0;
    for (k, (&p, &v)) in chart.iter().zip(&out).enumerate() {
        if k >= 12 {
            assert_eq!(p.map(f32::to_bits), v.map(f32::to_bits));
            continue;
        }
        assert_eq!(p[3].to_bits(), v[3].to_bits());
        let want = oracle([p[0], p[1], p[2]], selected.edge());
        for (got, expected) in v[..3].iter().zip(want) {
            assert!(
                (0.0..=1.).contains(got) && (f64::from(*got) - expected).abs() < 2e-6,
                "pixel{k}: {v:?} vs {want:?}"
            );
        }
        changed += usize::from(v[..3] != p[..3]);
    }
    assert!(changed >= 10);
    assert!(exact(&read(&d, &c, &original.texture), &chart));
    unsafe { d.GetDeviceRemovedReason().unwrap() };
}
