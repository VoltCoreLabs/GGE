#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual owned WARP G02 checked graph: full native D32/MRT producer, exact
//! typed AO gather/temporal/ambient composition and paired history backings.
//! No game, physical GPU timings, released shader compiler or owner ACK claim.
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
#[path = "ao_checked_graph/intent.rs"]
mod intent;
#[path = "ao_checked_graph/post_chain.rs"]
mod post_chain;
#[path = "ao_checked_graph/spatial.rs"]
mod spatial;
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
const AMBIENT: Shape = Shape {
    domain: Domain::DiffuseAmbient,
    ..HDR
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
const AO: Shape = Shape {
    domain: Domain::AmbientOcclusionFactor,
    ..HDR
};
const POSITION: Shape = Shape {
    domain: Domain::MetricViewPosition,
    ..HDR
};
const DIAG: Shape = Shape {
    domain: Domain::AmbientOcclusionDiagnostic,
    ..HDR
};
const META: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const PS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/copy_ps.dxbc");
const COMMON: &str = include_str!("../../../shaders/ao/ao_common.hlsli");
const GATHER: &str = include_str!("../../../shaders/ao/ao_reconstruct_cs.hlsl");
const RESOLVE: &str = include_str!("../../../shaders/ao/ao_temporal_cs.hlsl");
const COMPOSE: &str = include_str!("../../../shaders/ao/ao_ambient_composite_cs.hlsl");
const GEOMETRY: &str = include_str!("ao_checked_graph/geometry.hlsl");
const NEAR: f32 = 0.1;
const FAR: f32 = 40.;
const TAN: [f32; 2] = [0.9, 0.7];
const RADIUS: f32 = 1.4;
const BIAS: f32 = 0.04;
const STRENGTH: f32 = 0.9;
const COLOR: [f32; 4] = [0.8, 0.5, 0.3, 0.7];
const LIGHT: [f32; 4] = [0.2, 0.15, 0.1, 0.];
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
const DECL: [Resource; 13] = [
    resource(0, HDR, Storage::Input { backing: 100 }),
    resource(1, AMBIENT, Storage::Input { backing: 101 }),
    resource(2, DEPTH, Storage::NextHistory),
    resource(3, NORMAL, Storage::NextHistory),
    resource(4, MOTION, Storage::Retained),
    resource(5, AO, Storage::Retained),
    resource(6, POSITION, Storage::Retained),
    resource(7, AO, Storage::NextHistory),
    resource(8, DIAG, Storage::Retained),
    resource(9, HDR, Storage::Retained),
    resource(10, DEPTH, Storage::PreviousHistory { backing: 102 }),
    resource(11, NORMAL, Storage::PreviousHistory { backing: 103 }),
    resource(12, AO, Storage::PreviousHistory { backing: 104 }),
];
const HISTORY: [HistoryLink; 3] = [
    HistoryLink {
        key: HistoryKey(1),
        previous: ResourceId(10),
        next: ResourceId(2),
    },
    HistoryLink {
        key: HistoryKey(2),
        previous: ResourceId(11),
        next: ResourceId(3),
    },
    HistoryLink {
        key: HistoryKey(3),
        previous: ResourceId(12),
        next: ResourceId(7),
    },
];
fn plan_variant(which: PlanId, separate_motion: bool) -> CheckedExecutionPlan {
    plan_variant_with_geometry(which, separate_motion, false, false)
}
fn plan_variant_with_geometry(
    which: PlanId,
    separate_motion: bool,
    dual: bool,
    use_second: bool,
) -> CheckedExecutionPlan {
    let v = |n| Variant::new(n).unwrap();
    let active = Variants::only(v(1)).union(Variants::only(v(2)));
    let geometry_outputs: &[_] = if separate_motion {
        &[port(3, NORMAL), port(2, DEPTH)]
    } else {
        &[port(3, NORMAL), port(4, MOTION), port(2, DEPTH)]
    };
    let mut declarations = DECL.to_vec();
    let mut history = HISTORY.to_vec();
    if dual {
        declarations.extend([
            resource(13, DEPTH, Storage::NextHistory),
            resource(14, NORMAL, Storage::NextHistory),
            resource(15, MOTION, Storage::Retained),
            resource(16, DEPTH, Storage::PreviousHistory { backing: 105 }),
            resource(17, NORMAL, Storage::PreviousHistory { backing: 106 }),
        ]);
        history.extend([
            HistoryLink {
                key: HistoryKey(4),
                previous: ResourceId(16),
                next: ResourceId(13),
            },
            HistoryLink {
                key: HistoryKey(5),
                previous: ResourceId(17),
                next: ResourceId(14),
            },
        ]);
    }
    let (depth, normal, motion, old_depth, old_normal) = if use_second {
        assert!(dual && !separate_motion);
        (13, 14, 15, 16, 17)
    } else {
        (2, 3, 4, 10, 11)
    };
    let geometry_b_outputs = [port(14, NORMAL), port(15, MOTION), port(13, DEPTH)];
    let gather_reads = [port(depth, DEPTH), port(normal, NORMAL)];
    let gather_writes = [port(5, AO), port(6, POSITION)];
    let cold_reads = [port(5, AO), port(6, POSITION), port(normal, NORMAL)];
    let warm_reads = [
        port(5, AO),
        port(6, POSITION),
        port(normal, NORMAL),
        port(motion, MOTION),
        port(12, AO),
        port(old_depth, DEPTH),
        port(old_normal, NORMAL),
    ];
    let resolve_writes = [port(7, AO), port(8, DIAG)];
    let compose_reads = [port(0, HDR), port(1, AMBIENT), port(7, AO)];
    let compose_writes = [port(9, HDR)];
    let motion_writes = [port(4, MOTION)];
    let mut passes = vec![
        Pass {
            id: PassId(10),
            name: "actual owned D32/MRT geometry",
            reads: &[],
            writes: geometry_outputs,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(20),
            name: "metric AO gather",
            reads: &gather_reads,
            writes: &gather_writes,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(30),
            name: "AO cold resolve explicit null t3..6",
            reads: &cold_reads,
            writes: &resolve_writes,
            after: &[],
            variants: Variants::only(v(1)),
        },
        Pass {
            id: PassId(31),
            name: "AO warm resolve paired native history",
            reads: &warm_reads,
            writes: &resolve_writes,
            after: &[],
            variants: Variants::only(v(2)),
        },
        Pass {
            id: PassId(40),
            name: "explicit owned ambient composite",
            reads: &compose_reads,
            writes: &compose_writes,
            after: &[],
            variants: active,
        },
    ];
    if dual {
        passes.push(Pass {
            id: PassId(12),
            name: "second independent D32/MRT geometry",
            reads: &[],
            writes: &geometry_b_outputs,
            after: &[],
            variants: active,
        });
    }
    if separate_motion {
        passes.push(Pass {
            id: PassId(11),
            name: "independent unqualified motion producer",
            reads: &[],
            writes: &motion_writes,
            after: &[],
            variants: active,
        });
    }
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
    let compiled = compile(&declarations, &passes, export, v(which.0)).unwrap();
    if which != OFF && !separate_motion && !dual {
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
            resources: &declarations,
            passes: &passes,
            exports: export,
            history: &history,
            variant: v(which.0),
        },
        &compiled,
    )
    .unwrap()
}
fn plan(which: PlanId) -> CheckedExecutionPlan {
    plan_variant(which, false)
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
        panic!("actual strict AO shader compile {e:?} {detail:?}");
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
    let inc = "#include \"ao_common.hlsli\"";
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
            _ => panic!("unqualified actual AO resource"),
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
    let bytes = compile_native(GEOMETRY, s!("PSOwnedGeometry"), s!("ps_5_0"));
    let (r, desc) = reflection(&bytes);
    assert_eq!(
        (
            desc.Version,
            desc.BoundResources,
            desc.ConstantBuffers,
            desc.OutputParameters
        ),
        (0x50, 1, 1, 3)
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
                assert!(o.SemanticIndex < 2 && o.Mask == 15);
                mask |= 1 << o.SemanticIndex;
            }
            D3D_NAME_DEPTH => {
                assert!(!depth && o.Mask == 1);
                depth = true;
            }
            _ => panic!("unexpected geometry output"),
        }
    }
    assert_eq!((mask, depth), (3, true));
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
fn gather_wire() -> [u32; 12] {
    [
        NEAR.to_bits(),
        FAR.to_bits(),
        TAN[0].to_bits(),
        TAN[1].to_bits(),
        RADIUS.to_bits(),
        BIAS.to_bits(),
        STRENGTH.to_bits(),
        0,
        W,
        H,
        8,
        2,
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
        0.75f32.to_bits(),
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
fn input(d: &ID3D11Device, rgba: [f32; 4]) -> Input {
    let pixels = vec![rgba; PIXELS];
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
    ambient: &'a Input,
    ts: [Ticket; 11],
    current: usize,
) -> Vec<NativeBinding<'a>> {
    let prev = 1 - current;
    plan.resources()
        .iter()
        .map(|p| {
            let r = p.resource;
            let (declared, source) = match r.id.0 {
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
                    Some(101),
                    Source::Input {
                        texture: &ambient.texture,
                        srv: &ambient.srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                ),
                2 => (
                    None,
                    Source::Arena {
                        ticket: ts[current],
                    },
                ),
                3 => (
                    None,
                    Source::Arena {
                        ticket: ts[2 + current],
                    },
                ),
                4 => (None, Source::Arena { ticket: ts[6] }),
                5 => (None, Source::Arena { ticket: ts[7] }),
                6 => (None, Source::Arena { ticket: ts[8] }),
                7 => (
                    None,
                    Source::Arena {
                        ticket: ts[4 + current],
                    },
                ),
                8 => (None, Source::Arena { ticket: ts[9] }),
                9 => (None, Source::Arena { ticket: ts[10] }),
                10 => (Some(102), Source::Arena { ticket: ts[prev] }),
                11 => (
                    Some(103),
                    Source::Arena {
                        ticket: ts[2 + prev],
                    },
                ),
                12 => (
                    Some(104),
                    Source::Arena {
                        ticket: ts[4 + prev],
                    },
                ),
                _ => panic!(),
            };
            NativeBinding {
                id: r.id,
                declared_backing: declared,
                source,
            }
        })
        .collect()
}
fn state(c: &ID3D11DeviceContext) -> ([usize; 7], usize, usize) {
    let mut srvs = [None, None, None, None, None, None, None];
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
// Independently evaluate f64 metric geometry and radiometry; discrete sample
// rounding uses actual binary32 ordered footprint as specified by SM5 ABI.
fn point(i: usize, z: f64) -> [f64; 3] {
    let x = (i % W as usize) as f64;
    let y = (i / W as usize) as f64;
    [
        ((x + 0.5) / f64::from(W) * 2. - 1.) * f64::from(TAN[0]) * z,
        (1. - (y + 0.5) / f64::from(H) * 2.) * f64::from(TAN[1]) * z,
        z,
    ]
}
fn z64(d: f32) -> f64 {
    f64::from(NEAR) / (1. - f64::from(d) * (1. - f64::from(NEAR) / f64::from(FAR)))
}
fn z32(d: f32) -> f32 {
    NEAR / (1. - d * (1. - NEAR / FAR))
}
fn expected(i: usize, depth: &[f32], strength: f32) -> ([f64; 4], [f64; 4]) {
    let d = depth[i];
    if d == 1. {
        return ([1., 0., 0., 0.], [0.; 4]);
    }
    let center = point(i, z64(d));
    let f = [
        RADIUS * W as f32 / (2. * TAN[0] * z32(d)),
        RADIUS * H as f32 / (2. * TAN[1] * z32(d)),
    ];
    let q = 0.707_106_77f32;
    let dir = [
        [1., 0.],
        [0., 1.],
        [-1., 0.],
        [0., -1.],
        [q, q],
        [-q, q],
        [-q, -q],
        [q, -q],
    ];
    let mut support = 0;
    let mut sum = 0.;
    for xy in dir {
        for ring in 1..=2 {
            let frac = ring as f32 / 3.;
            let off = [
                (f[0] * xy[0] * frac).round_ties_even() as i32,
                (f[1] * xy[1] * frac).round_ties_even() as i32,
            ];
            if off == [0, 0] {
                continue;
            }
            let x = i as i32 % W as i32 + off[0];
            let y = i as i32 / W as i32 + off[1];
            if x < 0 || y < 0 || x >= W as i32 || y >= H as i32 {
                continue;
            }
            let j = (y * W as i32 + x) as usize;
            if depth[j] == 1. {
                continue;
            }
            let p = point(j, z64(depth[j]));
            let delta = std::array::from_fn::<_, 3, _>(|k| p[k] - center[k]);
            let len2 = delta.iter().map(|v| v * v).sum::<f64>();
            let radius = f64::from(RADIUS);
            if len2 <= 1e-8 || len2 >= radius * radius || delta[2].abs() > radius * 0.75 {
                continue;
            }
            let len = len2.sqrt();
            let bias = f64::from(BIAS);
            let angular = ((-delta[2] / len - bias) / (1. - bias)).clamp(0., 1.);
            let radial = (1. - len / radius).clamp(0., 1.);
            sum += angular * radial * radial;
            support += 1;
        }
    }
    let visibility =
        (1. - 0.65 * (3. * f64::from(strength) * sum / 16.).clamp(0., 1.)).clamp(0.35, 1.);
    (
        [visibility, f64::from(support), 1., 0.],
        [center[0], center[1], center[2], 1.],
    )
}
fn close(actual: [f32; 4], expected: [f64; 4], tolerance: f64) {
    for (a, b) in actual.into_iter().zip(expected) {
        assert!(
            (f64::from(a) - b).abs() <= tolerance,
            "{actual:?} expected {expected:?}"
        );
    }
}

struct Observed {
    depth: Vec<f32>,
    ao: Vec<[f32; 4]>,
}
fn check_frame(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    a: &OwnedResources,
    ts: [Ticket; 11],
    current: usize,
    variant: u32,
    previous: Option<&Observed>,
) -> Observed {
    check_frame_palette(d, c, a, ts, current, (variant, COLOR, LIGHT), previous)
}
fn check_frame_palette(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    a: &OwnedResources,
    ts: [Ticket; 11],
    current: usize,
    palette: (u32, [f32; 4], [f32; 4]),
    previous: Option<&Observed>,
) -> Observed {
    let (variant, color, light) = palette;
    check_frame_strength(
        d,
        c,
        a,
        ts,
        current,
        (variant, color, light, STRENGTH),
        previous,
    )
}
fn check_frame_strength(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    a: &OwnedResources,
    ts: [Ticket; 11],
    current: usize,
    palette: (u32, [f32; 4], [f32; 4], f32),
    previous: Option<&Observed>,
) -> Observed {
    check_frame_strength_filtered(
        d,
        c,
        a,
        ts,
        current,
        AoFrameOracle {
            palette,
            spatial: None,
        },
        previous,
    )
}
struct AoFrameOracle<'a> {
    palette: (u32, [f32; 4], [f32; 4], f32),
    spatial: Option<&'a [[f32; 4]]>,
}
fn check_frame_strength_filtered(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    a: &OwnedResources,
    ts: [Ticket; 11],
    current: usize,
    oracle: AoFrameOracle<'_>,
    previous: Option<&Observed>,
) -> Observed {
    let (variant, color, light, strength) = oracle.palette;
    let depth = read_floats(d, c, texture(a, ts[current]), 1);
    let normal = four(d, c, texture(a, ts[2 + current]));
    let motion = four(d, c, texture(a, ts[6]));
    let fresh = four(d, c, texture(a, ts[7]));
    let metric = four(d, c, texture(a, ts[8]));
    let ao = four(d, c, texture(a, ts[4 + current]));
    let diag = four(d, c, texture(a, ts[9]));
    let composed = four(d, c, texture(a, ts[10]));
    let mut positive = 0;
    let mut admitted = 0;
    let mut rejected_motion = 0;
    let mut rejected_depth = 0;
    for i in 0..PIXELS {
        let x = i % W as usize;
        let y = i / W as usize;
        let sky = y < 3;
        let caster = (12..=17).contains(&x) && (8..=18).contains(&y);
        let changed = variant == 1 && x >= 23;
        let z = if caster { 3.45 } else { 4. } + if changed { 0.5 } else { 0. };
        if sky {
            assert_eq!(depth[i], 1.);
            assert_eq!(normal[i], [0.; 4]);
        } else {
            assert!((z64(depth[i]) - z).abs() < 2e-4, "actual native depth {i}");
            assert_eq!(normal[i], [0., 0., -1., 1.]);
        }
        let motion_valid = !sky && !(variant == 1 && x.is_multiple_of(7));
        assert_eq!(
            motion[i],
            if motion_valid {
                [0., 0., 1., 4.]
            } else {
                [0.; 4]
            }
        );
        let (f, p) = expected(i, &depth, strength);
        close(fresh[i], f, 3e-4);
        close(metric[i], p, 3e-4);
        if f[0] < 0.995 {
            positive += 1;
        }
        let mut expected_resolved = fresh[i].map(f64::from);
        if let Some(old) = previous {
            if !motion_valid {
                assert_eq!(diag[i], [0., -1., -1., 1.]);
                if !sky {
                    rejected_motion += 1;
                }
            } else {
                let prev_valid = old.depth[i] < 1.;
                let depth_match = prev_valid
                    && (z64(old.depth[i]) - z64(depth[i])).abs()
                        <= 0.025f64.max(0.02 * z64(depth[i]));
                let value_match = (f64::from(old.ao[i][0]) - f64::from(fresh[i][0])).abs() <= 0.25;
                if depth_match && value_match && old.ao[i][2] == 1. && fresh[i][2] == 1. {
                    assert_eq!(diag[i], [0.75, x as f32, y as f32, 4.]);
                    admitted += 1;
                    let mut lo = f64::from(fresh[i][0]);
                    let mut hi = lo;
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            let qx = x as i32 + dx;
                            let qy = y as i32 + dy;
                            if qx < 0 || qy < 0 || qx >= W as i32 || qy >= H as i32 {
                                continue;
                            }
                            let j = (qy * W as i32 + qx) as usize;
                            if depth[j] == 1.
                                || fresh[j][2] != 1.
                                || (z64(depth[j]) - z64(depth[i])).abs()
                                    > 0.025f64.max(0.02 * z64(depth[i]))
                            {
                                continue;
                            }
                            lo = lo.min(f64::from(fresh[j][0]));
                            hi = hi.max(f64::from(fresh[j][0]));
                        }
                    }
                    let bounded = f64::from(old.ao[i][0]).clamp(lo, hi);
                    expected_resolved[0] = f64::from(fresh[i][0]) * 0.25 + bounded * 0.75;
                } else {
                    assert_eq!(diag[i], [0., -1., -1., 3.]);
                    if changed {
                        rejected_depth += 1;
                    }
                }
                if changed {
                    assert_eq!(
                        diag[i][3], 3.,
                        "changed actual depth must reject old visibility"
                    );
                }
            }
        } else {
            assert_eq!(diag[i], [0., -1., -1., 0.]);
        }
        close(ao[i], expected_resolved, 3e-5);
        let presented = oracle.spatial.map_or(ao[i][0], |spatial| spatial[i][0]);
        let expected_color = std::array::from_fn(|k| {
            if k == 3 {
                f64::from(color[k])
            } else {
                f64::from(color[k]) - f64::from(light[k]) * (1. - f64::from(presented))
            }
        });
        close(composed[i], expected_color, 3e-5);
        assert_eq!(composed[i][3].to_bits(), color[3].to_bits());
        if sky || presented == 1. {
            assert_eq!(composed[i].map(f32::to_bits), color.map(f32::to_bits));
        }
    }
    assert!(positive > 0, "actual nonneutral AO contact witness");
    if previous.is_some() {
        assert!(admitted > 0, "actual valid native previous history");
        if variant == 1 {
            assert!(
                rejected_motion > 0 && rejected_depth > 0,
                "actual rejection witnesses"
            );
        }
    }
    Observed { depth, ao }
}

#[test]
fn actual_owned_ao_graph_native_geometry_cold_warm_history_and_original_off() {
    gge_shader_pack::verify_fullscreen_slices(META, VS, PS).unwrap();
    let (d, c) = device();
    let base = input(&d, COLOR);
    let ambient = input(&d, LIGHT);
    let host = input(&d, [0.25, 0.5, 0.75, 1.]);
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
            depth, depth, color, color, storage, storage, color, storage, storage, storage,
            storage, depth,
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
    let gather = compute(
        &d,
        GATHER,
        s!("CSAoReconstruct"),
        &["DeviceDepth", "WorldNormal"],
        &["FreshAo", "ViewPosition"],
        Some(48),
    );
    let resolve = compute(
        &d,
        RESOLVE,
        s!("CSAoTemporal"),
        &[
            "FreshAo",
            "CurrentPosition",
            "CurrentNormal",
            "MotionStatus",
            "PreviousAo",
            "PreviousDepth",
            "PreviousNormal",
        ],
        &["ResolvedAo", "Diagnostic"],
        Some(64),
    );
    let compose = compute(
        &d,
        COMPOSE,
        s!("CSAoAmbientComposite"),
        &["OriginalColor", "OwnedAmbient", "ResolvedAo"],
        &["Composite"],
        None,
    );
    let geometry_cb = [Some(constants(&d, &[W, H, 0, 0]))];
    let gather_cb = [Some(constants(&d, &gather_wire()))];
    let resolve_cb = [Some(constants(&d, &resolve_wire(false)))];
    let graphics = |p| GraphicsRecipe {
        plan: p,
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
    let r = |p, pass, shader, constants| ComputeRecipe {
        plan: p,
        pass: PassId(pass),
        shader,
        classes: &[],
        constants,
        samplers: &[],
        threads: [8, 8],
    };
    let recipes = [
        PassRecipe::Fullscreen(graphics(COLD)),
        PassRecipe::AmbientOcclusionGather(r(COLD, 20, &gather, &gather_cb)),
        PassRecipe::AmbientOcclusionResolve(r(COLD, 30, &resolve, &resolve_cb)),
        PassRecipe::AmbientOcclusionComposite(r(COLD, 40, &compose, &[])),
        PassRecipe::Fullscreen(graphics(WARM)),
        PassRecipe::AmbientOcclusionGather(r(WARM, 20, &gather, &gather_cb)),
        PassRecipe::AmbientOcclusionResolve(r(WARM, 31, &resolve, &resolve_cb)),
        PassRecipe::AmbientOcclusionComposite(r(WARM, 40, &compose, &[])),
    ];
    let mut bad = recipes;
    bad[1] = PassRecipe::Compute(r(COLD, 20, &gather, &gather_cb));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) },
        Err(GraphError::InvalidRecipe(COLD, PassId(20)))
    ));
    let mut bad = recipes;
    bad[2] = PassRecipe::AmbientOcclusionResolve(r(COLD, 30, &resolve, &gather_cb));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) },
        Err(GraphError::InvalidRecipe(COLD, PassId(30)))
    ));
    // A pure structurally legal graph has a separate motion producer. The
    // native AO contract must reject the mismatched geometry lineage even
    // though all D32/normal/motion/history shapes are individually correct.
    let mut lineage_recipes = recipes.to_vec();
    lineage_recipes.push(PassRecipe::Fullscreen(GraphicsRecipe {
        pass: PassId(11),
        ..graphics(WARM)
    }));
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                epoch,
                vec![plan(OFF), plan(COLD), plan_variant(WARM, true)],
                &lineage_recipes,
            )
        },
        Err(GraphError::InvalidRecipe(WARM, PassId(31)))
    ));
    // Each variant is individually well formed with both independent native
    // depth/normal pairs and exactly the same history key schema. A cold
    // A-derived AO factor cannot become a warm B-derived factor merely
    // because B was independently committed in the preceding cold frame.
    let second_cb = [Some(constants(&d, &[W, H, 1, 0]))];
    let mut dual = recipes.to_vec();
    for id in [COLD, WARM] {
        dual.push(PassRecipe::Fullscreen(GraphicsRecipe {
            pass: PassId(12),
            pixel_constants: &second_cb,
            ..graphics(id)
        }));
    }
    let split = |id: PlanId| {
        dual.iter()
            .copied()
            .filter(|r| match r {
                PassRecipe::Fullscreen(r) => r.plan == id,
                PassRecipe::AmbientOcclusionGather(r)
                | PassRecipe::AmbientOcclusionResolve(r)
                | PassRecipe::AmbientOcclusionComposite(r) => r.plan == id,
                _ => false,
            })
            .collect::<Vec<_>>()
    };
    for id in [COLD, WARM] {
        assert!(
            unsafe {
                GraphExecutor::attach_mixed(
                    &c,
                    epoch,
                    vec![plan_variant_with_geometry(id, false, true, id == WARM)],
                    &split(id),
                )
            }
            .is_ok(),
            "each native variant independently legal"
        );
    }
    let dual_plans = |switch| {
        vec![
            plan_variant_with_geometry(OFF, false, true, false),
            plan_variant_with_geometry(COLD, false, true, false),
            plan_variant_with_geometry(WARM, false, true, switch),
        ]
    };
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, dual_plans(true), &dual) },
        Err(GraphError::InvalidRecipe(WARM, PassId(31)))
    ));
    assert!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, dual_plans(false), &dual) }.is_ok(),
        "same factor and same stable geometry across variants remains legal"
    );
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &recipes) }.unwrap();
    // Real unrelated host reads occupy all seven slots. Cold must clear the
    // exact inactive optional tail inside the guarded dispatch and restore it.
    unsafe {
        c.CSSetShader(&compose, None);
        c.PSSetShader(&geo, None);
        let old: [Option<ID3D11ShaderResourceView>; 7] =
            std::array::from_fn(|_| Some(host.srv.clone()));
        c.CSSetShaderResources(0, Some(&old));
    }
    let before = state(&c);
    let pristine = four(&d, &c, &base.texture);
    let ambient_pristine = four(&d, &c, &ambient.texture);
    let host_pristine = four(&d, &c, &host.texture);
    let mut previous = None;
    for (submission, which, current, variant) in [(1, COLD, 0, 0), (2, WARM, 1, 0), (3, WARM, 0, 1)]
    {
        update(&c, geometry_cb[0].as_ref().unwrap(), &[W, H, variant, 0]);
        update(
            &c,
            resolve_cb[0].as_ref().unwrap(),
            &resolve_wire(which == WARM),
        );
        if submission == 2 {
            // Right shape and current arena generation, wrong actual prior depth
            // (third distinct native D32 resource, not an alias); it must not consume f2.
            let mut bad = bindings(graph.plan(WARM).unwrap(), epoch, 2, &base, &ambient, ts, 1);
            bad.iter_mut()
                .find(|r| r.id == ResourceId(10))
                .unwrap()
                .source = Source::Arena {
                ticket: arena.ticket(set, 11).unwrap(),
            };
            let old = four(&d, &c, texture(&arena, ts[10]));
            assert!(matches!(
                unsafe { graph.execute_frame(WARM, epoch, 2, Some(&arena), &bad) },
                Err(GraphError::Logical(ExecutionError::HistoryMismatch(
                    HistoryKey(1)
                )))
            ));
            assert_eq!(four(&d, &c, texture(&arena, ts[10])), old);
            assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (3, 1));
            assert_eq!(state(&c), before);
        }
        let native = bindings(
            graph.plan(which).unwrap(),
            epoch,
            submission,
            &base,
            &ambient,
            ts,
            current,
        );
        let receipt =
            unsafe { graph.execute_frame(which, epoch, submission, Some(&arena), &native) }
                .unwrap();
        assert_eq!(receipt.logical().submission(), submission);
        assert!(!receipt.logical().bypass());
        assert_eq!(receipt.exports().len(), 1);
        assert_eq!(
            id(receipt.exports().next().unwrap().texture()),
            id(texture(&arena, ts[10]))
        );
        assert_eq!(state(&c), before);
        let observed = check_frame(&d, &c, &arena, ts, current, variant, previous.as_ref());
        if submission == 2 {
            let old = previous.as_ref().unwrap();
            assert_eq!(observed.depth, old.depth);
            assert_eq!(observed.ao, old.ao);
        }
        assert_eq!(four(&d, &c, &base.texture), pristine);
        assert_eq!(four(&d, &c, &ambient.texture), ambient_pristine);
        assert_eq!(four(&d, &c, &host.texture), host_pristine);
        previous = Some(observed);
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (9, 3));
    let old_out = four(&d, &c, texture(&arena, ts[10]));
    let old_ao = four(&d, &c, texture(&arena, ts[4]));
    let native = bindings(graph.plan(OFF).unwrap(), epoch, 4, &base, &ambient, ts, 1);
    let receipt = unsafe { graph.execute_frame(OFF, epoch, 4, None, &native) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(receipt.exports().len(), 1);
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (9, 3));
    assert_eq!(four(&d, &c, &base.texture), pristine);
    assert_eq!(four(&d, &c, texture(&arena, ts[10])), old_out);
    assert_eq!(four(&d, &c, texture(&arena, ts[4])), old_ao);
    assert_eq!(state(&c), before);
    let native = bindings(graph.plan(WARM).unwrap(), epoch, 5, &base, &ambient, ts, 1);
    assert!(matches!(
        unsafe { graph.execute_frame(WARM, epoch, 5, Some(&arena), &native) },
        Err(GraphError::Logical(ExecutionError::HistoryUnavailable(_)))
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (9, 3));
    drop(graph);
    spatial::run(&d, &c, &base, &ambient, &recipes);
}
