#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual owned WARP G05 checked graph: D32/normal/motion/material MRT,
//! exact typed SSR trace/resolve/composite and paired native history backings.
//! No game, physical GPU timings, released shader compiler or owner ACK claim.
#[path = "ssr_checked_graph/environment.rs"]
mod environment_fixture;
#[path = "ssr_checked_graph/fresnel.rs"]
mod fresnel_fixture;
#[path = "ssr_checked_graph/intent.rs"]
mod intent;
#[path = "native_profile_support/mod.rs"]
mod native_profile_support;
#[path = "owned_intent_support/mod.rs"]
mod owned_intent_support;
#[path = "ssr_checked_graph/spatial.rs"]
mod spatial;
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{graph_executor::*, resources::*};
use std::num::NonZeroU64;
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{Fxc::*, *},
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIAdapter},
        },
    },
    core::{IUnknown, Interface, PCSTR, s},
};
const W: u32 = 33;
const H: u32 = 25;
const PIXELS: usize = (W * H) as usize;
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
const DEPTH: Shape = Shape {
    format: Format::R32DepthFamily,
    domain: Domain::DeviceDepthLess,
    ..HDR
};
const NORMAL: Shape = Shape {
    domain: Domain::WorldNormalAndValid,
    ..HDR
};
const MOTION: Shape = Shape {
    domain: Domain::UvMotionStatus,
    ..HDR
};
const MATERIAL: Shape = Shape {
    domain: Domain::ReflectionMaterial,
    ..HDR
};
const SIGNAL: Shape = Shape {
    domain: Domain::ReflectionSignal,
    ..HDR
};
const HIT: Shape = Shape {
    domain: Domain::ReflectionHit,
    ..HDR
};
const DIAG: Shape = Shape {
    domain: Domain::ReflectionDiagnostic,
    ..HDR
};
const META: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const PS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/copy_ps.dxbc");
const COMMON: &str = include_str!("../../../shaders/ssr/ssr_common.hlsli");
const TRACE: &str = include_str!("../../../shaders/ssr/ssr_trace_cs.hlsl");
const RESOLVE: &str = include_str!("../../../shaders/ssr/ssr_temporal_cs.hlsl");
const COMPOSE: &str = include_str!("../../../shaders/ssr/ssr_composite_cs.hlsl");
const GEOMETRY: &str = include_str!("ssr_checked_graph/geometry.hlsl");
const NEAR: f32 = 0.1;
const FAR: f32 = 40.;
const TAN: [f32; 2] = [0.9, 0.7];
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
const DECL: [Resource; 15] = [
    resource(0, HDR, Storage::Input { backing: 100 }),
    resource(1, DEPTH, Storage::NextHistory),
    resource(2, NORMAL, Storage::NextHistory),
    resource(3, MOTION, Storage::Retained),
    resource(4, MATERIAL, Storage::NextHistory),
    resource(5, SIGNAL, Storage::Retained),
    resource(6, HIT, Storage::NextHistory),
    resource(7, SIGNAL, Storage::NextHistory),
    resource(8, DIAG, Storage::Retained),
    resource(9, HDR, Storage::Retained),
    resource(10, SIGNAL, Storage::PreviousHistory { backing: 101 }),
    resource(11, HIT, Storage::PreviousHistory { backing: 102 }),
    resource(12, DEPTH, Storage::PreviousHistory { backing: 103 }),
    resource(13, NORMAL, Storage::PreviousHistory { backing: 104 }),
    resource(14, MATERIAL, Storage::PreviousHistory { backing: 105 }),
];
const HISTORY: [HistoryLink; 5] = [
    HistoryLink {
        key: HistoryKey(1),
        previous: ResourceId(10),
        next: ResourceId(7),
    },
    HistoryLink {
        key: HistoryKey(2),
        previous: ResourceId(11),
        next: ResourceId(6),
    },
    HistoryLink {
        key: HistoryKey(3),
        previous: ResourceId(12),
        next: ResourceId(1),
    },
    HistoryLink {
        key: HistoryKey(4),
        previous: ResourceId(13),
        next: ResourceId(2),
    },
    HistoryLink {
        key: HistoryKey(5),
        previous: ResourceId(14),
        next: ResourceId(4),
    },
];
fn plan(which: PlanId, alternate_base: bool) -> CheckedExecutionPlan {
    let v = |n| Variant::new(n).unwrap();
    let active = Variants::only(v(1)).union(Variants::only(v(2)));
    let mut decl = DECL.to_vec();
    if alternate_base {
        decl.push(resource(15, HDR, Storage::Input { backing: 106 }));
    }
    let geometry = [
        port(2, NORMAL),
        port(3, MOTION),
        port(4, MATERIAL),
        port(1, DEPTH),
    ];
    let trace_read = [
        port(1, DEPTH),
        port(2, NORMAL),
        port(4, MATERIAL),
        port(0, HDR),
    ];
    let trace_write = [port(5, SIGNAL), port(6, HIT)];
    let cold = [
        port(5, SIGNAL),
        port(6, HIT),
        port(1, DEPTH),
        port(2, NORMAL),
        port(4, MATERIAL),
    ];
    let warm = [
        cold[0],
        cold[1],
        cold[2],
        cold[3],
        cold[4],
        port(3, MOTION),
        port(10, SIGNAL),
        port(11, HIT),
        port(12, DEPTH),
        port(13, NORMAL),
        port(14, MATERIAL),
    ];
    let resolve_write = [port(7, SIGNAL), port(8, DIAG)];
    let compose_read = [
        port(if alternate_base { 15 } else { 0 }, HDR),
        port(4, MATERIAL),
        port(7, SIGNAL),
    ];
    let compose_write = [port(9, HDR)];
    let passes = [
        Pass {
            id: PassId(10),
            name: "actual owned D32/MRT geometry",
            reads: &[],
            writes: &geometry,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(20),
            name: "owned metric SSR trace",
            reads: &trace_read,
            writes: &trace_write,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(30),
            name: "SSR cold explicit null t5..10",
            reads: &cold,
            writes: &resolve_write,
            after: &[],
            variants: Variants::only(v(1)),
        },
        Pass {
            id: PassId(31),
            name: "SSR warm dual receiver and hit",
            reads: &warm,
            writes: &resolve_write,
            after: &[],
            variants: Variants::only(v(2)),
        },
        Pass {
            id: PassId(40),
            name: "known unreflected original composite",
            reads: &compose_read,
            writes: &compose_write,
            after: &[],
            variants: active,
        },
    ];
    let (mode, export): (_, &[_]) = if which == OFF {
        (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &[ResourceId(0)],
        )
    } else {
        (Mode::Execute, &[ResourceId(9)])
    };
    let compiled = compile(&decl, &passes, export, v(which.0)).unwrap();
    if which != OFF {
        assert_eq!(
            compiled.order,
            [
                PassId(10),
                PassId(20),
                if which == COLD {
                    PassId(30)
                } else {
                    PassId(31)
                },
                PassId(40)
            ]
        );
    }
    CheckedExecutionPlan::new(
        which,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports: export,
            history: &HISTORY,
            variant: v(which.0),
        },
        &compiled,
    )
    .unwrap()
}
fn plans() -> Vec<CheckedExecutionPlan> {
    vec![plan(OFF, false), plan(COLD, false), plan(WARM, false)]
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
    let d = d.unwrap();
    assert_eq!(unsafe { d.GetFeatureLevel() }, D3D_FEATURE_LEVEL_11_0);
    (d, c.unwrap())
}
fn id<T: Interface>(v: &T) -> usize {
    v.cast::<IUnknown>().unwrap().as_raw() as usize
}
fn compile_native(source: &str, entry: PCSTR, profile: PCSTR) -> Vec<u8> {
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("owned-ao-graph.hlsl"),
            None,
            None::<&ID3DInclude>,
            entry,
            profile,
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
        panic!("actual strict SSR shader compile {e:?} {detail:?}");
    }
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    assert!(bytes.len() <= 1024 * 1024 && bytes.starts_with(b"DXBC"));
    bytes.to_vec()
}
fn reflection(bytes: &[u8]) -> (ID3D11ShaderReflection, D3D11_SHADER_DESC) {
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
    let r = unsafe { ID3D11ShaderReflection::from_raw(raw) };
    let mut desc = D3D11_SHADER_DESC::default();
    unsafe {
        r.GetDesc(&mut desc).unwrap();
    }
    (r, desc)
}
fn compute(
    device: &ID3D11Device,
    source: &str,
    entry: PCSTR,
    reads: &[&str],
    writes: &[&str],
    cb_size: Option<u32>,
) -> ID3D11ComputeShader {
    // Deterministic expansion of the one exact reviewed common file. No other
    // includes, externally fetched code, or runtime compiler in library path.
    let inc = "#include \"ssr_common.hlsli\"";
    assert_eq!(source.matches(inc).count(), 1);
    let expanded = source.replacen(inc, COMMON, 1);
    assert!(!expanded.contains("#include"));
    let bytes = compile_native(&expanded, entry, s!("cs_5_0"));
    compute_bytes(device, &bytes, reads, writes, cb_size)
}
fn compute_bytes(
    device: &ID3D11Device,
    bytes: &[u8],
    reads: &[&str],
    writes: &[&str],
    cb_size: Option<u32>,
) -> ID3D11ComputeShader {
    let (r, desc) = reflection(bytes);
    assert_eq!(
        (desc.Version, desc.ConstantBuffers, desc.BoundResources),
        (
            0x0005_0050,
            u32::from(cb_size.is_some()),
            (reads.len() + writes.len() + usize::from(cb_size.is_some())) as u32
        )
    );
    if let Some(size) = cb_size {
        let cb = unsafe { r.GetConstantBufferByIndex(0).expect("actual b0") };
        let mut bd = D3D11_SHADER_BUFFER_DESC::default();
        unsafe {
            cb.GetDesc(&mut bd).unwrap();
        }
        assert_eq!(bd.Size, size);
    }
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { r.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        64
    );
    assert_eq!((x, y, z), (8, 8, 1));
    let (mut seen_r, mut seen_w, mut seen_cb) = (0u32, 0u32, false);
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            r.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        assert_eq!(b.BindCount, 1);
        match b.Type {
            D3D_SIT_CBUFFER => {
                assert!(cb_size.is_some() && !seen_cb && b.BindPoint == 0);
                seen_cb = true;
            }
            D3D_SIT_TEXTURE | D3D_SIT_UAV_RWTYPED => {
                let (slots, seen) = if b.Type == D3D_SIT_TEXTURE {
                    (reads, &mut seen_r)
                } else {
                    (writes, &mut seen_w)
                };
                let slot = b.BindPoint as usize;
                assert!(slot < slots.len() && *seen & (1 << slot) == 0);
                assert_eq!(unsafe { b.Name.to_string().unwrap() }, slots[slot]);
                assert_eq!(
                    (b.Dimension, b.ReturnType),
                    (D3D_SRV_DIMENSION_TEXTURE2D, D3D_RETURN_TYPE_FLOAT)
                );
                *seen |= 1 << slot;
            }
            _ => panic!("unqualified actual SSR resource"),
        }
    }
    assert_eq!(
        (seen_r, seen_w, seen_cb),
        (
            (1 << reads.len()) - 1,
            (1 << writes.len()) - 1,
            cb_size.is_some()
        )
    );
    let mut cs = None;
    unsafe {
        device
            .CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut cs))
            .unwrap();
    }
    cs.unwrap()
}
fn geo_shader(device: &ID3D11Device) -> ID3D11PixelShader {
    geo_shader_source(device, GEOMETRY)
}
fn geo_shader_source(device: &ID3D11Device, source: &str) -> ID3D11PixelShader {
    let bytes = compile_native(source, s!("PSOwnedGeometry"), s!("ps_5_0"));
    let (r, desc) = reflection(&bytes);
    assert_eq!(
        (
            desc.Version,
            desc.BoundResources,
            desc.ConstantBuffers,
            desc.OutputParameters
        ),
        (0x50, 1, 1, 4)
    );
    let mut mask = 0;
    let mut depth = false;
    for i in 0..desc.OutputParameters {
        let mut o = D3D11_SIGNATURE_PARAMETER_DESC::default();
        unsafe {
            r.GetOutputParameterDesc(i, &mut o).unwrap();
        }
        match o.SystemValueType {
            D3D_NAME_TARGET => {
                assert!(o.SemanticIndex < 3 && o.Mask == 15);
                mask |= 1 << o.SemanticIndex;
            }
            D3D_NAME_DEPTH => {
                assert!(!depth && o.Mask == 1);
                depth = true;
            }
            _ => panic!("unexpected geometry output"),
        }
    }
    assert_eq!((mask, depth), (7, true));
    let mut ps = None;
    unsafe {
        device
            .CreatePixelShader(&bytes, None::<&ID3D11ClassLinkage>, Some(&mut ps))
            .unwrap();
    }
    ps.unwrap()
}
fn constants(d: &ID3D11Device, words: &[u32]) -> ID3D11Buffer {
    let mut buffer = None;
    unsafe {
        d.CreateBuffer(
            &D3D11_BUFFER_DESC {
                ByteWidth: (words.len() * 4) as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            },
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: words.as_ptr().cast(),
                ..Default::default()
            }),
            Some(&mut buffer),
        )
        .unwrap();
    }
    buffer.unwrap()
}
fn update(c: &ID3D11DeviceContext, cb: &ID3D11Buffer, words: &[u32]) {
    unsafe {
        c.UpdateSubresource(cb, 0, None, words.as_ptr().cast(), 0, 0);
    }
}
fn trace_wire() -> [u32; 12] {
    [
        NEAR.to_bits(),
        FAR.to_bits(),
        TAN[0].to_bits(),
        TAN[1].to_bits(),
        8f32.to_bits(),
        0.25f32.to_bits(),
        1f32.to_bits(),
        0,
        W,
        H,
        32,
        5,
    ]
}
fn resolve_wire(history: bool) -> [u32; 16] {
    [
        NEAR.to_bits(),
        FAR.to_bits(),
        TAN[0].to_bits(),
        TAN[1].to_bits(),
        0,
        0,
        0,
        0.625f32.to_bits(),
        0,
        0,
        0,
        0,
        W,
        H,
        u32::from(history),
        0,
    ]
}
struct Input {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
}
fn input(d: &ID3D11Device, pixels: &[[f32; 4]]) -> Input {
    assert_eq!(pixels.len(), PIXELS);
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
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: pixels.as_ptr().cast(),
                SysMemPitch: W * 16,
                SysMemSlicePitch: 0,
            }),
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
fn read_floats(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    t: &ID3D11Texture2D,
    channels: usize,
) -> Vec<f32> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        t.GetDesc(&mut desc);
    }
    assert_eq!((desc.Width, desc.Height), (W, H));
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    let mut stage = None;
    unsafe {
        d.CreateTexture2D(&desc, None, Some(&mut stage)).unwrap();
    }
    let stage = stage.unwrap();
    let row = W as usize * channels;
    let mut floats = vec![0f32; row * H as usize];
    unsafe {
        c.CopyResource(&stage, t);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        assert!(!m.pData.is_null() && m.RowPitch as usize >= row * 4);
        for y in 0..H as usize {
            std::ptr::copy_nonoverlapping(
                m.pData.cast::<u8>().add(y * m.RowPitch as usize),
                floats.as_mut_ptr().add(y * row).cast(),
                row * 4,
            );
        }
        c.Unmap(&stage, 0);
    }
    floats
}
fn texture(a: &OwnedResources, t: Ticket) -> &ID3D11Texture2D {
    match a.view(t).unwrap().native {
        NativeView::Texture { texture, .. } | NativeView::Depth { texture, .. } => texture,
        _ => panic!(),
    }
}
fn four(d: &ID3D11Device, c: &ID3D11DeviceContext, t: &ID3D11Texture2D) -> Vec<[f32; 4]> {
    read_floats(d, c, t, 4).as_chunks::<4>().0.to_vec()
}
fn bindings<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    base: &'a Input,
    ts: [Ticket; 14],
    current: usize,
) -> Vec<NativeBinding<'a>> {
    bindings_with_extra(plan, epoch, submission, base, ts, current, &[])
}
fn bindings_with_extra<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    base: &'a Input,
    ts: [Ticket; 14],
    current: usize,
    extra: &[(ResourceId, Ticket)],
) -> Vec<NativeBinding<'a>> {
    bindings_with_optical(plan, epoch, submission, base, ts, current, extra, None)
}
#[allow(
    clippy::too_many_arguments,
    reason = "same actual native binding fixture with optional explicit optical source"
)]
fn bindings_with_optical<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    base: &'a Input,
    ts: [Ticket; 14],
    current: usize,
    extra: &[(ResourceId, Ticket)],
    optical: Option<&'a Input>,
) -> Vec<NativeBinding<'a>> {
    let previous = 1 - current;
    plan.resources()
        .iter()
        .map(|p| {
            let (declared_backing, source) = match p.resource.id.0 {
                0 => (
                    Some(100),
                    Source::Input {
                        texture: &base.texture,
                        srv: &base.srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                ),
                1 => (
                    None,
                    Source::Arena {
                        ticket: ts[current],
                    },
                ),
                2 => (
                    None,
                    Source::Arena {
                        ticket: ts[2 + current],
                    },
                ),
                3 => (None, Source::Arena { ticket: ts[10] }),
                4 => (
                    None,
                    Source::Arena {
                        ticket: ts[4 + current],
                    },
                ),
                5 => (None, Source::Arena { ticket: ts[11] }),
                6 => (
                    None,
                    Source::Arena {
                        ticket: ts[6 + current],
                    },
                ),
                7 => (
                    None,
                    Source::Arena {
                        ticket: ts[8 + current],
                    },
                ),
                8 => (None, Source::Arena { ticket: ts[12] }),
                9 => (None, Source::Arena { ticket: ts[13] }),
                10 => (
                    Some(101),
                    Source::Arena {
                        ticket: ts[8 + previous],
                    },
                ),
                11 => (
                    Some(102),
                    Source::Arena {
                        ticket: ts[6 + previous],
                    },
                ),
                12 => (
                    Some(103),
                    Source::Arena {
                        ticket: ts[previous],
                    },
                ),
                13 => (
                    Some(104),
                    Source::Arena {
                        ticket: ts[2 + previous],
                    },
                ),
                14 => (
                    Some(105),
                    Source::Arena {
                        ticket: ts[4 + previous],
                    },
                ),
                16 if p.resource.shape.domain == Domain::ReflectionOpticalF0 => {
                    let f0 = optical.expect("explicit current optical input");
                    (
                        Some(107),
                        Source::Input {
                            texture: &f0.texture,
                            srv: &f0.srv,
                            producer_epoch: epoch,
                            producer_submission: submission,
                        },
                    )
                }
                _ => (
                    None,
                    Source::Arena {
                        ticket: extra
                            .iter()
                            .find(|pair| pair.0 == p.resource.id)
                            .expect("exact extra owned resource")
                            .1,
                    },
                ),
            };
            NativeBinding {
                id: p.resource.id,
                declared_backing,
                source,
            }
        })
        .collect()
}
fn state(c: &ID3D11DeviceContext) -> ([usize; 11], usize, usize) {
    let mut srvs: [Option<ID3D11ShaderResourceView>; 11] = std::array::from_fn(|_| None);
    let (mut cs, mut ps) = (None, None);
    unsafe {
        c.CSGetShaderResources(0, Some(&mut srvs));
        c.CSGetShader(&mut cs, None, None);
        c.PSGetShader(&mut ps, None, None);
    }
    let i = |x: Option<&ID3D11ShaderResourceView>| x.map_or(0, id);
    (
        srvs.each_ref().map(|s| i(s.as_ref())),
        cs.as_ref().map_or(0, id),
        ps.as_ref().map_or(0, id),
    )
}
fn floor_z(i: usize) -> Option<f64> {
    let y = (1. - 2. * ((i / W as usize) as f64 + 0.5) / f64::from(H)) * f64::from(TAN[1]);
    (y < 0. && -1.2 / y < 6.).then_some(-1.2 / y)
}
fn base_chart(raised: bool) -> Vec<[f32; 4]> {
    (0..PIXELS)
        .map(|i| {
            let x = (i % W as usize) as f32;
            let y = (i / W as usize) as f32;
            let a = 0.25 + (i % 11) as f32 * 0.05;
            if floor_z(i).is_some() {
                [0.2 + 0.004 * x, 0.3, 0.4, a]
            } else {
                [
                    1. + 0.015 * x + 0.02 * y + if raised { 0.005 } else { 0. },
                    0.6 + 0.01 * x,
                    0.2 + 0.015 * y,
                    a,
                ]
            }
        })
        .collect()
}
fn upload(c: &ID3D11DeviceContext, t: &ID3D11Texture2D, pixels: &[[f32; 4]]) {
    assert_eq!(pixels.len(), PIXELS);
    unsafe { c.UpdateSubresource(t, 0, None, pixels.as_ptr().cast(), W * 16, 0) }
}
fn z64(d: f32) -> f64 {
    let (n, f) = (f64::from(NEAR), f64::from(FAR));
    n / (1. - f64::from(d) * (1. - n / f))
}
fn point(i: usize, z: f64) -> [f64; 3] {
    let x = (i % W as usize) as f64;
    let y = (i / W as usize) as f64;
    [
        (2. * (x + 0.5) / f64::from(W) - 1.) * f64::from(TAN[0]) * z,
        (1. - 2. * (y + 0.5) / f64::from(H)) * f64::from(TAN[1]) * z,
        z,
    ]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
fn close(actual: [f32; 4], expected: [f64; 4], tol: f64) {
    for (k, (a, b)) in actual.into_iter().zip(expected).enumerate() {
        assert!(
            a.is_finite() && (f64::from(a) - b).abs() <= tol,
            "field {k}: {a:?} vs {b:?}"
        );
    }
}
struct Surface<'a> {
    depth: &'a [f32],
    normal: &'a [[f32; 4]],
    material: &'a [[f32; 4]],
    base: &'a [[f32; 4]],
}
#[derive(Clone, Copy)]
struct RaySample {
    xy: [usize; 2],
    delta: f64,
    z: f64,
    uv: [f64; 2],
}
fn ray_sample(origin: [f64; 3], ray: [f64; 3], t: f64, depth: &[f32]) -> Option<RaySample> {
    let p: [f64; 3] = std::array::from_fn(|k| origin[k] + ray[k] * t);
    if p[2] < f64::from(NEAR) || p[2] >= f64::from(FAR) {
        return None;
    }
    let uv = [
        0.5 + 0.5 * p[0] / (p[2] * f64::from(TAN[0])),
        0.5 - 0.5 * p[1] / (p[2] * f64::from(TAN[1])),
    ];
    if uv.iter().any(|u| !(0. ..1.).contains(u)) {
        return None;
    }
    let xy = [
        (uv[0] * f64::from(W)).floor() as usize,
        (uv[1] * f64::from(H)).floor() as usize,
    ];
    let z = z64(depth[xy[1] * W as usize + xy[0]]);
    Some(RaySample {
        xy,
        delta: p[2] - z,
        z,
        uv,
    })
}
// Independently trace the qualified analytic chart from actual native D32,
// normal/material and known original radiance. All pixels are checked; the
// two fixed plane geometry intentionally stays away from hit texel boundaries.
fn oracle_trace(i: usize, s: &Surface<'_>, steps: u32) -> Option<([f64; 4], [f64; 4])> {
    let m = s.material[i].map(f64::from);
    if m[0] >= 0.9 || m[1] == 0. {
        return None;
    }
    let p = point(i, z64(s.depth[i]));
    let n: [f64; 3] = s.normal[i][..3]
        .try_into()
        .map(|a: [f32; 3]| a.map(f64::from))
        .unwrap();
    let length = dot(p, p).sqrt();
    let incident = p.map(|x| x / length);
    let facing = dot(n, incident);
    if facing >= -0.05 {
        return None;
    }
    let ray = std::array::from_fn(|k| incident[k] - 2. * facing * n[k]);
    let origin = std::array::from_fn(|k| p[k] + 0.06 * n[k]);
    let self_xy = [i % W as usize, i / W as usize];
    let mut last = ray_sample(origin, ray, 0., s.depth)?.delta;
    let mut prev_t = 0.;
    for step in 1..=steps {
        let t = f64::from(step) * 8. / f64::from(steps);
        let q = ray_sample(origin, ray, t, s.depth)?;
        if last < 0. && q.delta >= 0. && q.xy != self_xy {
            let (mut lo, mut hi) = (prev_t, t);
            for _ in 0..5 {
                let mid = (lo + hi) * 0.5;
                if ray_sample(origin, ray, mid, s.depth)?.delta >= 0. {
                    hi = mid
                } else {
                    lo = mid
                }
            }
            let hit = ray_sample(origin, ray, hi, s.depth)?;
            let j = hit.xy[1] * W as usize + hit.xy[0];
            let hn: [f64; 3] = s.normal[j][..3]
                .try_into()
                .map(|a: [f32; 3]| a.map(f64::from))
                .unwrap();
            if hit.xy == self_xy || hi < 0.12 || hit.delta > 0.25 || dot(hn, ray) >= -0.05 {
                return None;
            }
            let edge = (hit.uv[0].min(1. - hit.uv[0]) * f64::from(W) / 3.)
                .min(hit.uv[1].min(1. - hit.uv[1]) * f64::from(H) / 3.)
                .clamp(0., 1.);
            let confidence = edge * (1. - m[0]).powi(2);
            if confidence <= 0. {
                return None;
            }
            return Some((
                [
                    f64::from(s.base[j][0]),
                    f64::from(s.base[j][1]),
                    f64::from(s.base[j][2]),
                    confidence,
                ],
                [hit.xy[0] as f64, hit.xy[1] as f64, hit.z, 1.],
            ));
        }
        last = q.delta;
        prev_t = t;
    }
    None
}
fn same_depth(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.04f64.max(a.abs() * 0.02)
}
fn hid(hit: [f32; 4]) -> usize {
    assert_eq!(hit[3], 1.);
    let (x, y) = (hit[0] as usize, hit[1] as usize);
    assert!(x < W as usize && y < H as usize);
    assert_eq!([hit[0], hit[1]], [x as f32, y as f32]);
    y * W as usize + x
}
struct Observed {
    depth: Vec<f32>,
    normal: Vec<[f32; 4]>,
    material: Vec<[f32; 4]>,
    hit: Vec<[f32; 4]>,
    resolved: Vec<[f32; 4]>,
}
#[allow(
    clippy::too_many_arguments,
    reason = "explicit independent test fixture native views and prior"
)]
fn check_frame(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    a: &OwnedResources,
    ts: [Ticket; 14],
    cur: usize,
    variant: u32,
    base: &[[f32; 4]],
    prior: Option<&Observed>,
) -> Observed {
    check_frame_steps(d, c, a, ts, cur, variant, base, prior, 32)
}
#[allow(
    clippy::too_many_arguments,
    reason = "same independent fixture oracle with explicit trace-step count"
)]
fn check_frame_steps(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    a: &OwnedResources,
    ts: [Ticket; 14],
    cur: usize,
    variant: u32,
    base: &[[f32; 4]],
    prior: Option<&Observed>,
    steps: u32,
) -> Observed {
    check_frame_steps_spatial(d, c, a, ts, cur, variant, base, prior, steps, None)
}
#[allow(
    clippy::too_many_arguments,
    reason = "same independent SSR oracle plus optional verified spatial presentation"
)]
fn check_frame_steps_spatial(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    a: &OwnedResources,
    ts: [Ticket; 14],
    cur: usize,
    variant: u32,
    base: &[[f32; 4]],
    prior: Option<&Observed>,
    steps: u32,
    spatial: Option<&[[f32; 4]]>,
) -> Observed {
    let depth = read_floats(d, c, texture(a, ts[cur]), 1);
    let normal = four(d, c, texture(a, ts[2 + cur]));
    let material = four(d, c, texture(a, ts[4 + cur]));
    let motion = four(d, c, texture(a, ts[10]));
    let fresh = four(d, c, texture(a, ts[11]));
    let hit = four(d, c, texture(a, ts[6 + cur]));
    let resolved = four(d, c, texture(a, ts[8 + cur]));
    let diag = four(d, c, texture(a, ts[12]));
    let output = four(d, c, texture(a, ts[13]));
    let s = Surface {
        depth: &depth,
        normal: &normal,
        material: &material,
        base,
    };
    let (mut hits, mut misses, mut admitted, mut rejected_receiver, mut rejected_hit, mut blends) =
        (0, 0, 0, 0, 0, 0);
    for i in 0..PIXELS {
        let x = i % W as usize;
        let y = i / W as usize;
        let floor = floor_z(i);
        assert!((z64(depth[i]) - floor.unwrap_or(6.)).abs() < 3e-4);
        assert_eq!(
            normal[i],
            if floor.is_some() {
                [0., 1., 0., 1.]
            } else {
                [0., 0., -1., 1.]
            }
        );
        assert_eq!(
            material[i],
            if floor.is_some() {
                [0.2, 0.6, 1., 0.]
            } else {
                [0.95, 0., 1., 0.]
            }
        );
        let valid = variant == 0 || (if floor.is_some() { x < 16 } else { x >= 16 });
        assert_eq!(motion[i], if valid { [0., 0., 1., 4.] } else { [0.; 4] });
        let Some((color, expected_hit)) = oracle_trace(i, &s, steps) else {
            misses += 1;
            assert_eq!(fresh[i], [0.; 4]);
            assert_eq!(hit[i], [0.; 4]);
            assert_eq!(resolved[i], [0.; 4]);
            assert_eq!(diag[i], [0., -1., -1., 0.]);
            assert_eq!(output[i].map(f32::to_bits), base[i].map(f32::to_bits));
            continue;
        };
        hits += 1;
        close(fresh[i], color, 0.0015);
        close(hit[i], expected_hit, 3e-4);
        assert_eq!(
            [hit[i][0], hit[i][1], hit[i][3]],
            [expected_hit[0] as f32, expected_hit[1] as f32, 1.]
        );
        let j = hid(hit[i]);
        assert_ne!(i, j);
        let mut want = fresh[i].map(f64::from);
        if let Some(old) = prior {
            assert_eq!(old.depth, depth);
            assert_eq!(old.normal, normal);
            assert_eq!(old.material, material);
            assert_eq!(old.hit[i], hit[i]);
            if !valid {
                rejected_receiver += 1;
                assert_eq!(diag[i], [0., -1., -1., 1.]);
            } else if motion[j][2] != 1. {
                rejected_hit += 1;
                assert_eq!(diag[i], [0., -1., -1., 2.]);
            } else {
                assert_eq!(diag[i], [0.625, x as f32, y as f32, 4.]);
                admitted += 1;
                assert!(old.resolved[i][3] > 0.);
                let mut lo = [want[0], want[1], want[2]];
                let mut hi = lo;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let qx = x as i32 + dx;
                        let qy = y as i32 + dy;
                        if qx < 0 || qy < 0 || qx >= W as i32 || qy >= H as i32 {
                            continue;
                        }
                        let k = (qy * W as i32 + qx) as usize;
                        if fresh[k][3] <= 0.
                            || !same_depth(z64(depth[i]), z64(depth[k]))
                            || normal[i] != normal[k]
                            || material[i] != material[k]
                        {
                            continue;
                        }
                        let qhit = hid(hit[k]);
                        if qhit == k
                            || material[qhit] != material[j]
                            || normal[qhit] != normal[j]
                            || !same_depth(f64::from(hit[i][2]), f64::from(hit[k][2]))
                            || !same_depth(f64::from(hit[k][2]), z64(depth[qhit]))
                        {
                            continue;
                        }
                        for lane in 0..3 {
                            lo[lane] = lo[lane].min(f64::from(fresh[k][lane]));
                            hi[lane] = hi[lane].max(f64::from(fresh[k][lane]));
                        }
                    }
                }
                for lane in 0..3 {
                    let bounded = f64::from(old.resolved[i][lane]).clamp(lo[lane], hi[lane]);
                    want[lane] = want[lane] * 0.375 + bounded * 0.625;
                }
                if (want[0] - f64::from(fresh[i][0])).abs() > 0.0001 {
                    blends += 1;
                }
            }
        } else {
            assert_eq!(diag[i], [0., -1., -1., 0.]);
        }
        close(resolved[i], want, 3e-5);
        let amount = f64::from(material[i][1]) * want[3];
        let out = std::array::from_fn(|k| {
            if k == 3 {
                f64::from(base[i][k])
            } else {
                f64::from(base[i][k]) * (1. - amount)
                    + spatial.map_or(want[k], |f| f64::from(f[i][k])) * amount
            }
        });
        close(output[i], out, 4e-5);
        assert_eq!(output[i][3].to_bits(), base[i][3].to_bits());
        assert_eq!(resolved[i][3].to_bits(), fresh[i][3].to_bits());
    }
    assert!(
        hits > 0 && misses > 0,
        "actual nonempty reflection and miss"
    );
    if prior.is_some() {
        if variant == 0 {
            assert!(
                admitted > 0 && blends > 0,
                "actual temporal radiance contribution"
            );
        } else {
            assert!(
                rejected_receiver > 0 && rejected_hit > 0,
                "actual dual current receiver/hit rejection"
            );
        }
    }
    Observed {
        depth,
        normal,
        material,
        hit,
        resolved,
    }
}
#[test]
fn actual_owned_ssr_graph_qualified_geometry_dual_history_and_original_off() {
    run_ssr_profile(false, false);
}
#[test]
fn actual_profiled_ssr_graph_current_native_pixels_and_markers() {
    run_ssr_profile(true, false);
}
fn run_ssr_profile(profiled: bool, intent_only: bool) {
    gge_shader_pack::verify_fullscreen_slices(META, VS, PS).unwrap();
    let (d, c) = device();
    let initial = base_chart(false);
    let raised = base_chart(true);
    let base = input(&d, &initial);
    let host_pixels = vec![[0.25, 0.5, 0.75, 1.]; PIXELS];
    let host = input(&d, &host_pixels);
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let depth = ResourceDesc::Depth {
        width: W,
        height: H,
        format: DepthFormat::D32Float,
    };
    let color = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Color,
    };
    let storage = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let Configured::Allocated(set) = arena
        .configure(&[
            depth, depth, color, color, color, color, storage, storage, storage, storage, color,
            storage, storage, storage, storage,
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
    let mut vs = None;
    unsafe {
        d.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
            .unwrap();
    }
    let vs = vs.unwrap();
    let geo = geo_shader(&d);
    let trace = compute(
        &d,
        TRACE,
        s!("CSSsrTrace"),
        &["DeviceDepth", "WorldNormal", "OwnedMaterial", "LinearBase"],
        &["FreshReflection", "CurrentHit"],
        Some(48),
    );
    let resolve = compute(
        &d,
        RESOLVE,
        s!("CSSsrTemporal"),
        &[
            "FreshReflection",
            "CurrentHit",
            "CurrentDepth",
            "CurrentNormal",
            "CurrentMaterial",
            "MotionStatus",
            "PreviousReflection",
            "PreviousHit",
            "PreviousDepth",
            "PreviousNormal",
            "PreviousMaterial",
        ],
        &["ResolvedReflection", "Diagnostic"],
        Some(64),
    );
    let compose = compute(
        &d,
        COMPOSE,
        s!("CSSsrComposite"),
        &["LinearBase", "OwnedMaterial", "ResolvedReflection"],
        &["Composite"],
        None,
    );
    let geometry_cb = [Some(constants(&d, &[W, H, 0, 0]))];
    let trace_cb = [Some(constants(&d, &trace_wire()))];
    let resolve_cb = [Some(constants(&d, &resolve_wire(false)))];
    let geometry = |plan| GraphicsRecipe {
        plan,
        pass: PassId(10),
        vertex: &vs,
        vertex_classes: &[],
        vertex_constants: &[],
        vertex_samplers: &[],
        vertex_reads: 0,
        pixel: &geo,
        pixel_classes: &[],
        pixel_constants: &geometry_cb,
        pixel_samplers: &[],
    };
    let r = |plan, pass, shader, constants| ComputeRecipe {
        plan,
        pass: PassId(pass),
        shader,
        classes: &[],
        constants,
        samplers: &[],
        threads: [8, 8],
    };
    let recipes = [
        PassRecipe::ReflectionGeometry(geometry(COLD)),
        PassRecipe::ReflectionTrace(r(COLD, 20, &trace, &trace_cb)),
        PassRecipe::ReflectionResolve(r(COLD, 30, &resolve, &resolve_cb)),
        PassRecipe::ReflectionComposite(r(COLD, 40, &compose, &[])),
        PassRecipe::ReflectionGeometry(geometry(WARM)),
        PassRecipe::ReflectionTrace(r(WARM, 20, &trace, &trace_cb)),
        PassRecipe::ReflectionResolve(r(WARM, 31, &resolve, &resolve_cb)),
        PassRecipe::ReflectionComposite(r(WARM, 40, &compose, &[])),
    ];
    let mut bad = recipes;
    bad[0] = PassRecipe::Fullscreen(geometry(COLD));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) },
        Err(GraphError::InvalidRecipe(COLD, PassId(10)))
    ));
    let mut bad = recipes;
    bad[1] = PassRecipe::Compute(r(COLD, 20, &trace, &trace_cb));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) },
        Err(GraphError::InvalidRecipe(COLD, PassId(20)))
    ));
    let mut bad = recipes;
    bad[2] = PassRecipe::ReflectionResolve(r(COLD, 30, &resolve, &trace_cb));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) },
        Err(GraphError::InvalidRecipe(COLD, PassId(30)))
    ));
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                epoch,
                vec![plan(OFF, false), plan(COLD, true), plan(WARM, false)],
                &recipes,
            )
        },
        Err(GraphError::InvalidRecipe(COLD, PassId(40)))
    ));
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &recipes) }.unwrap();
    let mut profile = profiled.then(|| unsafe {
        native_profile_support::Witness::new(&graph, &[OFF, COLD, WARM], &[(5, 0), (5, 1), (5, 2)])
    });
    unsafe {
        c.CSSetShader(&compose, None);
        c.PSSetShader(&geo, None);
        let old: [Option<ID3D11ShaderResourceView>; 11] =
            std::array::from_fn(|_| Some(host.srv.clone()));
        c.CSSetShaderResources(0, Some(&old));
    }
    let before = state(&c);
    assert_eq!(four(&d, &c, &base.texture), initial);
    if intent_only {
        intent::run(
            &d,
            &c,
            &arena,
            ts,
            epoch,
            &mut graph,
            trace_cb[0].as_ref().unwrap(),
            &base,
            &host,
            &initial,
            &host_pixels,
            before,
        );
        return;
    }
    let mut prior = None;
    for (submission, which, current, variant) in [(1, COLD, 0, 0), (2, WARM, 1, 0), (3, WARM, 0, 1)]
    {
        let pixels = if submission == 1 { &initial } else { &raised };
        if submission == 2 {
            upload(&c, &base.texture, pixels);
        }
        update(&c, geometry_cb[0].as_ref().unwrap(), &[W, H, variant, 0]);
        update(
            &c,
            resolve_cb[0].as_ref().unwrap(),
            &resolve_wire(which == WARM),
        );
        if submission == 2 {
            let previous_output = four(&d, &c, texture(&arena, ts[13]));
            let mut false_previous =
                bindings(graph.plan(WARM).unwrap(), epoch, 2, &base, ts, current);
            false_previous
                .iter_mut()
                .find(|r| r.id == ResourceId(11))
                .unwrap()
                .source = Source::Arena {
                ticket: arena.ticket(set, 14).unwrap(),
            };
            if let Some(p) = profile.as_mut() {
                unsafe {
                    p.refuse(
                        &mut graph,
                        WARM,
                        epoch,
                        2,
                        Some(&arena),
                        &false_previous,
                        GraphError::Logical(ExecutionError::HistoryMismatch(HistoryKey(2))),
                    )
                }
            } else {
                assert!(matches!(
                    unsafe { graph.execute_frame(WARM, epoch, 2, Some(&arena), &false_previous) },
                    Err(GraphError::Logical(ExecutionError::HistoryMismatch(
                        HistoryKey(2)
                    )))
                ));
            }
            assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (3, 1));
            assert_eq!(four(&d, &c, texture(&arena, ts[13])), previous_output);
            assert_eq!(state(&c), before);
        }
        let native = bindings(
            graph.plan(which).unwrap(),
            epoch,
            submission,
            &base,
            ts,
            current,
        );
        let witnessed = unsafe {
            native_profile_support::execute(
                &mut graph,
                which,
                epoch,
                submission,
                Some(&arena),
                &native,
                &d,
                &c,
                profile.as_mut(),
            )
        };
        let receipt = witnessed.native();
        assert_eq!(receipt.logical().submission(), submission);
        assert!(!receipt.logical().bypass());
        assert_eq!(receipt.exports().len(), 1);
        assert_eq!(
            id(receipt.exports().next().unwrap().texture()),
            id(texture(&arena, ts[13]))
        );
        assert_eq!(state(&c), before);
        prior = Some(check_frame(
            &d,
            &c,
            &arena,
            ts,
            current,
            variant,
            pixels,
            prior.as_ref(),
        ));
        assert_eq!(four(&d, &c, &base.texture), *pixels);
        assert_eq!(four(&d, &c, &host.texture), host_pixels);
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (9, 3));
    let old_out = four(&d, &c, texture(&arena, ts[13]));
    let old_hit = four(&d, &c, texture(&arena, ts[6]));
    let old_signal = four(&d, &c, texture(&arena, ts[8]));
    let native = bindings(graph.plan(OFF).unwrap(), epoch, 4, &base, ts, 1);
    let witnessed = unsafe {
        native_profile_support::execute(
            &mut graph,
            OFF,
            epoch,
            4,
            None,
            &native,
            &d,
            &c,
            profile.as_mut(),
        )
    };
    let receipt = witnessed.native();
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (9, 3));
    assert_eq!(four(&d, &c, &base.texture), raised);
    assert_eq!(four(&d, &c, texture(&arena, ts[13])), old_out);
    assert_eq!(four(&d, &c, texture(&arena, ts[6])), old_hit);
    assert_eq!(four(&d, &c, texture(&arena, ts[8])), old_signal);
    assert_eq!(state(&c), before);
    let native = bindings(graph.plan(WARM).unwrap(), epoch, 5, &base, ts, 1);
    assert!(matches!(
        unsafe { graph.execute_frame(WARM, epoch, 5, Some(&arena), &native) },
        Err(GraphError::Logical(ExecutionError::HistoryUnavailable(_)))
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (9, 3));
    if let Some(p) = profile.as_mut() {
        assert_eq!(p.pending(), 0);
        p.finish();
    }
    if !profiled {
        drop(profile);
        drop(graph);
        spatial::run(&d, &c, &base, &recipes);
        fresnel_fixture::run(&d, &c, &base, &recipes);
        environment_fixture::run(&d, &c, &base, &recipes);
    }
}

#[path = "ssr_checked_graph/hierarchy.rs"]
mod hierarchy;
