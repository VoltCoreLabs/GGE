#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual owned WARP G06 checked graph: D32/normal/motion/receiver-caster MRT,
//! exact directional trace/temporal/direct-only composite and paired history.
//! No game, physical GPU timings, released shader compiler or owner ACK claim.
#[path = "contact_checked_graph/disk.rs"]
mod disk;
#[path = "native_profile_support/mod.rs"]
mod native_profile_support;
#[path = "contact_checked_graph/relief.rs"]
mod relief;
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
const MASK: Shape = Shape {
    domain: Domain::ContactMask,
    ..HDR
};
const DIRECT: Shape = Shape {
    domain: Domain::ContactDirectComponent,
    ..HDR
};
const SIGNAL: Shape = Shape {
    domain: Domain::ContactShadowSignal,
    ..HDR
};
const BLOCKER: Shape = Shape {
    domain: Domain::ContactBlocker,
    ..HDR
};
const TRACE_DIAG: Shape = Shape {
    domain: Domain::ContactTraceDiagnostic,
    ..HDR
};
const DIAG: Shape = Shape {
    domain: Domain::ContactTemporalDiagnostic,
    ..HDR
};
const META: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const PS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/copy_ps.dxbc");
const COMMON: &str = include_str!("../../../shaders/contact/contact_common.hlsli");
const TRACE: &str = include_str!("../../../shaders/contact/contact_trace_cs.hlsl");
const RESOLVE: &str = include_str!("../../../shaders/contact/contact_temporal_cs.hlsl");
const COMPOSE: &str = include_str!("../../../shaders/contact/contact_composite_cs.hlsl");
const GEOMETRY: &str = include_str!("contact_checked_graph/geometry.hlsl");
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
const DECL: [Resource; 17] = [
    resource(0, HDR, Storage::Input { backing: 100 }),
    resource(1, DIRECT, Storage::Input { backing: 101 }),
    resource(2, DEPTH, Storage::NextHistory),
    resource(3, NORMAL, Storage::NextHistory),
    resource(4, MOTION, Storage::Retained),
    resource(5, MASK, Storage::NextHistory),
    resource(6, SIGNAL, Storage::Retained),
    resource(7, BLOCKER, Storage::NextHistory),
    resource(8, TRACE_DIAG, Storage::Retained),
    resource(9, SIGNAL, Storage::NextHistory),
    resource(10, DIAG, Storage::Retained),
    resource(11, HDR, Storage::Retained),
    resource(12, SIGNAL, Storage::PreviousHistory { backing: 102 }),
    resource(13, BLOCKER, Storage::PreviousHistory { backing: 103 }),
    resource(14, DEPTH, Storage::PreviousHistory { backing: 104 }),
    resource(15, NORMAL, Storage::PreviousHistory { backing: 105 }),
    resource(16, MASK, Storage::PreviousHistory { backing: 106 }),
];
const HISTORY: [HistoryLink; 5] = [
    HistoryLink {
        key: HistoryKey(1),
        previous: ResourceId(12),
        next: ResourceId(9),
    },
    HistoryLink {
        key: HistoryKey(2),
        previous: ResourceId(13),
        next: ResourceId(7),
    },
    HistoryLink {
        key: HistoryKey(3),
        previous: ResourceId(14),
        next: ResourceId(2),
    },
    HistoryLink {
        key: HistoryKey(4),
        previous: ResourceId(15),
        next: ResourceId(3),
    },
    HistoryLink {
        key: HistoryKey(5),
        previous: ResourceId(16),
        next: ResourceId(5),
    },
];
fn plan(which: PlanId, alternate_direct: bool) -> CheckedExecutionPlan {
    let v = |n| Variant::new(n).unwrap();
    let active = Variants::only(v(1)).union(Variants::only(v(2)));
    let mut decl = DECL.to_vec();
    if alternate_direct {
        decl.push(resource(17, DIRECT, Storage::Input { backing: 107 }));
    }
    let geometry = [
        port(3, NORMAL),
        port(4, MOTION),
        port(5, MASK),
        port(2, DEPTH),
    ];
    let trace_read = [
        port(2, DEPTH),
        port(3, NORMAL),
        port(5, MASK),
        port(1, DIRECT),
        port(0, HDR),
    ];
    let trace_write = [port(6, SIGNAL), port(7, BLOCKER), port(8, TRACE_DIAG)];
    let cold = [
        port(6, SIGNAL),
        port(7, BLOCKER),
        port(2, DEPTH),
        port(3, NORMAL),
        port(5, MASK),
    ];
    let warm = [
        cold[0],
        cold[1],
        cold[2],
        cold[3],
        cold[4],
        port(4, MOTION),
        port(12, SIGNAL),
        port(13, BLOCKER),
        port(14, DEPTH),
        port(15, NORMAL),
        port(16, MASK),
    ];
    let resolve_write = [port(9, SIGNAL), port(10, DIAG)];
    let compose_read = [
        port(0, HDR),
        port(if alternate_direct { 17 } else { 1 }, DIRECT),
        port(5, MASK),
        port(9, SIGNAL),
    ];
    let compose_write = [port(11, HDR)];
    let passes = [
        Pass {
            id: PassId(10),
            name: "actual owned D32/MRT receiver-caster geometry",
            reads: &[],
            writes: &geometry,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(20),
            name: "owned metric directional trace",
            reads: &trace_read,
            writes: &trace_write,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(30),
            name: "contact cold explicit null tail",
            reads: &cold,
            writes: &resolve_write,
            after: &[],
            variants: Variants::only(v(1)),
        },
        Pass {
            id: PassId(31),
            name: "contact warm directional history",
            reads: &warm,
            writes: &resolve_write,
            after: &[],
            variants: Variants::only(v(2)),
        },
        Pass {
            id: PassId(40),
            name: "explicit owned direct-only attenuation",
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
        (Mode::Execute, &[ResourceId(11)])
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
        panic!("actual strict contact shader compile {e:?} {detail:?}");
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
    let inc = "#include \"contact_common.hlsli\"";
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
            _ => panic!("unqualified actual contact resource"),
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
const LIGHT: [f32; 3] = [0., 0.6, 0.8];
const STRENGTH: f32 = 0.9;
const DIST: f32 = 3.;
const THICK: f32 = 0.16;
fn trace_wire() -> [u32; 16] {
    [
        NEAR.to_bits(),
        FAR.to_bits(),
        TAN[0].to_bits(),
        TAN[1].to_bits(),
        LIGHT[0].to_bits(),
        LIGHT[1].to_bits(),
        LIGHT[2].to_bits(),
        STRENGTH.to_bits(),
        DIST.to_bits(),
        THICK.to_bits(),
        0,
        0,
        W,
        H,
        32,
        4,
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
        if history { 0.625f32.to_bits() } else { 0 },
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
fn contact_preset(enabled: bool) -> gge_presets::Preset {
    let v2 = gge_presets::Preset::builtin(gge_presets::BuiltinProfile::Natural).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&v2.to_json().unwrap()).unwrap();
    json["master_enabled"] = serde_json::json!(true);
    json["effects"]["contact_shadows"]["enabled"] = serde_json::json!(enabled);
    gge_presets::Preset::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
}
fn contact_frame(epoch: GraphEpoch, submission: u64) -> gge_shader_pack::contact::Frame {
    use gge_shader_pack::{ao, contact};
    let n = NonZeroU64::new(submission).unwrap();
    contact::Frame {
        geometry: ao::Frame {
            stamp: ao::Stamp {
                generation: NonZeroU64::new(epoch.resource_generation).unwrap(),
                frame: n,
                submission: n,
            },
            extent: [W, H],
            space: ao::Space::OwnedForwardPerspectiveFixedAxes,
            origin: [0.; 3],
            clock_ns: submission * 20_000_000,
            camera_cut: false,
            projection: ao::Projection {
                near: NEAR,
                far: FAR,
                tan_half_fov: TAN,
            },
            settings: ao::Settings {
                radius_m: 1.,
                angular_bias: 0.04,
                strength: 1.,
                quality: ao::Quality::Low,
            },
        },
        settings: contact::Settings {
            to_light: LIGHT,
            distance_m: DIST,
            thickness_m: THICK,
            strength: STRENGTH,
            quality: contact::Quality::Balanced,
        },
    }
}
/// Before execution these are actual allocated native backing identifiers
/// for the checked current graph's ordered geometry producer and consumer
/// roles, not proof that the geometry pass has already written pixels.
/// Do not publish the prepared frame or its history until the native receipt.
fn contact_inputs(
    frame: gge_shader_pack::contact::Frame,
    arena: &OwnedResources,
    ts: [Ticket; 15],
    current: usize,
    inputs: [&Input; 2],
) -> gge_shader_pack::contact::Inputs {
    use ao::Format::{DepthR32Float as D, Float4 as F};
    use contact::Role as R;
    use gge_shader_pack::{ao, contact};
    let proven = |t: &ID3D11Texture2D, role, format| contact::Proven {
        stamp: frame.geometry.stamp,
        role,
        view: ao::View {
            resource: NonZeroU64::new(id(t) as u64).unwrap(),
            format,
            extent: [W, H],
            samples: 1,
            mip: 0,
            slice: 0,
        },
    };
    contact::Inputs {
        depth: proven(texture(arena, ts[current]), R::Depth, D),
        normal: proven(texture(arena, ts[2 + current]), R::WorldNormal, F),
        mask: proven(texture(arena, ts[4 + current]), R::ReceiverCasterMask, F),
        direct: proven(&inputs[1].texture, R::DirectLight, F),
        base: proven(&inputs[0].texture, R::LinearBase, F),
        motion: Some(proven(texture(arena, ts[10]), R::Motion, F)),
    }
}
fn words(bytes: [u8; 64]) -> [u32; 16] {
    std::array::from_fn(|i| u32::from_le_bytes(bytes.as_chunks::<4>().0[i]))
}
fn four(d: &ID3D11Device, c: &ID3D11DeviceContext, t: &ID3D11Texture2D) -> Vec<[f32; 4]> {
    read_floats(d, c, t, 4).as_chunks::<4>().0.to_vec()
}
fn bindings<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    inputs: [&'a Input; 2],
    ts: [Ticket; 15],
    current: usize,
) -> Vec<NativeBinding<'a>> {
    let previous = 1 - current;
    plan.resources()
        .iter()
        .map(|p| {
            let (declared_backing, source) = match p.resource.id.0 {
                x @ 0..=1 => (
                    Some(100 + u64::from(x)),
                    Source::Input {
                        texture: &inputs[x as usize].texture,
                        srv: &inputs[x as usize].srv,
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
                4 => (None, Source::Arena { ticket: ts[10] }),
                5 => (
                    None,
                    Source::Arena {
                        ticket: ts[4 + current],
                    },
                ),
                6 => (None, Source::Arena { ticket: ts[11] }),
                7 => (
                    None,
                    Source::Arena {
                        ticket: ts[6 + current],
                    },
                ),
                8 => (None, Source::Arena { ticket: ts[12] }),
                9 => (
                    None,
                    Source::Arena {
                        ticket: ts[8 + current],
                    },
                ),
                10 => (None, Source::Arena { ticket: ts[13] }),
                11 => (None, Source::Arena { ticket: ts[14] }),
                12 => (
                    Some(102),
                    Source::Arena {
                        ticket: ts[8 + previous],
                    },
                ),
                13 => (
                    Some(103),
                    Source::Arena {
                        ticket: ts[6 + previous],
                    },
                ),
                14 => (
                    Some(104),
                    Source::Arena {
                        ticket: ts[previous],
                    },
                ),
                15 => (
                    Some(105),
                    Source::Arena {
                        ticket: ts[2 + previous],
                    },
                ),
                16 => (
                    Some(106),
                    Source::Arena {
                        ticket: ts[4 + previous],
                    },
                ),
                _ => panic!(),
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
type Image = Vec<[f32; 4]>;
fn chart() -> (Image, Image) {
    let (mut base, mut direct) = (Vec::new(), Vec::new());
    for i in 0..PIXELS {
        let x = (i % W as usize) as f32;
        let y = (i / W as usize) as f32;
        let a = 0.25 + (i % 11) as f32 * 0.05;
        let light = [0.35 + 0.01 * x, 0.25 + 0.004 * y, 0.1, 0.];
        direct.push(light);
        base.push([light[0] + 0.25, light[1] + 0.2, light[2] + 0.4, a]);
    }
    (base, direct)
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
    mask: &'a [[f32; 4]],
}
#[derive(Clone, Copy)]
struct RaySample {
    xy: [usize; 2],
    delta: f64,
    z: f64,
    t: f64,
}
fn sample(origin: [f64; 3], t: f64, s: &Surface<'_>) -> Option<RaySample> {
    sample_direction(origin, LIGHT.map(f64::from), t, s)
}
fn sample_direction(
    origin: [f64; 3],
    direction: [f64; 3],
    t: f64,
    s: &Surface<'_>,
) -> Option<RaySample> {
    let p: [f64; 3] = std::array::from_fn(|k| origin[k] + direction[k] * t);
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
    let z = z64(s.depth[xy[1] * W as usize + xy[0]]);
    Some(RaySample {
        xy,
        delta: p[2] - z,
        z,
        t,
    })
}
fn index(xy: [usize; 2]) -> usize {
    xy[1] * W as usize + xy[0]
}
fn same_depth(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.035f64.max(a.abs() * 0.02)
}
fn candidate(q: RaySample, i: usize, s: &Surface<'_>) -> bool {
    let j = index(q.xy);
    j != i && s.mask[j][1] == 1. && s.normal[j][3] == 1.
}
fn same_caster(a: RaySample, b: RaySample, s: &Surface<'_>) -> bool {
    let (i, j) = (index(a.xy), index(b.xy));
    s.mask[i] == s.mask[j]
        && s.mask[i][1] == 1.
        && s.normal[i] == s.normal[j]
        && (a.z - b.z).abs() <= 0.025f64.max(a.z.abs() * 0.01)
        && a.xy[0].abs_diff(b.xy[0]) <= 1
        && a.xy[1].abs_diff(b.xy[1]) <= 1
}
const NEUTRAL: [f64; 4] = [1., 0., 0., 0.];
// Independent metric f64 directional trace on actual native qualified geometry;
// counts include all real coarse and refined work, even a missed/cut ray.
fn oracle(i: usize, s: &Surface<'_>) -> ([f64; 4], [f64; 4], [f64; 4]) {
    let mut diag = [0.; 4];
    if s.mask[i][0] != 1. {
        return (NEUTRAL, [0.; 4], diag);
    }
    let center = point(i, z64(s.depth[i]));
    let origin = std::array::from_fn(|k| center[k] + 0.04 * f64::from(s.normal[i][k]));
    let Some(mut previous) = sample(origin, 0., s) else {
        return (NEUTRAL, [0.; 4], diag);
    };
    let max = f64::from(DIST);
    let thickness = f64::from(THICK);
    let mut refined = 0u32;
    for step in 1..=32 {
        let t = f64::from(step) * max / 32.;
        diag = [f64::from(step), f64::from(refined), 0., 0.];
        let Some(now) = sample(origin, t, s) else {
            return (NEUTRAL, [0.; 4], diag);
        };
        let mut hit = now;
        let zero = (previous.delta < 0.) != (now.delta < 0.);
        let band = previous.delta > thickness && now.delta >= 0. && now.delta <= thickness;
        if candidate(previous, i, s)
            && candidate(now, i, s)
            && same_caster(previous, now, s)
            && (zero || band)
        {
            let threshold = if zero { 0. } else { thickness };
            let (mut a, mut b) = (previous, now);
            for _ in 0..4 {
                refined += 1;
                diag = [f64::from(step), f64::from(refined), 0., 0.];
                let Some(mid) = sample(origin, (a.t + b.t) * 0.5, s) else {
                    return (NEUTRAL, [0.; 4], diag);
                };
                if !candidate(mid, i, s) || !same_caster(previous, mid, s) {
                    return (NEUTRAL, [0.; 4], diag);
                }
                if (mid.delta < threshold) == (a.delta < threshold) {
                    a = mid
                } else {
                    b = mid
                }
            }
            hit = if zero {
                if a.delta >= 0. { a } else { b }
            } else if a.delta <= thickness {
                a
            } else {
                b
            };
        }
        if candidate(hit, i, s) && hit.t >= 0.08 && hit.delta >= 0. && hit.delta <= thickness {
            let visibility = 1. - f64::from(STRENGTH) * (1. - hit.t / max).clamp(0., 1.).powi(2);
            if visibility < 1. {
                diag[2] = 1.;
                return (
                    [visibility, hit.t, 1., 0.],
                    [hit.xy[0] as f64, hit.xy[1] as f64, hit.z, 1.],
                    diag,
                );
            }
        }
        previous = now;
    }
    (NEUTRAL, [0.; 4], diag)
}
fn blocker_index(hit: [f32; 4]) -> usize {
    assert_eq!(hit[3], 1.);
    let xy = [hit[0] as usize, hit[1] as usize];
    assert_eq!([hit[0], hit[1]], [xy[0] as f32, xy[1] as f32]);
    assert!(xy[0] < W as usize && xy[1] < H as usize);
    index(xy)
}
struct Observed {
    depth: Vec<f32>,
    normal: Image,
    mask: Image,
    hit: Image,
    resolved: Image,
}
#[allow(
    clippy::too_many_arguments,
    reason = "explicit independent native test fixture views and history"
)]
fn check_frame(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    a: &OwnedResources,
    ts: [Ticket; 15],
    cur: usize,
    variant: u32,
    base: &[[f32; 4]],
    direct: &[[f32; 4]],
    prior: Option<&Observed>,
) -> Observed {
    let depth = read_floats(d, c, texture(a, ts[cur]), 1);
    let normal = four(d, c, texture(a, ts[2 + cur]));
    let mask = four(d, c, texture(a, ts[4 + cur]));
    let motion = four(d, c, texture(a, ts[10]));
    let fresh = four(d, c, texture(a, ts[11]));
    let hit = four(d, c, texture(a, ts[6 + cur]));
    let trace_diag = four(d, c, texture(a, ts[12]));
    let resolved = four(d, c, texture(a, ts[8 + cur]));
    let diag = four(d, c, texture(a, ts[13]));
    let output = four(d, c, texture(a, ts[14]));
    let s = Surface {
        depth: &depth,
        normal: &normal,
        mask: &mask,
    };
    let (
        mut shadows,
        mut misses,
        mut refined,
        mut admitted,
        mut receiver_reject,
        mut blocker_reject,
        mut newly_lit,
    ) = (0, 0, 0, 0, 0, 0, 0);
    if let Some(old) = prior {
        assert_eq!(old.depth, depth);
        assert_eq!(old.normal, normal);
    }
    for i in 0..PIXELS {
        let (x, y) = (i % W as usize, i / W as usize);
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
        let caster = floor.is_none() && (variant == 0 || !(10..=22).contains(&x));
        assert_eq!(
            mask[i],
            [
                u8::from(floor.is_some()) as f32,
                u8::from(caster) as f32,
                1.,
                0.
            ]
        );
        let valid = variant == 0 || (if floor.is_some() { x < 16 } else { x >= 16 });
        assert_eq!(motion[i], if valid { [0., 0., 1., 4.] } else { [0.; 4] });
        let (expected, expected_hit, td) = oracle(i, &s);
        close(fresh[i], expected, 3e-5);
        close(hit[i], expected_hit, 3e-4);
        assert_eq!(trace_diag[i], td.map(|v| v as f32));
        if expected[2] == 0. {
            misses += 1;
            assert_eq!(fresh[i], NEUTRAL.map(|v| v as f32));
            assert_eq!(hit[i], [0.; 4]);
            assert_eq!(resolved[i], NEUTRAL.map(|v| v as f32));
            assert_eq!(diag[i], [0., -1., -1., 0.]);
            assert_eq!(output[i].map(f32::to_bits), base[i].map(f32::to_bits));
            if prior.is_some_and(|p| p.resolved[i][2] == 1.) {
                newly_lit += 1;
            }
            continue;
        }
        shadows += 1;
        assert_eq!(
            [hit[i][0], hit[i][1], hit[i][3]],
            [expected_hit[0] as f32, expected_hit[1] as f32, 1.]
        );
        let j = blocker_index(hit[i]);
        assert_ne!(i, j);
        assert_eq!(mask[j][1], 1.);
        if td[1] > 0. {
            refined += 1;
        }
        let mut want = fresh[i].map(f64::from);
        if let Some(old) = prior {
            if !valid {
                receiver_reject += 1;
                assert_eq!(diag[i], [0., -1., -1., 1.]);
            } else if motion[j][2] != 1. {
                blocker_reject += 1;
                assert_eq!(diag[i], [0., -1., -1., 2.]);
            } else if old.mask[j] != mask[j] {
                assert_eq!(diag[i], [0., -1., -1., 2.]);
            } else if old.resolved[i][2] != 1.
                || old.hit[i][3] != 1.
                || (old.hit[i][0], old.hit[i][1]) != (hit[i][0], hit[i][1])
                || (old.resolved[i][0] - fresh[i][0]).abs() > 0.25
                || (old.resolved[i][1] - fresh[i][1]).abs() > 0.25
            {
                assert_eq!(diag[i], [0., -1., -1., 3.]);
            } else {
                assert_eq!(diag[i], [0.625, x as f32, y as f32, 4.]);
                admitted += 1;
                let (mut lo, mut hi) = (want[0], want[0]);
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let qx = x as i32 + dx;
                        let qy = y as i32 + dy;
                        if qx < 0 || qy < 0 || qx >= W as i32 || qy >= H as i32 {
                            continue;
                        }
                        let k = (qy * W as i32 + qx) as usize;
                        if fresh[k][2] != 1.
                            || !same_depth(z64(depth[i]), z64(depth[k]))
                            || normal[i] != normal[k]
                            || mask[i] != mask[k]
                        {
                            continue;
                        }
                        let qb = blocker_index(hit[k]);
                        if qb == k
                            || mask[qb] != mask[j]
                            || normal[qb] != normal[j]
                            || !same_depth(f64::from(hit[k][2]), z64(depth[qb]))
                            || !same_depth(f64::from(hit[i][2]), f64::from(hit[k][2]))
                        {
                            continue;
                        }
                        lo = lo.min(f64::from(fresh[k][0]));
                        hi = hi.max(f64::from(fresh[k][0]));
                    }
                }
                want[0] = 0.375 * want[0] + 0.625 * f64::from(old.resolved[i][0]).clamp(lo, hi);
            }
        } else {
            assert_eq!(diag[i], [0., -1., -1., 0.]);
        }
        close(resolved[i], want, 3e-5);
        assert_eq!(resolved[i][1..], fresh[i][1..]);
        let color = std::array::from_fn(|k| {
            if k == 3 {
                f64::from(base[i][k])
            } else {
                f64::from(base[i][k]) - f64::from(direct[i][k]) * (1. - want[0])
            }
        });
        close(output[i], color, 4e-5);
        assert_eq!(output[i][3].to_bits(), base[i][3].to_bits());
    }
    assert!(
        shadows > 0 && misses > 0 && refined > 0,
        "actual nonempty refined contact and misses"
    );
    if prior.is_some() {
        if variant == 0 {
            assert!(admitted > 0, "actual stationary history admission");
        } else {
            assert!(
                receiver_reject > 0 && blocker_reject > 0 && newly_lit > 0,
                "actual dual motion rejection and newly lit cannot resurrect old shadow"
            );
        }
    }
    Observed {
        depth,
        normal,
        mask,
        hit,
        resolved,
    }
}
#[test]
fn actual_owned_directional_contact_graph_dual_history_direct_only_and_original_off() {
    run_contact_profile(false);
}
#[test]
fn actual_profiled_contact_graph_current_native_pixels_and_markers() {
    run_contact_profile(true);
}
fn run_contact_profile(profiled: bool) {
    gge_shader_pack::verify_fullscreen_slices(META, VS, PS).unwrap();
    let (d, c) = device();
    let (base_pixels, direct_pixels) = chart();
    let base = input(&d, &base_pixels);
    let direct = input(&d, &direct_pixels);
    let inputs = [&base, &direct];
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
            storage, storage, storage, storage, storage,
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
        s!("CSContactTrace"),
        &[
            "DeviceDepth",
            "WorldNormal",
            "ReceiverCasterMask",
            "OwnedDirect",
            "LinearBase",
        ],
        &["FreshShadow", "CurrentBlocker", "TraceDiagnostic"],
        Some(64),
    );
    let resolve = compute(
        &d,
        RESOLVE,
        s!("CSContactTemporal"),
        &[
            "FreshShadow",
            "CurrentBlocker",
            "CurrentDepth",
            "CurrentNormal",
            "CurrentMask",
            "MotionStatus",
            "PreviousShadow",
            "PreviousBlocker",
            "PreviousDepth",
            "PreviousNormal",
            "PreviousMask",
        ],
        &["ResolvedShadow", "Diagnostic"],
        Some(64),
    );
    let compose = compute(
        &d,
        COMPOSE,
        s!("CSContactComposite"),
        &[
            "LinearBase",
            "OwnedDirect",
            "ReceiverCasterMask",
            "ResolvedShadow",
        ],
        &["Composite"],
        None,
    );
    let geometry_cb = [Some(constants(&d, &[W, H, 0, 0]))];
    let trace_cb = [Some(constants(&d, &trace_wire()))];
    let resolve_cb = [Some(constants(&d, &resolve_wire(false)))];
    let wrong_cb = [Some(constants(&d, &[0; 12]))];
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
        PassRecipe::ContactGeometry(geometry(COLD)),
        PassRecipe::ContactTrace(r(COLD, 20, &trace, &trace_cb)),
        PassRecipe::ContactResolve(r(COLD, 30, &resolve, &resolve_cb)),
        PassRecipe::ContactComposite(r(COLD, 40, &compose, &[])),
        PassRecipe::ContactGeometry(geometry(WARM)),
        PassRecipe::ContactTrace(r(WARM, 20, &trace, &trace_cb)),
        PassRecipe::ContactResolve(r(WARM, 31, &resolve, &resolve_cb)),
        PassRecipe::ContactComposite(r(WARM, 40, &compose, &[])),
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
    bad[2] = PassRecipe::ContactResolve(r(COLD, 30, &resolve, &wrong_cb));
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
        native_profile_support::Witness::new(&graph, &[OFF, COLD, WARM], &[(6, 0), (6, 1), (6, 2)])
    });
    unsafe {
        c.CSSetShader(&compose, None);
        c.PSSetShader(&geo, None);
        let old: [Option<ID3D11ShaderResourceView>; 11] =
            std::array::from_fn(|_| Some(host.srv.clone()));
        c.CSSetShaderResources(0, Some(&old));
    }
    let before = state(&c);
    use gge_shader_pack::{contact::Action, ssr::History};
    let requested = contact_preset(true);
    let mut owner_prior = None;
    let mut prior = None;
    for (submission, which, current, variant) in [(1, COLD, 0, 0), (2, WARM, 1, 0), (3, WARM, 0, 1)]
    {
        let f = contact_frame(epoch, submission);
        let proofs = contact_inputs(f, &arena, ts, current, inputs);
        let Action::Trace(work) = gge_test_harness::owned_surface_intent::contact_shadows(
            &requested,
            f,
            Some(proofs),
            owner_prior,
        )
        .unwrap() else {
            panic!("qualified active G06")
        };
        assert_eq!(
            work.history(),
            if which == WARM {
                History::Reproject
            } else {
                History::NoPrior
            }
        );
        assert_eq!(work.prior(), owner_prior);
        let trace = words(work.current().trace_constants().unwrap());
        let resolve = words(work.resolve_constants());
        assert_eq!(trace, trace_wire());
        assert_eq!(resolve, resolve_wire(which == WARM));
        update(&c, geometry_cb[0].as_ref().unwrap(), &[W, H, variant, 0]);
        update(&c, trace_cb[0].as_ref().unwrap(), &trace);
        update(&c, resolve_cb[0].as_ref().unwrap(), &resolve);
        if submission == 2 {
            let old_output = four(&d, &c, texture(&arena, ts[14]));
            let mut wrong = bindings(graph.plan(WARM).unwrap(), epoch, 2, inputs, ts, current);
            wrong
                .iter_mut()
                .find(|r| r.id == ResourceId(13))
                .unwrap()
                .source = Source::Arena {
                ticket: arena.ticket(set, 15).unwrap(),
            };
            if let Some(p) = profile.as_mut() {
                unsafe {
                    p.refuse(
                        &mut graph,
                        WARM,
                        epoch,
                        2,
                        Some(&arena),
                        &wrong,
                        GraphError::Logical(ExecutionError::HistoryMismatch(HistoryKey(2))),
                    )
                }
            } else {
                assert!(matches!(
                    unsafe { graph.execute_frame(WARM, epoch, 2, Some(&arena), &wrong) },
                    Err(GraphError::Logical(ExecutionError::HistoryMismatch(
                        HistoryKey(2)
                    )))
                ));
            }
            assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (3, 1));
            assert_eq!(four(&d, &c, texture(&arena, ts[14])), old_output);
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
            id(texture(&arena, ts[14]))
        );
        assert_eq!(state(&c), before);
        prior = Some(check_frame(
            &d,
            &c,
            &arena,
            ts,
            current,
            variant,
            &base_pixels,
            &direct_pixels,
            prior.as_ref(),
        ));
        // Only the actual successful current graph receipt and verified
        // readback become available to the next temporal owner selection.
        owner_prior = Some(work.current());
        assert_eq!(four(&d, &c, &base.texture), base_pixels);
        assert_eq!(four(&d, &c, &direct.texture), direct_pixels);
        assert_eq!(four(&d, &c, &host.texture), host_pixels);
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (9, 3));
    let old_out = four(&d, &c, texture(&arena, ts[14]));
    let old_hit = four(&d, &c, texture(&arena, ts[6]));
    let old_signal = four(&d, &c, texture(&arena, ts[8]));
    assert_eq!(
        gge_test_harness::owned_surface_intent::contact_shadows(
            &contact_preset(false),
            contact_frame(epoch, 4),
            None,
            owner_prior.take()
        ),
        Ok(Action::Original)
    );
    // The true native OFF original plan retires the graph-owned history.
    let native = bindings(graph.plan(OFF).unwrap(), epoch, 4, inputs, ts, 1);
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
    assert_eq!(four(&d, &c, &base.texture), base_pixels);
    assert_eq!(four(&d, &c, texture(&arena, ts[14])), old_out);
    assert_eq!(four(&d, &c, texture(&arena, ts[6])), old_hit);
    assert_eq!(four(&d, &c, texture(&arena, ts[8])), old_signal);
    assert_eq!(state(&c), before);
    let next = contact_frame(epoch, 5);
    let Action::Trace(cold) = gge_test_harness::owned_surface_intent::contact_shadows(
        &requested,
        next,
        Some(contact_inputs(next, &arena, ts, 1, inputs)),
        owner_prior,
    )
    .unwrap() else {
        panic!("reenabled G06 needs a fresh plan")
    };
    assert_eq!((cold.history(), cold.prior()), (History::NoPrior, None));
    let native = bindings(graph.plan(WARM).unwrap(), epoch, 5, inputs, ts, 1);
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
        disk::run(&d, &c, inputs, &recipes);
        relief::run(&d, &c, &recipes);
    }
}
