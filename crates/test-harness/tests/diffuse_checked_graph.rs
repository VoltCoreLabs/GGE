#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual owned WARP G03/G04 checked graph: D32/normal/motion/albedo MRT,
//! honest direct-only/known sky inputs, independent diffuse lanes and paired history.
//! No game, physical GPU timings, released shader compiler or owner ACK claim.
#[path = "diffuse_checked_graph/intent.rs"]
mod intent;
#[path = "native_profile_support/consumer.rs"]
mod joint_consumer;
#[path = "owned_intent_support/mod.rs"]
mod owned_intent_support;
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{graph_executor::*, resources::*};
use gge_profiler::frame_query::{Aggregate, FrameStatus, PassTiming, Reject, d3d11::Admission};
use std::num::NonZeroU64;
use std::{
    io::Write,
    time::{Duration, Instant},
};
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
#[path = "diffuse_checked_graph/post_chain.rs"]
mod post_chain;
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
const ALBEDO: Shape = Shape {
    domain: Domain::DiffuseAlbedo,
    ..HDR
};
const DIRECT: Shape = Shape {
    domain: Domain::DirectDiffuseRadiance,
    ..HDR
};
const APERTURE: Shape = Shape {
    domain: Domain::VisibleSkyRadiance,
    ..HDR
};
const BOUNCE: Shape = Shape {
    domain: Domain::DiffuseBounceSignal,
    ..HDR
};
const SKY: Shape = Shape {
    domain: Domain::DiffuseSkySignal,
    ..HDR
};
const SPATIAL_BOUNCE: Shape = Shape {
    domain: Domain::DiffuseSpatialBounce,
    ..HDR
};
const SPATIAL_SKY: Shape = Shape {
    domain: Domain::DiffuseSpatialSky,
    ..HDR
};
const SPATIAL_DIAG: Shape = Shape {
    domain: Domain::DiffuseSpatialDiagnostic,
    ..HDR
};
const SPATIAL: &str = include_str!("../../../shaders/gi/diffuse_spatial_cs.hlsl");
const GATHER_DIAG: Shape = Shape {
    domain: Domain::DiffuseGatherDiagnostic,
    ..HDR
};
const TEMP_DIAG: Shape = Shape {
    domain: Domain::DiffuseTemporalDiagnostic,
    ..HDR
};
const META: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const PS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/copy_ps.dxbc");
const COMMON: &str = include_str!("../../../shaders/gi/diffuse_common.hlsli");
const GATHER: &str = include_str!("../../../shaders/gi/diffuse_gather_cs.hlsl");
const RESOLVE: &str = include_str!("../../../shaders/gi/diffuse_temporal_cs.hlsl");
const COMPOSE: &str = include_str!("../../../shaders/gi/diffuse_composite_cs.hlsl");
const GEOMETRY: &str = include_str!("diffuse_checked_graph/geometry.hlsl");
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
const DECL: [Resource; 19] = [
    resource(0, HDR, Storage::Input { backing: 100 }),
    resource(1, DIRECT, Storage::Input { backing: 101 }),
    resource(2, APERTURE, Storage::Input { backing: 102 }),
    resource(3, DEPTH, Storage::NextHistory),
    resource(4, NORMAL, Storage::NextHistory),
    resource(5, MOTION, Storage::Retained),
    resource(6, ALBEDO, Storage::NextHistory),
    resource(7, BOUNCE, Storage::Retained),
    resource(8, SKY, Storage::Retained),
    resource(9, GATHER_DIAG, Storage::Retained),
    resource(10, BOUNCE, Storage::NextHistory),
    resource(11, SKY, Storage::NextHistory),
    resource(12, TEMP_DIAG, Storage::Retained),
    resource(13, HDR, Storage::Retained),
    resource(14, BOUNCE, Storage::PreviousHistory { backing: 103 }),
    resource(15, SKY, Storage::PreviousHistory { backing: 104 }),
    resource(16, DEPTH, Storage::PreviousHistory { backing: 105 }),
    resource(17, NORMAL, Storage::PreviousHistory { backing: 106 }),
    resource(18, ALBEDO, Storage::PreviousHistory { backing: 107 }),
];
const HISTORY: [HistoryLink; 5] = [
    HistoryLink {
        key: HistoryKey(1),
        previous: ResourceId(14),
        next: ResourceId(10),
    },
    HistoryLink {
        key: HistoryKey(2),
        previous: ResourceId(15),
        next: ResourceId(11),
    },
    HistoryLink {
        key: HistoryKey(3),
        previous: ResourceId(16),
        next: ResourceId(3),
    },
    HistoryLink {
        key: HistoryKey(4),
        previous: ResourceId(17),
        next: ResourceId(4),
    },
    HistoryLink {
        key: HistoryKey(5),
        previous: ResourceId(18),
        next: ResourceId(6),
    },
];
fn plan(which: PlanId, alternate_sky: bool) -> CheckedExecutionPlan {
    plan_for(which, alternate_sky, false)
}
fn plan_for(which: PlanId, alternate_sky: bool, spatial: bool) -> CheckedExecutionPlan {
    assert!(!(alternate_sky && spatial));
    let v = |n| Variant::new(n).unwrap();
    let active = Variants::only(v(1)).union(Variants::only(v(2)));
    let mut decl = DECL.to_vec();
    let mut history = HISTORY.to_vec();
    if alternate_sky {
        decl.extend([
            resource(19, SKY, Storage::NextHistory),
            resource(20, SKY, Storage::PreviousHistory { backing: 108 }),
            resource(21, BOUNCE, Storage::NextHistory),
            resource(22, BOUNCE, Storage::PreviousHistory { backing: 109 }),
            resource(23, TEMP_DIAG, Storage::Retained),
        ]);
        history.extend([
            HistoryLink {
                key: HistoryKey(6),
                previous: ResourceId(20),
                next: ResourceId(19),
            },
            HistoryLink {
                key: HistoryKey(7),
                previous: ResourceId(22),
                next: ResourceId(21),
            },
        ]);
    }
    if spatial {
        decl.extend([
            resource(24, SPATIAL_BOUNCE, Storage::Retained),
            resource(25, SPATIAL_SKY, Storage::Retained),
            resource(26, SPATIAL_DIAG, Storage::Retained),
        ]);
    }
    let spatial_read = [
        port(10, BOUNCE),
        port(11, SKY),
        port(3, DEPTH),
        port(4, NORMAL),
        port(6, ALBEDO),
    ];
    let spatial_write = [
        port(24, SPATIAL_BOUNCE),
        port(25, SPATIAL_SKY),
        port(26, SPATIAL_DIAG),
    ];
    let geometry = [
        port(4, NORMAL),
        port(5, MOTION),
        port(6, ALBEDO),
        port(3, DEPTH),
    ];
    let gather_read = [
        port(3, DEPTH),
        port(4, NORMAL),
        port(1, DIRECT),
        port(6, ALBEDO),
        port(2, APERTURE),
    ];
    let gather_write = [port(7, BOUNCE), port(8, SKY), port(9, GATHER_DIAG)];
    let cold = [
        port(7, BOUNCE),
        port(8, SKY),
        port(3, DEPTH),
        port(4, NORMAL),
        port(6, ALBEDO),
    ];
    let warm = [
        cold[0],
        cold[1],
        cold[2],
        cold[3],
        cold[4],
        port(5, MOTION),
        port(14, BOUNCE),
        port(15, SKY),
        port(16, DEPTH),
        port(17, NORMAL),
        port(18, ALBEDO),
    ];
    let resolve_write = [port(10, BOUNCE), port(11, SKY), port(12, TEMP_DIAG)];
    let other_write = [port(21, BOUNCE), port(19, SKY), port(23, TEMP_DIAG)];
    let compose_read = if spatial {
        [
            port(0, HDR),
            port(24, SPATIAL_BOUNCE),
            port(25, SPATIAL_SKY),
        ]
    } else {
        [
            port(0, HDR),
            port(10, BOUNCE),
            port(if alternate_sky { 19 } else { 11 }, SKY),
        ]
    };
    let compose_write = [port(13, HDR)];
    let mut passes = vec![
        Pass {
            id: PassId(10),
            name: "actual owned D32/MRT albedo geometry",
            reads: &[],
            writes: &geometry,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(20),
            name: "independent owned diffuse gather",
            reads: &gather_read,
            writes: &gather_write,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(30),
            name: "diffuse cold explicit null tail",
            reads: &cold,
            writes: &resolve_write,
            after: &[],
            variants: Variants::only(v(1)),
        },
        Pass {
            id: PassId(31),
            name: "diffuse warm paired both lanes",
            reads: &warm,
            writes: &resolve_write,
            after: &[],
            variants: Variants::only(v(2)),
        },
        Pass {
            id: PassId(40),
            name: "explicit owned original plus both diffuse lanes",
            reads: &compose_read,
            writes: &compose_write,
            after: &[],
            variants: active,
        },
    ];
    if spatial {
        passes.push(Pass {
            id: PassId(35),
            name: "actual current joint diffuse spatial reconstruction",
            reads: &spatial_read,
            writes: &spatial_write,
            after: &[],
            variants: active,
        });
    }
    if alternate_sky {
        passes.push(Pass {
            id: PassId(32),
            name: "second genuine legal cold resolve for crossed-lane negative",
            reads: &cold,
            writes: &other_write,
            after: &[],
            variants: Variants::only(v(1)),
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
        (Mode::Execute, &[ResourceId(13)])
    };
    let compiled = compile(&decl, &passes, export, v(which.0)).unwrap();
    if which != OFF && spatial {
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
                PassId(35),
                PassId(40)
            ]
        );
    } else if which != OFF && !alternate_sky {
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
            history: &history,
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
        panic!("actual strict diffuse shader compile {e:?} {detail:?}");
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
    compute_with_common(
        device,
        source,
        ("#include \"diffuse_common.hlsli\"", COMMON),
        entry,
        reads,
        writes,
        cb_size,
    )
}
fn compute_with_common(
    device: &ID3D11Device,
    source: &str,
    common: (&str, &str),
    entry: PCSTR,
    reads: &[&str],
    writes: &[&str],
    cb_size: Option<u32>,
) -> ID3D11ComputeShader {
    // Deterministic expansion of the one exact reviewed common file. No other
    // includes, externally fetched code, or runtime compiler in library path.
    let (inc, common) = common;
    assert_eq!(source.matches(inc).count(), 1);
    let expanded = source.replacen(inc, common, 1);
    assert!(!expanded.contains("#include"));
    let bytes = compile_native(&expanded, entry, s!("cs_5_0"));
    let (r, desc) = reflection(&bytes);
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
            _ => panic!("unqualified actual diffuse resource"),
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
            .CreateComputeShader(&bytes, None::<&ID3D11ClassLinkage>, Some(&mut cs))
            .unwrap();
    }
    cs.unwrap()
}
fn geo_shader(device: &ID3D11Device) -> ID3D11PixelShader {
    geo_shader_with(device, GEOMETRY, 3)
}
fn geo_shader_with(device: &ID3D11Device, source: &str, targets: u32) -> ID3D11PixelShader {
    let bytes = compile_native(source, s!("PSOwnedGeometry"), s!("ps_5_0"));
    geo_shader_bytes_with(device, &bytes, targets, false)
}
fn geo_shader_bytes_with(
    device: &ID3D11Device,
    bytes: &[u8],
    targets: u32,
    shared: bool,
) -> ID3D11PixelShader {
    let (r, desc) = reflection(bytes);
    assert_eq!(
        (
            desc.Version,
            desc.BoundResources,
            desc.ConstantBuffers,
            desc.OutputParameters
        ),
        (0x50, 1, 1, targets + 1)
    );
    if shared {
        assert_eq!((targets, desc.InputParameters), (4, 1));
        let mut input = D3D11_SIGNATURE_PARAMETER_DESC::default();
        unsafe { r.GetInputParameterDesc(0, &mut input).unwrap() };
        assert_eq!(
            (
                input.SystemValueType,
                input.SemanticIndex,
                input.ComponentType
            ),
            (D3D_NAME_POSITION, 0, D3D_REGISTER_COMPONENT_FLOAT32)
        );
        assert_eq!(input.Mask & 3, 3);

        let mut bind = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe { r.GetResourceBindingDesc(0, &mut bind).unwrap() };
        assert_eq!(
            (bind.Type, bind.BindPoint, bind.BindCount),
            (D3D_SIT_CBUFFER, 0, 1)
        );
        assert_eq!(unsafe { bind.Name.to_string().unwrap() }, "OwnedGeometry");
        let cb = unsafe { r.GetConstantBufferByIndex(0) }.unwrap();
        let mut bd = D3D11_SHADER_BUFFER_DESC::default();
        unsafe { cb.GetDesc(&mut bd).unwrap() };
        assert_eq!((bd.Type, bd.Size, bd.Variables), (D3D_CT_CBUFFER, 16, 1));
        assert_eq!(unsafe { bd.Name.to_string().unwrap() }, "OwnedGeometry");
        let var = unsafe { cb.GetVariableByIndex(0) }.unwrap();
        let mut vd = D3D11_SHADER_VARIABLE_DESC::default();
        unsafe { var.GetDesc(&mut vd).unwrap() };
        assert_eq!((vd.StartOffset, vd.Size), (0, 16));
        assert_eq!(unsafe { vd.Name.to_string().unwrap() }, "ExtentVariant");
        let ty = unsafe { var.GetType() }.unwrap();
        let mut td = D3D11_SHADER_TYPE_DESC::default();
        unsafe { ty.GetDesc(&mut td).unwrap() };
        assert_eq!(
            (
                td.Class,
                td.Type,
                td.Rows,
                td.Columns,
                td.Elements,
                td.Members
            ),
            (D3D_SVC_VECTOR, D3D_SVT_UINT, 1, 4, 0, 0)
        );
    }
    let mut mask = 0;
    let mut depth = false;
    for i in 0..desc.OutputParameters {
        let mut o = D3D11_SIGNATURE_PARAMETER_DESC::default();
        unsafe {
            r.GetOutputParameterDesc(i, &mut o).unwrap();
        }
        if shared {
            assert_eq!(o.ComponentType, D3D_REGISTER_COMPONENT_FLOAT32);
        }
        match o.SystemValueType {
            D3D_NAME_TARGET => {
                assert!(o.SemanticIndex < targets && o.Mask == 15);
                if shared {
                    assert_eq!(o.Register, o.SemanticIndex);
                    assert_eq!(mask & (1 << o.SemanticIndex), 0);
                }
                mask |= 1 << o.SemanticIndex;
            }
            D3D_NAME_DEPTH => {
                assert!(!depth && o.Mask == 1);
                if shared {
                    assert_eq!(o.SemanticIndex, 0);
                }
                depth = true;
            }
            _ => panic!("unexpected geometry output"),
        }
    }
    assert_eq!((mask, depth), ((1 << targets) - 1, true));
    let mut ps = None;
    unsafe {
        device
            .CreatePixelShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut ps))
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
const RADIUS: f32 = 3.75;
const THICK: f32 = 0.16;
fn gather_wire(mask: u32) -> [u32; 12] {
    [
        NEAR.to_bits(),
        FAR.to_bits(),
        TAN[0].to_bits(),
        TAN[1].to_bits(),
        RADIUS.to_bits(),
        THICK.to_bits(),
        f32::from((mask & 1) as u8).to_bits(),
        f32::from((mask >> 1) as u8).to_bits(),
        W,
        H,
        8,
        2,
    ]
}
fn resolve_wire(history: bool, mask: u32) -> [u32; 16] {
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
        mask,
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
    inputs: [&'a Input; 3],
    ts: [Ticket; 16],
    current: usize,
) -> Vec<NativeBinding<'a>> {
    bindings_with_extra(plan, epoch, submission, inputs, ts, current, &[])
}
fn bindings_with_extra<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    inputs: [&'a Input; 3],
    ts: [Ticket; 16],
    current: usize,
    extra: &[(ResourceId, Ticket)],
) -> Vec<NativeBinding<'a>> {
    let previous = 1 - current;
    plan.resources()
        .iter()
        .map(|p| {
            let (declared_backing, source) = match p.resource.id.0 {
                x @ 0..=2 => (
                    Some(100 + u64::from(x)),
                    Source::Input {
                        texture: &inputs[x as usize].texture,
                        srv: &inputs[x as usize].srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                ),
                3 => (
                    None,
                    Source::Arena {
                        ticket: ts[current],
                    },
                ),
                4 => (
                    None,
                    Source::Arena {
                        ticket: ts[2 + current],
                    },
                ),
                5 => (None, Source::Arena { ticket: ts[10] }),
                6 => (
                    None,
                    Source::Arena {
                        ticket: ts[4 + current],
                    },
                ),
                7 => (None, Source::Arena { ticket: ts[11] }),
                8 => (None, Source::Arena { ticket: ts[12] }),
                9 => (None, Source::Arena { ticket: ts[13] }),
                10 => (
                    None,
                    Source::Arena {
                        ticket: ts[6 + current],
                    },
                ),
                11 => (
                    None,
                    Source::Arena {
                        ticket: ts[8 + current],
                    },
                ),
                12 => (None, Source::Arena { ticket: ts[14] }),
                13 => (None, Source::Arena { ticket: ts[15] }),
                14 => (
                    Some(103),
                    Source::Arena {
                        ticket: ts[6 + previous],
                    },
                ),
                15 => (
                    Some(104),
                    Source::Arena {
                        ticket: ts[8 + previous],
                    },
                ),
                16 => (
                    Some(105),
                    Source::Arena {
                        ticket: ts[previous],
                    },
                ),
                17 => (
                    Some(106),
                    Source::Arena {
                        ticket: ts[2 + previous],
                    },
                ),
                18 => (
                    Some(107),
                    Source::Arena {
                        ticket: ts[4 + previous],
                    },
                ),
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
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Floor,
    Wall,
    Aperture,
}
fn geometry(i: usize) -> (Kind, f64) {
    let x = i % W as usize;
    let y = i / W as usize;
    let ray_y = (1. - 2. * (y as f64 + 0.5) / f64::from(H)) * f64::from(TAN[1]);
    let floor = ray_y < 0. && -1.2 / ray_y < 6.;
    if floor {
        (Kind::Floor, -1.2 / ray_y)
    } else if y < 8 || (10..=22).contains(&x) && y < 14 {
        (Kind::Aperture, f64::from(FAR))
    } else {
        (Kind::Wall, 6.)
    }
}
type Image = Vec<[f32; 4]>;
struct Chart {
    base: Image,
    direct: Image,
    aperture: Image,
}
fn chart(raised: bool) -> Chart {
    let (mut base, mut direct, mut aperture) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..PIXELS {
        let x = (i % W as usize) as f32;
        let y = (i / W as usize) as f32;
        let alpha = 0.25 + (i % 11) as f32 * 0.05;
        let bump = if raised { 0.005 } else { 0. };
        let (kind, _) = geometry(i);
        if kind == Kind::Aperture {
            let sky = [0.35 + 0.01 * x + bump, 0.5 + 0.01 * y, 0.9, 1.];
            aperture.push(sky);
            direct.push([0.; 4]);
            base.push([sky[0], sky[1], sky[2], alpha]);
        } else {
            let light = if kind == Kind::Floor {
                [0.35 + 0.01 * x + bump, 0.65 + 0.005 * y, 0.45, 1.]
            } else {
                [0.75 + 0.012 * x + bump, 0.4 + 0.015 * y, 0.35, 1.]
            };
            direct.push(light);
            aperture.push([0.; 4]);
            base.push([light[0] + 0.125, light[1] + 0.125, light[2] + 0.125, alpha]);
        }
    }
    Chart {
        base,
        direct,
        aperture,
    }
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
fn norm(n: [f32; 4]) -> [f64; 3] {
    [f64::from(n[0]), f64::from(n[1]), f64::from(n[2])]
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
    albedo: &'a [[f32; 4]],
    chart: &'a Chart,
}
fn visible(a: [f64; 3], b: [f64; 3], s: &Surface<'_>) -> bool {
    for k in 1..=3 {
        let p: [f64; 3] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * f64::from(k) * 0.25);
        if p[2] < f64::from(NEAR) || p[2] >= f64::from(FAR) {
            return false;
        }
        let u = 0.5 + 0.5 * p[0] / (p[2] * f64::from(TAN[0]));
        let v = 0.5 - 0.5 * p[1] / (p[2] * f64::from(TAN[1]));
        if !(0. ..1.).contains(&u) || !(0. ..1.).contains(&v) {
            return false;
        }
        let j =
            (v * f64::from(H)).floor() as usize * W as usize + (u * f64::from(W)).floor() as usize;
        if s.depth[j] == 1. && s.chart.aperture[j][3] == 1. {
            continue;
        }
        if s.depth[j] >= 1. || p[2] > z64(s.depth[j]) + f64::from(THICK) {
            return false;
        }
    }
    true
}
// Independent metric/radiometric f64 quadrature on the known actual native
// floor/wall/aperture; all discrete support and blocked counts checked too.
fn gather_oracle(
    i: usize,
    s: &Surface<'_>,
    mask: u32,
    kernel: [u32; 2],
) -> ([[f64; 4]; 2], [f64; 4]) {
    let mut out = [[0.; 4]; 2];
    let mut blocked = 0u32;
    if s.depth[i] == 1. {
        return (out, [0.; 4]);
    }
    let center = point(i, z64(s.depth[i]));
    let n = norm(s.normal[i]);
    assert!(dot(n, center) < -0.001);
    let origin = std::array::from_fn(|k| center[k] + 0.06 * n[k]);
    let radius = f64::from(RADIUS);
    let footprint = [
        radius * f64::from(W) / (2. * f64::from(TAN[0]) * center[2]),
        radius * f64::from(H) / (2. * f64::from(TAN[1]) * center[2]),
    ];
    let h = f64::from(0.707_106_77f32);
    let x = i % W as usize;
    let y = i / W as usize;
    for dir in [
        [1., 0.],
        [0., 1.],
        [-1., 0.],
        [0., -1.],
        [h, h],
        [-h, h],
        [-h, -h],
        [h, -h],
    ]
    .into_iter()
    .take(kernel[0] as usize)
    {
        for ring in 1..=kernel[1] {
            let dx = (footprint[0] * dir[0] * f64::from(ring) / f64::from(kernel[1] + 1))
                .round_ties_even() as i32;
            let dy = (footprint[1] * dir[1] * f64::from(ring) / f64::from(kernel[1] + 1))
                .round_ties_even() as i32;
            let (qx, qy) = (x as i32 + dx, y as i32 + dy);
            if dx == 0 && dy == 0 || qx < 0 || qy < 0 || qx >= W as i32 || qy >= H as i32 {
                continue;
            }
            let j = (qy * W as i32 + qx) as usize;
            let sky = s.depth[j] == 1.;
            let lane = usize::from(sky);
            if mask & (1 << lane) == 0 {
                continue;
            }
            let source = if sky {
                s.chart.aperture[j]
            } else {
                s.chart.direct[j]
            };
            assert_eq!(source[3], 1.);
            let target = point(
                j,
                if sky {
                    center[2] + radius * 0.6
                } else {
                    z64(s.depth[j])
                },
            );
            let delta = std::array::from_fn(|k| target[k] - center[k]);
            let dist = dot(delta, delta).sqrt();
            if dist <= 0.08 || dist >= radius {
                continue;
            }
            let direction = delta.map(|v| v / dist);
            let receiver = dot(n, direction);
            let emitter = if sky {
                direction[1]
            } else {
                -dot(norm(s.normal[j]), direction)
            };
            if receiver <= 0. || emitter <= 0. {
                continue;
            }
            if !visible(origin, target, s) {
                blocked += 1;
                continue;
            }
            let weight = receiver * emitter * (1. - dist / radius).powi(2)
                / f64::from(kernel[0] * kernel[1]);
            for (k, value) in source[..3].iter().enumerate() {
                out[lane][k] += f64::from(*value) * f64::from(s.albedo[i][k]) * weight;
            }
            out[lane][3] += 1.;
        }
    }
    (out, [out[0][3], out[1][3], f64::from(blocked), 0.])
}
fn same_depth(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.04f64.max(a.abs() * 0.02)
}
fn lit(v: [f32; 4]) -> bool {
    v[3] > 0. && v[..3].iter().any(|&v| v >= f32::MIN_POSITIVE)
}
struct Observed {
    depth: Vec<f32>,
    normal: Image,
    albedo: Image,
    resolved: [Image; 2],
}
#[allow(
    clippy::too_many_arguments,
    reason = "explicit independent native test fixture views and prior"
)]
fn check_frame(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    a: &OwnedResources,
    ts: [Ticket; 16],
    cur: usize,
    variant: u32,
    mask: u32,
    chart: &Chart,
    prior: Option<&Observed>,
) -> Observed {
    check_frame_kernel(d, c, a, ts, cur, variant, mask, chart, prior, [8, 2])
}
#[allow(
    clippy::too_many_arguments,
    reason = "same independent fixture oracle with explicit shared kernel"
)]
fn check_frame_kernel(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    a: &OwnedResources,
    ts: [Ticket; 16],
    cur: usize,
    variant: u32,
    mask: u32,
    chart: &Chart,
    prior: Option<&Observed>,
    kernel: [u32; 2],
) -> Observed {
    let depth = read_floats(d, c, texture(a, ts[cur]), 1);
    let normal = four(d, c, texture(a, ts[2 + cur]));
    let albedo = four(d, c, texture(a, ts[4 + cur]));
    let motion = four(d, c, texture(a, ts[10]));
    let fresh = [
        four(d, c, texture(a, ts[11])),
        four(d, c, texture(a, ts[12])),
    ];
    let gather_diag = four(d, c, texture(a, ts[13]));
    let resolved = [
        four(d, c, texture(a, ts[6 + cur])),
        four(d, c, texture(a, ts[8 + cur])),
    ];
    let diag = four(d, c, texture(a, ts[14]));
    let output = four(d, c, texture(a, ts[15]));
    let surface = Surface {
        depth: &depth,
        normal: &normal,
        albedo: &albedo,
        chart,
    };
    let (mut positive, mut admitted, mut rejected, mut unsupported_prior, mut blends) =
        ([0; 2], [0; 2], [0; 2], [0; 2], [0; 2]);
    let mut blocked = 0u32;
    if let Some(old) = prior {
        assert_eq!(old.depth, depth);
        assert_eq!(old.normal, normal);
        assert_eq!(old.albedo, albedo);
    }
    for i in 0..PIXELS {
        let (x, y) = (i % W as usize, i / W as usize);
        let (kind, z) = geometry(i);
        match kind {
            Kind::Floor => {
                assert_eq!(normal[i], [0., 1., 0., 1.]);
                assert_eq!(albedo[i], [0.5, 0.625, 0.75, 1.]);
            }
            Kind::Wall => {
                assert_eq!(normal[i], [0., 0., -1., 1.]);
                assert_eq!(albedo[i], [0.625, 0.5, 0.375, 1.]);
            }
            Kind::Aperture => {
                assert_eq!(depth[i], 1.);
                assert_eq!(normal[i], [0.; 4]);
                assert_eq!(albedo[i], [0.; 4]);
            }
        }
        if kind != Kind::Aperture {
            assert!((z64(depth[i]) - z).abs() < 3e-4);
        }
        let valid = kind != Kind::Aperture && (variant == 0 || x < 16);
        assert_eq!(motion[i], if valid { [0., 0., 1., 4.] } else { [0.; 4] });
        let (expected, gd) = gather_oracle(i, &surface, mask, kernel);
        assert_eq!(gather_diag[i], gd.map(|v| v as f32));
        blocked += gather_diag[i][2] as u32;
        let mut want = [fresh[0][i].map(f64::from), fresh[1][i].map(f64::from)];
        let active = [lit(fresh[0][i]), lit(fresh[1][i])];
        let mut reasons = [0.; 2];
        let mut xy = [-1., -1.];
        for lane in 0..2 {
            close(fresh[lane][i], expected[lane], 2e-4);
            assert_eq!(fresh[lane][i][3], expected[lane][3] as f32);
            if active[lane] {
                positive[lane] += 1;
            }
            if mask & (1 << lane) == 0 {
                assert_eq!(fresh[lane][i], [0.; 4]);
                assert_eq!(resolved[lane][i], [0.; 4]);
            }
        }
        if let Some(old) = prior
            && active.into_iter().any(|v| v)
        {
            if !valid {
                for lane in 0..2 {
                    if active[lane] {
                        reasons[lane] = 1.;
                        rejected[lane] += 1;
                    }
                }
            } else {
                xy = [x as f32, y as f32];
                for lane in 0..2 {
                    if !active[lane] {
                        continue;
                    }
                    let previous = old.resolved[lane][i];
                    if !lit(previous)
                        || (previous[3] - fresh[lane][i][3]).abs() > 8.
                        || (0..3).any(|k| {
                            (previous[k] - fresh[lane][i][k]).abs()
                                > 0.025f32.max(0.35 * fresh[lane][i][k])
                        })
                    {
                        reasons[lane] = 3.;
                        unsupported_prior[lane] += 1;
                        continue;
                    }
                    reasons[lane] = 4.;
                    admitted[lane] += 1;
                    let mut lo = [want[lane][0], want[lane][1], want[lane][2]];
                    let mut hi = lo;
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            let qx = x as i32 + dx;
                            let qy = y as i32 + dy;
                            if qx < 0 || qy < 0 || qx >= W as i32 || qy >= H as i32 {
                                continue;
                            }
                            let j = (qy * W as i32 + qx) as usize;
                            if !lit(fresh[lane][j])
                                || depth[j] == 1.
                                || !same_depth(z64(depth[i]), z64(depth[j]))
                                || normal[i] != normal[j]
                                || albedo[i] != albedo[j]
                            {
                                continue;
                            }
                            for k in 0..3 {
                                lo[k] = lo[k].min(f64::from(fresh[lane][j][k]));
                                hi[k] = hi[k].max(f64::from(fresh[lane][j][k]));
                            }
                        }
                    }
                    for k in 0..3 {
                        want[lane][k] = 0.375 * want[lane][k]
                            + 0.625 * f64::from(previous[k]).clamp(lo[k], hi[k]);
                    }
                    if (0..3)
                        .any(|k| (want[lane][k] - f64::from(fresh[lane][i][k])).abs() > 0.00001)
                    {
                        blends[lane] += 1;
                    }
                }
            }
        }
        assert_eq!(diag[i], [xy[0], xy[1], reasons[0], reasons[1]]);
        for lane in 0..2 {
            close(resolved[lane][i], want[lane], 3e-5);
            assert_eq!(resolved[lane][i][3].to_bits(), fresh[lane][i][3].to_bits());
        }
        let want_color = std::array::from_fn(|k| {
            if k == 3 {
                f64::from(chart.base[i][k])
            } else {
                (f64::from(chart.base[i][k]) + want[0][k] + want[1][k]).min(64.)
            }
        });
        close(output[i], want_color, 4e-5);
        assert_eq!(output[i][3].to_bits(), chart.base[i][3].to_bits());
        if !active[0] && !active[1] {
            assert_eq!(output[i].map(f32::to_bits), chart.base[i].map(f32::to_bits));
        }
    }
    match (mask, prior.is_some(), variant) {
        (3, false, _) => {
            assert!(
                positive[0] > 0 && positive[1] > 0 && blocked > 0,
                "actual independent lit and blocked support"
            )
        }
        (1, false, _) => assert!(
            positive[0] > 0 && positive[1] == 0,
            "actual cold bounce-only"
        ),
        (2, false, _) => assert!(positive[0] == 0 && positive[1] > 0, "actual cold sky-only"),
        (3, true, 0) => {
            assert!(
                admitted[0] > 0 && admitted[1] > 0 && blends[0] + blends[1] > 0,
                "actual warm native blend"
            )
        }
        (1, true, 1) => {
            assert!(
                positive[0] > 0 && positive[1] == 0 && rejected[0] > 0,
                "actual bounce-only and motion rejection"
            )
        }
        (2, true, 0) => {
            assert!(
                positive[0] == 0 && positive[1] > 0 && unsupported_prior[1] > 0,
                "actual sky-only fresh support not resurrecting old disabled history"
            )
        }
        _ => panic!(),
    }
    Observed {
        depth,
        normal,
        albedo,
        resolved,
    }
}
fn collect_joint(
    p: &mut JointDiffuseProfiler<'_>,
    timing: ProfileSubmission,
    failed: bool,
) -> bool {
    assert_eq!(timing.owner(), p.owner());
    assert_eq!(timing.admission(), Admission::Recorded);
    assert_eq!(
        timing.status(),
        if failed {
            FrameStatus::PassFailed
        } else {
            FrameStatus::Complete
        }
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let receipt = loop {
        match p.poll_oldest() {
            JointDiffusePoll::Completed(r) => break r,
            JointDiffusePoll::Pending { frame } => {
                assert_eq!(frame, timing.frame());
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
            other => panic!("unexpected joint raw native receipt {other:?}"),
        }
    };
    assert_eq!(
        (receipt.owner(), receipt.frame()),
        (timing.owner(), timing.frame())
    );
    let mut out = std::io::stdout().lock();
    match receipt.aggregate() {
        Aggregate::Interval(a) => {
            assert!(
                !failed,
                "failed native joint work cannot expose numeric receipt"
            );
            let check = |m: gge_profiler::Sample| {
                assert_eq!((m.frame, m.frequency_hz), (a.frame, a.frequency_hz));
                assert!(m.frequency_hz > 0 && m.start_tick <= m.end_tick);
                assert_eq!(
                    m.elapsed_ns(),
                    Some(
                        u128::from(m.end_tick - m.start_tick) * 1_000_000_000
                            / u128::from(m.frequency_hz)
                    )
                );
            };
            assert_eq!(a.frame, timing.frame().get());
            check(a);
            let mut last = a.start_tick;
            writeln!(out,"OWNED_JOINT_DIFFUSE_PROFILE WARP frame={} aggregate_start={} aggregate_end={} hz={} status=actual_consumer_submitted_no_present joint_G03_G04_no_split",a.frame,a.start_tick,a.end_tick,a.frequency_hz).unwrap();
            for stage in JointDiffuseStage::ALL {
                let PassTiming::Interval(m) = receipt.stage(stage) else {
                    panic!("partial joint timing")
                };
                check(m);
                assert!(last <= m.start_tick && m.end_tick <= a.end_tick);
                last = m.end_tick;
                writeln!(out,"OWNED_JOINT_DIFFUSE_PROFILE WARP frame={} joint_stage={stage:?} start={} end={} hz={}",m.frame,m.start_tick,m.end_tick,m.frequency_hz).unwrap();
            }
            out.flush().unwrap();
            true
        }
        Aggregate::Discarded(reason) => {
            if failed {
                assert_eq!(reason, Reject::Frame(FrameStatus::PassFailed));
            } else {
                assert!(matches!(
                    reason,
                    Reject::ClockDisjoint
                        | Reject::ZeroFrequency
                        | Reject::ReversedAggregate
                        | Reject::MissingOrUnexpectedMarker
                        | Reject::MarkerOrderOrContainment
                ));
            }
            for stage in JointDiffuseStage::ALL {
                assert_eq!(receipt.stage(stage), PassTiming::Discarded(reason));
            }
            writeln!(
                out,
                "OWNED_JOINT_DIFFUSE_PROFILE WARP frame={} status=discarded reason={reason:?}",
                timing.frame()
            )
            .unwrap();
            out.flush().unwrap();
            false
        }
    }
}
#[test]
fn actual_owned_diffuse_graph_joint_geometry_independent_lanes_and_original_off() {
    run_joint_diffuse(false, false);
    spatial::run();
    hemisphere::run();
}
#[path = "diffuse_checked_graph/hemisphere.rs"]
mod hemisphere;
#[path = "diffuse_checked_graph/spatial.rs"]
mod spatial;
#[test]
fn actual_profiled_joint_diffuse_graph_current_native_pixels_and_shared_markers() {
    run_joint_diffuse(true, false);
}
fn run_joint_diffuse(profiled: bool, intent_only: bool) {
    gge_shader_pack::verify_fullscreen_slices(META, VS, PS).unwrap();
    let (d, c) = device();
    let initial = chart(false);
    let raised = chart(true);
    let base = input(&d, &initial.base);
    let direct = input(&d, &initial.direct);
    let aperture = input(&d, &initial.aperture);
    let inputs = [&base, &direct, &aperture];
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
            storage, storage, storage, storage, storage, storage,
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
        s!("CSDiffuseGather"),
        &[
            "DeviceDepth",
            "WorldNormal",
            "DirectRadiance",
            "DiffuseAlbedo",
            "ExplicitSky",
        ],
        &["FreshBounce", "FreshSky", "GatherDiagnostic"],
        Some(48),
    );
    let resolve = compute(
        &d,
        RESOLVE,
        s!("CSDiffuseTemporal"),
        &[
            "FreshBounce",
            "FreshSky",
            "CurrentDepth",
            "CurrentNormal",
            "CurrentAlbedo",
            "MotionStatus",
            "PreviousBounce",
            "PreviousSky",
            "PreviousDepth",
            "PreviousNormal",
            "PreviousAlbedo",
        ],
        &["ResolvedBounce", "ResolvedSky", "Diagnostic"],
        Some(64),
    );
    let compose = compute(
        &d,
        COMPOSE,
        s!("CSDiffuseComposite"),
        &["LinearBase", "ResolvedBounce", "ResolvedSky"],
        &["Composite"],
        None,
    );
    let geometry_cb = [Some(constants(&d, &[W, H, 0, 0]))];
    let gather_cb = [Some(constants(&d, &gather_wire(3)))];
    let resolve_cb = [Some(constants(&d, &resolve_wire(false, 3)))];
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
        PassRecipe::DiffuseGeometry(geometry(COLD)),
        PassRecipe::DiffuseGather(r(COLD, 20, &gather, &gather_cb)),
        PassRecipe::DiffuseResolve(r(COLD, 30, &resolve, &resolve_cb)),
        PassRecipe::DiffuseComposite(r(COLD, 40, &compose, &[])),
        PassRecipe::DiffuseGeometry(geometry(WARM)),
        PassRecipe::DiffuseGather(r(WARM, 20, &gather, &gather_cb)),
        PassRecipe::DiffuseResolve(r(WARM, 31, &resolve, &resolve_cb)),
        PassRecipe::DiffuseComposite(r(WARM, 40, &compose, &[])),
    ];
    let mut bad = recipes;
    bad[0] = PassRecipe::Fullscreen(geometry(COLD));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) },
        Err(GraphError::InvalidRecipe(COLD, PassId(10)))
    ));
    let mut bad = recipes;
    bad[1] = PassRecipe::Compute(r(COLD, 20, &gather, &gather_cb));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) },
        Err(GraphError::InvalidRecipe(COLD, PassId(20)))
    ));
    let mut bad = recipes;
    bad[2] = PassRecipe::DiffuseResolve(r(COLD, 30, &resolve, &gather_cb));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &bad) },
        Err(GraphError::InvalidRecipe(COLD, PassId(30)))
    ));
    let mut crossed = recipes[..4].to_vec();
    crossed.push(PassRecipe::DiffuseResolve(r(
        COLD,
        32,
        &resolve,
        &resolve_cb,
    )));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, vec![plan(COLD, true)], &crossed) },
        Err(GraphError::InvalidRecipe(COLD, PassId(40)))
    ));
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &recipes) }.unwrap();
    // These are actual qualified joint G03/G04 native shaders. A single
    // dispatch performs both effects; the single-effect marker API must not
    // infer a split or duplicate the shared native time under two labels.
    assert!(matches!(
        unsafe { graph.create_profiler(&[OFF, COLD, WARM], 1) },
        Err(ProfileError::UnsupportedRecipe(COLD, PassId(10)))
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
    // A selected single-effect roster cannot invent a measured independent
    // G01 lane in this actual native joint-only graph.
    assert!(matches!(
        unsafe { graph.create_selected_profiler(&[OFF, COLD, WARM], 1, &[SelectedEffect::G01]) },
        Err(ProfileError::SelectionUnavailable(COLD))
    ));
    let mut profiler = profiled
        .then(|| unsafe { graph.create_joint_diffuse_profiler(&[OFF, COLD, WARM], 1) }.unwrap());
    let mut first_timing = None;
    let mut valid = 0;
    unsafe {
        c.CSSetShader(&compose, None);
        c.PSSetShader(&geo, None);
        let old: [Option<ID3D11ShaderResourceView>; 11] =
            std::array::from_fn(|_| Some(host.srv.clone()));
        c.CSSetShaderResources(0, Some(&old));
    }
    let before = state(&c);
    if intent_only {
        intent::run(
            &d,
            &c,
            &arena,
            ts,
            epoch,
            &mut graph,
            gather_cb[0].as_ref().unwrap(),
            resolve_cb[0].as_ref().unwrap(),
            inputs,
            &host,
            &initial,
            &host_pixels,
            before,
        );
        return;
    }
    let mut prior = None;
    for (submission, which, current, variant, mask) in [
        (1, COLD, 0, 0, 3),
        (2, WARM, 1, 0, 3),
        (3, WARM, 0, 1, 1),
        (4, WARM, 1, 0, 2),
    ] {
        let source = if submission == 1 { &initial } else { &raised };
        if submission == 2 {
            for (input, pixels) in
                inputs
                    .into_iter()
                    .zip([&source.base, &source.direct, &source.aperture])
            {
                upload(&c, &input.texture, pixels);
            }
        }
        update(&c, geometry_cb[0].as_ref().unwrap(), &[W, H, variant, 0]);
        update(&c, gather_cb[0].as_ref().unwrap(), &gather_wire(mask));
        update(
            &c,
            resolve_cb[0].as_ref().unwrap(),
            &resolve_wire(which == WARM, mask),
        );
        if submission == 2 {
            let old_output = four(&d, &c, texture(&arena, ts[15]));
            let mut wrong = bindings(graph.plan(WARM).unwrap(), epoch, 2, inputs, ts, current);
            wrong
                .iter_mut()
                .find(|r| r.id == ResourceId(15))
                .unwrap()
                .source = Source::Arena {
                ticket: arena.ticket(set, 16).unwrap(),
            };
            if let Some(p) = profiler.as_mut() {
                assert_eq!(p.pending_count(), 1);
                assert!(matches!(
                    unsafe {
                        graph.execute_joint_diffuse_frame(WARM, epoch, 2, Some(&arena), &wrong, p)
                    },
                    Err(ProfileError::Graph {
                        error: GraphError::Logical(ExecutionError::HistoryMismatch(HistoryKey(2))),
                        timing: None
                    })
                ));
                assert_eq!(p.pending_count(), 1);
            } else {
                assert!(matches!(
                    unsafe { graph.execute_frame(WARM, epoch, 2, Some(&arena), &wrong) },
                    Err(GraphError::Logical(ExecutionError::HistoryMismatch(
                        HistoryKey(2)
                    )))
                ));
            }
            assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (3, 1));
            assert_eq!(four(&d, &c, texture(&arena, ts[15])), old_output);
            assert_eq!(state(&c), before);
        }
        let native = bindings(
            graph.plan(which).unwrap(),
            epoch,
            submission,
            inputs,
            ts,
            current,
        );
        let inspect = |receipt: &NativeFrameReceipt<'_>| {
            assert_eq!(receipt.logical().submission(), submission);
            assert!(!receipt.logical().bypass());
            assert_eq!(receipt.exports().len(), 1);
            assert_eq!(
                id(receipt.exports().next().unwrap().texture()),
                id(texture(&arena, ts[15]))
            );
        };
        if let Some(p) = profiler.as_mut() {
            let r = unsafe {
                graph.execute_joint_diffuse_frame(
                    which,
                    epoch,
                    submission,
                    Some(&arena),
                    &native,
                    p,
                )
            }
            .unwrap();
            inspect(r.native());
            joint_consumer::consumer(&d, &c, r.native());
            let timing = r.timing();
            assert_eq!(
                (timing.owner(), timing.frame().get(), timing.status()),
                (p.owner(), submission, FrameStatus::Complete)
            );
            if submission == 2 {
                assert_eq!(timing.admission(), Admission::Full);
                valid += usize::from(collect_joint(p, first_timing.take().unwrap(), false));
            } else {
                assert_eq!(timing.admission(), Admission::Recorded);
                if submission == 1 {
                    first_timing = Some(timing);
                } else {
                    valid += usize::from(collect_joint(p, timing, false));
                }
            }
            assert_eq!(p.pending_count(), usize::from(submission == 1));
        } else {
            inspect(
                &unsafe { graph.execute_frame(which, epoch, submission, Some(&arena), &native) }
                    .unwrap(),
            );
        }
        assert_eq!(state(&c), before);
        prior = Some(check_frame(
            &d,
            &c,
            &arena,
            ts,
            current,
            variant,
            mask,
            source,
            prior.as_ref(),
        ));
        for (input, pixels) in
            inputs
                .into_iter()
                .zip([&source.base, &source.direct, &source.aperture])
        {
            assert_eq!(four(&d, &c, &input.texture), *pixels);
        }
        assert_eq!(four(&d, &c, &host.texture), host_pixels);
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (12, 4));
    let old_out = four(&d, &c, texture(&arena, ts[15]));
    let old_bounce = four(&d, &c, texture(&arena, ts[7]));
    let old_sky = four(&d, &c, texture(&arena, ts[9]));
    let native = bindings(graph.plan(OFF).unwrap(), epoch, 5, inputs, ts, 0);
    let inspect = |receipt: &NativeFrameReceipt<'_>| {
        assert!(receipt.logical().bypass());
        assert_eq!(
            id(receipt.exports().next().unwrap().texture()),
            id(&base.texture)
        );
    };
    if let Some(p) = profiler.as_mut() {
        let r =
            unsafe { graph.execute_joint_diffuse_frame(OFF, epoch, 5, None, &native, p) }.unwrap();
        inspect(r.native());
        joint_consumer::consumer(&d, &c, r.native());
        assert_eq!(
            (r.timing().admission(), r.timing().status()),
            (Admission::NoDispatch, FrameStatus::NoDispatch)
        );
        assert_eq!(p.poll_oldest(), JointDiffusePoll::Empty);
        assert!(valid > 0);
    } else {
        inspect(&unsafe { graph.execute_frame(OFF, epoch, 5, None, &native) }.unwrap());
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (12, 4));
    assert_eq!(four(&d, &c, &base.texture), raised.base);
    assert_eq!(four(&d, &c, texture(&arena, ts[15])), old_out);
    assert_eq!(four(&d, &c, texture(&arena, ts[7])), old_bounce);
    assert_eq!(four(&d, &c, texture(&arena, ts[9])), old_sky);
    assert_eq!(state(&c), before);
    let native = bindings(graph.plan(WARM).unwrap(), epoch, 6, inputs, ts, 0);
    if let Some(p) = profiler.as_mut() {
        assert!(matches!(
            unsafe { graph.execute_joint_diffuse_frame(WARM, epoch, 6, Some(&arena), &native, p) },
            Err(ProfileError::Graph {
                error: GraphError::Logical(ExecutionError::HistoryUnavailable(_)),
                timing: None
            })
        ));
        assert_eq!(p.poll_oldest(), JointDiffusePoll::Empty);
    } else {
        assert!(matches!(
            unsafe { graph.execute_frame(WARM, epoch, 6, Some(&arena), &native) },
            Err(GraphError::Logical(ExecutionError::HistoryUnavailable(_)))
        ));
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (12, 4));
    if let Some(p) = profiler.as_mut() {
        let NativeView::Texture { srv, .. } = arena.view(ts[15]).unwrap().native else {
            panic!()
        };
        unsafe {
            c.PSSetShaderResources(127, Some(&[Some(srv.clone())]));
        }
        update(&c, geometry_cb[0].as_ref().unwrap(), &[W, H, 0, 0]);
        update(&c, gather_cb[0].as_ref().unwrap(), &gather_wire(3));
        update(&c, resolve_cb[0].as_ref().unwrap(), &resolve_wire(false, 3));
        let cold = bindings(graph.plan(COLD).unwrap(), epoch, 7, inputs, ts, 0);
        let Err(ProfileError::Graph {
            error: GraphError::Guard(gge_gfx_d3d11::pass_state::PassError::Aliased),
            timing: Some(timing),
        }) = (unsafe { graph.execute_joint_diffuse_frame(COLD, epoch, 7, Some(&arena), &cold, p) })
        else {
            panic!("actual final joint composition guard failure")
        };
        assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (14, 5));
        assert_eq!(four(&d, &c, texture(&arena, ts[15])), old_out);
        assert_eq!(state(&c), before);
        let mut high = [None];
        unsafe {
            c.PSGetShaderResources(127, Some(&mut high));
        }
        assert_eq!(high[0].as_ref().map(id), Some(id(srv)));
        // Drain the actual failed graph receipt only, not a consumer ACK.
        unsafe {
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
        assert!(!collect_joint(p, timing, true));
        assert_eq!(p.poll_oldest(), JointDiffusePoll::Empty);
        let next = bindings(graph.plan(COLD).unwrap(), epoch, 8, inputs, ts, 1);
        assert!(matches!(
            unsafe { graph.execute_joint_diffuse_frame(COLD, epoch, 8, Some(&arena), &next, p) },
            Err(ProfileError::Graph {
                error: GraphError::Logical(ExecutionError::Poisoned),
                timing: None
            })
        ));
        assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (14, 5));
        unsafe {
            c.PSSetShaderResources(127, Some(&[None]));
        }
        assert_eq!(state(&c), before);
    }
}

#[path = "diffuse_checked_graph/hierarchy.rs"]
mod hierarchy;

#[path = "diffuse_checked_graph/shared_surface.rs"]
mod shared_surface;
