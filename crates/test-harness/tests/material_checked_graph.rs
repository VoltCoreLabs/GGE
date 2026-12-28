#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual owned WARP G10 checked graph: private stamped CB, explicit native
//! D32 and authored material/source components, independent f64 light oracle.
//! No game, physical GPU timings, released shader compiler or owner ACK claim.
#[path = "../examples/owned_material_lighting/native.rs"]
mod material_example;
#[path = "native_profile_support/mod.rs"]
mod native_profile_support;
#[path = "material_checked_graph/skin_diffusion.rs"]
mod skin_diffusion;
#[path = "material_checked_graph/spotlight.rs"]
mod spotlight;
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
const W: u32 = 7;
const H: u32 = 3;
const PIXELS: usize = (W * H) as usize;
const OFF: PlanId = PlanId(0);
const ON: PlanId = PlanId(1);
const HDR: Shape = Shape {
    width: W,
    height: H,
    samples: 1,
    format: Format::Rgba32Float,
    domain: Domain::SceneLinearRec709,
};
const DEPTH: Shape = Shape {
    format: Format::R32DepthFamily,
    domain: Domain::MaterialDeviceDepth,
    ..HDR
};
const NORMAL: Shape = Shape {
    domain: Domain::MaterialWorldNormal,
    ..HDR
};
const CLASS: Shape = Shape {
    domain: Domain::MaterialClassMask,
    ..HDR
};
const ALBEDO: Shape = Shape {
    domain: Domain::MaterialAlbedo,
    ..HDR
};
const OLD_DIRECT: Shape = Shape {
    domain: Domain::MaterialOldDirect,
    ..HDR
};
const OLD_AMBIENT: Shape = Shape {
    domain: Domain::MaterialOldAmbient,
    ..HDR
};
const SKIN: Shape = Shape {
    domain: Domain::MaterialSkinProfile,
    ..HDR
};
const DIRECT_TARGET: Shape = Shape {
    domain: Domain::MaterialDirectTarget,
    ..HDR
};
const AMBIENT_TARGET: Shape = Shape {
    domain: Domain::MaterialAmbientTarget,
    ..HDR
};
const DIAG: Shape = Shape {
    domain: Domain::MaterialDiagnostic,
    ..HDR
};
const SOURCE: &str = include_str!("../../../shaders/material/material_lighting_cs.hlsl");
const COAT_SOURCE: &str = include_str!("../../../shaders/material/material_clear_coat_cs.hlsl");
const COAT: Shape = Shape {
    domain: Domain::MaterialClearCoat,
    ..HDR
};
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
const DECL: [Resource; 12] = [
    resource(0, HDR, Storage::Input { backing: 100 }),
    resource(1, DEPTH, Storage::Input { backing: 101 }),
    resource(2, NORMAL, Storage::Input { backing: 102 }),
    resource(3, CLASS, Storage::Input { backing: 103 }),
    resource(4, ALBEDO, Storage::Input { backing: 104 }),
    resource(5, OLD_DIRECT, Storage::Input { backing: 105 }),
    resource(6, OLD_AMBIENT, Storage::Input { backing: 106 }),
    resource(7, SKIN, Storage::Input { backing: 107 }),
    resource(8, HDR, Storage::Retained),
    resource(9, DIRECT_TARGET, Storage::Retained),
    resource(10, AMBIENT_TARGET, Storage::Retained),
    resource(11, DIAG, Storage::Retained),
];
fn plan(which: PlanId) -> CheckedExecutionPlan {
    material_plan(which, false)
}
fn material_plan(which: PlanId, coated: bool) -> CheckedExecutionPlan {
    let v = Variant::new(which.0).unwrap();
    let mut decl = DECL.to_vec();
    let mut reads = vec![
        port(0, HDR),
        port(1, DEPTH),
        port(2, NORMAL),
        port(3, CLASS),
        port(4, ALBEDO),
        port(5, OLD_DIRECT),
        port(6, OLD_AMBIENT),
        port(7, SKIN),
    ];
    if coated {
        decl.push(resource(12, COAT, Storage::Input { backing: 112 }));
        reads.push(port(12, COAT));
    }
    let writes = [
        port(8, HDR),
        port(9, DIRECT_TARGET),
        port(10, AMBIENT_TARGET),
        port(11, DIAG),
    ];
    let passes = [Pass {
        id: PassId(10),
        name: "actual explicit material component replacement",
        reads: &reads,
        writes: &writes,
        after: &[],
        variants: Variants::only(Variant::new(1).unwrap()),
    }];
    let (mode, export): (_, &[_]) = if which == OFF {
        (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &[ResourceId(0)],
        )
    } else {
        (Mode::Execute, &[ResourceId(8)])
    };
    let compiled = compile(&decl, &passes, export, v).unwrap();
    CheckedExecutionPlan::new(
        which,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports: export,
            history: &[],
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}
fn plans() -> Vec<CheckedExecutionPlan> {
    vec![plan(OFF), plan(ON)]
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
        panic!("actual strict material shader compile {e:?} {detail:?}");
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
    assert!(!source.contains("#include"));
    let bytes = compile_native(source, entry, s!("cs_5_0"));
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
            _ => panic!("unqualified actual material resource"),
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
fn depth_input(d: &ID3D11Device, c: &ID3D11DeviceContext, depth: f32) -> Input {
    let mut t = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: W,
                Height: H,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R32_TYPELESS,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_DEPTH_STENCIL | D3D11_BIND_SHADER_RESOURCE).0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut t),
        )
        .unwrap();
    }
    let texture = t.unwrap();
    let mut srv = None;
    let mut dsv = None;
    unsafe {
        d.CreateShaderResourceView(
            &texture,
            Some(&D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32_FLOAT,
                ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_SRV {
                        MostDetailedMip: 0,
                        MipLevels: 1,
                    },
                },
            }),
            Some(&mut srv),
        )
        .unwrap();
        d.CreateDepthStencilView(
            &texture,
            Some(&D3D11_DEPTH_STENCIL_VIEW_DESC {
                Format: DXGI_FORMAT_D32_FLOAT,
                ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
                Flags: 0,
                Anonymous: D3D11_DEPTH_STENCIL_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_DSV { MipSlice: 0 },
                },
            }),
            Some(&mut dsv),
        )
        .unwrap();
        c.ClearDepthStencilView(&dsv.unwrap(), D3D11_CLEAR_DEPTH.0, depth, 0);
    }
    Input {
        texture,
        srv: srv.unwrap(),
    }
}
fn bindings<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    inputs: [&'a Input; 8],
    ts: [Ticket; 4],
) -> Vec<NativeBinding<'a>> {
    bindings_with_coat(plan, epoch, submission, inputs, ts, None)
}
fn bindings_with_coat<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    inputs: [&'a Input; 8],
    ts: [Ticket; 4],
    coat: Option<&'a Input>,
) -> Vec<NativeBinding<'a>> {
    plan.resources()
        .iter()
        .map(|p| {
            let (declared_backing, source) = match p.resource.id.0 {
                x @ 0..=7 => (
                    Some(100 + u64::from(x)),
                    Source::Input {
                        texture: &inputs[x as usize].texture,
                        srv: &inputs[x as usize].srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                ),
                x @ 8..=11 => (
                    None,
                    Source::Arena {
                        ticket: ts[(x - 8) as usize],
                    },
                ),
                12 => {
                    let coat = coat.expect("active coat native input");
                    (
                        Some(112),
                        Source::Input {
                            texture: &coat.texture,
                            srv: &coat.srv,
                            producer_epoch: epoch,
                            producer_submission: submission,
                        },
                    )
                }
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
fn state(c: &ID3D11DeviceContext) -> ([usize; 8], usize, usize) {
    let mut srvs: [Option<ID3D11ShaderResourceView>; 8] = std::array::from_fn(|_| None);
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
type Image = Vec<[f32; 4]>;
struct Chart {
    base: Image,
    normal: Image,
    class: Image,
    albedo: Image,
    old_direct: Image,
    old_ambient: Image,
    skin: Image,
}
fn chart() -> Chart {
    let (mut base, mut normal, mut class, mut albedo, mut old_direct, mut old_ambient, mut skin) = (
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );
    for i in 0..PIXELS {
        let x = i % W as usize;
        let alpha = 0.25 + (i % 9) as f32 * 0.05;
        let m = match x {
            0 => [0.; 4],
            1 => [1., 0.5, 0., 1.],
            2 => [2., 0.35, 1., 1.],
            3 => [3., 0.6, 0., 1.],
            4 => [1., 0.5, 0., 1.],
            5 => [1., 0.9, 0., 1.],
            _ => [3., 0.8, 0., 1.],
        };
        let a = if x == 2 {
            [0.75, 0.5, 0.25, 0.]
        } else {
            [0.65, 0.4, 0.3, 0.]
        };
        let od = if x == 4 {
            [1., 0.15, 0.1, 0.]
        } else {
            [0.2, 0.15, 0.1, 0.]
        };
        let oa = [0.1, 0.1, 0.1, 0.];
        let b = if x == 0 {
            [-0., f32::from_bits(1), 0.35, alpha]
        } else {
            [0.45, 0.4, 0.35, alpha]
        };
        base.push(b);
        normal.push([0., 0., -1., 1.]);
        class.push(m);
        albedo.push(a);
        old_direct.push(od);
        old_ambient.push(oa);
        skin.push(if x == 3 || x == 6 {
            [0.8, 0.4, 0.2, 0.6]
        } else {
            [0.; 4]
        });
    }
    Chart {
        base,
        normal,
        class,
        albedo,
        old_direct,
        old_ambient,
        skin,
    }
}
const DIRECT_LIGHT: [f32; 3] = [1.25, 0.75, 0.5];
const AMBIENT_LIGHT: [f32; 3] = [0.3, 0.5, 0.75];
const STRENGTH: f32 = 0.8;
fn constants(reverse: bool) -> [u8; MATERIAL_CONSTANT_BYTES] {
    let light = if reverse { 1f32 } else { -1f32 };
    let words = [
        NEAR.to_bits(),
        FAR.to_bits(),
        TAN[0].to_bits(),
        TAN[1].to_bits(),
        0,
        0,
        light.to_bits(),
        STRENGTH.to_bits(),
        DIRECT_LIGHT[0].to_bits(),
        DIRECT_LIGHT[1].to_bits(),
        DIRECT_LIGHT[2].to_bits(),
        0,
        AMBIENT_LIGHT[0].to_bits(),
        AMBIENT_LIGHT[1].to_bits(),
        AMBIENT_LIGHT[2].to_bits(),
        0,
        W,
        H,
        0,
        0,
    ];
    let mut bytes = [0; MATERIAL_CONSTANT_BYTES];
    for (dst, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *dst = word.to_le_bytes();
    }
    bytes
}
fn material_preset(enabled: bool) -> gge_presets::Preset {
    let v2 = gge_presets::Preset::builtin(gge_presets::BuiltinProfile::Natural).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&v2.to_json().unwrap()).unwrap();
    json["master_enabled"] = serde_json::json!(true);
    json["effects"]["materials"]["enabled"] = serde_json::json!(enabled);
    gge_presets::Preset::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
}
fn material_frame(
    epoch: GraphEpoch,
    submission: u64,
    reverse: bool,
) -> gge_shader_pack::material::Frame {
    use gge_shader_pack::{ao, material};
    let n = NonZeroU64::new(submission).unwrap();
    let stamp = ao::Stamp {
        generation: NonZeroU64::new(epoch.resource_generation).unwrap(),
        frame: n,
        submission: n,
    };
    let geometry = ao::Frame {
        stamp,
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
    };
    material::Frame {
        geometry,
        strength: STRENGTH,
        light: material::Light {
            to_light: [0., 0., if reverse { 1. } else { -1. }],
            direct: DIRECT_LIGHT,
            ambient: AMBIENT_LIGHT,
        },
    }
}
fn material_proofs(
    frame: gge_shader_pack::material::Frame,
    inputs: [&Input; 8],
) -> gge_shader_pack::material::Inputs {
    use gge_shader_pack::{ao, material};
    let stamp = frame.geometry.stamp;
    let proven = |i: usize, role, format| material::Proven {
        stamp,
        role,
        view: ao::View {
            resource: NonZeroU64::new(id(&inputs[i].texture) as u64).unwrap(),
            format,
            extent: [W, H],
            samples: 1,
            mip: 0,
            slice: 0,
        },
    };
    use ao::Format::{DepthR32Float as D, Float4 as F};
    use material::Role as R;
    material::Inputs {
        original: proven(0, R::Original, F),
        depth: proven(1, R::Depth, D),
        normal: proven(2, R::Normal, F),
        material: proven(3, R::Material, F),
        albedo: proven(4, R::Albedo, F),
        old_direct: proven(5, R::OldDirect, F),
        old_ambient: proven(6, R::OldAmbient, F),
        skin: proven(7, R::Skin, F),
    }
}
fn mapped_material(
    planner: &mut gge_shader_pack::material::Planner,
    preset: &gge_presets::Preset,
    epoch: GraphEpoch,
    submission: u64,
    reverse: bool,
    inputs: Option<[&Input; 8]>,
) -> gge_shader_pack::material::Action {
    let frame = material_frame(epoch, submission, reverse);
    let proofs = inputs.map(|inputs| material_proofs(frame, inputs));
    gge_test_harness::owned_surface_intent::materials(planner, preset, frame, proofs).unwrap()
}
fn close(actual: [f32; 4], expected: [f64; 4], tol: f64) {
    for (k, (a, b)) in actual.into_iter().zip(expected).enumerate() {
        assert!(
            a.is_finite() && (f64::from(a) - b).abs() <= tol,
            "field {k}: {a:?} vs {b:?}"
        );
    }
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
fn unit(v: [f64; 3]) -> [f64; 3] {
    let length = dot(v, v).sqrt();
    v.map(|x| x / length)
}
// Independent f64 GGX/Smith/Schlick and known half-area skin surrogate. The
// chart is fully authored: no inferred class, normals, lighting or game.
fn oracle(i: usize, c: &Chart, reverse: bool) -> [[f64; 4]; 4] {
    let x = i % W as usize;
    let y = i / W as usize;
    let original = c.base[i].map(f64::from);
    if x == 0 || x == 4 {
        return [original, [0.; 4], [0.; 4], [0.; 4]];
    }
    let m = c.class[i].map(f64::from);
    let albedo = c.albedo[i].map(f64::from);
    let skin = c.skin[i].map(f64::from);
    let normal = [0., 0., -1.];
    let view = unit([
        -(2. * (x as f64 + 0.5) / f64::from(W) - 1.) * f64::from(TAN[0]),
        -(1. - 2. * (y as f64 + 0.5) / f64::from(H)) * f64::from(TAN[1]),
        -1.,
    ]);
    let light = [0., 0., if reverse { 1. } else { -1. }];
    let nv = dot(normal, view).min(1.);
    let nl = dot(normal, light).clamp(-1., 1.);
    let a2 = m[1].powi(4);
    let mut distribution = 0.;
    let mut geometry = 0.;
    let mut vh = 1.;
    let half: [f64; 3] = std::array::from_fn(|k| view[k] + light[k]);
    if nl > 0. && dot(half, half).sqrt() > 1e-9 {
        let h = unit(half);
        let nh = dot(normal, h).clamp(0., 1.);
        vh = dot(view, h).clamp(0., 1.);
        distribution = a2 / (std::f64::consts::PI * (nh * nh * (a2 - 1.) + 1.).powi(2));
        let smith = |v: f64| 2. * v / (v + (a2 + (1. - a2) * v * v).sqrt());
        geometry = smith(nv) * smith(nl);
    }
    let fraction = if m[0] == 3. { skin[3] } else { 0. };
    let mut target_d = [0.; 4];
    let mut target_a = [0.; 4];
    let mut out = original;
    for k in 0..3 {
        let f0 = 0.04 + (albedo[k] - 0.04) * m[2];
        let fresnel = f0 + (1. - f0) * (1. - vh).powi(5);
        let kd = (1. - m[2]) * (1. - fresnel);
        let mut diffuse = kd * albedo[k] / std::f64::consts::PI;
        diffuse *= if m[0] == 3. {
            (1. - fraction) * nl.max(0.) + 0.5 * fraction * skin[k] * nl.abs()
        } else {
            nl.max(0.)
        };
        let spec = if nl > 0. {
            distribution * geometry * fresnel / (4. * nv)
        } else {
            0.
        };
        target_d[k] = ((diffuse + spec) * f64::from(DIRECT_LIGHT[k])).clamp(0., 64.);
        target_a[k] = ((1. - m[2]) * (1. - f0) * albedo[k] / std::f64::consts::PI
            * ((1. - fraction) + 0.5 * fraction * skin[k])
            * f64::from(AMBIENT_LIGHT[k]))
        .clamp(0., 64.);
        out[k] = (original[k]
            + f64::from(STRENGTH)
                * (target_d[k] + target_a[k]
                    - f64::from(c.old_direct[i][k])
                    - f64::from(c.old_ambient[i][k])))
        .clamp(0., 64.);
    }
    [out, target_d, target_a, [m[0], nl, nv, 1.]]
}
fn observations(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    a: &OwnedResources,
    ts: [Ticket; 4],
) -> [Image; 4] {
    ts.map(|t| four(d, c, texture(a, t)))
}
fn check_observations(actual: &[Image; 4], chart: &Chart, reverse: bool) {
    let mut positive = [0; 3];
    for i in 0..PIXELS {
        let x = i % W as usize;
        let expected = oracle(i, chart, reverse);
        for (lane, image) in actual.iter().enumerate() {
            close(image[i], expected[lane], 4e-4);
        }
        assert_eq!(actual[0][i][3].to_bits(), chart.base[i][3].to_bits());
        if x == 0 || x == 4 {
            assert_eq!(
                actual[0][i].map(f32::to_bits),
                chart.base[i].map(f32::to_bits)
            );
            assert_eq!(actual[1][i], [0.; 4]);
            assert_eq!(actual[2][i], [0.; 4]);
            assert_eq!(actual[3][i], [0.; 4]);
        } else {
            let cls = chart.class[i][0] as usize;
            assert_eq!(actual[3][i][0], cls as f32);
            assert_eq!(actual[3][i][3], 1.);
            if actual[1][i][..3].iter().any(|&v| v > 0.) {
                positive[cls - 1] += 1;
            }
        }
    }
    if reverse {
        assert_eq!((positive[0], positive[1]), (0, 0));
        assert!(
            positive[2] > 0,
            "actual qualified reverse-light skin-only thin response"
        );
    } else {
        assert!(
            positive.into_iter().all(|n| n > 0),
            "actual all three owned material classes direct response"
        );
    }
}
#[test]
fn actual_owned_material_graph_stamped_controls_native_inputs_and_original_off() {
    let old = run_material_profile(false);
    run_clear_coat(&old);
    skin_diffusion::run();
    spotlight::run();
}
#[test]
fn actual_profiled_material_graph_current_native_pixels_and_markers() {
    let _ = run_material_profile(true);
}
fn run_material_profile(profiled: bool) -> [Image; 4] {
    let (d, c) = device();
    let (foreign_d, foreign_context) = device();
    let chart = chart();
    let base = input(&d, &chart.base);
    let native_depth = (1. - NEAR / 4.) / (1. - NEAR / FAR);
    let depth = depth_input(&d, &c, native_depth);
    let normal = input(&d, &chart.normal);
    let class = input(&d, &chart.class);
    let albedo = input(&d, &chart.albedo);
    let old_direct = input(&d, &chart.old_direct);
    let old_ambient = input(&d, &chart.old_ambient);
    let skin = input(&d, &chart.skin);
    let inputs = [
        &base,
        &depth,
        &normal,
        &class,
        &albedo,
        &old_direct,
        &old_ambient,
        &skin,
    ];
    let host_pixels = vec![[0.25, 0.5, 0.75, 1.]; PIXELS];
    let host = input(&d, &host_pixels);
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let storage = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let Configured::Allocated(set) = arena.configure(&[storage; 4]).unwrap() else {
        panic!()
    };
    let ts = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let epoch = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let shader = compute(
        &d,
        SOURCE,
        s!("CSMaterialLighting"),
        &[
            "Original",
            "DeviceDepth",
            "WorldNormal",
            "OwnedMaterial",
            "OwnedAlbedo",
            "OwnedOldDirect",
            "OwnedOldAmbient",
            "OwnedSkinProfile",
        ],
        &[
            "MaterialColor",
            "DirectTarget",
            "AmbientTarget",
            "Diagnostic",
        ],
        Some(80),
    );
    assert!(matches!(
        unsafe { MaterialConstants::new(&c, epoch, [0, H]) },
        Err(MaterialControlError::InvalidExtent)
    ));
    let controls = unsafe { MaterialConstants::new(&c, epoch, [W, H]) }.unwrap();
    let foreign_controls =
        unsafe { MaterialConstants::new(&foreign_context, epoch, [W, H]) }.unwrap();
    let recipe = |constants| {
        PassRecipe::MaterialLighting(MaterialRecipe {
            plan: ON,
            pass: PassId(10),
            shader: &shader,
            constants,
        })
    };
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &[recipe(&foreign_controls)]) },
        Err(GraphError::InvalidRecipe(ON, PassId(10)))
    ));
    let generic = PassRecipe::Compute(ComputeRecipe {
        plan: ON,
        pass: PassId(10),
        shader: &shader,
        classes: &[],
        constants: &[],
        samplers: &[],
        threads: [8, 8],
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &[generic]) },
        Err(GraphError::InvalidRecipe(ON, PassId(10)))
    ));
    let mut graph =
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &[recipe(&controls)]) }.unwrap();
    let mut profile = profiled
        .then(|| unsafe { native_profile_support::Witness::new(&graph, &[OFF, ON], &[(10, 0)]) });
    unsafe {
        c.CSSetShader(&shader, None);
        let old: [Option<ID3D11ShaderResourceView>; 8] =
            std::array::from_fn(|_| Some(host.srv.clone()));
        c.CSSetShaderResources(0, Some(&old));
        c.PSSetShaderResources(127, Some(&[Some(host.srv.clone())]));
    }
    let before = state(&c);
    let high = || {
        let mut old = [None];
        unsafe {
            c.PSGetShaderResources(127, Some(&mut old));
        }
        old[0].as_ref().map(id)
    };
    let high_before = high();
    assert_eq!(high_before, Some(id(&host.srv)));
    // Initialize the owned native targets with an actual poison color. Refused
    // controls and binding attempts must not mutate these or any host state.
    for ticket in ts {
        let view = arena.view(ticket).unwrap();
        let NativeView::Texture { uav: Some(uav), .. } = view.native else {
            panic!()
        };
        unsafe {
            c.ClearUnorderedAccessViewFloat(uav, &[17., 18., 19., 0.25]);
        }
    }
    let poison = observations(&d, &c, &arena, ts);
    let native1 = bindings(graph.plan(ON).unwrap(), epoch, 1, inputs, ts);
    if let Some(p) = profile.as_mut() {
        unsafe {
            p.refuse(
                &mut graph,
                ON,
                epoch,
                1,
                Some(&arena),
                &native1,
                GraphError::StaleMaterialControls(ON),
            )
        }
    } else {
        assert!(matches!(
            unsafe { graph.execute_frame(ON, epoch, 1, Some(&arena), &native1) },
            Err(GraphError::StaleMaterialControls(ON))
        ));
    }
    let mut malformed = constants(false);
    malformed[64..68].copy_from_slice(&(W + 1).to_le_bytes());
    assert_eq!(
        unsafe { controls.update(&c, epoch, 1, &malformed) },
        Err(MaterialControlError::InvalidControls)
    );
    assert!(matches!(
        unsafe { graph.execute_frame(ON, epoch, 1, Some(&arena), &native1) },
        Err(GraphError::StaleMaterialControls(ON))
    ));
    assert_eq!(observations(&d, &c, &arena, ts), poison);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
    assert_eq!(state(&c), before);
    use gge_shader_pack::material::{Action, Planner};
    let requested = material_preset(true);
    let mut planner = Planner::default();
    let Action::Apply(forward_work) =
        mapped_material(&mut planner, &requested, epoch, 2, false, Some(inputs))
    else {
        panic!("qualified active G10")
    };
    assert_eq!(forward_work.constants(), constants(false));
    unsafe { controls.update(&c, epoch, 2, &forward_work.constants()) }.unwrap();
    let native3 = bindings(graph.plan(ON).unwrap(), epoch, 3, inputs, ts);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, epoch, 3, Some(&arena), &native3) },
        Err(GraphError::StaleMaterialControls(ON))
    ));
    let mut wrong = bindings(graph.plan(ON).unwrap(), epoch, 2, inputs, ts);
    wrong
        .iter_mut()
        .find(|r| r.id == ResourceId(6))
        .unwrap()
        .source = Source::Input {
        texture: &old_direct.texture,
        srv: &old_direct.srv,
        producer_epoch: epoch,
        producer_submission: 2,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(ON, epoch, 2, Some(&arena), &wrong) },
        Err(GraphError::Logical(ExecutionError::Aliased(_, _)))
    ));
    let mut wrong = bindings(graph.plan(ON).unwrap(), epoch, 2, inputs, ts);
    wrong
        .iter_mut()
        .find(|r| r.id == ResourceId(5))
        .unwrap()
        .source = Source::Input {
        texture: &old_direct.texture,
        srv: &old_direct.srv,
        producer_epoch: epoch,
        producer_submission: 1,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(ON, epoch, 2, Some(&arena), &wrong) },
        Err(GraphError::ForeignEpoch(ResourceId(5)))
    ));
    assert_eq!(observations(&d, &c, &arena, ts), poison);
    assert_eq!(state(&c), before);
    assert_eq!(high(), high_before);
    let native = bindings(graph.plan(ON).unwrap(), epoch, 2, inputs, ts);
    let witnessed = unsafe {
        native_profile_support::execute(
            &mut graph,
            ON,
            epoch,
            2,
            Some(&arena),
            &native,
            &d,
            &c,
            profile.as_mut(),
        )
    };
    let receipt = witnessed.native();
    assert_eq!(receipt.logical().submission(), 2);
    assert!(!receipt.logical().bypass());
    assert_eq!(receipt.exports().len(), 1);
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(texture(&arena, ts[0]))
    );
    let forward = observations(&d, &c, &arena, ts);
    check_observations(&forward, &chart, false);
    planner.commit(forward_work).unwrap();
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (1, 0));
    assert_eq!(state(&c), before);
    assert_eq!(high(), high_before);
    // Actual second native device context does not rebind the private control.
    assert_eq!(
        unsafe { controls.update(&foreign_context, epoch, 3, &constants(true)) },
        Err(MaterialControlError::ForeignContext)
    );
    assert!(matches!(
        unsafe { graph.execute_frame(ON, epoch, 3, Some(&arena), &native3) },
        Err(GraphError::StaleMaterialControls(ON))
    ));
    assert_eq!(observations(&d, &c, &arena, ts), forward);
    let Action::Apply(reverse_work) =
        mapped_material(&mut planner, &requested, epoch, 3, true, Some(inputs))
    else {
        panic!("qualified active G10")
    };
    assert_eq!(reverse_work.constants(), constants(true));
    unsafe { controls.update(&c, epoch, 3, &reverse_work.constants()) }.unwrap();
    let witnessed = unsafe {
        native_profile_support::execute(
            &mut graph,
            ON,
            epoch,
            3,
            Some(&arena),
            &native3,
            &d,
            &c,
            profile.as_mut(),
        )
    };
    let receipt = witnessed.native();
    assert_eq!(receipt.logical().submission(), 3);
    let reverse = observations(&d, &c, &arena, ts);
    check_observations(&reverse, &chart, true);
    planner.commit(reverse_work).unwrap();
    assert_ne!(reverse[0], forward[0]);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    assert_eq!(state(&c), before);
    assert_eq!(high(), high_before);
    assert_eq!(
        unsafe { controls.update(&c, epoch, 3, &constants(true)) },
        Err(MaterialControlError::StaleSubmission)
    );
    let mut zero = constants(false);
    zero[28..32].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(
        unsafe { controls.update(&c, epoch, 4, &zero) },
        Err(MaterialControlError::InvalidControls)
    );
    let native4 = bindings(graph.plan(ON).unwrap(), epoch, 4, inputs, ts);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, epoch, 4, Some(&arena), &native4) },
        Err(GraphError::StaleMaterialControls(ON))
    ));
    assert_eq!(
        mapped_material(&mut planner, &material_preset(false), epoch, 4, false, None),
        Action::Original
    );
    assert!(planner.committed().is_none());
    let off = bindings(graph.plan(OFF).unwrap(), epoch, 4, inputs, ts);
    let witnessed = unsafe {
        native_profile_support::execute(
            &mut graph,
            OFF,
            epoch,
            4,
            None,
            &off,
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
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    assert_eq!(observations(&d, &c, &arena, ts), reverse);
    assert_eq!(state(&c), before);
    assert_eq!(high(), high_before);
    let mut tiny = constants(false);
    tiny[32..36].copy_from_slice(&0x80000001u32.to_le_bytes());
    assert_eq!(
        unsafe { controls.update(&c, epoch, 5, &tiny) },
        Err(MaterialControlError::InvalidControls)
    );
    let native5 = bindings(graph.plan(ON).unwrap(), epoch, 5, inputs, ts);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, epoch, 5, Some(&arena), &native5) },
        Err(GraphError::StaleMaterialControls(ON))
    ));
    assert_eq!(observations(&d, &c, &arena, ts), reverse);
    for (input, pixels) in [
        &base,
        &normal,
        &class,
        &albedo,
        &old_direct,
        &old_ambient,
        &skin,
    ]
    .into_iter()
    .zip([
        &chart.base,
        &chart.normal,
        &chart.class,
        &chart.albedo,
        &chart.old_direct,
        &chart.old_ambient,
        &chart.skin,
    ]) {
        assert_eq!(
            four(&d, &c, &input.texture)
                .iter()
                .map(|p| p.map(f32::to_bits))
                .collect::<Vec<_>>(),
            pixels
                .iter()
                .map(|p| p.map(f32::to_bits))
                .collect::<Vec<_>>()
        );
    }
    assert!(
        read_floats(&d, &c, &depth.texture, 1)
            .into_iter()
            .all(|v| v.to_bits() == native_depth.to_bits())
    );
    assert_eq!(four(&d, &c, &host.texture), host_pixels);
    assert_eq!(state(&c), before);
    assert_eq!(high(), high_before);
    drop(graph);
    // Genuine OFF-only variant does not need a material CB or optional arena.
    let mut off_only =
        unsafe { GraphExecutor::attach_mixed(&c, epoch, vec![plan(OFF)], &[]) }.unwrap();
    let off = bindings(off_only.plan(OFF).unwrap(), epoch, 1, inputs, ts);
    let receipt = unsafe { off_only.execute_frame(OFF, epoch, 1, None, &off) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!(
        (off_only.issued_dispatches(), off_only.issued_draws()),
        (0, 0)
    );
    assert_eq!(state(&c), before);
    drop(foreign_d);
    if let Some(p) = profile.as_mut() {
        assert_eq!(p.pending(), 0);
        p.finish();
    }
    forward
}

fn run_clear_coat(old: &[Image; 4]) {
    use gge_shader_pack::{ao, material};
    let (d, c) = device();
    let chart = chart();
    let base = input(&d, &chart.base);
    let native_depth = (1. - NEAR / 4.) / (1. - NEAR / FAR);
    let depth = depth_input(&d, &c, native_depth);
    let normal = input(&d, &chart.normal);
    let class = input(&d, &chart.class);
    let albedo = input(&d, &chart.albedo);
    let old_direct = input(&d, &chart.old_direct);
    let old_ambient = input(&d, &chart.old_ambient);
    let skin = input(&d, &chart.skin);
    let inputs = [
        &base,
        &depth,
        &normal,
        &class,
        &albedo,
        &old_direct,
        &old_ambient,
        &skin,
    ];
    let coat_pixels: Image = (0..PIXELS)
        .map(|i| match (i % W as usize, i / W as usize) {
            (1, 0) => [0.5, 0.3, 0., 1.],
            (1, 1) => [1., 0.3, 0., 1.],
            (2, 0) => [1., 0.35, 0., 1.],
            (2, 1) => [0.5, 0.6, 0., 1.],
            (5, 0) => [1., 0.2, 0., 1.],
            (5, 1) => [f32::from_bits(1), 0.5, 0., 1.],
            (3, 0) => [1., 0.3, 0., 1.],
            (6, 0) => [1., 0.3, 1., 1.],
            _ => [0.; 4],
        })
        .collect();
    let coat = input(&d, &coat_pixels);
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let storage = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let Configured::Allocated(set) = arena.configure(&[storage; 4]).unwrap() else {
        panic!()
    };
    let ts = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let epoch = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let shader_bytes = compile_native(COAT_SOURCE, s!("CSMaterialClearCoat"), s!("cs_5_0"));
    let shader = compute_bytes(
        &d,
        &shader_bytes,
        &[
            "Original",
            "DeviceDepth",
            "WorldNormal",
            "OwnedMaterial",
            "OwnedAlbedo",
            "OwnedOldDirect",
            "OwnedOldAmbient",
            "OwnedSkinProfile",
            "OwnedClearCoat",
        ],
        &[
            "MaterialColor",
            "DirectTarget",
            "AmbientTarget",
            "Diagnostic",
        ],
        Some(80),
    );
    let controls = unsafe { MaterialConstants::new(&c, epoch, [W, H]) }.unwrap();
    let recipe = PassRecipe::MaterialClearCoat(MaterialClearCoatRecipe {
        plan: ON,
        pass: PassId(10),
        shader: &shader,
        constants: &controls,
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, epoch, plans(), &[recipe]) },
        Err(GraphError::InvalidRecipe(ON, PassId(10)))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(
            &c,
            epoch,
            vec![material_plan(OFF, true), material_plan(ON, true)],
            &[recipe],
        )
    }
    .unwrap();
    assert!(matches!(
        unsafe { graph.create_profiler(&[ON], 2) },
        Err(ProfileError::UnsupportedRecipe(ON, PassId(10)))
    ));
    let make = |submission, reverse| {
        let f = material_frame(epoch, submission, reverse);
        let b = material_proofs(f, inputs);
        let proof = material::Proven {
            stamp: f.geometry.stamp,
            role: material::Role::ClearCoat,
            view: ao::View {
                resource: NonZeroU64::new(id(&coat.texture) as u64).unwrap(),
                format: ao::Format::Float4,
                extent: [W, H],
                samples: 1,
                mip: 0,
                slice: 0,
            },
        };
        (
            f,
            material::CoatInputs {
                base: b,
                coat: proof,
            },
        )
    };
    let requested = material_preset(true);
    let mut planner = material::CoatPlanner::default();
    let (f, mut bad) = make(1, false);
    bad.coat.view.resource = bad.base.skin.view.resource;
    assert_eq!(
        planner.plan(true, f, Some(bad)),
        Err(material::Error::Aliased)
    );
    let (f, proof) = make(2, false);
    let material::CoatAction::Apply(work) =
        gge_test_harness::owned_surface_intent::material_clear_coat(
            &mut planner,
            &requested,
            f,
            Some(proof),
        )
        .unwrap()
    else {
        panic!()
    };
    let native = |graph: &GraphExecutor<'_>, submission| {
        bindings_with_coat(
            graph.plan(ON).unwrap(),
            epoch,
            submission,
            inputs,
            ts,
            Some(&coat),
        )
    };
    let b2 = native(&graph, 2);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, epoch, 2, Some(&arena), &b2) },
        Err(GraphError::StaleMaterialControls(ON))
    ));
    unsafe { controls.update(&c, epoch, 2, &work.constants()) }.unwrap();
    let mut bad = native(&graph, 2);
    bad.iter_mut()
        .find(|r| r.id == ResourceId(12))
        .unwrap()
        .source = Source::Input {
        texture: &skin.texture,
        srv: &skin.srv,
        producer_epoch: epoch,
        producer_submission: 2,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(ON, epoch, 2, Some(&arena), &bad) },
        Err(GraphError::Logical(ExecutionError::Aliased(_, _)))
    ));
    let mut stale = native(&graph, 2);
    stale
        .iter_mut()
        .find(|r| r.id == ResourceId(12))
        .unwrap()
        .source = Source::Input {
        texture: &coat.texture,
        srv: &coat.srv,
        producer_epoch: epoch,
        producer_submission: 1,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(ON, epoch, 2, Some(&arena), &stale) },
        Err(GraphError::ForeignEpoch(ResourceId(12)))
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
    // Preserve the newly touched native slot, independently of the old eight.
    unsafe {
        c.CSSetShaderResources(8, Some(&[Some(base.srv.clone())]));
    }
    let slot = || {
        let mut s = [None];
        unsafe {
            c.CSGetShaderResources(8, Some(&mut s));
        }
        s[0].as_ref().map(id)
    };
    let before = slot();
    let actual_coat = four(&d, &c, &coat.texture);
    assert_eq!(
        actual_coat
            .iter()
            .map(|p| p.map(f32::to_bits))
            .collect::<Vec<_>>(),
        coat_pixels
            .iter()
            .map(|p| p.map(f32::to_bits))
            .collect::<Vec<_>>()
    );
    let fields = [
        &base,
        &normal,
        &class,
        &albedo,
        &old_direct,
        &old_ambient,
        &skin,
    ]
    .map(|t| four(&d, &c, &t.texture));
    let actual_depth = read_floats(&d, &c, &depth.texture, 1);
    let receipt = unsafe { graph.execute_frame(ON, epoch, 2, Some(&arena), &b2) }.unwrap();
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(texture(&arena, ts[0]))
    );
    let forward = observations(&d, &c, &arena, ts);
    planner.commit(work).unwrap();
    let mut changed = 0;
    for i in 0..PIXELS {
        let pixel = material::Pixel {
            base: fields[0][i],
            depth: actual_depth[i],
            normal: fields[1][i],
            material: fields[2][i],
            albedo: fields[3][i],
            old_direct: fields[4][i],
            old_ambient: fields[5][i],
            skin: fields[6][i],
        };
        let expected =
            material::evaluate_coat(work, [i as u32 % W, i as u32 / W], pixel, actual_coat[i])
                .unwrap();
        for (lane, wanted) in [
            expected.color,
            expected.direct,
            expected.ambient,
            expected.diagnostic,
        ]
        .into_iter()
        .enumerate()
        {
            close(forward[lane][i], wanted, 4e-4);
        }
        assert_eq!(forward[0][i][3].to_bits(), pixel.base[3].to_bits());
        if actual_coat[i]
            .into_iter()
            .all(|v| v.to_bits() & 0x7fff_ffff == 0)
        {
            for lane in 0..4 {
                assert_eq!(
                    forward[lane][i].map(f32::to_bits),
                    old[lane][i].map(f32::to_bits),
                    "zero coat must equal old native shader"
                );
            }
        } else if expected.diagnostic[3] == 0. {
            assert_eq!(
                forward[0][i].map(f32::to_bits),
                pixel.base.map(f32::to_bits)
            );
            for lane in &forward[1..] {
                assert_eq!(lane[i], [0.; 4]);
            }
        } else {
            assert_ne!(
                forward[1][i], old[1][i],
                "real coat lobe must change the native direct response"
            );
            changed += 1;
            if pixel.material[0] == 2. {
                assert_eq!(forward[2][i], [0.; 4]);
            }
        }
    }
    assert_eq!(changed, 5);
    assert_eq!(slot(), before);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (1, 0));
    let (f, _) = make(3, false);
    assert_eq!(
        gge_test_harness::owned_surface_intent::material_clear_coat(
            &mut planner,
            &material_preset(false),
            f,
            None
        ),
        Ok(material::CoatAction::Original)
    );
    let off = bindings_with_coat(graph.plan(OFF).unwrap(), epoch, 3, inputs, ts, None);
    let receipt = unsafe { graph.execute_frame(OFF, epoch, 3, None, &off) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&inputs[0].texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (1, 0));
    assert!(planner.committed().is_none());
    assert_eq!(observations(&d, &c, &arena, ts), forward);
    assert_eq!(slot(), before);

    // Reuse the same actually compiled native bytes to exercise the distinct
    // bundle verifier, exact reflection, actual owner CLI consumer and OFF.
    // The test bundle is temporary development evidence, not an FXC release.
    let bundle = tempfile::tempdir().unwrap();
    let path = bundle.path();
    std::fs::write(path.join("material_clear_coat_cs.dxbc"), &shader_bytes).unwrap();
    let manifest =
        gge_shader_pack::offline_manifest(path, gge_shader_pack::Layout::MaterialClearCoatOwnedLab)
            .unwrap();
    std::fs::write(path.join("manifest.json"), manifest).unwrap();
    assert!(gge_shader_pack::verify_material_owned_bundle(path).is_err());
    let args = |enabled| {
        vec![
            std::ffi::OsString::from("--warp"),
            "--preset-json".into(),
            String::from_utf8(material_preset(enabled).to_json().unwrap())
                .unwrap()
                .into(),
            "--material-clear-coat-bundle".into(),
            path.as_os_str().to_owned(),
            "--inspect".into(),
        ]
    };
    let mut conflicting = args(true);
    conflicting.extend([
        std::ffi::OsString::from("--material-bundle"),
        path.as_os_str().to_owned(),
    ]);
    assert!(material_example::run_cli(conflicting.into_iter()).is_err());
    material_example::run_cli(args(true).into_iter()).unwrap();
    // OFF must not even open an intentionally missing optional bundle.
    let mut disabled = args(false);
    disabled[4] = path.join("not-present").into_os_string();
    material_example::run_cli(disabled.into_iter()).unwrap();
}
