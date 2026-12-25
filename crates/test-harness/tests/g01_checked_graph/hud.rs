//! Owned finite HDR + separately authored display HUD through one checked native
//! graph. The original HUD HLSL is the reviewed Graphics source; native compiler
//! and reflection are test-only, not a released shader compiler/manifest claim.
use super::*;
use windows::{Win32::Graphics::Direct3D::Fxc::*, core::s};

const HUD_HLSL: &[u8] = include_bytes!("../../../../shaders/post/owned_hud_composite_ps.hlsl");
const PRE_SDR: Shape = Shape {
    domain: Domain::G01SceneDisplay,
    ..SDR
};
const HUD_INPUT: Shape = Shape {
    domain: Domain::G01HudDisplay,
    ..SDR
};
const HUD_DECL: [Resource; 7] = [
    DECL[0],
    DECL[1],
    DECL[2],
    DECL[3],
    resource(4, PRE_SDR, Storage::Retained),
    resource(5, HUD_INPUT, Storage::Input { backing: 15 }),
    resource(6, SDR, Storage::Retained),
];
#[derive(Clone, Copy, PartialEq)]
enum HudMutation {
    None,
    PreviewSource,
    HudSource,
    HudMeter,
    HudDomain,
}
fn hud_plan(id: PlanId) -> CheckedExecutionPlan {
    hud_plan_variant(id, HudMutation::None)
}
fn hud_plan_variant(id: PlanId, mutation: HudMutation) -> CheckedExecutionPlan {
    let v = |n| Variant::new(n).unwrap();
    let on = Variants::only(v(1));
    let mut decl = HUD_DECL.to_vec();
    let mut history = HISTORY.to_vec();
    if matches!(
        mutation,
        HudMutation::PreviewSource | HudMutation::HudSource
    ) {
        decl.push(resource(7, HDR, Storage::Input { backing: 17 }));
    }
    if mutation == HudMutation::HudDomain {
        decl[5].shape = SDR;
    }
    if mutation == HudMutation::HudMeter {
        decl.extend([
            resource(7, HIST, Storage::Retained),
            resource(8, METER, Storage::PreviousHistory { backing: 18 }),
            resource(9, METER, Storage::NextHistory),
        ]);
        history.push(HistoryLink {
            key: HistoryKey(2),
            previous: ResourceId(8),
            next: ResourceId(9),
        });
    }
    let hist_r = [port(0, HDR)];
    let hist_w = [port(1, HIST)];
    let meter_r = [port(1, HIST)];
    let meter_w = [port(3, METER)];
    let preview_r = [
        port(
            if mutation == HudMutation::PreviewSource {
                7
            } else {
                0
            },
            HDR,
        ),
        port(3, METER),
    ];
    let preview_w = [port(4, PRE_SDR)];
    let hud_r = [
        port(4, PRE_SDR),
        port(5, decl[5].shape),
        port(
            if mutation == HudMutation::HudMeter {
                9
            } else {
                3
            },
            METER,
        ),
        port(
            if mutation == HudMutation::HudSource {
                7
            } else {
                0
            },
            HDR,
        ),
    ];
    let hud_w = [port(6, SDR)];
    let mut passes = vec![
        Pass {
            id: PassId(10),
            name: "pre-HUD HDR histogram",
            reads: &hist_r,
            writes: &hist_w,
            after: &[],
            variants: on,
        },
        Pass {
            id: PassId(20),
            name: "pre-HUD meter reset",
            reads: &meter_r,
            writes: &meter_w,
            after: &[],
            variants: on,
        },
        Pass {
            id: PassId(30),
            name: "pre-HUD scene SDR",
            reads: &preview_r,
            writes: &preview_w,
            after: &[],
            variants: on,
        },
        Pass {
            id: PassId(40),
            name: "separate display HUD",
            reads: &hud_r,
            writes: &hud_w,
            after: &[],
            variants: on,
        },
    ];
    let second_hist = [port(7, HIST)];
    let second_meter = [port(9, METER)];
    if mutation == HudMutation::HudMeter {
        passes.extend([
            Pass {
                id: PassId(11),
                name: "independent actual second histogram",
                reads: &hist_r,
                writes: &second_hist,
                after: &[],
                variants: on,
            },
            Pass {
                id: PassId(22),
                name: "independent actual second current meter",
                reads: &second_hist,
                writes: &second_meter,
                after: &[],
                variants: on,
            },
        ]);
    }
    let (mode, exports): (_, &[_]) = if id == OFF {
        (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &[ResourceId(0)],
        )
    } else {
        (
            Mode::Execute,
            &[ResourceId(6), ResourceId(4), ResourceId(3)],
        )
    };
    let compiled = compile(&decl, &passes, exports, v(id.0)).unwrap();
    if mutation == HudMutation::None && id != OFF {
        assert_eq!(
            compiled.order,
            [PassId(10), PassId(20), PassId(30), PassId(40)]
        );
    }
    CheckedExecutionPlan::new(
        id,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports,
            history: &history,
            variant: v(id.0),
        },
        &compiled,
    )
    .unwrap()
}

fn shader(device: &ID3D11Device) -> ID3D11PixelShader {
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            HUD_HLSL.as_ptr().cast(),
            HUD_HLSL.len(),
            s!("owned_hud_composite_ps.hlsl"),
            None,
            None::<&ID3DInclude>,
            s!("PSOwnedHudComposite"),
            s!("ps_5_0"),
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
        panic!("actual original HUD SM5 compile {e:?} {detail:?}");
    }
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    assert!(bytes.len() <= 1024 * 1024 && bytes.starts_with(b"DXBC"));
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
        (
            desc.Version,
            desc.ConstantBuffers,
            desc.BoundResources,
            desc.OutputParameters
        ),
        (0x0000_0050, 0, 4, 1)
    );
    let names = [
        "SceneDisplay",
        "HudDisplay",
        "ResolvedExposure",
        "CurrentHdr",
    ];
    let mut seen = [false; 4];
    for i in 0..4 {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            reflection.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        assert_eq!(
            (b.Type, b.Dimension, b.ReturnType, b.BindCount),
            (
                D3D_SIT_TEXTURE,
                D3D_SRV_DIMENSION_TEXTURE2D,
                D3D_RETURN_TYPE_FLOAT,
                1
            )
        );
        let slot = b.BindPoint as usize;
        assert!(slot < names.len() && !seen[slot]);
        assert_eq!(unsafe { b.Name.to_string().unwrap() }, names[slot]);
        seen[slot] = true;
    }
    assert_eq!(seen, [true; 4]);
    let mut output = D3D11_SIGNATURE_PARAMETER_DESC::default();
    unsafe {
        reflection.GetOutputParameterDesc(0, &mut output).unwrap();
    }
    assert_eq!(
        (
            output.SystemValueType,
            output.SemanticIndex,
            output.ComponentType,
            output.Mask
        ),
        (D3D_NAME_TARGET, 0, D3D_REGISTER_COMPONENT_FLOAT32, 15)
    );
    let mut ps = None;
    unsafe {
        device
            .CreatePixelShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut ps))
            .unwrap();
    }
    ps.unwrap()
}
fn hud_input(device: &ID3D11Device) -> Input {
    let mut texture = None;
    unsafe {
        device
            .CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: W,
                    Height: H,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut texture),
            )
            .unwrap();
    }
    let texture = texture.unwrap();
    let mut srv = None;
    unsafe {
        device
            .CreateShaderResourceView(&texture, None, Some(&mut srv))
            .unwrap();
    }
    Input {
        texture,
        srv: srv.unwrap(),
    }
}
fn scene_pixels() -> Vec<[f32; 4]> {
    (0..W * H)
        .map(|i| [0.18, 0.18, 0.18, [1.0, 0.5, 0.25, 0.75][i as usize % 4]])
        .collect()
}
fn hud_pixels(variant: u32) -> Vec<[u8; 4]> {
    (0..W * H)
        .map(|i| {
            let a = [0, 255, 64, 128, 191][i as usize % 5];
            if variant == 0 {
                [(i * 19 + 5) as u8, (i * 13 + 49) as u8, 93, a]
            } else {
                [221, (i * 7 + 99) as u8, (i * 11 + 23) as u8, a]
            }
        })
        .collect()
}
fn upload_scene(context: &ID3D11DeviceContext, source: &Input, pixels: &[[f32; 4]]) {
    assert_eq!(pixels.len(), (W * H) as usize);
    unsafe {
        context.UpdateSubresource(&source.texture, 0, None, pixels.as_ptr().cast(), W * 16, 0);
    }
}
fn upload_hud(context: &ID3D11DeviceContext, source: &Input, pixels: &[[u8; 4]]) {
    assert_eq!(pixels.len(), (W * H) as usize);
    unsafe {
        context.UpdateSubresource(&source.texture, 0, None, pixels.as_ptr().cast(), W * 4, 0);
    }
}
fn hbind<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    src: &'a Input,
    hud: &'a Input,
    tickets: [Ticket; 4],
) -> Vec<NativeBinding<'a>> {
    plan.resources()
        .iter()
        .map(|planned| {
            let r = planned.resource;
            let (declared_backing, source) = match r.id.0 {
                0 => (
                    Some(10),
                    Source::Input {
                        texture: &src.texture,
                        srv: &src.srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                ),
                1 => (None, Source::Arena { ticket: tickets[0] }),
                3 => (None, Source::Arena { ticket: tickets[1] }),
                4 => (None, Source::Arena { ticket: tickets[2] }),
                5 => (
                    Some(15),
                    Source::Input {
                        texture: &hud.texture,
                        srv: &hud.srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                ),
                6 => (None, Source::Arena { ticket: tickets[3] }),
                _ => panic!("unexpected checked HUD resource"),
            };
            NativeBinding {
                id: r.id,
                declared_backing,
                source,
            }
        })
        .collect()
}
fn decode(code: u8) -> f64 {
    let x = f64::from(code) / 255.;
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}
fn encode(linear: f64) -> u8 {
    let x = linear.clamp(0., 1.);
    let y = if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1. / 2.4) - 0.055
    };
    (y * 255.).round_ties_even() as u8
}
fn blend(scene: [u8; 4], hud: [u8; 4]) -> [u8; 4] {
    if hud[3] == 0 {
        return scene;
    }
    if hud[3] == 255 || scene[3] == 0 {
        return hud;
    }
    let ha = f64::from(hud[3]) / 255.;
    let keep = f64::from(scene[3]) / 255. * (1. - ha);
    let a = ha + keep;
    let mut result = [0; 4];
    for k in 0..3 {
        result[k] = encode((decode(hud[k]) * ha + decode(scene[k]) * keep) / a);
    }
    result[3] = (a * 255.).round_ties_even() as u8;
    result
}
fn ps_slots(c: &ID3D11DeviceContext) -> [usize; 4] {
    let mut slots = [None, None, None, None];
    unsafe {
        c.PSGetShaderResources(0, Some(&mut slots));
    }
    slots.each_ref().map(view)
}

#[test]
fn actual_checked_g01_hud_independent_from_pre_hud_histogram_and_sdr() {
    gge_shader_pack::verify_exposure_slices(META, HCS, RESET, ADAPT, PREVIEW).unwrap();
    gge_shader_pack::verify_fullscreen_slices(COPY_META, VS, COPY).unwrap();
    let (d, c) = device();
    let source = input(&d);
    let host = input(&d);
    let hud = hud_input(&d);
    upload(&c, &host, 0.125);
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let meter = ResourceDesc::Texture {
        width: 1,
        height: 1,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let sdr = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba8Unorm,
        role: TextureRole::Color,
    };
    let Configured::Allocated(set) = arena
        .configure(&[ResourceDesc::LuminanceHistogram, meter, sdr, sdr])
        .unwrap()
    else {
        panic!()
    };
    let ts = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let epoch = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let NativeView::LuminanceHistogram {
        buffer,
        uav: hist_uav,
        ..
    } = arena.view(ts[0]).unwrap().native
    else {
        panic!()
    };
    let NativeView::Texture {
        texture: pre,
        srv: pre_srv,
        rtv: Some(pre_rtv),
        ..
    } = arena.view(ts[2]).unwrap().native
    else {
        panic!()
    };
    let NativeView::Texture {
        texture: post,
        rtv: Some(post_rtv),
        ..
    } = arena.view(ts[3]).unwrap().native
    else {
        panic!()
    };
    assert_ne!(id(pre), id(post));
    let mut cs = [None, None];
    for (p, bytes) in cs.iter_mut().zip([HCS, RESET]) {
        unsafe {
            d.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(p))
                .unwrap()
        }
    }
    let [hist, reset] = cs.map(Option::unwrap);
    let (mut vs, mut ps) = (None, None);
    unsafe {
        d.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
            .unwrap();
        d.CreatePixelShader(PREVIEW, None::<&ID3D11ClassLinkage>, Some(&mut ps))
            .unwrap();
    }
    let (vs, ps) = (vs.unwrap(), ps.unwrap());
    let composite = shader(&d);
    let constants = [0.18f32, -6., 6., 0., 0.25, 1., 0.25, 0.];
    let mut cb = None;
    unsafe {
        d.CreateBuffer(
            &D3D11_BUFFER_DESC {
                ByteWidth: 32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            },
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: constants.as_ptr().cast(),
                ..Default::default()
            }),
            Some(&mut cb),
        )
        .unwrap();
    }
    let cb = [cb];
    let graphics = |pass, pixel| GraphicsRecipe {
        plan: COLD,
        pass: PassId(pass),
        vertex: &vs,
        vertex_classes: &[],
        vertex_constants: &[],
        vertex_samplers: &[],
        vertex_reads: 0,
        pixel,
        pixel_classes: &[],
        pixel_constants: &[],
        pixel_samplers: &[],
    };
    let recipes = [
        PassRecipe::LuminanceHistogram(ComputeRecipe {
            plan: COLD,
            pass: PassId(10),
            shader: &hist,
            classes: &[],
            constants: &[],
            samplers: &[],
            threads: [16, 16],
        }),
        PassRecipe::ExposureResolve(ComputeRecipe {
            plan: COLD,
            pass: PassId(20),
            shader: &reset,
            classes: &[],
            constants: &cb,
            samplers: &[],
            threads: [1, 1],
        }),
        PassRecipe::ExposurePreview(graphics(30, &ps)),
        PassRecipe::HudComposite(graphics(40, &composite)),
    ];
    // Structurally legal full native setup, wrong G01 source authority.
    // Actual checked HDR preview and HUD must name the exact current
    // histogram/resolve/source, not another compatible texture or meter.
    for (mutation, denied_pass) in [
        (HudMutation::PreviewSource, 30),
        (HudMutation::HudSource, 40),
        (HudMutation::HudDomain, 40),
    ] {
        assert!(
            matches!(unsafe{GraphExecutor::attach_mixed(&c,epoch,vec![hud_plan_variant(COLD,mutation)],&recipes)},Err(GraphError::InvalidRecipe(COLD,p)) if p==PassId(denied_pass))
        );
    }
    let mut crossed = recipes.to_vec();
    let [
        PassRecipe::LuminanceHistogram(h),
        PassRecipe::ExposureResolve(m),
        ..,
    ] = recipes
    else {
        panic!()
    };
    crossed.extend([
        PassRecipe::LuminanceHistogram(ComputeRecipe {
            pass: PassId(11),
            ..h
        }),
        PassRecipe::ExposureResolve(ComputeRecipe {
            pass: PassId(22),
            ..m
        }),
    ]);
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                epoch,
                vec![hud_plan_variant(COLD, HudMutation::HudMeter)],
                &crossed,
            )
        },
        Err(GraphError::InvalidRecipe(COLD, PassId(40)))
    ));
    let mut generic = recipes;
    generic[2] = PassRecipe::Fullscreen(graphics(30, &ps));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, vec![hud_plan(COLD)], &generic) },
        Err(GraphError::InvalidRecipe(COLD, PassId(30)))
    ));
    let mut generic = recipes;
    generic[3] = PassRecipe::Fullscreen(graphics(40, &composite));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, vec![hud_plan(COLD)], &generic) },
        Err(GraphError::InvalidRecipe(COLD, PassId(40)))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(&c, epoch, vec![hud_plan(OFF), hud_plan(COLD)], &recipes)
    }
    .unwrap();
    let scene = scene_pixels();
    let h0 = hud_pixels(0);
    upload_scene(&c, &source, &scene);
    upload_hud(&c, &hud, &h0);
    unsafe {
        c.PSSetShader(&ps, None);
        c.PSSetShaderResources(
            0,
            Some(&[
                Some(host.srv.clone()),
                None,
                Some(host.srv.clone()),
                Some(host.srv.clone()),
            ]),
        );
        c.ClearUnorderedAccessViewUint(hist_uav, &[97; 4]);
        c.ClearRenderTargetView(pre_rtv, &[0.15, 0.25, 0.35, 1.]);
        c.ClearRenderTargetView(post_rtv, &[0.4, 0.3, 0.2, 1.]);
    }
    let old = state(&c);
    let old_slots = ps_slots(&c);
    let pristine = texture_bytes(&d, &c, &source.texture, 16);
    let pre_before = texture_bytes(&d, &c, pre, 4);
    let post_before = texture_bytes(&d, &c, post, 4);
    // Same-frame foreign semantic alias: t1 HUD actual native backing equals
    // pre-HUD destination. No optional pass or clear may execute on refusal.
    let mut bad = hbind(graph.plan(COLD).unwrap(), epoch, 1, &source, &hud, ts);
    bad.iter_mut()
        .find(|r| r.id == ResourceId(5))
        .unwrap()
        .source = Source::Input {
        texture: pre,
        srv: pre_srv,
        producer_epoch: epoch,
        producer_submission: 1,
    };
    assert!(unsafe { graph.execute_frame(COLD, epoch, 1, Some(&arena), &bad) }.is_err());
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
    assert!(histogram_bytes(&d, &c, buffer).iter().all(|x| *x == 97));
    assert_eq!(texture_bytes(&d, &c, pre, 4), pre_before);
    assert_eq!(texture_bytes(&d, &c, post, 4), post_before);
    old.exact(&state(&c));
    assert_eq!(ps_slots(&c), old_slots);
    let mut pair = None;
    let mut prior_post = None;
    for submission in [1u64, 2] {
        let chart = hud_pixels((submission - 1) as u32);
        upload_scene(&c, &source, &scene);
        upload_hud(&c, &hud, &chart);
        let native = hbind(
            graph.plan(COLD).unwrap(),
            epoch,
            submission,
            &source,
            &hud,
            ts,
        );
        let receipt =
            unsafe { graph.execute_frame(COLD, epoch, submission, Some(&arena), &native) }.unwrap();
        assert_eq!(receipt.logical().submission(), submission);
        let mut exports = receipt.exports();
        assert_eq!(id(exports.next().unwrap().texture()), id(post));
        assert_eq!(id(exports.next().unwrap().texture()), id(pre));
        assert_eq!(
            id(exports.next().unwrap().texture()),
            id(arena_tex(&arena, ts[1]))
        );
        assert!(exports.next().is_none());
        old.exact(&state(&c));
        assert_eq!(ps_slots(&c), old_slots);
        let bins = histogram_bytes(&d, &c, buffer);
        let actual_meter = texture_bytes(&d, &c, arena_tex(&arena, ts[1]), 16);
        let before_hud = texture_bytes(&d, &c, pre, 4);
        let after_hud = texture_bytes(&d, &c, post, 4);
        let (bin, expected_meter, scene_code) = oracle(0.18, None);
        for (i, &count) in bins.iter().enumerate() {
            assert_eq!(count, if i == bin { W * H } else { 0 });
        }
        for (raw, expected) in actual_meter.as_chunks::<4>().0.iter().zip(expected_meter) {
            assert!((f64::from(f32::from_ne_bytes(*raw)) - expected).abs() < 2e-4);
        }
        let mut endpoints = 0;
        let mut partial = 0;
        for (i, ((scene_rgba, hud_rgba), actual)) in before_hud
            .as_chunks::<4>()
            .0
            .iter()
            .zip(chart.iter())
            .zip(after_hud.as_chunks::<4>().0.iter())
            .enumerate()
        {
            assert!(scene_rgba[..3].iter().all(|v| v.abs_diff(scene_code) <= 1));
            assert_eq!(scene_rgba[3], (scene[i][3] * 255.).round_ties_even() as u8);
            let expected = blend(*scene_rgba, *hud_rgba);
            if matches!(hud_rgba[3], 0 | 255) {
                assert_eq!(*actual, expected);
                endpoints += 1;
            } else {
                assert!(
                    actual[..3]
                        .iter()
                        .zip(expected[..3].iter())
                        .all(|(a, b)| a.abs_diff(*b) <= 1)
                );
                assert!(actual[3].abs_diff(expected[3]) <= 1);
                partial += 1;
            }
        }
        assert!(endpoints > 0 && partial > 0);
        assert_eq!(texture_bytes(&d, &c, &source.texture, 16), pristine);
        assert_eq!(texture_bytes(&d, &c, &hud.texture, 4), chart.as_flattened());
        if let Some((old_bins, old_meter, old_pre)) = pair.as_ref() {
            assert_eq!(&bins, old_bins);
            assert_eq!(&actual_meter, old_meter);
            assert_eq!(&before_hud, old_pre);
            assert_ne!(&after_hud, prior_post.as_ref().unwrap());
        } else {
            pair = Some((bins, actual_meter, before_hud));
            prior_post = Some(after_hud);
        }
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (4, 4));
    let bins = histogram_bytes(&d, &c, buffer);
    let pre_last = texture_bytes(&d, &c, pre, 4);
    let post_last = texture_bytes(&d, &c, post, 4);
    let native = hbind(graph.plan(OFF).unwrap(), epoch, 3, &source, &hud, ts);
    let receipt = unsafe { graph.execute_frame(OFF, epoch, 3, None, &native) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(receipt.exports().len(), 1);
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&source.texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (4, 4));
    assert_eq!(histogram_bytes(&d, &c, buffer), bins);
    assert_eq!(texture_bytes(&d, &c, pre, 4), pre_last);
    assert_eq!(texture_bytes(&d, &c, post, 4), post_last);
    assert_eq!(texture_bytes(&d, &c, &source.texture, 16), pristine);
    old.exact(&state(&c));
    assert_eq!(ps_slots(&c), old_slots);
}
