#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual owned G09 native graph. Exact Graphics source compiled in Windows
//! test-only FXC; genuine separate native D32 surface/background source chart, independent f64
//! visible-plane optical oracle. No real Legacy/effect/FPS/physical claim.
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{
    graph_executor::{
        ComputeRecipe, GraphError, GraphExecutor, NativeBinding, PassRecipe, ProfileError, Source,
        WATER_CONSTANT_BYTES, WaterConstants, WaterControlError, WaterDetailFoamRecipe,
        WaterRecipe,
    },
    resources::{
        ArenaError, Configured, NativeView, OwnedResources, ResourceDesc, ResourceSet,
        TextureFormat, TextureRole,
    },
};
use std::{ffi::CStr, num::NonZeroU64};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{Fxc::*, *},
            Direct3D11::*,
            Dxgi::{
                Common::*, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice,
            },
        },
    },
    core::{IUnknown, Interface, s},
};
#[path = "water_graph/medium.rs"]
mod medium;
#[path = "water_graph/puddle.rs"]
mod puddle_fixture;
const W: u32 = 32;
const H: u32 = 24;
const EXTENT: [u32; 2] = [W, H];
const COUNT: usize = (W * H) as usize;
const OFF: PlanId = PlanId(0);
const ON: PlanId = PlanId(1);
const PASS: PassId = PassId(10);
const HLSL: &[u8] = include_bytes!("../../../shaders/water/water_wetness_cs.hlsl");
const DETAIL_HLSL: &[u8] = include_bytes!("../../../shaders/water/water_detail_foam_cs.hlsl");
const NEAR: f32 = 0.5;
const FAR: f32 = 20.;
const TAN: [f32; 2] = [0.72, 0.54];
const MAX_DISTANCE: f32 = 10.;
const THICKNESS: f32 = 0.35;
const ABSORPTION: [f32; 3] = [0.18, 0.08, 0.035];
const SUN_DIRECTION: [f32; 3] = [0., 0.8, -0.6];
const SUN: [f32; 3] = [2., 1.5, 1.];
fn shape(domain: Domain) -> Shape {
    Shape {
        width: W,
        height: H,
        samples: 1,
        format: if matches!(
            domain,
            Domain::WaterSurfaceDepth | Domain::WaterBackgroundDepth
        ) {
            Format::R32DepthFamily
        } else {
            Format::Rgba32Float
        },
        domain,
    }
}
#[derive(Clone, Copy)]
enum Mutation {
    None,
    SwapDepthRoles,
    SwapNormalRoles,
    SwapHitRoles,
    ExternalOutput,
}
fn plan(id: PlanId, mutation: Mutation) -> CheckedExecutionPlan {
    water_plan(id, mutation, false)
}
fn water_plan(id: PlanId, mutation: Mutation, detailed: bool) -> CheckedExecutionPlan {
    let mut resources = [
        Domain::SceneLinearRec709,
        Domain::WaterSurfaceDepth,
        Domain::WaterSurfaceNormal,
        Domain::WaterMaterial,
        Domain::WaterDiffuseComponent,
        Domain::WaterBackgroundDepth,
        Domain::WaterBackgroundNormal,
        Domain::WaterBackgroundColor,
        Domain::SceneLinearRec709,
        Domain::WaterReflectionHit,
        Domain::WaterTransmissionHit,
        Domain::WaterDiagnostic,
    ]
    .map(shape)
    .into_iter()
    .enumerate()
    .map(|(i, shape)| Resource {
        id: ResourceId(i as u16),
        shape,
        storage: if i < 8 {
            Storage::Input {
                backing: i as u64 + 11,
            }
        } else {
            Storage::Retained
        },
    })
    .collect::<Vec<_>>();
    if matches!(mutation, Mutation::ExternalOutput) {
        resources[8].storage = Storage::ExternalOutput { backing: 90 };
    }
    let mut reads = resources[..8]
        .iter()
        .map(|r| Port {
            id: r.id,
            expected: r.shape,
        })
        .collect::<Vec<_>>();
    if detailed {
        let shape = shape(Domain::WaterDetailFoam);
        resources.push(Resource {
            id: ResourceId(12),
            shape,
            storage: Storage::Input { backing: 23 },
        });
        reads.push(Port {
            id: ResourceId(12),
            expected: shape,
        });
    }
    if matches!(mutation, Mutation::SwapDepthRoles) {
        reads.swap(1, 5);
    }
    if matches!(mutation, Mutation::SwapNormalRoles) {
        reads.swap(2, 6);
    }
    let mut writes = resources[8..12]
        .iter()
        .map(|r| Port {
            id: r.id,
            expected: r.shape,
        })
        .collect::<Vec<_>>();
    if matches!(mutation, Mutation::SwapHitRoles) {
        writes.swap(1, 2);
    }
    let on = Variant::new(1).unwrap();
    let variant = if id == OFF {
        Variant::new(0).unwrap()
    } else {
        on
    };
    let passes = [Pass {
        id: PASS,
        name: "owned G09 water",
        reads: &reads,
        writes: &writes,
        after: &[],
        variants: Variants::only(on),
    }];
    let (exports, mode) = if id == OFF {
        (
            [ResourceId(0)],
            Mode::Bypass {
                original: ResourceId(0),
            },
        )
    } else {
        ([ResourceId(8)], Mode::Execute)
    };
    let compiled = compile(&resources, &passes, &exports, variant).unwrap();
    CheckedExecutionPlan::new(
        id,
        mode,
        PlanSpec {
            resources: &resources,
            passes: &passes,
            exports: &exports,
            history: &[],
            variant,
        },
        &compiled,
    )
    .unwrap()
}
fn plans() -> Vec<CheckedExecutionPlan> {
    vec![plan(OFF, Mutation::None), plan(ON, Mutation::None)]
}
fn epoch(generation: u64) -> GraphEpoch {
    GraphEpoch {
        device_owner: 7,
        device_generation: 1,
        resource_generation: generation,
    }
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
    let dxgi: IDXGIDevice = d.cast().unwrap();
    let actual: IDXGIAdapter1 = unsafe { dxgi.GetAdapter().unwrap().cast().unwrap() };
    assert_ne!(
        unsafe { actual.GetDesc1().unwrap() }.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32,
        0
    );
    assert_eq!(unsafe { d.GetFeatureLevel() }, D3D_FEATURE_LEVEL_11_0);
    (d, c.unwrap())
}
fn shader(d: &ID3D11Device) -> ID3D11ComputeShader {
    shader_for(d, false)
}
fn shader_for(d: &ID3D11Device, detailed: bool) -> ID3D11ComputeShader {
    let source = if detailed { DETAIL_HLSL } else { HLSL };
    let entry = if detailed {
        s!("CSWaterDetailFoam")
    } else {
        s!("CSWaterWetness")
    };
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("gge-exact-water-wetness.hlsl"),
            None,
            None::<&ID3DInclude>,
            entry,
            s!("cs_5_0"),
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
        panic!("actual FXC G09 compile {e:?} {detail:?}");
    }
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    assert!(!bytes.is_empty());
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
        (desc.Version, desc.ConstantBuffers, desc.BoundResources),
        (0x0005_0050, 1, if detailed { 14 } else { 13 })
    );
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { reflection.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        64
    );
    assert_eq!([x, y, z], [8, 8, 1]);
    let mut reads = vec![
        "Original",
        "SurfaceDepth",
        "SurfaceNormal",
        "OwnedMaterial",
        "OwnedDiffuse",
        "BackgroundDepth",
        "BackgroundNormal",
        "BackgroundColor",
    ];
    if detailed {
        reads.push("OwnedDetailFoam");
    }
    let writes = [
        "WaterColor",
        "ReflectionHit",
        "TransmissionHit",
        "Diagnostic",
    ];
    let mut seen = vec![false; reads.len() + writes.len() + 1];
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            reflection.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        assert_eq!(b.BindCount, 1);
        let name = unsafe { CStr::from_ptr(b.Name.as_ptr().cast()) }
            .to_str()
            .unwrap();
        let index = match b.Type {
            D3D_SIT_CBUFFER => {
                assert_eq!((name, b.BindPoint), ("WaterWetness", 0));
                reads.len() + writes.len()
            }
            D3D_SIT_TEXTURE => {
                let j = b.BindPoint as usize;
                assert_eq!(name, reads[j]);
                assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
                assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
                j
            }
            D3D_SIT_UAV_RWTYPED => {
                let j = b.BindPoint as usize;
                assert_eq!(name, writes[j]);
                assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
                assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
                j + reads.len()
            }
            other => panic!("unexpected actual G09 shader binding {other:?}"),
        };
        assert!(!seen[index]);
        seen[index] = true;
    }
    assert!(seen.into_iter().all(|v| v));
    let cb = unsafe { reflection.GetConstantBufferByName(s!("WaterWetness")) }.unwrap();
    let mut bd = D3D11_SHADER_BUFFER_DESC::default();
    unsafe {
        cb.GetDesc(&mut bd).unwrap();
    }
    assert_eq!((bd.Size, bd.Variables), (96, 6));
    for (i, name) in [
        s!("Projection"),
        s!("Optics"),
        s!("Absorption"),
        s!("SunDirection"),
        s!("SunRadiance"),
        s!("ExtentSteps"),
    ]
    .into_iter()
    .enumerate()
    {
        let v = unsafe { cb.GetVariableByName(name) }.unwrap();
        let mut desc = D3D11_SHADER_VARIABLE_DESC::default();
        unsafe {
            v.GetDesc(&mut desc).unwrap();
        }
        assert_eq!((desc.StartOffset, desc.Size), (i as u32 * 16, 16));
        let ty = unsafe { v.GetType().unwrap() };
        let mut td = D3D11_SHADER_TYPE_DESC::default();
        unsafe {
            ty.GetDesc(&mut td).unwrap();
        }
        assert_eq!(
            (
                td.Class,
                td.Type,
                td.Rows,
                td.Columns,
                td.Elements,
                td.Members
            ),
            (
                D3D_SVC_VECTOR,
                if i == 5 { D3D_SVT_UINT } else { D3D_SVT_FLOAT },
                1,
                4,
                0,
                0
            )
        );
    }
    let mut s = None;
    unsafe {
        d.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut s))
            .unwrap();
    }
    s.unwrap()
}

fn controls(water: f32, wetness: f32, steps: u32) -> [u8; WATER_CONSTANT_BYTES] {
    let f = [
        NEAR,
        FAR,
        TAN[0],
        TAN[1],
        MAX_DISTANCE,
        THICKNESS,
        water,
        wetness,
        ABSORPTION[0],
        ABSORPTION[1],
        ABSORPTION[2],
        0.,
        SUN_DIRECTION[0],
        SUN_DIRECTION[1],
        SUN_DIRECTION[2],
        0.,
        SUN[0],
        SUN[1],
        SUN[2],
        0.,
    ];
    let mut words = [0u32; 24];
    for (dst, v) in words[..20].iter_mut().zip(f) {
        *dst = v.to_bits();
    }
    words[20..24].copy_from_slice(&[W, H, steps, 5]);
    let mut out = [0u8; WATER_CONSTANT_BYTES];
    for (dst, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *dst = v.to_le_bytes();
    }
    out
}
fn water_preset(enabled: bool) -> gge_presets::Preset {
    let v2 = gge_presets::Preset::builtin(gge_presets::BuiltinProfile::Natural).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&v2.to_json().unwrap()).unwrap();
    json["master_enabled"] = serde_json::json!(true);
    json["effects"]["water_wetness"]["enabled"] = serde_json::json!(enabled);
    gge_presets::Preset::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
}
fn identity<T: Interface>(v: &T) -> usize {
    v.cast::<IUnknown>().unwrap().as_raw() as usize
}
struct Input {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
}
fn texture(
    d: &ID3D11Device,
    values: *const std::ffi::c_void,
    format: DXGI_FORMAT,
    bind: u32,
    pitch: u32,
) -> ID3D11Texture2D {
    let mut t = None;
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: values,
        SysMemPitch: pitch,
        SysMemSlicePitch: 0,
    };
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: W,
                Height: H,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: bind,
                ..Default::default()
            },
            Some(&data),
            Some(&mut t),
        )
        .unwrap();
    }
    t.unwrap()
}
fn color(d: &ID3D11Device, values: &[[f32; 4]; COUNT], extra: u32) -> Input {
    let t = texture(
        d,
        values.as_ptr().cast(),
        DXGI_FORMAT_R32G32B32A32_FLOAT,
        D3D11_BIND_SHADER_RESOURCE.0 as u32 | extra,
        W * 16,
    );
    let mut srv = None;
    unsafe {
        d.CreateShaderResourceView(&t, None, Some(&mut srv))
            .unwrap();
    }
    Input {
        texture: t,
        srv: srv.unwrap(),
    }
}
fn depth(d: &ID3D11Device, values: &[f32; COUNT]) -> Input {
    // Real ordinary D32-family allocation with actual typed depth-only SRV and
    // writable native DSV. Authored current owner chart, not inferred game sky.
    let t = texture(
        d,
        values.as_ptr().cast(),
        DXGI_FORMAT_R32_TYPELESS,
        (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_DEPTH_STENCIL.0) as u32,
        W * 4,
    );
    let (mut srv, mut dsv) = (None, None);
    unsafe {
        d.CreateShaderResourceView(
            &t,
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
            &t,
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
    }
    let dsv = dsv.unwrap();
    let mut desc = D3D11_DEPTH_STENCIL_VIEW_DESC::default();
    unsafe {
        dsv.GetDesc(&mut desc);
        assert_eq!(identity(&dsv.GetResource().unwrap()), identity(&t));
    }
    assert_eq!(
        (desc.Format, desc.ViewDimension, desc.Flags),
        (DXGI_FORMAT_D32_FLOAT, D3D11_DSV_DIMENSION_TEXTURE2D, 0)
    );
    Input {
        texture: t,
        srv: srv.unwrap(),
    }
}
fn read_words(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    t: &ID3D11Texture2D,
    expected: DXGI_FORMAT,
    words: u32,
) -> Vec<u32> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        t.GetDesc(&mut desc);
    }
    assert_eq!([desc.Width, desc.Height], EXTENT);
    assert_eq!(desc.Format, expected);
    let mut stage = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                ..desc
            },
            None,
            Some(&mut stage),
        )
        .unwrap();
    }
    let stage = stage.unwrap();
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        c.CopyResource(&stage, t);
        c.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut map)).unwrap();
    }
    struct Unmap<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
    impl Drop for Unmap<'_> {
        fn drop(&mut self) {
            unsafe {
                self.0.Unmap(self.1, 0);
            }
        }
    }
    let _guard = Unmap(c, &stage);
    assert!(!map.pData.is_null() && map.RowPitch >= W * words * 4);
    let mut result = Vec::new();
    for y in 0..H {
        let bytes = unsafe {
            std::slice::from_raw_parts(
                map.pData.cast::<u8>().add((y * map.RowPitch) as usize),
                (W * words * 4) as usize,
            )
        };
        result.extend(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| u32::from_le_bytes(*p)),
        );
    }
    result
}
fn read_color(d: &ID3D11Device, c: &ID3D11DeviceContext, t: &ID3D11Texture2D) -> Vec<[f32; 4]> {
    read_words(d, c, t, DXGI_FORMAT_R32G32B32A32_FLOAT, 4)
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p.map(f32::from_bits))
        .collect()
}
fn read_depth(d: &ID3D11Device, c: &ID3D11DeviceContext, t: &ID3D11Texture2D) -> Vec<f32> {
    read_words(d, c, t, DXGI_FORMAT_R32_TYPELESS, 1)
        .into_iter()
        .map(f32::from_bits)
        .collect()
}
fn exact(a: &[[f32; 4]], b: &[[f32; 4]]) {
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b) {
        assert_eq!(x.map(f32::to_bits), y.map(f32::to_bits));
    }
}
fn encoded(z: f32) -> f32 {
    FAR / (FAR - NEAR) * (1. - NEAR / z)
}
fn metric(d: f32) -> f64 {
    let n = f64::from(NEAR);
    n / (1. - f64::from(d) * (1. - n / f64::from(FAR)))
}
fn ray_xy(i: usize) -> [f64; 2] {
    [
        (2. * (f64::from((i % W as usize) as u32) + 0.5) / f64::from(W) - 1.) * f64::from(TAN[0]),
        (1. - 2. * (f64::from((i / W as usize) as u32) + 0.5) / f64::from(H)) * f64::from(TAN[1]),
    ]
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Dry,
    Unknown,
    Wet,
    Water,
    Malformed,
    InvalidBase,
}
#[derive(Clone, Copy)]
struct Pixel {
    original: [f32; 4],
    surface_depth: f32,
    surface_normal: [f32; 4],
    material: [f32; 4],
    diffuse: [f32; 4],
    background_depth: f32,
    background_normal: [f32; 4],
    background_color: [f32; 4],
    kind: Kind,
}
// Fixed-size chart payloads must be allocated directly on the heap: the
// unoptimized native test used to retain several full inline charts and
// array::map copied the entire chart by value for each of the eight SRVs.
// A boxed-slice conversion preserves the exact size without constructing a
// [T; COUNT] temporary on the test thread's stack.
fn heap_fixed<T>(items: impl ExactSizeIterator<Item = T>) -> Box<[T; COUNT]> {
    assert_eq!(items.len(), COUNT);
    items
        .collect::<Vec<_>>()
        .into_boxed_slice()
        .try_into()
        .ok()
        .expect("exact fixed fixture extent")
}
fn channel<T>(values: &[Pixel; COUNT], select: impl FnMut(&Pixel) -> T) -> Box<[T; COUNT]> {
    heap_fixed(values.iter().map(select))
}
fn solid(v: [f32; 4]) -> Box<[[f32; 4]; COUNT]> {
    heap_fixed(std::iter::repeat_n(v, COUNT))
}
fn chart() -> Box<[Pixel; COUNT]> {
    heap_fixed((0..COUNT).map(|i| {
        let x = (i % W as usize) as u32;
        let y = (i / W as usize) as u32;
        // Exact explicit opaque wall plane at z=6m. Known distinct colored
        // samples make actual dual-hit coordinates and color provenance testable.
        let back = [0.375 + x as f32 / 64., 0.5 + y as f32 / 64., 1.0, 0.75];
        let mut p = Pixel {
            original: back,
            surface_depth: encoded(6.),
            surface_normal: [0., 0., -1., 1.],
            material: [1., 0., 0., 1.],
            diffuse: [0.; 4],
            background_depth: encoded(6.),
            background_normal: [0., 0., -1., 1.],
            background_color: back,
            kind: Kind::Dry,
        };
        if y < 12 && (x + y).is_multiple_of(3) {
            p.kind = Kind::Wet;
            p.material = [2., 0.75, 0.55, 1.];
            p.diffuse = [0.125, 0.25, 0.375, 0.];
        }
        let [rx, ry] = ray_xy(i);
        if ry < 0. {
            let z = -0.75 / ry;
            if (2. ..=5.5).contains(&z) && (rx * z).abs() < 3.4 {
                // Separate explicitly authored water plane y=-.75m in front.
                // Tests actually create separate D32 resources, not fake game depths.
                p.kind = Kind::Water;
                p.surface_depth = encoded(z as f32);
                p.surface_normal = [0., 1., 0., 1.];
                p.material = [3., 0., 0., 1.];
                p.diffuse = [0.; 4];
                p.original = [
                    0.25,
                    0.375,
                    0.5,
                    if x == W / 2 && y == 15 { -0. } else { 0.5 },
                ];
            }
        }
        // Unqualified corners/sky are explicit unknown, never inferred samples.
        if i == 0 {
            p.kind = Kind::Unknown;
            p.material = [0.; 4];
            p.surface_depth = 1.;
            p.background_depth = 1.;
            p.surface_normal = [0.; 4];
            p.background_normal = [0.; 4];
            p.original = [-0., f32::from_bits(1), 0., -0.];
        }
        if i == 3 {
            p.kind = Kind::Malformed;
            p.material = [2., 1., 0.55, 1.];
            p.diffuse = [p.original[0] + 1., 0.25, 0.25, 0.];
        }
        if i == 6 {
            p.kind = Kind::Malformed;
            p.material = [2., 1., 0.55, 1.];
            p.diffuse = [-f32::from_bits(1), 0.25, 0.25, 0.];
        }
        if i == 9 {
            p.kind = Kind::Malformed;
            p.material = [2., 1., 0.55, 1.];
            p.diffuse = [0.125, 0.25, 0.25, 0.];
            p.background_color[0] += 0.125;
        }
        if i == COUNT - 1 {
            p.kind = Kind::InvalidBase;
            p.original = [-f32::from_bits(1), 0., 0., 1.];
        }
        p
    }))
}
struct Sources {
    values: Box<[Pixel; COUNT]>,
    inputs: [Input; 8],
    epoch: GraphEpoch,
    submission: u64,
}
// Only a small metadata/COM-handle record may remain inline, even when a
// native test intentionally keeps several independent source generations.
const _: () = assert!(size_of::<Sources>() <= 256);
impl Sources {
    fn new(d: &ID3D11Device, epoch: GraphEpoch, submission: u64) -> Self {
        let values = chart();
        let inputs = [
            color(d, &channel(&values, |p| p.original), 0),
            depth(d, &channel(&values, |p| p.surface_depth)),
            color(d, &channel(&values, |p| p.surface_normal), 0),
            color(d, &channel(&values, |p| p.material), 0),
            color(d, &channel(&values, |p| p.diffuse), 0),
            depth(d, &channel(&values, |p| p.background_depth)),
            color(d, &channel(&values, |p| p.background_normal), 0),
            color(d, &channel(&values, |p| p.background_color), 0),
        ];
        Self {
            values,
            inputs,
            epoch,
            submission,
        }
    }
    fn owner_frame(
        &self,
        water_strength: f32,
        weather: gge_shader_pack::weather_light::Weather,
        quality: gge_shader_pack::water::Quality,
        cut: bool,
    ) -> gge_shader_pack::water::Frame {
        use gge_shader_pack::{ao, water, weather_light as wl};
        let n = NonZeroU64::new(self.submission).unwrap();
        let stamp = ao::Stamp {
            generation: NonZeroU64::new(self.epoch.resource_generation).unwrap(),
            frame: n,
            submission: n,
        };
        let geometry = ao::Frame {
            stamp,
            extent: EXTENT,
            space: ao::Space::OwnedForwardPerspectiveFixedAxes,
            origin: [0.; 3],
            clock_ns: self.submission * 20_000_000,
            camera_cut: cut,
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
        // Fixed authored pre-solar noon light. Its independently expected
        // effective shader wire is SUN; neither is selected from a preset.
        let solar_ns = 12 * 3600 * wl::SECOND_NS;
        const OWNER_RADIANCE: [f32; 3] = [1.8518518, 1.4705882, 1.0869565];
        water::Frame {
            weather: wl::Frame {
                geometry,
                solar_ns,
                target: Some(weather),
                duration_ns: wl::SECOND_NS,
            },
            settings: water::Settings {
                water_strength,
                wetness_strength: 1.,
                max_distance: MAX_DISTANCE,
                thickness: THICKNESS,
                absorption: ABSORPTION,
                quality,
            },
            light: water::Light {
                to_sun: SUN_DIRECTION,
                radiance: OWNER_RADIANCE,
            },
        }
    }
    fn proofs(&self, frame: gge_shader_pack::water::Frame) -> gge_shader_pack::water::Inputs {
        use gge_shader_pack::{ao, water};
        let stamp = frame.weather.geometry.stamp;
        let proven = |i: usize, role, format| water::Proven {
            stamp,
            role,
            view: ao::View {
                resource: NonZeroU64::new(identity(&self.inputs[i].texture) as u64).unwrap(),
                format,
                extent: EXTENT,
                samples: 1,
                mip: 0,
                slice: 0,
            },
        };
        use ao::Format::{DepthR32Float as D, Float4 as F};
        use water::Role as R;
        water::Inputs {
            original: proven(0, R::Original, F),
            surface_depth: proven(1, R::SurfaceDepth, D),
            surface_normal: proven(2, R::SurfaceNormal, F),
            material: proven(3, R::Material, F),
            diffuse: proven(4, R::Diffuse, F),
            background_depth: proven(5, R::BackgroundDepth, D),
            background_normal: proven(6, R::BackgroundNormal, F),
            background_color: proven(7, R::BackgroundColor, F),
        }
    }
    fn mapped_water(
        &self,
        planner: &mut gge_shader_pack::water::Planner,
        preset: &gge_presets::Preset,
        water_strength: f32,
        weather: gge_shader_pack::weather_light::Weather,
        quality: gge_shader_pack::water::Quality,
        cut: bool,
    ) -> gge_shader_pack::water::Action {
        let frame = self.owner_frame(water_strength, weather, quality, cut);
        let enabled = gge_presets::owned_intent::water_wetness_requested(preset).unwrap();
        let proofs = enabled.then(|| self.proofs(frame));
        planner.plan(enabled, frame, proofs).unwrap()
    }
    fn input(&self, id: usize) -> NativeBinding<'_> {
        let v = &self.inputs[id];
        NativeBinding {
            id: ResourceId(id as u16),
            declared_backing: Some(id as u64 + 11),
            source: Source::Input {
                texture: &v.texture,
                srv: &v.srv,
                producer_epoch: self.epoch,
                producer_submission: self.submission,
            },
        }
    }
    fn bindings(&self, arena: &OwnedResources, set: ResourceSet) -> Vec<NativeBinding<'_>> {
        let mut result = (0..8).map(|id| self.input(id)).collect::<Vec<_>>();
        for id in 8..12 {
            result.push(NativeBinding {
                id: ResourceId(id as u16),
                declared_backing: None,
                source: Source::Arena {
                    ticket: arena.ticket(set, id - 8).unwrap(),
                },
            });
        }
        result
    }
    fn verify(&self, d: &ID3D11Device, c: &ID3D11DeviceContext) {
        type SourceField<T> = (usize, fn(&Pixel) -> T);
        let colors: [SourceField<[f32; 4]>; 6] = [
            (0, |p| p.original),
            (2, |p| p.surface_normal),
            (3, |p| p.material),
            (4, |p| p.diffuse),
            (6, |p| p.background_normal),
            (7, |p| p.background_color),
        ];
        for (i, select) in colors {
            let values = channel(&self.values, select);
            exact(&read_color(d, c, &self.inputs[i].texture), &values[..]);
        }
        let depths: [SourceField<f32>; 2] = [(1, |p| p.surface_depth), (5, |p| p.background_depth)];
        for (i, select) in depths {
            let values = channel(&self.values, select);
            assert_eq!(
                read_depth(d, c, &self.inputs[i].texture)
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>(),
                values.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
            );
        }
    }
}
fn desc() -> ResourceDesc {
    ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    }
}
fn outputs(
    arena: &OwnedResources,
    set: ResourceSet,
) -> [(&ID3D11Texture2D, &ID3D11UnorderedAccessView); 4] {
    std::array::from_fn(
        |i| match arena.view(arena.ticket(set, i).unwrap()).unwrap().native {
            NativeView::Texture {
                texture,
                uav: Some(uav),
                ..
            } => (texture, uav),
            _ => panic!("actual owned water output"),
        },
    )
}
fn observed(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    arena: &OwnedResources,
    set: ResourceSet,
) -> [Vec<[f32; 4]>; 4] {
    outputs(arena, set).map(|(t, _)| read_color(d, c, t))
}
fn close(a: f32, b: f64, tol: f64) {
    assert!(
        a.is_finite() && (f64::from(a) - b).abs() <= tol,
        "actual {a} expected {b} tol {tol}"
    );
}
fn norm(v: [f64; 3]) -> [f64; 3] {
    let l = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    v.map(|x| x / l)
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
fn project(p: [f64; 3]) -> [f64; 2] {
    [
        (p[0] / (p[2] * f64::from(TAN[0])) * 0.5 + 0.5) * f64::from(W),
        (-p[1] / (p[2] * f64::from(TAN[1])) * 0.5 + 0.5) * f64::from(H),
    ]
}
/// Independent f64 bounded trace classification. Geometry is the explicit
/// current chart, not the shader receipt. Only a near viewport/unknown-depth
/// boundary or final acceptance threshold may be ambiguous. Interior texel
/// rounding on the same known plane does not permit culling a valid ray.
fn expected_trace(
    values: &[Pixel; COUNT],
    origin: [f64; 3],
    direction: [f64; 3],
    steps: u32,
) -> Option<bool> {
    use std::cell::Cell;
    const TEXEL_EPS: f64 = 0.0005;
    const METRIC_EPS: f64 = 0.00015;
    let ambiguous = Cell::new(false);
    let sample = |t: f64| {
        let p = std::array::from_fn(|k| origin[k] + direction[k] * t);
        if (p[2] - f64::from(NEAR)).abs() <= METRIC_EPS
            || (p[2] - f64::from(FAR)).abs() <= METRIC_EPS
        {
            ambiguous.set(true);
        }
        if !p.into_iter().all(f64::is_finite) || p[2] < f64::from(NEAR) || p[2] >= f64::from(FAR) {
            return None;
        }
        let uv = project(p);
        let size = [f64::from(W), f64::from(H)];
        for j in 0..2 {
            if uv[j].abs() <= TEXEL_EPS || (uv[j] - size[j]).abs() <= TEXEL_EPS {
                ambiguous.set(true);
            }
        }
        if uv.into_iter().zip(size).any(|(v, n)| v < 0. || v >= n) {
            return None;
        }
        let at = [uv[0].floor() as u32, uv[1].floor() as u32];
        let index = (at[1] * W + at[0]) as usize;
        let q = values[index];
        // At an interior boundary only neighboring *different* depth/normal
        // authority can affect hit vs miss. All ordinary plane neighbors
        // are the same metric surface, even though their radiance differs.
        for axis in 0..2 {
            let nearest = uv[axis].round();
            if (uv[axis] - nearest).abs() <= TEXEL_EPS && nearest > 0. && nearest < size[axis] {
                let mut other = at;
                other[axis] = if at[axis] == nearest as u32 {
                    nearest as u32 - 1
                } else {
                    nearest as u32
                };
                let neighbor = values[(other[1] * W + other[0]) as usize];
                if neighbor.background_depth.to_bits() != q.background_depth.to_bits()
                    || neighbor.background_normal != q.background_normal
                {
                    ambiguous.set(true);
                }
            }
        }
        if !(0. ..1.).contains(&q.background_depth) {
            return None;
        }
        Some((index, p[2] - metric(q.background_depth)))
    };
    let finish = |hit: bool| if ambiguous.get() { None } else { Some(hit) };
    let Some((_, mut last)) = sample(0.) else {
        return finish(false);
    };
    if last.abs() <= METRIC_EPS {
        ambiguous.set(true);
    }
    if last >= 0. {
        return finish(false);
    }
    let step = f64::from(MAX_DISTANCE) / f64::from(steps);
    let mut prior = 0.;
    for k in 1..=steps {
        let t = f64::from(k) * step;
        let Some((_, delta)) = sample(t) else {
            return finish(false);
        };
        // Only a *coarse* sign threshold may alter the bracket chosen by
        // binary32. Fine refinement rounding is covered by the explicit
        // path tolerance of the independent hit verifier.
        if delta.abs() <= METRIC_EPS {
            ambiguous.set(true);
        }
        if last < 0. && delta >= 0. {
            let mut lo = prior;
            let mut hi = t;
            for _ in 0..5 {
                let m = (lo + hi) * 0.5;
                let Some((_, d)) = sample(m) else {
                    return finish(false);
                };
                if d >= 0. {
                    hi = m;
                } else {
                    lo = m;
                }
            }
            let Some((i, d)) = sample(hi) else {
                return finish(false);
            };
            let p = values[i];
            let n = [
                f64::from(p.background_normal[0]),
                f64::from(p.background_normal[1]),
                f64::from(p.background_normal[2]),
            ];
            let facing = dot(n, direction);
            if (hi - 0.12).abs() <= METRIC_EPS
                || (d - f64::from(THICKNESS)).abs() <= METRIC_EPS
                || (facing + 0.05).abs() <= METRIC_EPS
            {
                ambiguous.set(true);
            }
            let valid = hi >= 0.12
                && d <= f64::from(THICKNESS)
                && p.background_normal[3] == 1.
                && facing < -0.05
                && p.background_color.into_iter().all(f32::is_finite);
            return finish(valid);
        }
        last = delta;
        prior = t;
    }
    finish(false)
}
fn expected_water_pair(values: &[Pixel; COUNT], i: usize, steps: u32) -> Option<bool> {
    let p = values[i];
    let [x, y] = ray_xy(i);
    let z = metric(p.surface_depth);
    let point = [x * z, y * z, z];
    let incident = norm(point);
    let facing = incident[1];
    let eta = f64::from(1f32 / 1.333f32);
    if facing >= -0.05 || p.surface_depth >= p.background_depth {
        return Some(false);
    }
    let reflected = [incident[0], -incident[1], incident[2]];
    let transmitted = [
        eta * incident[0],
        eta * incident[1] - (eta * facing + (1. - eta * eta * (1. - facing * facing)).sqrt()),
        eta * incident[2],
    ];
    let reflection = expected_trace(
        values,
        [point[0], point[1] + 0.06, point[2]],
        reflected,
        steps,
    );
    let transmission = expected_trace(
        values,
        [point[0], point[1] - 0.06, point[2]],
        transmitted,
        steps,
    );
    match (reflection, transmission) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

fn oracle(
    values: &[Pixel; COUNT],
    actual: &[Vec<[f32; 4]>; 4],
    water_strength: f32,
    wetness: f32,
    steps: u32,
) -> [usize; 4] {
    let mut counts = [0usize; 4];
    let mut expected_counts = [0usize; 3]; // definite hit, definite miss, numerical boundary
    let [color, reflection, transmission, diag] = actual;
    for (i, p) in values.iter().enumerate() {
        if p.kind == Kind::InvalidBase {
            assert_eq!(color[i], [0.; 4]);
            assert_eq!(reflection[i], [0.; 4]);
            assert_eq!(transmission[i], [0.; 4]);
            assert_eq!(diag[i], [0.; 4]);
            continue;
        }
        assert_eq!(color[i][3].to_bits(), p.original[3].to_bits());
        let [x, y] = ray_xy(i);
        let z = metric(p.surface_depth);
        let point = [x * z, y * z, z];
        let incident = norm(point);
        // Decide every declared water pixel independently of observed diag.
        // The small explicitly enumerated ambiguity set cannot hide broad
        // culling; expected hit/miss counts are checked below.
        if p.kind == Kind::Water && water_strength > 0. {
            match expected_water_pair(values, i, steps) {
                Some(expected) => {
                    expected_counts[usize::from(!expected)] += 1;
                    assert_eq!(
                        diag[i][3] == 1.,
                        expected,
                        "water expected independently qualified dual ray at {i}, steps {steps}"
                    );
                }
                None => expected_counts[2] += 1,
            }
        }
        if p.kind == Kind::Wet && wetness > 0. {
            counts[2] += 1;
            let a = f64::from(wetness) * f64::from(p.material[1]);
            let n = p.surface_normal[..3]
                .iter()
                .copied()
                .map(f64::from)
                .collect::<Vec<_>>();
            let n = [n[0], n[1], n[2]];
            let l = SUN_DIRECTION.map(f64::from);
            let lobe = norm(std::array::from_fn(|k| l[k] - incident[k]));
            let spec = 0.04
                * a
                * dot(n, l).max(0.)
                * dot(n, lobe)
                    .clamp(0., 1.)
                    .powf(8. + 120. * (1. - f64::from(p.material[2])));
            for k in 0..3 {
                let expected = f64::from(p.original[k]) - 0.35 * a * f64::from(p.diffuse[k])
                    + spec * f64::from(SUN[k]);
                close(color[i][k], expected, 0.0002);
            }
            assert_eq!(diag[i][0], 2.);
            close(diag[i][1], a, 0.00001);
            assert_eq!(diag[i][2..], [0., 1.]);
            assert_eq!(reflection[i], [0.; 4]);
            assert_eq!(transmission[i], [0.; 4]);
        } else if p.kind == Kind::Water && water_strength > 0. && diag[i][3] == 1. {
            counts[0] += 1;
            assert_eq!(diag[i][0], 3.);
            let eta = f64::from(1f32 / 1.333f32);
            let facing = incident[1];
            let reflected = [incident[0], -incident[1], incident[2]];
            let transmitted = [
                eta * incident[0],
                eta * incident[1]
                    - (eta * facing + (1. - eta * eta * (1. - facing * facing)).sqrt()),
                eta * incident[2],
            ];
            let hit_check = |hit: [f32; 4], origin: [f64; 3], ray: [f64; 3]| {
                assert!(hit.into_iter().all(f32::is_finite));
                let sx = hit[0] as u32;
                let sy = hit[1] as u32;
                assert!(sx < W && sy < H && hit[0] == sx as f32 && hit[1] == sy as f32);
                let idx = (sy * W + sx) as usize;
                let target = values[idx];
                assert!(target.background_depth < 1.);
                let back_z = metric(target.background_depth);
                close(hit[2], back_z, 0.00015);
                let t = f64::from(hit[3]);
                let exact = (back_z - origin[2]) / ray[2];
                assert!(
                    t >= exact - 0.00015
                        && t <= exact + f64::from(MAX_DISTANCE) / f64::from(steps) / 32. + 0.0002
                        && t >= 0.12
                        && t <= f64::from(MAX_DISTANCE)
                );
                let at = std::array::from_fn(|k| origin[k] + ray[k] * t);
                let uv = project(at);
                assert!(
                    uv[0] >= f64::from(sx) - 0.002
                        && uv[0] <= f64::from(sx + 1) + 0.002
                        && uv[1] >= f64::from(sy) - 0.002
                        && uv[1] <= f64::from(sy + 1) + 0.002
                );
                assert!(dot(ray, [0., 0., -1.]) < -0.05);
                target.background_color
            };
            let reflected = hit_check(
                reflection[i],
                [point[0], point[1] + 0.06, point[2]],
                reflected,
            );
            let transmitted = hit_check(
                transmission[i],
                [point[0], point[1] - 0.06, point[2]],
                transmitted,
            );
            let f0 = ((1. - eta) / (1. + eta)).powi(2);
            let fresnel = f0 + (1. - f0) * (1. + facing).powi(5);
            close(diag[i][1], fresnel, 0.00005);
            assert!(
                diag[i][2] >= 14.
                    && diag[i][2] <= ((steps + 7) * 2) as f32
                    && diag[i][2] == diag[i][2].floor()
            );
            for k in 0..3 {
                let expected = f64::from(reflected[k]) * fresnel
                    + f64::from(transmitted[k])
                        * (1. - fresnel)
                        * (-f64::from(ABSORPTION[k]) * f64::from(transmission[i][3])).exp();
                close(
                    color[i][k],
                    f64::from(p.original[k])
                        + (expected - f64::from(p.original[k])) * f64::from(water_strength),
                    0.0003,
                );
            }
        } else {
            counts[if p.kind == Kind::Water { 1 } else { 3 }] += 1;
            assert_eq!(color[i].map(f32::to_bits), p.original.map(f32::to_bits));
            assert_eq!(reflection[i], [0.; 4]);
            assert_eq!(transmission[i], [0.; 4]);
            assert_eq!(diag[i], [0.; 4]);
        }
    }
    assert!(counts[1] > 0 && counts[3] > 0);
    if water_strength > 0. {
        assert!(counts[0] > 0);
    } else {
        assert_eq!(counts[0], 0);
    }
    if wetness > 0. {
        assert!(counts[2] > 0);
    } else {
        assert_eq!(counts[2], 0);
    }
    if water_strength > 0. {
        // The explicitly authored chart has no near-boundary ambiguity at
        // any supported quality. All 160 water receivers are independently
        // classified; enforce exact expected counts, not a single center hit.
        let expected = if steps == 64 {
            [58, 102, 0]
        } else {
            [54, 106, 0]
        };
        assert_eq!(
            expected_counts, expected,
            "independent expected water classification {steps}"
        );
        assert_eq!([counts[0], counts[1]], [expected[0], expected[1]]);
    }
    // Analytically interior water ray and off-screen transmission witness.
    let center = (15 * W + W / 2) as usize;
    let miss = (19 * W + W / 2) as usize;
    assert_eq!(values[center].kind, Kind::Water);
    assert_eq!(diag[center][0], if water_strength > 0. { 3. } else { 0. });
    assert_eq!(values[miss].kind, Kind::Water);
    assert_eq!(diag[miss], [0.; 4]);
    counts
}
#[derive(Debug, Eq, PartialEq)]
struct State {
    shader: usize,
    cb: Vec<usize>,
    srvs: Vec<usize>,
    uavs: Vec<usize>,
    topology: D3D_PRIMITIVE_TOPOLOGY,
}
fn snapshot(c: &ID3D11DeviceContext) -> State {
    unsafe {
        let mut sh = None;
        let mut cb = [None];
        let mut reads: [Option<ID3D11ShaderResourceView>; 8] = std::array::from_fn(|_| None);
        let mut writes: [Option<ID3D11UnorderedAccessView>; 4] = std::array::from_fn(|_| None);
        c.CSGetShader(&mut sh, None, None);
        c.CSGetConstantBuffers(0, Some(&mut cb));
        c.CSGetShaderResources(0, Some(&mut reads));
        c.CSGetUnorderedAccessViews(0, Some(&mut writes));
        State {
            shader: sh.as_ref().map_or(0, identity),
            cb: cb.iter().map(|v| v.as_ref().map_or(0, identity)).collect(),
            srvs: reads
                .iter()
                .map(|v| v.as_ref().map_or(0, identity))
                .collect(),
            uavs: writes
                .iter()
                .map(|v| v.as_ref().map_or(0, identity))
                .collect(),
            topology: c.IAGetPrimitiveTopology(),
        }
    }
}
fn sentinel(d: &ID3D11Device, c: &ID3D11DeviceContext, shader: &ID3D11ComputeShader) -> State {
    let read0 = color(d, &solid([0.25; 4]), 0);
    let read7 = color(d, &solid([0.375; 4]), 0);
    let writable0 = color(d, &solid([0.5; 4]), D3D11_BIND_UNORDERED_ACCESS.0 as u32);
    let writable3 = color(d, &solid([0.625; 4]), D3D11_BIND_UNORDERED_ACCESS.0 as u32);
    let (mut u0, mut u3, mut cb) = (None, None, None);
    unsafe {
        d.CreateUnorderedAccessView(&writable0.texture, None, Some(&mut u0))
            .unwrap();
        d.CreateUnorderedAccessView(&writable3.texture, None, Some(&mut u3))
            .unwrap();
        d.CreateBuffer(
            &D3D11_BUFFER_DESC {
                ByteWidth: 16,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut cb),
        )
        .unwrap();
        c.CSSetShader(shader, None);
        c.CSSetConstantBuffers(0, Some(&[cb]));
        c.CSSetShaderResources(
            0,
            Some(&[
                Some(read0.srv),
                None,
                None,
                None,
                None,
                None,
                None,
                Some(read7.srv),
            ]),
        );
        c.CSSetUnorderedAccessViews(0, 4, Some([u0, None, None, u3].as_ptr()), None);
        c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_LINELIST);
    }
    let state = snapshot(c);
    assert_ne!(state.shader, 0);
    assert_ne!(state.cb[0], 0);
    assert_ne!(state.srvs[0], 0);
    assert_ne!(state.srvs[7], 0);
    assert_ne!(state.uavs[0], 0);
    assert_ne!(state.uavs[3], 0);
    state
}
#[test]
fn checked_owned_water_graph_current_controls_actual_dual_hits_wetness_and_guard() {
    run_existing_water_graph();
    puddle_fixture::run();
}

#[inline(never)]
fn run_existing_water_graph() {
    // Debug native receipt values carry two bounded 128-entry arrays.
    // Finish each large fixture frame before entering the next one.
    let old = run_water_baseline();
    let case = run_water_detail(&old);
    case.run_medium();
}

#[inline(never)]
fn run_water_baseline() -> [Vec<[f32; 4]>; 4] {
    let (d, c) = device();
    // Cold OFF-only registration needs no optional shader, private constant
    // buffer or output arena. Returned identity and bytes are actual original.
    let original = color(&d, &channel(&chart(), |p| p.original), 0);
    let mut off = unsafe {
        GraphExecutor::attach_mixed(&c, epoch(1), vec![plan(OFF, Mutation::None)], &[]).unwrap()
    };
    let binding = [NativeBinding {
        id: ResourceId(0),
        declared_backing: Some(11),
        source: Source::Input {
            texture: &original.texture,
            srv: &original.srv,
            producer_epoch: epoch(1),
            producer_submission: 0,
        },
    }];
    let receipt = unsafe { off.execute_frame(OFF, epoch(1), 0, None, &binding).unwrap() };
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&original.texture)
    );
    exact(
        &read_color(&d, &c, &original.texture),
        &channel(&chart(), |p| p.original)[..],
    );
    assert_eq!((off.issued_dispatches(), off.issued_draws()), (0, 0));
    drop(off);
    let mut arena = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 4]).unwrap() else {
        panic!("actual four owned water targets")
    };
    let ep = epoch(set.generation());
    let shader = shader(&d);
    let control = unsafe { WaterConstants::new(&c, ep, EXTENT).unwrap() };
    let recipe = PassRecipe::WaterWetness(WaterRecipe {
        plan: ON,
        pass: PASS,
        shader: &shader,
        constants: &control,
    });
    for mutation in [
        Mutation::SwapDepthRoles,
        Mutation::SwapNormalRoles,
        Mutation::SwapHitRoles,
        Mutation::ExternalOutput,
    ] {
        assert!(matches!(
            unsafe { GraphExecutor::attach_mixed(&c, ep, vec![plan(ON, mutation)], &[recipe]) },
            Err(GraphError::InvalidRecipe(ON, PASS))
        ));
    }
    let generic = PassRecipe::Compute(ComputeRecipe {
        plan: ON,
        pass: PASS,
        shader: &shader,
        classes: &[],
        constants: &[],
        samplers: &[],
        threads: [8, 8],
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, ep, plans(), &[generic]) },
        Err(GraphError::InvalidRecipe(ON, PASS))
    ));
    let wrong = unsafe { WaterConstants::new(&c, ep, [W + 1, H]).unwrap() };
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                ep,
                plans(),
                &[PassRecipe::WaterWetness(WaterRecipe {
                    constants: &wrong,
                    plan: ON,
                    pass: PASS,
                    shader: &shader,
                })],
            )
        },
        Err(GraphError::InvalidRecipe(ON, PASS))
    ));
    let (_foreign_device, foreign_context) = device();
    let foreign = unsafe { WaterConstants::new(&foreign_context, ep, EXTENT).unwrap() };
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                ep,
                plans(),
                &[PassRecipe::WaterWetness(WaterRecipe {
                    constants: &foreign,
                    plan: ON,
                    pass: PASS,
                    shader: &shader,
                })],
            )
        },
        Err(GraphError::InvalidRecipe(ON, PASS))
    ));
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, ep, plans(), &[recipe]).unwrap() };
    let state = sentinel(&d, &c, &shader);
    for (_, uav) in outputs(&arena, set) {
        unsafe {
            c.ClearUnorderedAccessViewFloat(uav, &[-1.; 4]);
        }
    }
    let poison = observed(&d, &c, &arena, set);
    assert!(poison.iter().flatten().all(|v| *v == [-1.; 4]));
    let source1 = Sources::new(&d, ep, 1);
    let rows1 = source1.bindings(&arena, set);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 1, Some(&arena), &rows1) },
        Err(GraphError::InvalidWaterControls(ON, PASS))
    ));
    let mut invalid = controls(1., 0.75, 16);
    invalid[80..84].copy_from_slice(&(W + 1).to_le_bytes());
    assert_eq!(
        unsafe { control.update(&c, ep, 1, &invalid) },
        Err(WaterControlError::InvalidControls)
    );
    assert_eq!(
        unsafe { control.update(&c, ep, 1, &controls(1., 0.75, 16)) },
        Err(WaterControlError::StaleSubmission)
    );
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 1, Some(&arena), &rows1) },
        Err(GraphError::InvalidWaterControls(ON, PASS))
    ));
    assert_eq!(observed(&d, &c, &arena, set), poison);
    assert_eq!(snapshot(&c), state);
    assert_eq!(graph.issued_dispatches(), 0);
    use gge_shader_pack::{
        water::{Action, Planner, Quality},
        weather_light::Weather,
    };
    let requested = water_preset(true);
    let mut planner = Planner::default();
    let src = Sources::new(&d, ep, 2);
    src.verify(&d, &c);
    let Action::Apply(w16) = src.mapped_water(
        &mut planner,
        &requested,
        1.,
        Weather::Rain,
        Quality::Low,
        false,
    ) else {
        panic!("qualified active G09")
    };
    assert_eq!(w16.constants(), controls(1., 0.75, 16));
    unsafe {
        control.update(&c, ep, 2, &w16.constants()).unwrap();
    }
    let rows = src.bindings(&arena, set);
    let mut alias = rows.clone();
    alias[5].source = alias[1].source;
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 2, Some(&arena), &alias) },
        Err(GraphError::Logical(ExecutionError::Aliased(..)))
    ));
    let mut wrong_view = rows.clone();
    wrong_view[2].source = Source::Input {
        texture: &src.inputs[2].texture,
        srv: &src.inputs[6].srv,
        producer_epoch: ep,
        producer_submission: 2,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 2, Some(&arena), &wrong_view) },
        Err(GraphError::NativeView(ResourceId(2)))
    ));
    let mut stale = rows.clone();
    stale[7].source = Source::Input {
        texture: &src.inputs[7].texture,
        srv: &src.inputs[7].srv,
        producer_epoch: ep,
        producer_submission: 1,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 2, Some(&arena), &stale) },
        Err(GraphError::ForeignEpoch(ResourceId(7)))
    ));
    assert_eq!(observed(&d, &c, &arena, set), poison);
    assert_eq!(snapshot(&c), state);
    assert_eq!(graph.issued_dispatches(), 0);
    let receipt = unsafe { graph.execute_frame(ON, ep, 2, Some(&arena), &rows).unwrap() };
    assert_eq!(
        (
            receipt.logical().epoch(),
            receipt.logical().plan(),
            receipt.logical().submission(),
            receipt.logical().bypass()
        ),
        (ep, ON, 2, false)
    );
    assert_eq!(receipt.exports().len(), 1);
    let export = receipt.exports().next().unwrap();
    assert_eq!(export.receipt().origin(), ExportOrigin::DeclaredWrite);
    assert_eq!(
        identity(export.texture()),
        identity(outputs(&arena, set)[0].0)
    );
    assert_ne!(identity(export.texture()), identity(&src.inputs[0].texture));
    let out16 = observed(&d, &c, &arena, set);
    let counts16 = oracle(&src.values, &out16, 1., 0.75, 16);
    planner.commit(w16).unwrap();
    src.verify(&d, &c);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (1, 0));
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 2, Some(&arena), &rows) },
        Err(GraphError::Logical(ExecutionError::NonMonotonicSubmission))
    ));
    let source3 = Sources::new(&d, ep, 3);
    let rows3 = source3.bindings(&arena, set);
    assert_eq!(
        unsafe { control.update(&foreign_context, ep, 3, &controls(1., 0.75, 32)) },
        Err(WaterControlError::ForeignContext)
    );
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 3, Some(&arena), &rows3) },
        Err(GraphError::InvalidWaterControls(ON, PASS))
    ));
    assert_eq!(observed(&d, &c, &arena, set), out16);
    assert_eq!(snapshot(&c), state);
    let Action::Apply(w32) = source3.mapped_water(
        &mut planner,
        &requested,
        1.,
        Weather::Rain,
        Quality::Balanced,
        false,
    ) else {
        panic!("qualified active G09")
    };
    assert_eq!(w32.constants(), controls(1., 0.75, 32));
    unsafe {
        control.update(&c, ep, 3, &w32.constants()).unwrap();
    }
    let receipt = unsafe {
        graph
            .execute_frame(ON, ep, 3, Some(&arena), &rows3)
            .unwrap()
    };
    assert_eq!(receipt.logical().submission(), 3);
    let out32 = observed(&d, &c, &arena, set);
    let counts32 = oracle(&source3.values, &out32, 1., 0.75, 32);
    planner.commit(w32).unwrap();
    source3.verify(&d, &c);
    assert_eq!(snapshot(&c), state);
    let source4 = Sources::new(&d, ep, 4);
    let rows4 = source4.bindings(&arena, set);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 4, Some(&arena), &rows4) },
        Err(GraphError::InvalidWaterControls(ON, PASS))
    ));
    let Action::Apply(w64) = source4.mapped_water(
        &mut planner,
        &requested,
        1.,
        Weather::Rain,
        Quality::High,
        false,
    ) else {
        panic!("qualified active G09")
    };
    assert_eq!(w64.constants(), controls(1., 0.75, 64));
    unsafe {
        control.update(&c, ep, 4, &w64.constants()).unwrap();
    }
    let receipt = unsafe {
        graph
            .execute_frame(ON, ep, 4, Some(&arena), &rows4)
            .unwrap()
    };
    assert_eq!(receipt.logical().submission(), 4);
    let rain = observed(&d, &c, &arena, set);
    let counts64 = oracle(&source4.values, &rain, 1., 0.75, 64);
    planner.commit(w64).unwrap();
    source4.verify(&d, &c);
    assert_eq!(snapshot(&c), state);
    // Separate known dry and rain endpoint charts deliberately reset the
    // logical weather transition; the existing continuous ramp tests remain.
    let source5 = Sources::new(&d, ep, 5);
    let rows5 = source5.bindings(&arena, set);
    let Action::Apply(w_dry) = source5.mapped_water(
        &mut planner,
        &requested,
        1.,
        Weather::Clear,
        Quality::High,
        true,
    ) else {
        panic!("qualified active G09")
    };
    assert_eq!(w_dry.constants(), controls(1., 0., 64));
    unsafe {
        control.update(&c, ep, 5, &w_dry.constants()).unwrap();
    }
    let receipt = unsafe {
        graph
            .execute_frame(ON, ep, 5, Some(&arena), &rows5)
            .unwrap()
    };
    assert_eq!(receipt.logical().submission(), 5);
    let dry = observed(&d, &c, &arena, set);
    let dry_counts = oracle(&source5.values, &dry, 1., 0., 64);
    planner.commit(w_dry).unwrap();
    source5.verify(&d, &c);
    let mut changed = 0usize;
    for (i, p) in source5.values.iter().enumerate() {
        if p.kind == Kind::Wet {
            changed += usize::from(rain[0][i] != dry[0][i]);
        } else {
            assert_eq!(rain[0][i].map(f32::to_bits), dry[0][i].map(f32::to_bits));
        }
    }
    assert!(changed > 0 && dry_counts[0] > 0);
    assert_eq!(dry[1], rain[1]);
    assert_eq!(dry[2], rain[2]);
    assert_eq!(snapshot(&c), state);
    let source6 = Sources::new(&d, ep, 6);
    let rows6 = source6.bindings(&arena, set);
    let Action::Apply(w_wet) = source6.mapped_water(
        &mut planner,
        &requested,
        0.,
        Weather::Rain,
        Quality::High,
        true,
    ) else {
        panic!("qualified active G09")
    };
    assert_eq!(w_wet.constants(), controls(0., 0.75, 64));
    unsafe {
        control.update(&c, ep, 6, &w_wet.constants()).unwrap();
    }
    let receipt = unsafe {
        graph
            .execute_frame(ON, ep, 6, Some(&arena), &rows6)
            .unwrap()
    };
    assert_eq!(receipt.logical().submission(), 6);
    let only_wet = observed(&d, &c, &arena, set);
    let wet_counts = oracle(&source6.values, &only_wet, 0., 0.75, 64);
    planner.commit(w_wet).unwrap();
    source6.verify(&d, &c);
    assert_eq!(wet_counts[0], 0);
    assert_eq!(snapshot(&c), state);
    // Actual malformed current-control uploads do not accidentally authorize
    // a previous b0; all native scratch and guard state stay exact.
    for (n, index, value) in [
        (7, 6, 1),
        (8, 7, 0x80000001),
        (9, 8, 0x80000001),
        (10, 11, 1),
        (11, 12, 2f32.to_bits()),
        (12, 15, 1),
        (13, 19, 1),
        (14, 22, 17),
        (15, 23, 4),
    ] {
        let mut bad = controls(1., 0.75, 64);
        bad[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        assert_eq!(
            unsafe { control.update(&c, ep, n, &bad) },
            Err(WaterControlError::InvalidControls)
        );
        assert!(matches!(
            unsafe { graph.execute_frame(ON, ep, n, Some(&arena), &[]) },
            Err(GraphError::InvalidWaterControls(ON, PASS))
        ));
    }
    assert_eq!(
        unsafe { control.update(&c, ep, 16, &controls(0., 0., 64)) },
        Err(WaterControlError::InvalidControls)
    );
    let old_ticket = arena.ticket(set, 0).unwrap();
    let source16 = Sources::new(&d, ep, 16);
    assert_eq!(
        source16.mapped_water(
            &mut planner,
            &water_preset(false),
            1.,
            Weather::Rain,
            Quality::High,
            false
        ),
        Action::Original
    );
    assert!(planner.committed().is_none());
    let off_rows = [source16.input(0)];
    let receipt = unsafe { graph.execute_frame(OFF, ep, 16, None, &off_rows).unwrap() };
    assert!(receipt.logical().bypass());
    assert_eq!(
        receipt.exports().next().unwrap().receipt().origin(),
        ExportOrigin::OriginalInput
    );
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&source16.inputs[0].texture)
    );
    exact(
        &read_color(&d, &c, &source16.inputs[0].texture),
        &channel(&source16.values, |p| p.original)[..],
    );
    assert_eq!(observed(&d, &c, &arena, set), only_wet);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (5, 0));
    assert!(matches!(
        unsafe { graph.execute_frame(OFF, epoch(ep.resource_generation + 1), 17, None, &off_rows) },
        Err(GraphError::Logical(ExecutionError::ForeignEpoch))
    ));
    arena.suspend();
    assert!(matches!(
        arena.view(old_ticket),
        Err(ArenaError::StaleTicket)
    ));
    assert_eq!(arena.stats().allocations, 0);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (5, 0));
    unsafe {
        d.GetDeviceRemovedReason().unwrap();
    }
    use std::io::Write;
    writeln!(std::io::stdout().lock(),"PASS owned checked G09 WARP actual D32 surface/background native dual hits/miss/rain/known dry matched analytic rays q16={counts16:?} q32={counts32:?} q64={counts64:?} dry={dry_counts:?} wet_only={wet_counts:?} matched_changed_wet={changed} dispatches=5 physical_GPU_timing=not_measured GTA=unverified").unwrap();
    std::io::stdout().lock().flush().unwrap();
    // The existing named native fixture also checks the distinct detail
    // route against this actual original WARP output for inactive texels.
    drop(graph);
    out32
}

// Only actual owned native resources and heap-backed readbacks survive these
// sequential fixture scopes, never a large by-value graph receipt.
struct MediumCase {
    arena: OwnedResources,
    set: ResourceSet,
    src: Sources,
    native_detail: Input,
    shader: ID3D11ComputeShader,
    detail_pixels: Vec<[f32; 4]>,
    active: [Vec<[f32; 4]>; 4],
    state: State,
    slot8: Option<usize>,
    counts: [usize; 5],
    c: ID3D11DeviceContext,
    d: ID3D11Device,
}
const _: () = assert!(size_of::<MediumCase>() <= 1024);
impl MediumCase {
    #[inline(never)]
    fn run_medium(&self) {
        medium::run(
            &self.d,
            &self.c,
            &self.src,
            &self.native_detail,
            &self.detail_pixels,
            &self.active,
            &self.shader,
        );
        // Retain the original cross-medium readback and native state/t8
        // witness after both actual fixture routes, not before.
        assert_eq!(
            observed(&self.d, &self.c, &self.arena, self.set),
            self.active
        );
        assert_eq!(snapshot(&self.c), self.state);
        let mut slot = [None];
        unsafe {
            self.c.CSGetShaderResources(8, Some(&mut slot));
        }
        assert_eq!(slot[0].as_ref().map(identity), self.slot8);
        let [
            positive_wave,
            positive_foam,
            changed_wave,
            inactive,
            refused,
        ] = self.counts;
        use std::io::Write;
        writeln!(std::io::stdout().lock(), "PASS owned G09 detail-foam WARP actual_wave={positive_wave} foam_changed={positive_foam} wave_only_changed={changed_wave} raw_zero={inactive} refused={refused} dispatches=1 off_dispatch=0 old_profile=refused physical_GPU_timing=not_measured GTA=unverified").unwrap();
        std::io::stdout().lock().flush().unwrap();
    }
}

#[inline(never)]
fn run_water_detail(old: &[Vec<[f32; 4]>; 4]) -> MediumCase {
    use gge_shader_pack::{ao, water, weather_light::Weather};
    let (d, c) = device();
    let mut arena = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 4]).unwrap() else {
        panic!()
    };
    let ep = epoch(set.generation());
    let shader = shader_for(&d, true);
    let control = unsafe { WaterConstants::new(&c, ep, EXTENT).unwrap() };
    let recipe = PassRecipe::WaterDetailFoam(WaterDetailFoamRecipe {
        plan: ON,
        pass: PASS,
        shader: &shader,
        constants: &control,
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, ep, plans(), &[recipe]) },
        Err(GraphError::InvalidRecipe(ON, PASS))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(
            &c,
            ep,
            vec![
                water_plan(OFF, Mutation::None, true),
                water_plan(ON, Mutation::None, true),
            ],
            &[recipe],
        )
    }
    .unwrap();
    assert!(matches!(
        unsafe { graph.create_profiler(&[ON], 2) },
        Err(ProfileError::UnsupportedRecipe(ON, PASS))
    ));
    let src = Sources::new(&d, ep, 2);
    src.verify(&d, &c);
    let frame = src.owner_frame(1., Weather::Rain, water::Quality::Balanced, false);
    let clock = frame.weather.geometry.clock_ns;
    // The test owns a real front depth plane with an explicit far edge z=5.5.
    // The native opaque wall at z=6 gives a real local clearance. Author a
    // tangent gradient and foam band only at that boundary, never from RGB.
    let detail = heap_fixed(src.values.iter().enumerate().map(|(i, p)| {
        if i == 12 {
            return [0., 1., 0., 0.4];
        } // explicit invalid wet-land mask
        if p.kind != Kind::Water || i.is_multiple_of(4) {
            return [-0., 0., 0., -0.];
        }
        if i == (15 * W + 3) as usize {
            return [0., -1., 0., 0.4];
        } // inverted normal
        if i == (15 * W + 7) as usize {
            return [0., 1., 0., -f32::from_bits(1)];
        }
        if i == (16 * W + 5) as usize {
            return [0., 1., 0., 0.5];
        } // excessive local clearance
        let z = metric(p.surface_depth);
        let [rx, ry] = ray_xy(i);
        let gap = -ry * (metric(p.background_depth) - z);
        let shore = (0.02..=0.45)
            .contains(&gap)
            .then(|| (5.5 - z).max(0.) as f32);
        water::authored_plane_detail([(rx * z) as f32, z as f32], clock, shore).unwrap()
    }));
    let native_detail = color(&d, &detail, 0);
    let detail_pixels = read_color(&d, &c, &native_detail.texture);
    exact(&detail_pixels, &detail[..]);
    let proof = water::Proven {
        stamp: frame.weather.geometry.stamp,
        role: water::Role::DetailFoam,
        view: ao::View {
            resource: NonZeroU64::new(identity(&native_detail.texture) as u64).unwrap(),
            format: ao::Format::Float4,
            extent: EXTENT,
            samples: 1,
            mip: 0,
            slice: 0,
        },
    };
    let inputs = water::WaveInputs {
        base: src.proofs(frame),
        detail: Some(proof),
    };
    let mut invalid = water::WavePlanner::default();
    let mut alias_proof = proof;
    alias_proof.view.resource = inputs.base.surface_normal.view.resource;
    assert_eq!(
        invalid.plan(
            true,
            frame,
            Some(water::WaveInputs {
                detail: Some(alias_proof),
                ..inputs
            })
        ),
        Err(water::Error::Aliased)
    );
    // Logical dry transition still needs no optional t8 or GPU receipt.
    let dry = src.owner_frame(0., Weather::Clear, water::Quality::Balanced, false);
    let mut dry_planner = water::WavePlanner::default();
    assert_eq!(
        dry_planner.plan(
            true,
            dry,
            Some(water::WaveInputs {
                base: src.proofs(dry),
                detail: None
            })
        ),
        Ok(water::WaveAction::Original)
    );
    assert!(dry_planner.committed().is_none());
    let mut planner = water::WavePlanner::default();
    let water::WaveAction::Apply(work) = planner.plan(true, frame, Some(inputs)).unwrap() else {
        panic!()
    };
    assert_eq!(
        planner.plan(true, frame, Some(inputs)),
        Err(water::Error::Stale)
    );
    assert_eq!(work.constants(), controls(1., 0.75, 32));
    let binding = NativeBinding {
        id: ResourceId(12),
        declared_backing: Some(23),
        source: Source::Input {
            texture: &native_detail.texture,
            srv: &native_detail.srv,
            producer_epoch: ep,
            producer_submission: 2,
        },
    };
    let mut rows = src.bindings(&arena, set);
    rows.push(binding);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 2, Some(&arena), &rows) },
        Err(GraphError::InvalidWaterControls(ON, PASS))
    ));
    unsafe { control.update(&c, ep, 2, &work.constants()) }.unwrap();
    let mut alias = rows.clone();
    alias[12].source = alias[2].source;
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 2, Some(&arena), &alias) },
        Err(GraphError::Logical(ExecutionError::Aliased(..)))
    ));
    let mut stale = rows.clone();
    stale[12].source = Source::Input {
        texture: &native_detail.texture,
        srv: &native_detail.srv,
        producer_epoch: ep,
        producer_submission: 1,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 2, Some(&arena), &stale) },
        Err(GraphError::ForeignEpoch(ResourceId(12)))
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
    let state = sentinel(&d, &c, &shader);
    unsafe {
        c.CSSetShaderResources(8, Some(&[Some(src.inputs[0].srv.clone())]));
    }
    let slot = || {
        let mut s = [None];
        unsafe {
            c.CSGetShaderResources(8, Some(&mut s));
        }
        s[0].as_ref().map(identity)
    };
    let before = slot();
    let receipt = unsafe { graph.execute_frame(ON, ep, 2, Some(&arena), &rows) }.unwrap();
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(outputs(&arena, set)[0].0)
    );
    let active = observed(&d, &c, &arena, set);
    planner.commit(work).unwrap();
    // Source readback was matched raw before submission. The portable oracle
    // independently chooses the actual D32 ray samples and f64 optical energy.
    let pixels = src
        .values
        .iter()
        .map(|p| water::Pixel {
            original: p.original,
            depth: p.surface_depth,
            normal: p.surface_normal,
            material: p.material,
            diffuse: p.diffuse,
            back_depth: p.background_depth,
            back_normal: p.background_normal,
            back_color: p.background_color,
        })
        .collect::<Vec<_>>();
    let mut positive_wave = 0;
    let mut positive_foam = 0;
    let mut refused = 0;
    let mut changed_wave = 0;
    let mut inactive = 0;
    for (i, p) in pixels.iter().enumerate() {
        let mask = detail_pixels[i];
        if mask.into_iter().all(|v| v.to_bits() & 0x7fff_ffff == 0) {
            for j in 0..4 {
                assert_eq!(
                    active[j][i].map(f32::to_bits),
                    old[j][i].map(f32::to_bits),
                    "raw zero mask matches actual original water path at {i}"
                );
            }
            inactive += 1;
            continue;
        }
        let expected =
            water::evaluate_wave(work, [i as u32 % W, i as u32 / W], &pixels, &detail_pixels)
                .unwrap();
        assert_eq!(active[0][i][3].to_bits(), p.original[3].to_bits());
        if expected.diagnostic[3] == 0. {
            assert_eq!(
                active[0][i].map(f32::to_bits),
                p.original.map(f32::to_bits),
                "refused detail {i}"
            );
            for lane in &active[1..] {
                assert_eq!(lane[i], [0.; 4]);
            }
            refused += 1;
            continue;
        }
        assert_eq!(expected.diagnostic[0], 3.);
        assert_eq!(active[3][i][0], 3.);
        assert_eq!(active[3][i][3], 1.);
        assert_eq!(active[3][i][2] as f64, expected.diagnostic[2]);
        for (pair, wanted) in [
            (active[1][i], expected.reflection),
            (active[2][i], expected.transmission),
        ] {
            assert_eq!(pair[0] as f64, wanted[0]);
            assert_eq!(pair[1] as f64, wanted[1]);
            close(pair[2], wanted[2], 0.00015);
            close(pair[3], wanted[3], 0.0002);
        }
        close(active[3][i][1], expected.diagnostic[1], 0.00005);
        for (a, b) in active[0][i].into_iter().zip(expected.color) {
            close(a, b, 0.0004);
        }
        if mask[3] > 0. {
            // Actual qualified foam must differ from the unfoamed response
            // under the same known native hit receipts and actual direct sun.
            let r = active[1][i];
            let t = active[2][i];
            let hit_texel = |v: [f32; 4]| (v[1] as usize * W as usize) + v[0] as usize;
            let f64_fresnel = f64::from(active[3][i][1]);
            let unfoamed: [f64; 3] = std::array::from_fn(|k| {
                f64::from(pixels[hit_texel(r)].back_color[k]) * f64_fresnel
                    + f64::from(pixels[hit_texel(t)].back_color[k])
                        * (1. - f64_fresnel)
                        * (-f64::from(ABSORPTION[k]) * f64::from(t[3])).exp()
            });
            if (0..3).any(|k| (f64::from(active[0][i][k]) - unfoamed[k]).abs() > 0.001) {
                positive_foam += 1;
            }
        } else if active[1][i] != old[1][i]
            || active[2][i] != old[2][i]
            || active[3][i][1] != old[3][i][1]
        {
            changed_wave += 1;
        }
        positive_wave += 1;
    }
    assert!(
        positive_wave > 0 && positive_foam > 0 && changed_wave > 0 && inactive > 0 && refused >= 4
    );
    for i in [
        12,
        (15 * W + 3) as usize,
        (15 * W + 7) as usize,
        (16 * W + 5) as usize,
    ] {
        assert_eq!(active[3][i], [0.; 4]);
    }
    assert_eq!(snapshot(&c), state);
    assert_eq!(slot(), before);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (1, 0));
    exact(&read_color(&d, &c, &native_detail.texture), &detail[..]);
    src.verify(&d, &c);
    // Fresh original-only owner submission; unlike the registered active
    // graph, this requires no new optional source texture or control upload.
    let mut off_frame = frame;
    let next = NonZeroU64::new(3).unwrap();
    off_frame.weather.geometry.stamp.frame = next;
    off_frame.weather.geometry.stamp.submission = next;
    off_frame.weather.geometry.clock_ns += 20_000_000;
    assert_eq!(
        planner.plan(false, off_frame, None),
        Ok(water::WaveAction::Original)
    );
    let off_original = color(&d, &channel(&chart(), |p| p.original), 0);
    let off = [NativeBinding {
        id: ResourceId(0),
        declared_backing: Some(11),
        source: Source::Input {
            texture: &off_original.texture,
            srv: &off_original.srv,
            producer_epoch: ep,
            producer_submission: 3,
        },
    }];
    let receipt = unsafe { graph.execute_frame(OFF, ep, 3, None, &off) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&off_original.texture)
    );
    exact(
        &read_color(&d, &c, &off_original.texture),
        &channel(&chart(), |p| p.original)[..],
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (1, 0));
    assert!(planner.committed().is_none());
    // Drop the detail graph before its holder, retain its actual output
    // arena and immutable source for the post-medium cross-route witness.
    drop(graph);
    drop(rows);
    drop(alias);
    drop(stale);
    MediumCase {
        arena,
        set,
        src,
        native_detail,
        shader,
        detail_pixels,
        active,
        state,
        slot8: before,
        counts: [
            positive_wave,
            positive_foam,
            changed_wave,
            inactive,
            refused,
        ],
        c,
        d,
    }
}
/// Exact native G09 lane only, not a frame/FPS estimate. Successful rendering
/// and an independent actual consumer copy are required before attributing
/// a raw calibrated interval to the checked graph submission.
fn collect_water_marker(
    profiler: &mut gge_gfx_d3d11::graph_executor::GraphProfiler<'_>,
    submitted: gge_gfx_d3d11::graph_executor::ProfileSubmission,
) -> bool {
    use gge_profiler::frame_query::{
        Aggregate, FrameStatus, PassKey, PassTiming, Reject,
        d3d11::{Admission, FramePoll},
    };
    use std::{
        io::Write,
        time::{Duration, Instant},
    };
    assert_eq!(submitted.owner(), profiler.owner());
    assert_eq!(submitted.admission(), Admission::Recorded);
    assert_eq!(submitted.status(), FrameStatus::Complete);
    let deadline = Instant::now() + Duration::from_secs(10);
    let receipt = loop {
        match profiler.poll_oldest() {
            FramePoll::Completed(r) => break r,
            FramePoll::Pending { frame } => {
                assert_eq!(frame, submitted.frame());
                assert!(
                    Instant::now() < deadline,
                    "actual WARP marker completion timeout"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            other => panic!("actual native G09 timing correlation unavailable: {other:?}"),
        }
    };
    assert_eq!(receipt.owner(), submitted.owner());
    assert_eq!(receipt.frame(), submitted.frame());
    let lanes = receipt.passes().collect::<Vec<_>>();
    assert_eq!(lanes.len(), 1);
    assert_eq!(lanes[0].key, PassKey::new(9, 0).unwrap());
    let mut out = std::io::stdout().lock();
    let valid = match receipt.aggregate() {
        Aggregate::Interval(a) => {
            let PassTiming::Interval(m) = lanes[0].timing else {
                panic!("partial actual water marker")
            };
            for sample in [a, m] {
                assert_eq!(sample.frame, submitted.frame().get());
                assert_eq!(sample.frequency_hz, a.frequency_hz);
                assert!(sample.frequency_hz > 0 && sample.start_tick <= sample.end_tick);
                assert_eq!(
                    sample.elapsed_ns(),
                    Some(
                        u128::from(sample.end_tick - sample.start_tick) * 1_000_000_000
                            / u128::from(sample.frequency_hz)
                    )
                );
            }
            assert!(a.start_tick <= m.start_tick && m.end_tick <= a.end_tick);
            writeln!(out,"GGE_G09_WARP_MARKER owner={:?} frame={} effect=9 ordinal=0 status=calibrated frequency_hz={} aggregate_start={} aggregate_end={} aggregate_ns={} pass_start={} pass_end={} pass_ns={} consumer_copy_verified=true physical_gpu=false fps=unavailable",
                receipt.owner(),receipt.frame(),a.frequency_hz,a.start_tick,a.end_tick,a.elapsed_ns().unwrap(),m.start_tick,m.end_tick,m.elapsed_ns().unwrap()).unwrap();
            true
        }
        Aggregate::Discarded(reason) => {
            assert!(matches!(
                reason,
                Reject::ClockDisjoint
                    | Reject::ZeroFrequency
                    | Reject::ReversedAggregate
                    | Reject::MissingOrUnexpectedMarker
                    | Reject::MarkerOrderOrContainment
            ));
            assert_eq!(lanes[0].timing, PassTiming::Discarded(reason));
            writeln!(out,"GGE_G09_WARP_MARKER owner={:?} frame={} effect=9 ordinal=0 status=discarded reason={reason:?} frequency_hz=unavailable aggregate_start=unavailable aggregate_end=unavailable aggregate_ns=unavailable pass_start=unavailable pass_end=unavailable pass_ns=unavailable consumer_copy_verified=true physical_gpu=false fps=unavailable",receipt.owner(),receipt.frame()).unwrap();
            false
        }
    };
    out.flush().unwrap();
    valid
}
fn water_profile_none(
    submission: gge_gfx_d3d11::graph_executor::ProfileSubmission,
    admission: gge_profiler::frame_query::d3d11::Admission,
    status: gge_profiler::frame_query::FrameStatus,
) {
    use std::io::Write;
    assert_eq!(submission.admission(), admission);
    assert_eq!(submission.status(), status);
    let mut out = std::io::stdout().lock();
    writeln!(out,"GGE_G09_WARP_MARKER owner={:?} frame={} effect=9 ordinal=0 status={admission:?} frequency_hz=unavailable aggregate_start=unavailable aggregate_end=unavailable aggregate_ns=unavailable pass_start=unavailable pass_end=unavailable pass_ns=unavailable consumer_copy_verified=true physical_gpu=false fps=unavailable",submission.owner(),submission.frame()).unwrap();
    out.flush().unwrap();
}

#[test]
fn actual_owned_profiled_water_graph_preserves_pixels_and_exact_single_marker() {
    use gge_gfx_d3d11::graph_executor::ProfileError;
    use gge_profiler::frame_query::{
        FrameStatus, PassKey,
        d3d11::{Admission, FramePoll},
    };
    let (d, c) = device();
    let mut arena = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 4]).unwrap() else {
        panic!("actual four owned targets")
    };
    let ep = epoch(set.generation());
    let shader = shader(&d);
    let control = unsafe { WaterConstants::new(&c, ep, EXTENT).unwrap() };
    let recipes = [PassRecipe::WaterWetness(WaterRecipe {
        plan: ON,
        pass: PASS,
        shader: &shader,
        constants: &control,
    })];
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, ep, plans(), &recipes).unwrap() };
    let mut foreign = unsafe { GraphExecutor::attach_mixed(&c, ep, plans(), &recipes).unwrap() };
    let mut profiler = unsafe { graph.create_profiler(&[OFF, ON], 1).unwrap() };
    assert_eq!(
        profiler.plan().keys().collect::<Vec<_>>(),
        [PassKey::new(9, 0).unwrap()]
    );
    let state = sentinel(&d, &c, &shader);
    let consumer = color(&d, &solid([-9.; 4]), 0);
    for (_, uav) in outputs(&arena, set) {
        unsafe {
            c.ClearUnorderedAccessViewFloat(uav, &[-1.; 4]);
        }
    }
    let poison = observed(&d, &c, &arena, set);
    assert!(poison.iter().flatten().all(|v| *v == [-1.; 4]));
    let source1 = Sources::new(&d, ep, 1);
    let rows1 = source1.bindings(&arena, set);
    assert!(matches!(
        unsafe { foreign.execute_profiled_frame(ON, ep, 1, Some(&arena), &rows1, &mut profiler) },
        Err(ProfileError::ForeignGraph)
    ));
    assert!(matches!(
        unsafe { graph.execute_profiled_frame(ON, ep, 0, Some(&arena), &rows1, &mut profiler) },
        Err(ProfileError::ZeroSubmission)
    ));
    assert!(matches!(
        unsafe { graph.execute_profiled_frame(ON, ep, 1, Some(&arena), &rows1, &mut profiler) },
        Err(ProfileError::Graph {
            error: GraphError::InvalidWaterControls(ON, PASS),
            timing: None
        })
    ));
    assert_eq!(profiler.pending_count(), 0);
    assert_eq!(profiler.poll_oldest(), FramePoll::Empty);
    assert_eq!(
        (
            graph.issued_dispatches(),
            graph.issued_draws(),
            foreign.issued_dispatches(),
            foreign.issued_draws()
        ),
        (0, 0, 0, 0)
    );
    assert_eq!(snapshot(&c), state);
    for (actual, expected) in observed(&d, &c, &arena, set).iter().zip(&poison) {
        exact(actual, expected);
    }
    exact(&read_color(&d, &c, &consumer.texture), &solid([-9.; 4])[..]);

    let mut first = None;
    let mut calibrated = 0usize;
    for (submission, steps) in [(1, 16), (2, 32), (3, 64)] {
        let src = Sources::new(&d, ep, submission);
        src.verify(&d, &c);
        let rows = src.bindings(&arena, set);
        unsafe {
            control
                .update(&c, ep, submission, &controls(1., 0.75, steps))
                .unwrap();
        }
        if submission == 1 {
            let mut wrong = rows.clone();
            wrong[2].source = Source::Input {
                texture: &src.inputs[2].texture,
                srv: &src.inputs[6].srv,
                producer_epoch: ep,
                producer_submission: submission,
            };
            assert!(matches!(
                unsafe {
                    graph.execute_profiled_frame(
                        ON,
                        ep,
                        submission,
                        Some(&arena),
                        &wrong,
                        &mut profiler,
                    )
                },
                Err(ProfileError::Graph {
                    error: GraphError::NativeView(ResourceId(2)),
                    timing: None
                })
            ));
            let mut stale = rows.clone();
            stale[7].source = Source::Input {
                texture: &src.inputs[7].texture,
                srv: &src.inputs[7].srv,
                producer_epoch: ep,
                producer_submission: 0,
            };
            assert!(matches!(
                unsafe {
                    graph.execute_profiled_frame(
                        ON,
                        ep,
                        submission,
                        Some(&arena),
                        &stale,
                        &mut profiler,
                    )
                },
                Err(ProfileError::Graph {
                    error: GraphError::ForeignEpoch(ResourceId(7)),
                    timing: None
                })
            ));
            assert_eq!(profiler.pending_count(), 0);
            assert_eq!(profiler.poll_oldest(), FramePoll::Empty);
            assert_eq!(graph.issued_dispatches(), 0);
            for (actual, expected) in observed(&d, &c, &arena, set).iter().zip(&poison) {
                exact(actual, expected);
            }
            assert_eq!(snapshot(&c), state);
        }
        let receipt = unsafe {
            graph
                .execute_profiled_frame(ON, ep, submission, Some(&arena), &rows, &mut profiler)
                .unwrap()
        };
        let t = receipt.timing();
        assert_eq!(t.owner(), profiler.owner());
        assert_eq!(t.frame().get(), submission);
        assert_eq!(t.status(), FrameStatus::Complete);
        assert_eq!(
            t.admission(),
            if submission == 2 {
                Admission::Full
            } else {
                Admission::Recorded
            }
        );
        let native = receipt.native();
        assert_eq!(
            (
                native.logical().epoch(),
                native.logical().plan(),
                native.logical().submission(),
                native.logical().bypass()
            ),
            (ep, ON, submission, false)
        );
        assert_eq!(native.exports().len(), 1);
        let export = native.exports().next().unwrap();
        assert_eq!(export.receipt().origin(), ExportOrigin::DeclaredWrite);
        assert_eq!(
            identity(export.texture()),
            identity(outputs(&arena, set)[0].0)
        );
        assert_ne!(identity(export.texture()), identity(&src.inputs[0].texture));
        assert_ne!(identity(export.texture()), identity(&consumer.texture));
        assert_eq!(snapshot(&c), state);
        // Entire pass scope and disjoint interval ended before this distinct
        // actual consumer submission. No unrelated GPU work inside the marker.
        unsafe {
            c.CopyResource(&consumer.texture, export.texture());
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
        let actual = observed(&d, &c, &arena, set);
        exact(&read_color(&d, &c, &consumer.texture), &actual[0]);
        oracle(&src.values, &actual, 1., 0.75, steps);
        src.verify(&d, &c);
        assert_eq!(snapshot(&c), state);
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            (submission, 0)
        );
        assert_eq!(profiler.pending_count(), 1);
        if submission == 1 {
            first = Some(t);
        } else if submission == 2 {
            water_profile_none(t, Admission::Full, FrameStatus::Complete);
            calibrated += usize::from(collect_water_marker(&mut profiler, first.take().unwrap()));
            assert_eq!(profiler.pending_count(), 0);
            assert_eq!(profiler.poll_oldest(), FramePoll::Empty);
        } else {
            calibrated += usize::from(collect_water_marker(&mut profiler, t));
            assert_eq!(profiler.pending_count(), 0);
            assert_eq!(profiler.poll_oldest(), FramePoll::Empty);
        }
        assert!(matches!(
            unsafe {
                graph.execute_profiled_frame(ON, ep, submission, Some(&arena), &rows, &mut profiler)
            },
            Err(ProfileError::Graph {
                error: GraphError::Logical(ExecutionError::NonMonotonicSubmission),
                timing: None
            })
        ));
        assert_eq!(profiler.pending_count(), usize::from(submission == 1));
        for (observed, expected) in observed(&d, &c, &arena, set).iter().zip(&actual) {
            exact(observed, expected);
        }
        exact(&read_color(&d, &c, &consumer.texture), &actual[0]);
        assert_eq!(snapshot(&c), state);
    }
    assert!(
        calibrated > 0,
        "actual WARP must yield at least one calibrated complete bracket"
    );
    let stored = observed(&d, &c, &arena, set);
    let src = Sources::new(&d, ep, 4);
    let off = [src.input(0)];
    let receipt = unsafe {
        graph
            .execute_profiled_frame(OFF, ep, 4, None, &off, &mut profiler)
            .unwrap()
    };
    assert!(receipt.native().logical().bypass());
    assert_eq!(receipt.native().exports().len(), 1);
    let export = receipt.native().exports().next().unwrap();
    assert_eq!(identity(export.texture()), identity(&src.inputs[0].texture));
    assert_ne!(identity(export.texture()), identity(&consumer.texture));
    let t = receipt.timing();
    assert_eq!(t.owner(), profiler.owner());
    assert_eq!(t.frame().get(), 4);
    assert_eq!(t.admission(), Admission::NoDispatch);
    assert_eq!(t.status(), FrameStatus::NoDispatch);
    unsafe {
        c.CopyResource(&consumer.texture, export.texture());
        c.Flush();
        d.GetDeviceRemovedReason().unwrap();
    }
    exact(
        &read_color(&d, &c, &consumer.texture),
        &channel(&src.values, |p| p.original)[..],
    );
    src.verify(&d, &c);
    assert_eq!(snapshot(&c), state);
    for (actual, expected) in observed(&d, &c, &arena, set).iter().zip(&stored) {
        exact(actual, expected);
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (3, 0));
    assert_eq!(profiler.pending_count(), 0);
    assert_eq!(profiler.poll_oldest(), FramePoll::Empty);
    water_profile_none(t, Admission::NoDispatch, FrameStatus::NoDispatch);
}
