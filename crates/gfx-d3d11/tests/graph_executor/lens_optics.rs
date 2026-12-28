//! Additional sequential native lens optics in the existing named G01 grade fixture.
use super::*;
use gge_gfx_d3d11::graph_executor::{LensOpticsConstants, LensOpticsNativeInput, LensOpticsRecipe};
use gge_shader_pack::{ao, lens_optics, verify_lens_optics_owned_bundle};
const LENS: PlanId = PlanId(19);
const PASS: PassId = PassId(19);
const LENS_SHAPE: Shape = Shape {
    domain: Domain::DisplayLinearRec709,
    ..SHAPE
};
const HLSL_LENS: &[u8] = include_bytes!("../../../../shaders/post/owned_lens_optics_cs.hlsl");
fn lens_plan(active: bool, shape: Shape) -> CheckedExecutionPlan {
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
        name: "owned current display-linear lens optics",
        reads: &ports[..1],
        writes: &ports[1..],
        after: &[],
        variants: Variants::only(Variant::new(1).unwrap()),
    }];
    let exports = [ResourceId(u16::from(active))];
    let compiled = compile(&resources, &passes, &exports, v).unwrap();
    CheckedExecutionPlan::new(
        if active { LENS } else { OFF },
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
fn compiled_verified(d: &ID3D11Device) -> ID3D11ComputeShader {
    let verified = verified_program(
        HLSL_LENS,
        s!("gge-owned-lens-optics.hlsl"),
        s!("CSOwnedLensOptics"),
        Layout::LensOpticsOwnedLab,
        "lens-optics",
        verify_lens_optics_owned_bundle,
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
            .GetConstantBufferByName(s!("LensOptics"))
            .unwrap()
    };
    let mut info = D3D11_SHADER_BUFFER_DESC::default();
    unsafe { cb.GetDesc(&mut info).unwrap() }
    assert_eq!(
        (info.Size, info.Variables),
        (lens_optics::CONSTANT_BYTES as u32, 2)
    );
    for (name, offset, ty) in [
        (s!("Strengths"), 0, D3D_SVT_FLOAT),
        (s!("Extent"), 16, D3D_SVT_UINT),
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
        (c"LensOptics", D3D_SIT_CBUFFER),
        (c"DisplayLinear", D3D_SIT_TEXTURE),
        (c"LensLinear", D3D_SIT_UAV_RWTYPED),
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

fn chart() -> [[f32; 4]; (W * H) as usize] {
    [
        [f32::from_bits(1), 0.6, 0.8, -0.],
        [0.85, 0.15, 0.35, 0.75],
        [0.25, 0.9, 0.42, 0.75],
        [0.4, 0.3, 0.15, 0.75],
        [0.95, 0.45, 0.7, 0.75],
        [0.1, 0.2, 0.9, 0.75],
        [0.4, 0.5, 0.5, 0.75],
        [0.8, 0.7, 0.1, 0.75],
        [0.6, 0.4, 0.35, 0.75],
        [0.2, 0.3, 0.85, 0.25], // actual alpha discontinuity for the positive red tap at x=3
        [0.35, 0.9, 0.2, 0.75],
        [0.5, 0.1, 0.6, 0.75],
        [0.9, 0.3, 0.45, 0.75],
        [0.1, 0.85, 0.3, 0.75],
        [0.5, f32::from_bits(0x80000001), 0.2, 0.75], // malformed center raw fallback
    ]
}
fn stamp(ep: GraphEpoch, n: u64) -> ao::Stamp {
    let n = NonZeroU64::new(n).unwrap();
    ao::Stamp {
        generation: NonZeroU64::new(ep.resource_generation).unwrap(),
        frame: n,
        submission: n,
    }
}
fn loan(tex: &Tex, ep: GraphEpoch, n: u64) -> NativeBinding<'_> {
    NativeBinding {
        id: ResourceId(0),
        declared_backing: Some(10),
        source: Source::Input {
            texture: &tex.texture,
            srv: &tex.srv,
            producer_epoch: ep,
            producer_submission: n,
        },
    }
}
#[inline(never)]
fn refused(
    graph: &mut GraphExecutor<'_>,
    ep: GraphEpoch,
    n: u64,
    arena: &OwnedResources,
    rows: &[NativeBinding<'_>],
) {
    assert!(matches!(
        unsafe { graph.execute_frame(LENS, ep, n, Some(arena), rows) },
        Err(GraphError::InvalidLensOpticsControls(LENS, PASS))
    ));
}
#[inline(never)]
pub(super) fn exercise() {
    let (d, c) = device();
    let ep = epoch(1);
    let original = texture(&d);
    let consumer = texture(&d);
    let mut values = chart();
    upload(&c, &original, &values);
    let source = ao::View {
        resource: NonZeroU64::new(identity(&original.texture) as u64).unwrap(),
        format: ao::Format::Float4,
        extent: [W, H],
        samples: 1,
        mip: 0,
        slice: 0,
    };
    let zero = lens_optics::Settings {
        vignette: -0.,
        dispersion_px: 0.,
    };
    let invalid = lens_optics::Settings {
        vignette: f32::from_bits(0x80000001),
        dispersion_px: 0.,
    };
    // Truly cold OFF and both-zero selection: no optional shader, CB or arena.
    let mut off = unsafe {
        GraphExecutor::attach_mixed(&c, ep, vec![lens_plan(false, LENS_SHAPE)], &[]).unwrap()
    };
    assert_eq!(
        lens_optics::select(false, invalid, stamp(ep, 1), None),
        Ok(None)
    );
    assert_eq!(
        lens_optics::select(true, zero, stamp(ep, 2), None),
        Ok(None)
    );
    assert_eq!(
        lens_optics::select(true, invalid, stamp(ep, 2), None),
        Err(ao::Refusal::InvalidSettings)
    );
    for n in 1..=2 {
        let rows = [loan(&original, ep, n)];
        let receipt = unsafe { off.execute_frame(OFF, ep, n, None, &rows).unwrap() };
        assert!(receipt.logical().bypass());
        consume(&d, &c, &receipt, &consumer, &original.texture);
        assert!(exact(&read(&d, &c, &consumer.texture), &values));
    }
    assert_eq!((off.issued_dispatches(), off.issued_draws()), (0, 0));
    drop(off);
    let cs = compiled_verified(&d);
    let controls = unsafe { LensOpticsConstants::new(&c, ep, [W, H]).unwrap() };
    let recipe = PassRecipe::DisplayLensOptics(LensOpticsRecipe {
        plan: LENS,
        pass: PASS,
        shader: &cs,
        constants: &controls,
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, ep, vec![lens_plan(true, SHAPE)], &[recipe]) },
        Err(GraphError::InvalidRecipe(..))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(&c, ep, vec![lens_plan(true, LENS_SHAPE)], &[recipe]).unwrap()
    };
    assert!(unsafe { graph.create_profiler(&[LENS], 1) }.is_err());
    let mut arena = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena
        .configure(&[ResourceDesc::Texture {
            width: W,
            height: H,
            format: TextureFormat::Rgba32Float,
            role: TextureRole::Storage,
        }])
        .unwrap()
    else {
        panic!("actual lens output");
    };
    assert_eq!(set.generation(), ep.resource_generation);
    let ticket = arena.ticket(set, 0).unwrap();
    let target = arena_texture(&arena, ticket).0;
    let before = state(&c);
    let params = [
        lens_optics::Settings {
            vignette: 0.3,
            dispersion_px: 0.,
        },
        lens_optics::Settings {
            vignette: 0.,
            dispersion_px: 1.5,
        },
        lens_optics::Settings {
            vignette: 0.4,
            dispersion_px: 1.5,
        },
    ];
    for (i, settings) in params.into_iter().enumerate() {
        let n = i as u64 + 3;
        // Final case has the same current plane but a genuinely malformed
        // positive-weight texel, not an inferred or clamped border sample.
        if i == 2 {
            values[9][3] = 0.75;
            values[9][2] = f32::from_bits(0x80000001);
            upload(&c, &original, &values);
        }
        let evidence = lens_optics::Evidence {
            stamp: stamp(ep, n),
            source,
            stage: grade::Stage::OwnedPostToneMapDisplayLinearRec709,
        };
        if i == 0 {
            assert_eq!(
                lens_optics::select(
                    true,
                    settings,
                    stamp(ep, n),
                    Some(lens_optics::Evidence {
                        stage: grade::Stage::EncodedSceneLinearOrUnknown,
                        ..evidence
                    })
                ),
                Err(ao::Refusal::InvalidViews)
            );
            assert_eq!(
                lens_optics::select(true, settings, stamp(ep, n + 1), Some(evidence)),
                Err(ao::Refusal::StaleEvidence)
            );
        }
        let work = lens_optics::select(true, settings, stamp(ep, n), Some(evidence))
            .unwrap()
            .unwrap();
        let rows = [
            loan(&original, ep, n),
            NativeBinding {
                id: ResourceId(1),
                declared_backing: None,
                source: Source::Arena { ticket },
            },
        ];
        if i == 0 {
            refused(&mut graph, ep, n, &arena, &rows);
        }
        unsafe {
            controls
                .update(
                    &c,
                    ep,
                    n,
                    work,
                    LensOpticsNativeInput {
                        source: &original.texture,
                        source_srv: &original.srv,
                    },
                )
                .unwrap();
        }
        if i == 0 {
            let foreign = texture(&d);
            upload(&c, &foreign, &values);
            let wrong = [loan(&foreign, ep, n), rows[1]];
            refused(&mut graph, ep, n, &arena, &wrong);
            let stale = [loan(&original, ep, n - 1), rows[1]];
            refused(&mut graph, ep, n, &arena, &stale);
        }
        {
            let receipt = unsafe {
                graph
                    .execute_frame(LENS, ep, n, Some(&arena), &rows)
                    .unwrap()
            };
            consume(&d, &c, &receipt, &consumer, target);
        }
        if i == 0 {
            refused(&mut graph, ep, n, &arena, &rows);
        }
        assert_eq!(graph.issued_dispatches(), i as u64 + 1);
        assert_eq!(state(&c), before);
        let got = read(&d, &c, &consumer.texture);
        for (k, (&source_pixel, &actual)) in values.iter().zip(&got).enumerate() {
            let want = lens_optics::pixel(work, [k as u32 % W, k as u32 / W], &values).unwrap();
            for (lane, &value) in actual.iter().enumerate() {
                if want.raw_center[lane] {
                    assert_eq!(
                        value.to_bits(),
                        source_pixel[lane].to_bits(),
                        "exact raw lens case {i} pixel {k} lane {lane}"
                    );
                } else {
                    assert!(
                        (0. ..=1.).contains(&value)
                            && (f64::from(value) - want.color[lane]).abs() < 3e-6,
                        "lens case {i} pixel {k} lane {lane} actual={} expected={}",
                        value,
                        want.color[lane]
                    );
                }
            }
        }
        assert_eq!(got[7].map(f32::to_bits), values[7].map(f32::to_bits));
        assert_eq!(got[14].map(f32::to_bits), values[14].map(f32::to_bits));
        if i == 0 {
            assert_eq!(got[0][0].to_bits(), 1);
            assert_eq!(got[0][3].to_bits(), (-0.0f32).to_bits());
            assert!(got[0][1] < values[0][1] && got[1][0] < values[1][0]);
        } else if i == 1 {
            assert!(got[6][0] < values[6][0] && got[6][2] < values[6][2]);
            assert_eq!(got[6][1].to_bits(), values[6][1].to_bits());
            for k in [0, 5, 8, 9] {
                assert_eq!(got[k].map(f32::to_bits), values[k].map(f32::to_bits));
            }
        } else {
            // The malformed positive-weight red neighbor rejects both
            // chromatic footprints at i=8, without disabling vignette.
            let expected = lens_optics::pixel(work, [3, 1], &values).unwrap();
            assert!(!expected.paired_footprint && expected.gain < 1.);
            assert!(
                got[8][0] < values[8][0] && got[8][1] < values[8][1] && got[8][2] < values[8][2]
            );
        }
        assert!(exact(&read(&d, &c, &original.texture), &values));
    }
    unsafe { d.GetDeviceRemovedReason().unwrap() };
}
