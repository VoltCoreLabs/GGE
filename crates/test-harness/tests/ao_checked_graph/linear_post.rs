//! Owned split G01 native companion. Same actual committed fullscreen and
//! meter shaders as the old fixture; new exact strict SM5 bytecode and MRT.
use super::*;
use gge_shader_pack::{Layout, color_grade::Controls, offline_manifest};

const LINEAR: Shape = Shape {
    domain: Domain::DisplayLinearRec709,
    ..HDR
};
const VALIDITY: Shape = Shape {
    format: Format::R32Uint,
    domain: Domain::G01LinearValidity,
    ..HDR
};
const NEUTRAL: PlanId = PlanId(3);
const NEUTRAL_HUD: PlanId = PlanId(4);
const AUTO: PlanId = PlanId(5);
const AUTO_HUD: PlanId = PlanId(6);
const AUTO_WARM: PlanId = PlanId(7);
const PAIR: [ResourceId; 2] = [ResourceId(8), ResourceId(9)];
const LINKS: [HistoryLink; 1] = [HistoryLink {
    key: HistoryKey(1),
    previous: ResourceId(3),
    next: ResourceId(4),
}];

fn plan(which: PlanId, fault: u8) -> CheckedExecutionPlan {
    let v = Variant::new(which.0).unwrap();
    let on = which != OFF;
    let auto = which.0 >= AUTO.0;
    let hud = matches!(which, NEUTRAL_HUD | AUTO_HUD | AUTO_WARM);
    let warm = which == AUTO_WARM;
    let decl = [
        resource(0, HDR, Storage::Input { backing: 100 }),
        resource(
            1,
            HDR,
            if fault == 5 {
                Storage::Retained
            } else {
                Storage::Input { backing: 101 }
            },
        ),
        resource(2, HIST, Storage::Retained),
        resource(3, METER, Storage::PreviousHistory { backing: 103 }),
        resource(4, METER, Storage::NextHistory),
        resource(5, LINEAR, Storage::Retained),
        resource(6, LINEAR, Storage::Retained),
        resource(7, HUD, Storage::Input { backing: 107 }),
        resource(8, SDR, Storage::Retained),
        resource(9, VALIDITY, Storage::Retained),
        resource(10, LINEAR, Storage::Input { backing: 110 }),
    ];
    let hdr = [port(if fault == 4 || fault == 5 { 1 } else { 0 }, HDR)];
    let source_r = [port(0, HDR)];
    let source_w = [port(1, HDR)];
    let hist_r = [port(if fault == 1 || fault == 4 { 1 } else { 0 }, HDR)];
    let hist_w = [port(2, HIST)];
    let meter_r = [port(2, HIST), port(3, METER)];
    let meter_w = [port(4, METER)];
    let tone_r = [hdr[0], port(4, METER)];
    let tone_w = [port(5, LINEAR)];
    let grade_w = [port(6, LINEAR)];
    let final_r = [
        port(
            if fault == 2 {
                10
            } else if auto {
                6
            } else {
                5
            },
            LINEAR,
        ),
        port(7, HUD),
    ];
    let final_w = [port(8, SDR), port(9, VALIDITY)];
    let mut passes = Vec::new();
    let mut pass = |number, name, reads, writes| {
        passes.push(Pass {
            id: PassId(number),
            name,
            reads,
            writes,
            after: &[],
            variants: Variants::only(v),
        })
    };
    if on {
        if fault == 5 {
            pass(5, "unqualified internal HDR copy", &source_r, &source_w);
        }
        if auto {
            pass(10, "owned HDR histogram", &hist_r, &hist_w);
            pass(
                20,
                "current meter",
                &meter_r[..if warm { 2 } else { 1 }],
                &meter_w,
            );
        }
        pass(
            30,
            "current owned tone linear",
            &tone_r[..if auto { 2 } else { 1 }],
            &tone_w,
        );
        if auto {
            pass(40, "current owned grade", &tone_w, &grade_w);
        }
        pass(
            50,
            "one encode with validity",
            &final_r[..if hud { 2 } else { 1 }],
            &final_w,
        );
    }
    let exports = if !on {
        &[ResourceId(0)][..]
    } else {
        &PAIR[..if fault == 3 { 1 } else { 2 }]
    };
    let compiled = compile(&decl, &passes, exports, v).unwrap();
    CheckedExecutionPlan::new(
        which,
        if on {
            Mode::Execute
        } else {
            Mode::Bypass {
                original: ResourceId(0),
            }
        },
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports,
            history: &LINKS,
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}

fn bundle(layout: Layout, sources: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (spec, source) in layout.specs().iter().zip(sources) {
        let entry = std::ffi::CString::new(spec.entry).unwrap();
        let profile = std::ffi::CString::new(spec.profile).unwrap();
        let bytes = compile_native(
            source,
            PCSTR(entry.as_ptr().cast()),
            PCSTR(profile.as_ptr().cast()),
        );
        std::fs::File::create_new(dir.path().join(spec.file))
            .unwrap()
            .write_all(&bytes)
            .unwrap();
    }
    let manifest = offline_manifest(dir.path(), layout).unwrap();
    std::fs::File::create_new(dir.path().join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    dir
}

fn load_pixel(d: &ID3D11Device, bytes: &[u8], names: &[&str], pair: bool) -> ID3D11PixelShader {
    let (r, desc) = reflection(bytes);
    assert_eq!(
        (
            desc.Version,
            desc.BoundResources,
            desc.ConstantBuffers,
            desc.OutputParameters
        ),
        (0x50, names.len() as u32, 0, if pair { 2 } else { 1 })
    );
    let mut seen = 0;
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            r.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        let slot = b.BindPoint as usize;
        assert!(slot < names.len() && seen & (1 << slot) == 0);
        seen |= 1 << slot;
        assert_eq!(unsafe { b.Name.to_string().unwrap() }, names[slot]);
        assert_eq!(
            (b.Type, b.Dimension, b.ReturnType, b.BindCount),
            (
                D3D_SIT_TEXTURE,
                D3D_SRV_DIMENSION_TEXTURE2D,
                D3D_RETURN_TYPE_FLOAT,
                1
            )
        );
    }
    assert_eq!(seen, (1 << names.len()) - 1);
    for i in 0..desc.OutputParameters {
        let mut o = D3D11_SIGNATURE_PARAMETER_DESC::default();
        unsafe {
            r.GetOutputParameterDesc(i, &mut o).unwrap();
        }
        assert_eq!(
            (
                o.SystemValueType,
                o.SemanticIndex,
                o.Register,
                o.ComponentType,
                o.Mask
            ),
            (
                D3D_NAME_TARGET,
                i,
                i,
                if i == 0 {
                    D3D_REGISTER_COMPONENT_FLOAT32
                } else {
                    D3D_REGISTER_COMPONENT_UINT32
                },
                if i == 0 { 15 } else { 1 }
            )
        );
    }
    let mut native = None;
    unsafe {
        d.CreatePixelShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut native))
            .unwrap();
    }
    native.unwrap()
}
fn load_compute(d: &ID3D11Device, bytes: &[u8]) -> ID3D11ComputeShader {
    let mut native = None;
    unsafe {
        d.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut native))
            .unwrap();
    }
    native.unwrap()
}
fn bind<'a>(
    p: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    base: &'a Input,
    hud: &'a Input,
    ts: [Ticket; 10],
    current: usize,
) -> Vec<NativeBinding<'a>> {
    p.resources()
        .iter()
        .map(|r| {
            let loan = |i: &'a Input| Source::Input {
                texture: &i.texture,
                srv: &i.srv,
                producer_epoch: epoch,
                producer_submission: submission,
            };
            let arena = |i: usize| Source::Arena { ticket: ts[i] };
            let (declared_backing, source) = match r.resource.id.0 {
                0 => (Some(100), loan(base)),
                2 => (None, arena(0)),
                3 => (Some(103), arena(1 + 1 - current)),
                4 => (None, arena(1 + current)),
                5 => (None, arena(3)),
                6 => (None, arena(4)),
                7 => (Some(107), loan(hud)),
                8 => (None, arena(5)),
                9 => (None, arena(6)),
                _ => panic!(),
            };
            NativeBinding {
                id: r.resource.id,
                declared_backing,
                source,
            }
        })
        .collect()
}
fn tone_ref(p: [f32; 4], ev: f64) -> [f64; 4] {
    let peak = p[..3].iter().copied().fold(0., f32::max) as f64;
    let gain = 2f64.powf(ev);
    let s = (peak * gain).min(4.);
    let target = if s <= 0.25 {
        s
    } else {
        1. - 0.75 * ((4. - s) / 3.75).powi(5)
    };
    std::array::from_fn(|i| {
        if i == 3 {
            f64::from(p[3])
        } else if s <= 0.25 {
            f64::from(p[i]) * gain
        } else {
            f64::from(p[i]) / peak * target
        }
    })
}
fn grade_ref(p: [f64; 4], controls: Controls) -> [f64; 4] {
    let (g, s, k) = controls.parameters();
    let rgb: [f64; 3] = std::array::from_fn(|i| p[i] * f64::from(g[i]));
    let m = rgb.into_iter().fold(1., f64::max);
    let rgb = rgb.map(|x| x / m);
    let y: f64 = rgb
        .into_iter()
        .zip([0.2126, 0.7152, 0.0722])
        .map(|(x, w)| x * w)
        .sum();
    let y2 = y + (f64::from(k) - 1.) * (6. * y * y - 4. * y * y * y - 2. * y);
    let chroma = rgb.map(|x| (x - y) * f64::from(s));
    let fit = chroma
        .into_iter()
        .filter(|x| *x != 0.)
        .map(|x| if x > 0. { (1. - y2) / x } else { -y2 / x })
        .fold(1., f64::min);
    [
        y2 + fit * chroma[0],
        y2 + fit * chroma[1],
        y2 + fit * chroma[2],
        p[3],
    ]
}
fn display_ref(p: [f64; 4], hud: [u8; 4]) -> [u8; 4] {
    if hud[3] == 255 || (hud[3] > 0 && p[3] == 0.) {
        return hud;
    }
    let h = f64::from(hud[3]) / 255.;
    let keep = p[3] * (1. - h);
    let a = h + keep;
    let rgb = std::array::from_fn::<_, 3, _>(|i| {
        let code = f64::from(hud[i]) / 255.;
        let linear = if code <= 0.04045 {
            code / 12.92
        } else {
            ((code + 0.055) / 1.055).powf(2.4)
        };
        let x = if h == 0. {
            p[i]
        } else {
            (p[i] * keep + linear * h) / a
        };
        let code = if x <= 0.0031308 {
            12.92 * x
        } else {
            1.055 * x.powf(1. / 2.4) - 0.055
        };
        (code.clamp(0., 1.) * 255.).round_ties_even() as u8
    });
    let h = f32::from(hud[3]) / 255.;
    let a = h + (p[3] as f32) * (1. - h);
    [rgb[0], rgb[1], rgb[2], (a * 255.).round_ties_even() as u8]
}
fn upload(c: &ID3D11DeviceContext, base: &Input, pixels: &[[f32; 4]]) {
    assert_eq!(pixels.len(), PIXELS);
    unsafe {
        c.UpdateSubresource(&base.texture, 0, None, pixels.as_ptr().cast(), W * 16, 0);
    }
}

#[test]
fn actual_owned_split_g01_current_linear_grade_single_transfer_and_paired_validity() {
    let (d, c) = device();
    let base = input(&d, [0.25, 0.5, 1., 0.3]);
    let initial = four(&d, &c, &base.texture);
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let epoch = GraphEpoch {
        device_owner: 91,
        device_generation: 1,
        resource_generation: 1,
    };
    // OFF uses only actual original input, before optional programs/constants/arena.
    let mut off =
        unsafe { GraphExecutor::attach_mixed(&c, epoch, vec![plan(OFF, 0)], &[]) }.unwrap();
    let binding = [NativeBinding {
        id: ResourceId(0),
        declared_backing: Some(100),
        source: Source::Input {
            texture: &base.texture,
            srv: &base.srv,
            producer_epoch: epoch,
            producer_submission: 1,
        },
    }];
    let r = unsafe { off.execute_frame(OFF, epoch, 1, None, &binding) }.unwrap();
    assert!(r.logical().bypass());
    assert_eq!(r.exports().len(), 1);
    assert_eq!(id(r.exports().next().unwrap().texture()), id(&base.texture));
    assert_eq!((off.issued_draws(), off.issued_dispatches()), (0, 0));
    assert_eq!(four(&d, &c, &base.texture), initial);

    gge_shader_pack::verify_fullscreen_slices(META, VS, PS).unwrap();
    gge_shader_pack::verify_exposure_slices(EMETA, HIST_CS, RESET, ADAPT, PREVIEW).unwrap();
    let tone = include_str!("../../../../shaders/post/owned_tone_linear_ps.hlsl");
    let encode = include_str!("../../../../shaders/post/owned_linear_encode_ps.hlsl");
    let b = bundle(Layout::LinearG01OwnedLab, &[tone, tone, encode, encode]);
    let p = gge_shader_pack::verify_linear_g01_owned_bundle(b.path()).unwrap();
    let neutral = load_pixel(&d, &p.tone_neutral, &["SceneLinear"], false);
    let auto = load_pixel(
        &d,
        &p.tone_auto,
        &["SceneLinear", "ResolvedExposure"],
        false,
    );
    let encode = load_pixel(&d, &p.encode, &["SceneDisplayLinear"], true);
    let composite = load_pixel(
        &d,
        &p.hud_encode,
        &["SceneDisplayLinear", "HudDisplay"],
        true,
    );
    let g = bundle(
        Layout::ColorGradeOwnedLab,
        &[include_str!(
            "../../../../shaders/post/owned_color_grade_cs.hlsl"
        )],
    );
    let grade = load_compute(
        &d,
        &gge_shader_pack::verify_color_grade_owned_bundle(g.path()).unwrap(),
    );
    let [hist, reset, adapt] = [HIST_CS, RESET, ADAPT].map(|bytes| load_compute(&d, bytes));
    let mut vs = None;
    unsafe {
        d.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
            .unwrap();
    }
    let vs = vs.unwrap();
    let tex = |format, role| ResourceDesc::Texture {
        width: W,
        height: H,
        format,
        role,
    };
    let linear = tex(TextureFormat::Rgba32Float, TextureRole::Color);
    let graded = tex(TextureFormat::Rgba32Float, TextureRole::Storage);
    let meter = ResourceDesc::Texture {
        width: 1,
        height: 1,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let display = tex(TextureFormat::Rgba8Unorm, TextureRole::Color);
    let marker = tex(TextureFormat::R32Uint, TextureRole::Color);
    let Configured::Allocated(set) = arena
        .configure(&[
            ResourceDesc::LuminanceHistogram,
            meter,
            meter,
            linear,
            graded,
            display,
            marker,
            display,
            marker,
            meter,
        ])
        .unwrap()
    else {
        panic!()
    };
    let ts: [Ticket; 10] = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let epoch = GraphEpoch {
        resource_generation: set.generation(),
        ..epoch
    };
    let t = |i: usize| texture(&arena, ts[i]);
    let NativeView::LuminanceHistogram { buffer, .. } = arena.view(ts[0]).unwrap().native else {
        panic!()
    };
    let controls = Controls::new([1.2, 0.9, 1.05], 0.8, 1.1).unwrap();
    let grade_cb = unsafe { ColorGradeConstants::new(&c, epoch, [W, H]) }.unwrap();
    let wire = controls.planned_wire([W, H]).unwrap().unwrap();
    let meter_cb = [Some(constants(
        &d,
        &[0.18f32, -6., 6., 0., 0.25, 1., 0.25, 0.].map(f32::to_bits),
    ))];
    let graphics = |plan, pass, pixel| GraphicsRecipe {
        plan,
        pass: PassId(pass),
        vertex: &vs,
        vertex_reads: 0,
        vertex_classes: &[],
        vertex_constants: &[],
        vertex_samplers: &[],
        pixel,
        pixel_classes: &[],
        pixel_constants: &[],
        pixel_samplers: &[],
    };
    let compute = |plan, pass, shader, constants, threads| ComputeRecipe {
        plan,
        pass: PassId(pass),
        shader,
        classes: &[],
        constants,
        samplers: &[],
        threads,
    };
    let variant = |p| {
        let auto_mode = p == AUTO || p == AUTO_HUD || p == AUTO_WARM;
        let mut r = vec![if auto_mode {
            PassRecipe::ToneLinearAuto(graphics(p, 30, &auto))
        } else {
            PassRecipe::ToneLinearNeutral(graphics(p, 30, &neutral))
        }];
        if auto_mode {
            r.extend([
                PassRecipe::LuminanceHistogram(compute(p, 10, &hist, &[], [16, 16])),
                PassRecipe::ExposureResolve(compute(
                    p,
                    20,
                    if p == AUTO_WARM { &adapt } else { &reset },
                    &meter_cb,
                    [1, 1],
                )),
                PassRecipe::DisplayColorGrade(ColorGradeRecipe {
                    plan: p,
                    pass: PassId(40),
                    shader: &grade,
                    constants: &grade_cb,
                }),
            ]);
        }
        r.push(if p == NEUTRAL || p == AUTO {
            PassRecipe::LinearEncode(graphics(p, 50, &encode))
        } else {
            PassRecipe::LinearHudEncode(graphics(p, 50, &composite))
        });
        r
    };
    for fault in 1..=3 {
        assert!(matches!(
            unsafe {
                GraphExecutor::attach_mixed(&c, epoch, vec![plan(AUTO, fault)], &variant(AUTO))
            },
            Err(GraphError::InvalidRecipe(AUTO, _))
        ));
    }
    // Even a structurally valid generic same-format HDR producer is not an
    // explicitly imported current owner source for the split tone pass.
    let mut copy = None;
    unsafe {
        d.CreatePixelShader(PS, None::<&ID3D11ClassLinkage>, Some(&mut copy))
            .unwrap();
    }
    let copy = copy.unwrap();
    let mut derived = variant(NEUTRAL);
    derived.insert(0, PassRecipe::Fullscreen(graphics(NEUTRAL, 5, &copy)));
    let unchanged = state(&c);
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, vec![plan(NEUTRAL, 5)], &derived) },
        Err(GraphError::InvalidRecipe(NEUTRAL, PassId(30)))
    ));
    assert_eq!(state(&c), unchanged);
    // A coherent alternative HDR source still cannot reuse the original
    // stream's prior meter key in another registered variant.
    let cross_stream = [variant(AUTO), variant(AUTO_WARM)].concat();
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                epoch,
                vec![plan(AUTO, 0), plan(AUTO_WARM, 4)],
                &cross_stream,
            )
        },
        Err(GraphError::InvalidRecipe(AUTO_WARM, PassId(20)))
    ));
    let modes = [NEUTRAL, NEUTRAL_HUD, AUTO, AUTO_HUD, AUTO_WARM];
    let recipes = modes.into_iter().flat_map(variant).collect::<Vec<_>>();
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(
            &c,
            epoch,
            std::iter::once(OFF)
                .chain(modes)
                .map(|p| plan(p, 0))
                .collect(),
            &recipes,
        )
    }
    .unwrap();
    assert!(matches!(
        unsafe { graph.create_profiler(&[AUTO, AUTO_WARM], 1) },
        Err(ProfileError::UnsupportedRecipe(AUTO, _))
    ));
    let huds = [hud_pixels(false), hud_pixels(true)];
    let inputs = huds.each_ref().map(|p| hud_input(&d, p));
    assert!(matches!(
        unsafe { graph.create_selected_profiler(&[AUTO, AUTO_WARM], 1, &[SelectedEffect::G01]) },
        Err(ProfileError::UnsupportedRecipe(AUTO, _))
    ));
    // A real unrelated host binding survives every stage, including the integer/float MRT.
    let host = input(&d, [0.25, 0.5, 0.75, 1.]);
    unsafe {
        c.PSSetShader(&neutral, None);
        c.CSSetShader(&hist, None);
        c.CSSetShaderResources(0, Some(&[Some(host.srv.clone())]));
        c.PSSetShaderResources(127, Some(&[Some(host.srv.clone())]));
    }
    let before = state(&c);
    let verify_state = || {
        assert_eq!(state(&c), before);
        let mut high = [None];
        unsafe {
            c.PSGetShaderResources(127, Some(&mut high));
        }
        assert_eq!(high[0].as_ref().map(id), Some(id(&host.srv)));
    };
    let mut prior = None;
    let mut pair_upstream = None;
    let mut neutral_final = None;
    let mut auto_final = None;
    let mut changed = false;
    let mut previous_final = None;
    let mut counts = (0, 0);
    for (i, p) in [
        NEUTRAL,
        NEUTRAL_HUD,
        AUTO,
        AUTO_HUD,
        AUTO_HUD,
        AUTO_WARM,
        AUTO_WARM,
        NEUTRAL_HUD,
    ]
    .into_iter()
    .enumerate()
    {
        let frame = i as u64 + 1;
        let auto_mode = p.0 >= AUTO.0;
        let invalid = i == 6;
        let malformed_source = i == 7;
        let hud_mode = p != NEUTRAL && p != AUTO;
        let hud_idx = usize::from(i == 4);
        let pixels = (0..PIXELS)
            .map(|j| {
                let scale = [0.13, 0.53, 1.37, 3.72, 12.4][j % 5] * if i == 5 { 2. } else { 1. };
                [
                    if malformed_source && j == 1 {
                        -1.
                    } else {
                        scale * 0.86
                    },
                    scale,
                    scale * 0.71,
                    if invalid || (!auto_mode && j % 7 == 0) {
                        if invalid { 0. } else { -0.0 }
                    } else if j % 4 >= 2 {
                        // Keep the independently modeled partial HUD alpha
                        // away from ambiguous implementation UNORM midpoint conversion.
                        [0.31, 0.61, 0.77, 1.][(j / 3) % 4]
                    } else {
                        [0.3, 0.5, 0.7, 1.][(j / 3) % 4]
                    },
                ]
            })
            .collect::<Vec<[f32; 4]>>();
        upload(&c, &base, &pixels);
        let current = i % 2;
        let b = bind(
            &plan(p, 0),
            epoch,
            frame,
            &base,
            &inputs[hud_idx],
            ts,
            current,
        );
        if i == 2 {
            assert!(matches!(
                unsafe { graph.execute_frame(p, epoch, frame, Some(&arena), &b) },
                Err(GraphError::InvalidColorGradeControls(AUTO, PassId(40)))
            ));
            assert_eq!((graph.issued_draws(), graph.issued_dispatches()), counts);
        }
        if auto_mode {
            unsafe { grade_cb.update(&c, epoch, frame, &wire) }.unwrap();
        }
        if i == 5 {
            let old_pair = [read_bytes(&d, &c, t(5), 4), read_bytes(&d, &c, t(6), 4)];
            let old_hist = read_hist(&d, &c, buffer);
            let mut bad = b.clone();
            bad.iter_mut()
                .find(|r| r.id == ResourceId(0))
                .unwrap()
                .source = Source::Input {
                texture: &base.texture,
                srv: &base.srv,
                producer_epoch: epoch,
                producer_submission: frame - 1,
            };
            assert!(matches!(
                unsafe { graph.execute_frame(p, epoch, frame, Some(&arena), &bad) },
                Err(GraphError::ForeignEpoch(ResourceId(0)))
            ));
            bad.clone_from(&b);
            bad.iter_mut()
                .find(|r| r.id == ResourceId(3))
                .unwrap()
                .source = Source::Arena { ticket: ts[9] };
            assert!(matches!(
                unsafe { graph.execute_frame(p, epoch, frame, Some(&arena), &bad) },
                Err(GraphError::Logical(ExecutionError::HistoryMismatch(
                    HistoryKey(1)
                )))
            ));
            assert_eq!(
                [read_bytes(&d, &c, t(5), 4), read_bytes(&d, &c, t(6), 4)],
                old_pair
            );
            assert_eq!(read_hist(&d, &c, buffer), old_hist);
            assert_eq!((graph.issued_draws(), graph.issued_dispatches()), counts);
            verify_state();
        }
        let r = unsafe { graph.execute_frame(p, epoch, frame, Some(&arena), &b) }.unwrap();
        assert_eq!(r.logical().submission(), frame);
        let exports = r.exports().collect::<Vec<_>>();
        assert_eq!(exports.len(), 2);
        for (export, logical) in exports.iter().zip(PAIR) {
            assert_eq!(export.receipt().binding().id, logical);
            assert_eq!(export.receipt().submission(), frame);
        }
        for (export, (src, dst)) in exports.iter().zip([(5, 7), (6, 8)]) {
            assert_eq!(id(export.texture()), id(t(src)));
            assert_ne!(id(export.texture()), id(t(dst)));
            unsafe {
                c.CopyResource(t(dst), export.texture());
            }
        }
        unsafe {
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
        verify_state();
        counts.0 += 2;
        counts.1 += if auto_mode { 3 } else { 0 };
        assert_eq!((graph.issued_draws(), graph.issued_dispatches()), counts);
        assert_eq!(four(&d, &c, &base.texture), pixels);
        let raw = read_bytes(&d, &c, t(7), 4);
        let validity = read_bytes(&d, &c, t(8), 4);
        assert_eq!(raw, read_bytes(&d, &c, t(5), 4));
        assert_eq!(validity, read_bytes(&d, &c, t(6), 4));
        assert!(
            validity
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .all(|(j, v)| u32::from_le_bytes(*v)
                    == u32::from(!(invalid || malformed_source && j == 1)))
        );
        let tone = four(&d, &c, t(3));
        let final_linear = if auto_mode {
            four(&d, &c, t(4))
        } else {
            tone.clone()
        };
        let ev = if auto_mode {
            let bins = if invalid {
                [0; 256]
            } else {
                hist_reference(&pixels)
            };
            assert_eq!(read_hist(&d, &c, buffer), bins);
            let bytes = read_bytes(&d, &c, t(1 + current), 16);
            let actual = std::array::from_fn(|k| {
                f32::from_le_bytes(bytes[k * 4..(k + 1) * 4].try_into().unwrap())
            });
            let expected = if invalid {
                [0.; 4]
            } else {
                meter_reference(bins, if p == AUTO_WARM { prior } else { None })
            };
            close(actual, expected, 0.0001);
            prior = Some(expected[0]);
            if (2..=4).contains(&i) {
                let upstream = (bins, bytes, tone.clone(), final_linear.clone());
                if let Some(first) = &pair_upstream {
                    assert_eq!(&upstream, first);
                } else {
                    pair_upstream = Some(upstream);
                }
            }
            expected[0]
        } else {
            0.
        };
        if invalid {
            assert!(
                tone.iter()
                    .chain(&final_linear)
                    .all(|p| *p == [0., 0., 0., -1.])
            );
            assert!(raw.iter().all(|b| *b == 0));
            continue;
        }
        for j in 0..PIXELS {
            if malformed_source && j == 1 {
                assert_eq!(tone[j], [0., 0., 0., -1.]);
                assert_eq!(&raw[j * 4..(j + 1) * 4], &[0; 4]);
                continue;
            }
            let expected = tone_ref(pixels[j], ev);
            close(tone[j], expected, 0.00015);
            assert_eq!(tone[j][3].to_bits(), pixels[j][3].to_bits());
            let expected = if auto_mode {
                grade_ref(expected, controls)
            } else {
                expected
            };
            close(final_linear[j], expected, 0.0003);
            assert_eq!(final_linear[j][3].to_bits(), pixels[j][3].to_bits());
            changed |= auto_mode && tone[j][..3] != final_linear[j][..3];
            let h = if hud_mode { huds[hud_idx][j] } else { [0; 4] };
            let actual = &raw[j * 4..(j + 1) * 4];
            let expected = display_ref(expected, h);
            assert_eq!(actual[3], expected[3], "alpha frame {frame} pixel {j}");
            if h[3] == 255 || (h[3] > 0 && pixels[j][3] == 0.) {
                assert_eq!(actual, h);
            } else {
                for k in 0..3 {
                    assert!(
                        actual[k].abs_diff(expected[k]) <= 1,
                        "frame {frame} pixel {j} channel {k} {actual:?} {expected:?}"
                    );
                }
            }
        }
        if i == 0 {
            neutral_final = Some(raw.clone());
        }
        if i == 1 {
            for (j, h) in huds[0].iter().enumerate() {
                if h[3] == 0 {
                    assert_eq!(
                        &raw[j * 4..(j + 1) * 4],
                        &neutral_final.as_ref().unwrap()[j * 4..(j + 1) * 4]
                    );
                }
            }
        }
        if i == 2 {
            auto_final = Some(raw.clone());
        }
        if i == 3 || i == 4 {
            for (j, h) in huds[hud_idx].iter().enumerate() {
                if h[3] == 0 {
                    assert_eq!(
                        &raw[j * 4..(j + 1) * 4],
                        &auto_final.as_ref().unwrap()[j * 4..(j + 1) * 4]
                    );
                }
            }
        }
        if i == 3 {
            previous_final = Some(raw.clone());
        }
        if i == 4 {
            assert_ne!(raw, previous_final.take().unwrap());
        }
    }
    assert!(changed);
    let frame = 9;
    let b = bind(&plan(OFF, 0), epoch, frame, &base, &inputs[0], ts, 0);
    let r = unsafe { graph.execute_frame(OFF, epoch, frame, None, &b) }.unwrap();
    assert!(r.logical().bypass());
    assert_eq!(id(r.exports().next().unwrap().texture()), id(&base.texture));
    assert_eq!((graph.issued_draws(), graph.issued_dispatches()), counts);
    verify_state();
}
