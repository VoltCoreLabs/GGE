#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual original verified G01 DXBC through the checked all-port owned graph.
//! All readback and native state observations are test-only, outside execution.
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{graph_executor::*, pass_state::PassError, resources::*};
use std::num::NonZeroU64;
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIAdapter},
        },
    },
    core::{IUnknown, Interface},
};
const W: u32 = 17;
const H: u32 = 19;
const OFF: PlanId = PlanId(0);
const COLD: PlanId = PlanId(1);
const WARM: PlanId = PlanId(2);
const HDR: Shape = Shape {
    width: W,
    height: H,
    samples: 1,
    format: Format::Rgba32Float,
    domain: Domain::SceneLinearRec709,
};
const HIST: Shape = Shape {
    width: 256,
    height: 1,
    samples: 1,
    format: Format::R32Uint,
    domain: Domain::LuminanceHistogram,
};
const METER: Shape = Shape {
    width: 1,
    height: 1,
    samples: 1,
    format: Format::Rgba32Float,
    domain: Domain::ExposureMeter,
};
const SDR: Shape = Shape {
    format: Format::Rgba8Unorm,
    domain: Domain::DisplayEncodedSrgb,
    ..HDR
};
const META: &[u8] = include_bytes!("../../../shaders/post/exposure-sm5/manifest.json");
const HCS: &[u8] = include_bytes!("../../../shaders/post/exposure-sm5/exposure_histogram_cs.dxbc");
const RESET: &[u8] = include_bytes!("../../../shaders/post/exposure-sm5/exposure_reset_cs.dxbc");
const ADAPT: &[u8] = include_bytes!("../../../shaders/post/exposure-sm5/exposure_adapt_cs.dxbc");
const PREVIEW: &[u8] =
    include_bytes!("../../../shaders/post/exposure-sm5/exposure_preview_ps.dxbc");
const COPY_META: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const COPY: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/copy_ps.dxbc");
const fn resource(id: u16, shape: Shape, storage: Storage) -> Resource {
    Resource {
        id: ResourceId(id),
        shape,
        storage,
    }
}
const fn port(id: u16, shape: Shape) -> Port {
    Port {
        id: ResourceId(id),
        expected: shape,
    }
}
const DECL: [Resource; 5] = [
    resource(0, HDR, Storage::Input { backing: 10 }),
    resource(1, HIST, Storage::Retained),
    resource(2, METER, Storage::PreviousHistory { backing: 12 }),
    resource(3, METER, Storage::NextHistory),
    resource(4, SDR, Storage::Retained),
];
const HISTORY: [HistoryLink; 1] = [HistoryLink {
    key: HistoryKey(1),
    previous: ResourceId(2),
    next: ResourceId(3),
}];
fn plan(id: PlanId) -> CheckedExecutionPlan {
    plan_source(id, false)
}
fn plan_source(id: PlanId, alternate: bool) -> CheckedExecutionPlan {
    plan_variant(id, alternate, false)
}
fn plan_variant(id: PlanId, alternate: bool, resized: bool) -> CheckedExecutionPlan {
    let mut decl = DECL.to_vec();
    let hdr = Shape {
        width: W + u32::from(resized),
        ..HDR
    };
    let sdr = Shape {
        width: hdr.width,
        ..SDR
    };
    decl[0].shape = hdr;
    decl[4].shape = sdr;
    if alternate {
        decl.push(resource(6, hdr, Storage::Input { backing: 16 }));
    }
    let hdr_source = if alternate { 6 } else { 0 };
    let v = |n| Variant::new(n).unwrap();
    let active = Variants::only(v(1)).union(Variants::only(v(2)));
    let passes = [
        Pass {
            id: PassId(10),
            name: "real histogram",
            reads: &[port(hdr_source, hdr)],
            writes: &[port(1, HIST)],
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(20),
            name: "real meter reset",
            reads: &[port(1, HIST)],
            writes: &[port(3, METER)],
            after: &[],
            variants: Variants::only(v(1)),
        },
        Pass {
            id: PassId(21),
            name: "real meter adapt",
            reads: &[port(1, HIST), port(2, METER)],
            writes: &[port(3, METER)],
            after: &[],
            variants: Variants::only(v(2)),
        },
        Pass {
            id: PassId(30),
            name: "real SDR",
            reads: &[port(hdr_source, hdr), port(3, METER)],
            writes: &[port(4, sdr)],
            after: &[],
            variants: active,
        },
    ];
    let (mode, exports): (_, &[_]) = if id == OFF {
        (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &[ResourceId(0)],
        )
    } else {
        (Mode::Execute, &[ResourceId(4), ResourceId(3)])
    };
    let compiled = compile(&decl, &passes, exports, v(id.0)).unwrap();
    CheckedExecutionPlan::new(
        id,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports,
            history: &HISTORY,
            variant: v(id.0),
        },
        &compiled,
    )
    .unwrap()
}
fn plans() -> Vec<CheckedExecutionPlan> {
    vec![plan(OFF), plan(COLD), plan(WARM)]
}
fn device() -> (ID3D11Device, ID3D11DeviceContext) {
    let (mut d, mut c) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut d),
            None,
            Some(&mut c),
        )
        .unwrap();
    }
    (d.unwrap(), c.unwrap())
}
fn id<T: Interface>(v: &T) -> usize {
    v.cast::<IUnknown>().unwrap().as_raw() as usize
}
struct Input {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
}
fn input(d: &ID3D11Device) -> Input {
    let mut texture = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: W,
                Height: H,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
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
        d.CreateShaderResourceView(&texture, None, Some(&mut srv))
            .unwrap();
    }
    Input {
        texture,
        srv: srv.unwrap(),
    }
}
fn upload(c: &ID3D11DeviceContext, i: &Input, value: f32) {
    let pixels = vec![[value, value, value, 1f32]; (W * H) as usize];
    unsafe {
        c.UpdateSubresource(&i.texture, 0, None, pixels.as_ptr().cast(), W * 16, 0);
    }
}
fn texture_bytes(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    t: &ID3D11Texture2D,
    bpp: usize,
) -> Vec<u8> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { t.GetDesc(&mut desc) };
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    let mut s = None;
    unsafe {
        d.CreateTexture2D(&desc, None, Some(&mut s)).unwrap();
    }
    let s = s.unwrap();
    let row = desc.Width as usize * bpp;
    let mut data = vec![0; row * desc.Height as usize];
    unsafe {
        c.CopyResource(&s, t);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        assert!(!m.pData.is_null() && m.RowPitch as usize >= row);
        for y in 0..desc.Height as usize {
            std::ptr::copy_nonoverlapping(
                m.pData.cast::<u8>().add(y * m.RowPitch as usize),
                data.as_mut_ptr().add(y * row),
                row,
            );
        }
        c.Unmap(&s, 0);
    }
    data
}
fn histogram_bytes(d: &ID3D11Device, c: &ID3D11DeviceContext, b: &ID3D11Buffer) -> [u32; 256] {
    let mut s = None;
    unsafe {
        d.CreateBuffer(
            &D3D11_BUFFER_DESC {
                ByteWidth: 1024,
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut s),
        )
        .unwrap();
    }
    let s = s.unwrap();
    let mut bins = [0; 256];
    unsafe {
        c.CopyResource(&s, b);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        assert!(!m.pData.is_null());
        std::ptr::copy_nonoverlapping(m.pData.cast::<u32>(), bins.as_mut_ptr(), 256);
        c.Unmap(&s, 0);
    }
    bins
}
fn arena_tex(a: &OwnedResources, t: Ticket) -> &ID3D11Texture2D {
    let NativeView::Texture { texture, .. } = a.view(t).unwrap().native else {
        panic!()
    };
    texture
}
fn bindings<'a>(
    p: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    src: &'a Input,
    tickets: [Ticket; 4],
    previous: usize,
    next: usize,
) -> Vec<NativeBinding<'a>> {
    p.resources()
        .iter()
        .map(|r| {
            let r = r.resource;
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
                2 => (
                    Some(12),
                    Source::Arena {
                        ticket: tickets[previous],
                    },
                ),
                3 => (
                    None,
                    Source::Arena {
                        ticket: tickets[next],
                    },
                ),
                4 => (None, Source::Arena { ticket: tickets[3] }),
                _ => panic!(),
            };
            NativeBinding {
                id: r.id,
                declared_backing,
                source,
            }
        })
        .collect()
}
struct State {
    cs: usize,
    ps: usize,
    cs_srvs: [usize; 2],
    ps_srvs: [usize; 2],
    uav: usize,
    high: usize,
    rtv: usize,
}
fn view<T: Interface>(a: &Option<T>) -> usize {
    a.as_ref().map(id).unwrap_or(0)
}
fn state(c: &ID3D11DeviceContext) -> State {
    let (mut cs, mut ps) = (None, None);
    let (mut csrc, mut psrc) = ([None, None], [None, None]);
    let (mut u, mut high, mut rt) = ([None], [None], [None]);
    unsafe {
        c.CSGetShader(&mut cs, None, None);
        c.PSGetShader(&mut ps, None, None);
        c.CSGetShaderResources(0, Some(&mut csrc));
        c.PSGetShaderResources(0, Some(&mut psrc));
        c.CSGetUnorderedAccessViews(0, Some(&mut u));
        c.PSGetShaderResources(127, Some(&mut high));
        c.OMGetRenderTargets(Some(&mut rt), None);
    }
    State {
        cs: view(&cs),
        ps: view(&ps),
        cs_srvs: csrc.each_ref().map(view),
        ps_srvs: psrc.each_ref().map(view),
        uav: view(&u[0]),
        high: view(&high[0]),
        rtv: view(&rt[0]),
    }
}
impl State {
    fn exact(&self, other: &Self) {
        assert_eq!(
            (
                self.cs,
                self.ps,
                self.cs_srvs,
                self.ps_srvs,
                self.uav,
                self.high,
                self.rtv
            ),
            (
                other.cs,
                other.ps,
                other.cs_srvs,
                other.ps_srvs,
                other.uav,
                other.high,
                other.rtv
            )
        );
    }
}
fn oracle(value: f32, previous: Option<f64>) -> (usize, [f64; 4], u8) {
    let v = f64::from(value);
    let bin = (((v.log2() + 12.) * (256. / 24.)).floor() as usize).min(255);
    let mean = -12. + (bin as f64 + 0.5) * (24. / 256.);
    let target = (0.18f64.log2() - mean).clamp(-6., 6.);
    let ev = previous
        .map(|old| {
            let half = if target > old { 1. } else { 0.25 };
            old + (target - old) * (1. - 2f64.powf(-0.25 / half))
        })
        .unwrap_or(target);
    let x = v * 2f64.powf(ev);
    let peak = if x <= 0.25 {
        x
    } else if x >= 4. {
        1.
    } else {
        1. - 0.75 * ((4. - x) / 3.75).powi(5)
    };
    let srgb = if peak <= 0.0031308 {
        12.92 * peak
    } else {
        1.055 * peak.powf(1. / 2.4) - 0.055
    };
    (
        bin,
        [ev, target, mean, f64::from(W * H)],
        (srgb * 255.).round() as u8,
    )
}
#[test]
fn actual_verified_g01_checked_graph_reset_adapt_off_and_preclear_hazard() {
    gge_shader_pack::verify_exposure_slices(META, HCS, RESET, ADAPT, PREVIEW).unwrap();
    gge_shader_pack::verify_fullscreen_slices(COPY_META, VS, COPY).unwrap();
    let (d, c) = device();
    let source = input(&d);
    let host = input(&d);
    upload(&c, &host, 0.125);
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let meter_desc = ResourceDesc::Texture {
        width: 1,
        height: 1,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let output_desc = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba8Unorm,
        role: TextureRole::Color,
    };
    let Configured::Allocated(set) = arena
        .configure(&[
            ResourceDesc::LuminanceHistogram,
            meter_desc,
            meter_desc,
            output_desc,
        ])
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
        srv: hist_srv,
        uav: hist_uav,
    } = arena.view(ts[0]).unwrap().native
    else {
        panic!()
    };
    let mut shaders = [None, None, None];
    for (p, bytes) in shaders.iter_mut().zip([HCS, RESET, ADAPT]) {
        unsafe {
            d.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(p))
                .unwrap()
        }
    }
    let [hist, reset, adapt] = shaders.map(Option::unwrap);
    let (mut vs, mut ps) = (None, None);
    unsafe {
        d.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
            .unwrap();
        d.CreatePixelShader(PREVIEW, None::<&ID3D11ClassLinkage>, Some(&mut ps))
            .unwrap();
    }
    let (vs, ps) = (vs.unwrap(), ps.unwrap());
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
    let hist_recipe = |p| ComputeRecipe {
        plan: p,
        pass: PassId(10),
        shader: &hist,
        classes: &[],
        constants: &[],
        samplers: &[],
        threads: [16, 16],
    };
    let meter_recipe = |p, pass, shader| ComputeRecipe {
        plan: p,
        pass: PassId(pass),
        shader,
        classes: &[],
        constants: &cb,
        samplers: &[],
        threads: [1, 1],
    };
    let preview = |p| GraphicsRecipe {
        plan: p,
        pass: PassId(30),
        vertex: &vs,
        vertex_classes: &[],
        vertex_constants: &[],
        vertex_samplers: &[],
        vertex_reads: 0,
        pixel: &ps,
        pixel_classes: &[],
        pixel_constants: &[],
        pixel_samplers: &[],
    };
    let recipes = [
        PassRecipe::LuminanceHistogram(hist_recipe(COLD)),
        PassRecipe::ExposureResolve(meter_recipe(COLD, 20, &reset)),
        PassRecipe::ExposurePreview(preview(COLD)),
        PassRecipe::LuminanceHistogram(hist_recipe(WARM)),
        PassRecipe::ExposureResolve(meter_recipe(WARM, 21, &adapt)),
        PassRecipe::ExposurePreview(preview(WARM)),
    ];
    // Each variant is a legal checked meter/preview from its own actual
    // qualified current HDR stream. The same history key cannot silently
    // switch streams between independently registered cold and warm plans.
    assert!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, vec![plan(COLD)], &recipes[..3]) }.is_ok()
    );
    assert!(
        unsafe {
            GraphExecutor::attach_mixed(&c, epoch, vec![plan_source(WARM, true)], &recipes[3..])
        }
        .is_ok()
    );
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                epoch,
                vec![plan(COLD), plan_source(WARM, true)],
                &recipes,
            )
        },
        Err(GraphError::InvalidRecipe(WARM, PassId(21)))
    ));
    // A logical HDR ID alone is not a resize receipt. Even a separately
    // valid matched new extent cannot warm the same graph-history key.
    assert!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                epoch,
                vec![plan_variant(WARM, false, true)],
                &recipes[3..],
            )
        }
        .is_ok()
    );
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                epoch,
                vec![plan(COLD), plan_variant(WARM, false, true)],
                &recipes,
            )
        },
        Err(GraphError::InvalidRecipe(WARM, PassId(21)))
    ));
    assert!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, vec![plan(COLD), plan(WARM)], &recipes) }
            .is_ok()
    );
    let mut bad = recipes;
    bad[0] = PassRecipe::Compute(hist_recipe(COLD));
    assert!(unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) }.is_err());
    let mut bad = recipes;
    bad[0] = PassRecipe::LuminanceHistogram(ComputeRecipe {
        threads: [8, 8],
        ..hist_recipe(COLD)
    });
    assert!(unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) }.is_err());
    let mut bad = recipes;
    bad[1] = PassRecipe::Compute(meter_recipe(COLD, 20, &reset));
    assert!(unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) }.is_err());
    let mut bad = recipes;
    bad[1] = PassRecipe::Fullscreen(GraphicsRecipe {
        pass: PassId(20),
        ..preview(COLD)
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) },
        Err(GraphError::InvalidRecipe(COLD, PassId(20)))
    ));
    // Independent structurally legal pure meter-history graph with a texture
    // input only (no histogram read). A generic fullscreen writer must still
    // refuse this new meter, not mint a previous-resolve authority.
    let direct_passes = [Pass {
        id: PassId(99),
        name: "unqualified arbitrary meter writer",
        reads: &[port(0, HDR)],
        writes: &[port(3, METER)],
        after: &[],
        variants: Variants::ALL,
    }];
    let direct_variant = Variant::new(0).unwrap();
    let out = [ResourceId(3)];
    let direct_compiled = compile(&DECL, &direct_passes, &out, direct_variant).unwrap();
    let direct_plan = CheckedExecutionPlan::new(
        COLD,
        Mode::Execute,
        PlanSpec {
            resources: &DECL,
            passes: &direct_passes,
            exports: &out,
            history: &HISTORY,
            variant: direct_variant,
        },
        &direct_compiled,
    )
    .unwrap();
    let direct_recipe = [PassRecipe::Fullscreen(GraphicsRecipe {
        pass: PassId(99),
        ..preview(COLD)
    })];
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, vec![direct_plan], &direct_recipe) },
        Err(GraphError::InvalidRecipe(COLD, PassId(99)))
    ));
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &recipes) }.unwrap();
    // Unrelated actual owned read bindings and shader sentinels in touched/high slots.
    unsafe {
        c.PSSetShader(&ps, None);
        c.CSSetShader(&hist, None);
        c.PSSetShaderResources(0, Some(&[Some(host.srv.clone()), None]));
        c.CSSetShaderResources(0, Some(&[Some(host.srv.clone()), None]));
        c.PSSetShaderResources(127, Some(&[Some(host.srv.clone())]));
        c.ClearUnorderedAccessViewUint(hist_uav, &[97; 4]);
    }
    let old = state(&c);
    let pristine = texture_bytes(&d, &c, &host.texture, 16);
    upload(&c, &source, 0.18);
    let mut wrong = bindings(graph.plan(COLD).unwrap(), epoch, 1, &source, ts, 2, 1);
    wrong
        .iter_mut()
        .find(|r| r.id == ResourceId(1))
        .unwrap()
        .source = Source::Arena { ticket: ts[1] };
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, epoch, 1, Some(&arena), &wrong) },
        Err(GraphError::BindingRole(ResourceId(1)))
    ));
    assert!(histogram_bytes(&d, &c, buffer).iter().all(|x| *x == 97));
    old.exact(&state(&c));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
    let mut previous = None;
    for (submission, which, value, prior, next) in
        [(1, COLD, 0.18f32, 2, 1), (2, WARM, 0.045, 1, 2)]
    {
        upload(&c, &source, value);
        let native = bindings(
            graph.plan(which).unwrap(),
            epoch,
            submission,
            &source,
            ts,
            prior,
            next,
        );
        let receipt =
            unsafe { graph.execute_frame(which, epoch, submission, Some(&arena), &native) }
                .unwrap();
        assert_eq!(receipt.logical().submission(), submission);
        assert!(!receipt.logical().bypass());
        let exports: Vec<_> = receipt.exports().collect();
        assert_eq!(exports.len(), 2);
        assert_eq!(id(exports[0].texture()), id(arena_tex(&arena, ts[3])));
        assert_eq!(id(exports[1].texture()), id(arena_tex(&arena, ts[next])));
        drop(exports);
        old.exact(&state(&c));
        let (bin, meter, code) = oracle(value, previous);
        let actual = histogram_bytes(&d, &c, buffer);
        for (i, &count) in actual.iter().enumerate() {
            assert_eq!(count, if i == bin { W * H } else { 0 });
        }
        let actual = texture_bytes(&d, &c, arena_tex(&arena, ts[next]), 16);
        for (raw, expected) in actual.as_chunks::<4>().0.iter().zip(meter) {
            assert!(
                (f64::from(f32::from_ne_bytes(*raw)) - expected).abs() < 2e-4,
                "actual meter"
            );
        }
        for pix in texture_bytes(&d, &c, arena_tex(&arena, ts[3]), 4)
            .as_chunks::<4>()
            .0
        {
            assert!(pix[..3].iter().all(|x| x.abs_diff(code) <= 1));
            assert_eq!(pix[3], 255);
        }
        let original = texture_bytes(&d, &c, &source.texture, 16);
        assert!(original.as_chunks::<16>().0.iter().all(|pixel| {
            let components = pixel.as_chunks::<4>().0;
            components[..3]
                .iter()
                .all(|r| f32::from_ne_bytes(*r).to_bits() == value.to_bits())
                && f32::from_ne_bytes(components[3]) == 1.
        }));
        previous = Some(meter[0]);
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (4, 2));
    let old_bins = histogram_bytes(&d, &c, buffer);
    let old_output = texture_bytes(&d, &c, arena_tex(&arena, ts[3]), 4);
    upload(&c, &source, 0.72);
    let native = bindings(graph.plan(OFF).unwrap(), epoch, 3, &source, ts, 1, 2);
    let receipt = unsafe { graph.execute_frame(OFF, epoch, 3, None, &native) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&source.texture)
    );
    old.exact(&state(&c));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (4, 2));
    assert_eq!(histogram_bytes(&d, &c, buffer), old_bins);
    assert_eq!(
        texture_bytes(&d, &c, arena_tex(&arena, ts[3]), 4),
        old_output
    );
    assert!(
        texture_bytes(&d, &c, &source.texture, 16)
            .as_chunks::<16>()
            .0
            .iter()
            .all(|pixel| {
                let components = pixel.as_chunks::<4>().0;
                components[..3]
                    .iter()
                    .all(|r| f32::from_ne_bytes(*r).to_bits() == 0.72f32.to_bits())
                    && f32::from_ne_bytes(components[3]) == 1.
            })
    );
    // OFF has retired the previous meter receipt. Warm cannot reuse it even
    // though its actual bytes and generation still exist. Exact same submission
    // remains available for a correctly chosen cold plan.
    let native = bindings(graph.plan(WARM).unwrap(), epoch, 4, &source, ts, 2, 1);
    assert!(matches!(
        unsafe { graph.execute_frame(WARM, epoch, 4, Some(&arena), &native) },
        Err(GraphError::Logical(ExecutionError::HistoryUnavailable(_)))
    ));
    assert_eq!(histogram_bytes(&d, &c, buffer), old_bins);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (4, 2));
    // A native high-slot alias must refuse before zero clear or actual dispatch.
    unsafe {
        c.PSSetShaderResources(127, Some(&[Some(hist_srv.clone())]));
    }
    let hazard = state(&c);
    let native = bindings(graph.plan(COLD).unwrap(), epoch, 4, &source, ts, 2, 1);
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, epoch, 4, Some(&arena), &native) },
        Err(GraphError::Guard(PassError::Aliased))
    ));
    hazard.exact(&state(&c));
    assert_eq!(histogram_bytes(&d, &c, buffer), old_bins);
    assert_eq!(
        texture_bytes(&d, &c, arena_tex(&arena, ts[3]), 4),
        old_output
    );
    assert_eq!(texture_bytes(&d, &c, &host.texture, 16), pristine);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (4, 2));
    unsafe {
        c.PSSetShaderResources(127, Some(&[None]));
    }
    let native = bindings(graph.plan(COLD).unwrap(), epoch, 5, &source, ts, 2, 1);
    assert!(unsafe { graph.execute_frame(COLD, epoch, 5, Some(&arena), &native) }.is_err());
}

#[path = "g01_checked_graph/hud.rs"]
mod hud;
