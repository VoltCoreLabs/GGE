#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual owned G07 native graph. Exact Graphics source compiled in Windows
//! test-only FXC; genuine D32/known-sky/front source chart, independent f64
//! homogeneous-medium oracle. No real Legacy/effect/FPS/physical claim.
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{
    graph_executor::{
        ComputeRecipe, FOG_CONSTANT_BYTES, FogConstants, FogControlError, FogRecipe, GraphError,
        GraphExecutor, NativeBinding, PassRecipe, Source,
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
    core::{IUnknown, Interface, PCSTR, s},
};
const W: u32 = 5;
const H: u32 = 3;
const EXTENT: [u32; 2] = [W, H];
const COUNT: usize = (W * H) as usize;
const OFF: PlanId = PlanId(0);
const ON: PlanId = PlanId(1);
const PASS: PassId = PassId(10);
const HLSL: &[u8] = include_bytes!("../../../shaders/fog/fog_volume_cs.hlsl");
const NEAR: f32 = 1.;
const FAR: f32 = 64.;
const TAN: [f32; 2] = [0.8, 0.6];
const MAX_DISTANCE: f32 = 30.;
const SUN: [f32; 3] = [1., 0.5, 0.25];
const AMBIENT: [f32; 3] = [0.125, 0.25, 0.375];
const TINT: [f32; 3] = [1., 0.875, 0.75];
fn shape(domain: Domain) -> Shape {
    Shape {
        width: W,
        height: H,
        samples: 1,
        format: if matches!(domain, Domain::FogBackDepth | Domain::FogFrontDepth) {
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
    ExternalOutput,
}
fn plan(id: PlanId, mutation: Mutation) -> CheckedExecutionPlan {
    let mut resources = [
        Domain::SceneLinearRec709,
        Domain::FogBackground,
        Domain::FogBackDepth,
        Domain::FogFrontLayer,
        Domain::FogFrontDepth,
        Domain::FogSurfaceMask,
        Domain::SceneLinearRec709,
        Domain::FogOpticalDiagnostic,
        Domain::FogSampleDiagnostic,
    ]
    .map(shape)
    .into_iter()
    .enumerate()
    .map(|(i, shape)| Resource {
        id: ResourceId(i as u16),
        shape,
        storage: if i < 6 {
            Storage::Input {
                backing: i as u64 + 11,
            }
        } else {
            Storage::Retained
        },
    })
    .collect::<Vec<_>>();
    if matches!(mutation, Mutation::ExternalOutput) {
        resources[6].storage = Storage::ExternalOutput { backing: 90 };
    }
    let mut reads = resources[..6]
        .iter()
        .map(|r| Port {
            id: r.id,
            expected: r.shape,
        })
        .collect::<Vec<_>>();
    if matches!(mutation, Mutation::SwapDepthRoles) {
        reads.swap(2, 4);
    }
    let writes = resources[6..]
        .iter()
        .map(|r| Port {
            id: r.id,
            expected: r.shape,
        })
        .collect::<Vec<_>>();
    let on = Variant::new(1).unwrap();
    let variant = if id == OFF {
        Variant::new(0).unwrap()
    } else {
        on
    };
    let passes = [Pass {
        id: PASS,
        name: "owned G07 fog",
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
        ([ResourceId(6)], Mode::Execute)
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
const FOG_READS: [&str; 6] = [
    "Original",
    "Background",
    "BackDepth",
    "FrontLayer",
    "FrontDepth",
    "SurfaceMask",
];
const FOG_WRITES: [&str; 3] = ["FogColor", "OpticalDiagnostic", "SampleDiagnostic"];
fn shader(d: &ID3D11Device) -> ID3D11ComputeShader {
    shader_for(d, HLSL, s!("CSFogVolume"), &FOG_READS, &FOG_WRITES)
}
fn shader_for(
    d: &ID3D11Device,
    source: &[u8],
    entry: PCSTR,
    reads: &[&str],
    writes: &[&str],
) -> ID3D11ComputeShader {
    shader_for_layout(d, source, entry, reads, writes, false)
}
fn shader_for_layout(
    d: &ID3D11Device,
    source: &[u8],
    entry: PCSTR,
    reads: &[&str],
    writes: &[&str],
    local: bool,
) -> ID3D11ComputeShader {
    let extra: &[PCSTR] = if local {
        &[s!("EmitterCenterRadius"), s!("EmitterRadiance")]
    } else {
        &[]
    };
    shader_for_fields(d, source, entry, reads, writes, extra)
}
fn shader_for_fields(
    d: &ID3D11Device,
    source: &[u8],
    entry: PCSTR,
    reads: &[&str],
    writes: &[&str],
    extra: &[PCSTR],
) -> ID3D11ComputeShader {
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("gge-exact-fog-volume.hlsl"),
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
        panic!("actual FXC G07 compile {e:?} {detail:?}");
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
        (
            0x0005_0050,
            1,
            u32::try_from(reads.len() + writes.len() + 1).unwrap()
        )
    );
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { reflection.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        64
    );
    assert_eq!([x, y, z], [8, 8, 1]);
    let cb_index = reads.len() + writes.len();
    let mut seen = vec![false; cb_index + 1];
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
                assert_eq!((name, b.BindPoint), ("FogVolume", 0));
                cb_index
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
            other => panic!("unexpected actual G07 shader binding {other:?}"),
        };
        assert!(!seen[index]);
        seen[index] = true;
    }
    assert!(seen.into_iter().all(|v| v));
    let cb = unsafe { reflection.GetConstantBufferByName(s!("FogVolume")) }.unwrap();
    let mut bd = D3D11_SHADER_BUFFER_DESC::default();
    unsafe {
        cb.GetDesc(&mut bd).unwrap();
    }
    let names = [
        s!("Projection"),
        s!("CameraDistance"),
        s!("Medium"),
        s!("SunDirection"),
        s!("SunRadiance"),
        s!("AmbientRadiance"),
        s!("MediumTint"),
        s!("ExtentSteps"),
    ];
    let count = (names.len() + extra.len()) as u32;
    assert_eq!((bd.Size, bd.Variables), (count * 16, count));
    for (i, name) in names.into_iter().chain(extra.iter().copied()).enumerate() {
        let v = unsafe { cb.GetVariableByName(name) }.unwrap();
        let mut d = D3D11_SHADER_VARIABLE_DESC::default();
        unsafe {
            v.GetDesc(&mut d).unwrap();
        }
        assert_eq!((d.StartOffset, d.Size), (i as u32 * 16, 16));
    }
    let mut s = None;
    unsafe {
        d.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut s))
            .unwrap();
    }
    s.unwrap()
}
fn controls(sigma: f32, steps: u32) -> [u8; FOG_CONSTANT_BYTES] {
    let f = [
        NEAR,
        FAR,
        TAN[0],
        TAN[1],
        0.,
        0.,
        0.,
        MAX_DISTANCE,
        sigma,
        0.,
        0.,
        0.,
        0.,
        0.,
        1.,
        0.,
        SUN[0],
        SUN[1],
        SUN[2],
        0.,
        AMBIENT[0],
        AMBIENT[1],
        AMBIENT[2],
        0.,
        TINT[0],
        TINT[1],
        TINT[2],
        0.,
    ];
    let mut words = [0u32; 32];
    for (dst, v) in words[..28].iter_mut().zip(f) {
        *dst = v.to_bits();
    }
    words[28..32].copy_from_slice(&[W, H, steps, 0]);
    let mut bytes = [0u8; FOG_CONSTANT_BYTES];
    for (dst, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *dst = word.to_le_bytes();
    }
    bytes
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
    read_words_extent(d, c, t, expected, words, EXTENT)
}
fn read_words_extent(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    t: &ID3D11Texture2D,
    expected: DXGI_FORMAT,
    words: u32,
    extent: [u32; 2],
) -> Vec<u32> {
    let [width, height] = extent;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        t.GetDesc(&mut desc);
    }
    assert_eq!([desc.Width, desc.Height], extent);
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
    assert!(!map.pData.is_null() && map.RowPitch >= width * words * 4);
    let mut result = Vec::new();
    for y in 0..height {
        let bytes = unsafe {
            std::slice::from_raw_parts(
                map.pData.cast::<u8>().add((y * map.RowPitch) as usize),
                (width * words * 4) as usize,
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
    (FAR / (FAR - NEAR)) * (1. - NEAR / z)
}
#[derive(Clone, Copy)]
struct Pixel {
    original: [f32; 4],
    background: [f32; 4],
    back: f32,
    front: [f32; 4],
    front_depth: f32,
    mask: [f32; 4],
    valid: bool,
    base_valid: bool,
}
fn chart() -> [Pixel; COUNT] {
    std::array::from_fn(|i| {
        let sky = matches!(i % 7, 1 | 3);
        let present = matches!(i % 7, 2 | 3 | 5 | 6);
        let cover = match i % 7 {
            2 | 5 => 0.5,
            3 => 1.,
            _ => 0.,
        };
        let background = [0.25, 0.5, 0.75, 0.625];
        let front = if present {
            [0.75, 0.25, 0.125, cover]
        } else {
            [0.; 4]
        };
        let mut original = background;
        for k in 0..3 {
            original[k] = background[k] + (front[k] - background[k]) * cover;
        }
        let mut mask = [
            if sky { 2. } else { 1. },
            f32::from(u8::from(present)),
            1.,
            0.,
        ];
        let back = if sky { 1. } else { encoded(10.) };
        let mut front_depth = if present { encoded(4.) } else { 1. };
        let mut valid = true;
        let mut base_valid = true;
        if i % 7 == 4 {
            mask = [0.; 4];
            valid = false;
        }
        if i % 7 == 5 {
            front_depth = encoded(12.);
            valid = false;
        }
        if i == COUNT - 1 {
            original = [-1., 0., 0., 1.];
            valid = false;
            base_valid = false;
        }
        Pixel {
            original,
            background,
            back,
            front,
            front_depth,
            mask,
            valid,
            base_valid,
        }
    })
}
struct Sources {
    values: [Pixel; COUNT],
    inputs: [Input; 6],
    epoch: GraphEpoch,
    submission: u64,
}
impl Sources {
    fn new(d: &ID3D11Device, epoch: GraphEpoch, submission: u64) -> Self {
        Self::from_values(d, epoch, submission, chart())
    }
    fn from_values(
        d: &ID3D11Device,
        epoch: GraphEpoch,
        submission: u64,
        values: [Pixel; COUNT],
    ) -> Self {
        let inputs = [
            color(d, &values.map(|p| p.original), 0),
            color(d, &values.map(|p| p.background), 0),
            depth(d, &values.map(|p| p.back)),
            color(d, &values.map(|p| p.front), 0),
            depth(d, &values.map(|p| p.front_depth)),
            color(d, &values.map(|p| p.mask), 0),
        ];
        Self {
            values,
            inputs,
            epoch,
            submission,
        }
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
        let mut result = (0..6).map(|id| self.input(id)).collect::<Vec<_>>();
        for id in 6..9 {
            result.push(NativeBinding {
                id: ResourceId(id as u16),
                declared_backing: None,
                source: Source::Arena {
                    ticket: arena.ticket(set, id - 6).unwrap(),
                },
            });
        }
        result
    }
    fn verify(&self, d: &ID3D11Device, c: &ID3D11DeviceContext) {
        for (i, values) in [
            (0, self.values.map(|p| p.original)),
            (1, self.values.map(|p| p.background)),
            (3, self.values.map(|p| p.front)),
            (5, self.values.map(|p| p.mask)),
        ] {
            exact(&read_color(d, c, &self.inputs[i].texture), &values);
        }
        for (i, values) in [
            (2, self.values.map(|p| p.back)),
            (4, self.values.map(|p| p.front_depth)),
        ] {
            assert_eq!(
                read_depth(d, c, &self.inputs[i].texture)
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>(),
                values.map(f32::to_bits)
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
) -> [(&ID3D11Texture2D, &ID3D11UnorderedAccessView); 3] {
    std::array::from_fn(
        |i| match arena.view(arena.ticket(set, i).unwrap()).unwrap().native {
            NativeView::Texture {
                texture,
                uav: Some(uav),
                ..
            } => (texture, uav),
            _ => panic!("actual owned fog output"),
        },
    )
}
fn observed(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    arena: &OwnedResources,
    set: ResourceSet,
) -> [Vec<[f32; 4]>; 3] {
    outputs(arena, set).map(|(t, _)| read_color(d, c, t))
}
fn close(actual: f32, expected: f64, tol: f64) {
    assert!(
        actual.is_finite() && (f64::from(actual) - expected).abs() <= tol,
        "native {actual:?} expected {expected:?} tolerance {tol:?}"
    );
}
fn oracle(values: &[Pixel; COUNT], actual: &[Vec<[f32; 4]>; 3], sigma: f32, steps: u32) {
    let phase = 1. / (4. * std::f64::consts::PI);
    let light = std::array::from_fn::<_, 3, _>(|k| {
        f64::from(TINT[k]) * (f64::from(AMBIENT[k]) + f64::from(SUN[k]) * phase)
    });
    for (i, p) in values.iter().enumerate() {
        let col = actual[0][i];
        let optical = actual[1][i];
        let diagnostic = actual[2][i];
        if !p.valid {
            let expected = if p.base_valid { p.original } else { [0.; 4] };
            assert_eq!(col.map(f32::to_bits), expected.map(f32::to_bits));
            assert_eq!(optical, [0.; 4]);
            assert_eq!(diagnostic, [0.; 4]);
            continue;
        }
        let x = ((i % W as usize) as f64 + 0.5) / f64::from(W) * 2. - 1.;
        let y = 1. - ((i / W as usize) as f64 + 0.5) / f64::from(H) * 2.;
        let ray_z =
            1. / ((x * f64::from(TAN[0])).powi(2) + (y * f64::from(TAN[1])).powi(2) + 1.).sqrt();
        let metric = |depth: f32| {
            f64::from(NEAR) / (1. - f64::from(depth) * (1. - f64::from(NEAR) / f64::from(FAR)))
        };
        let far = if p.mask[0] == 2. {
            f64::from(MAX_DISTANCE)
        } else {
            (metric(p.back) / ray_z).min(f64::from(MAX_DISTANCE))
        };
        let coverage = if p.mask[1] == 1. {
            f64::from(p.front[3])
        } else {
            0.
        };
        let near = if coverage == 0. {
            0.
        } else {
            (metric(p.front_depth) / ray_z).min(far)
        };
        let trans_back = (-f64::from(sigma) * far).exp();
        let trans_front = (-f64::from(sigma) * near).exp();
        for k in 0..3 {
            let back = f64::from(p.background[k]) * trans_back + light[k] * (1. - trans_back);
            let front = f64::from(p.front[k]) * trans_front + light[k] * (1. - trans_front);
            close(col[k], back + (front - back) * coverage, 3e-4);
        }
        assert_eq!(col[3].to_bits(), p.original[3].to_bits());
        for (v, w) in optical
            .into_iter()
            .zip([far, near, trans_back, trans_front])
        {
            close(v, w, 2e-3);
        }
        let split = coverage > 0. && near > 0. && near < far;
        if split {
            let ratio = near / far * f64::from(steps);
            assert!(
                (ratio - ratio.round()).abs() > 1e-3,
                "fixture split must not lie on a step boundary"
            );
        }
        assert_eq!(
            diagnostic,
            [
                steps as f32 + f32::from(u8::from(split)),
                coverage as f32,
                1.,
                0.
            ]
        );
    }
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
        let mut reads: [Option<ID3D11ShaderResourceView>; 6] = std::array::from_fn(|_| None);
        let mut writes: [Option<ID3D11UnorderedAccessView>; 3] = std::array::from_fn(|_| None);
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
    let read = color(d, &[[0.25; 4]; COUNT], 0);
    let writable = color(d, &[[0.5; 4]; COUNT], D3D11_BIND_UNORDERED_ACCESS.0 as u32);
    let (mut uav, mut cb) = (None, None);
    unsafe {
        d.CreateUnorderedAccessView(&writable.texture, None, Some(&mut uav))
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
        c.CSSetShaderResources(0, Some(&[Some(read.srv)]));
        c.CSSetUnorderedAccessViews(0, 1, Some([uav].as_ptr()), None);
        c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_LINELIST);
    }
    let state = snapshot(c);
    assert_ne!(state.shader, 0);
    assert_ne!(state.cb[0], 0);
    assert_ne!(state.srvs[0], 0);
    assert_ne!(state.uavs[0], 0);
    state
}

#[test]
fn checked_owned_fog_graph_current_controls_fallback_and_guard() {
    let (d, c) = device();
    // OFF-only setup needs no optional shader, control buffer or output arena.
    let original = color(&d, &chart().map(|p| p.original), 0);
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
        &chart().map(|p| p.original),
    );
    assert_eq!((off.issued_dispatches(), off.issued_draws()), (0, 0));
    drop(off);

    let mut arena = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 3]).unwrap() else {
        panic!("real three owned fog targets")
    };
    let ep = epoch(set.generation());
    let shader = shader(&d);
    let control = unsafe { FogConstants::new(&c, ep, EXTENT).unwrap() };
    let recipe = PassRecipe::FogVolume(FogRecipe {
        plan: ON,
        pass: PASS,
        shader: &shader,
        constants: &control,
    });
    for mutation in [Mutation::SwapDepthRoles, Mutation::ExternalOutput] {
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
    let wrong = unsafe { FogConstants::new(&c, ep, [W + 1, H]).unwrap() };
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                ep,
                plans(),
                &[PassRecipe::FogVolume(FogRecipe {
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
    let foreign = unsafe { FogConstants::new(&foreign_context, ep, EXTENT).unwrap() };
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                ep,
                plans(),
                &[PassRecipe::FogVolume(FogRecipe {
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
        Err(GraphError::InvalidFogControls(ON, PASS))
    ));
    let mut invalid = controls(0.05, 16);
    invalid[112..116].copy_from_slice(&(W + 1).to_le_bytes());
    assert_eq!(
        unsafe { control.update(&c, ep, 1, &invalid) },
        Err(FogControlError::InvalidControls)
    );
    assert_eq!(
        unsafe { control.update(&c, ep, 1, &controls(0.05, 16)) },
        Err(FogControlError::StaleSubmission)
    );
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 1, Some(&arena), &rows1) },
        Err(GraphError::InvalidFogControls(ON, PASS))
    ));
    assert_eq!(observed(&d, &c, &arena, set), poison);
    assert_eq!(snapshot(&c), state);
    assert_eq!(graph.issued_dispatches(), 0);

    // All reads are this exact native producer submission; back/front depth
    // are distinct actual allocations even though both have the same format.
    unsafe {
        control.update(&c, ep, 2, &controls(0.05, 16)).unwrap();
    }
    let source2 = Sources::new(&d, ep, 2);
    source2.verify(&d, &c);
    let rows2 = source2.bindings(&arena, set);
    let mut alias = rows2.clone();
    alias[4].source = alias[2].source;
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 2, Some(&arena), &alias) },
        Err(GraphError::Logical(ExecutionError::Aliased(..)))
    ));
    let mut stale = rows2.clone();
    stale[1].source = Source::Input {
        texture: &source2.inputs[1].texture,
        srv: &source2.inputs[1].srv,
        producer_epoch: ep,
        producer_submission: 1,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 2, Some(&arena), &stale) },
        Err(GraphError::ForeignEpoch(ResourceId(1)))
    ));
    assert_eq!(observed(&d, &c, &arena, set), poison);
    assert_eq!(snapshot(&c), state);
    assert_eq!(graph.issued_dispatches(), 0);
    let receipt = unsafe {
        graph
            .execute_frame(ON, ep, 2, Some(&arena), &rows2)
            .unwrap()
    };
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
    assert_ne!(
        identity(export.texture()),
        identity(&source2.inputs[0].texture)
    );
    let out2 = observed(&d, &c, &arena, set);
    oracle(&source2.values, &out2, 0.05, 16);
    source2.verify(&d, &c);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (1, 0));
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 2, Some(&arena), &rows2) },
        Err(GraphError::Logical(ExecutionError::NonMonotonicSubmission))
    ));

    let source3 = Sources::new(&d, ep, 3);
    let rows3 = source3.bindings(&arena, set);
    assert_eq!(
        unsafe { control.update(&foreign_context, ep, 3, &controls(0.08, 32)) },
        Err(FogControlError::ForeignContext)
    );
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 3, Some(&arena), &rows3) },
        Err(GraphError::InvalidFogControls(ON, PASS))
    ));
    assert_eq!(observed(&d, &c, &arena, set), out2);
    assert_eq!(snapshot(&c), state);
    assert_eq!(graph.issued_dispatches(), 1);
    unsafe {
        control.update(&c, ep, 3, &controls(0.08, 32)).unwrap();
    }
    let receipt = unsafe {
        graph
            .execute_frame(ON, ep, 3, Some(&arena), &rows3)
            .unwrap()
    };
    assert_eq!(receipt.logical().submission(), 3);
    assert_eq!(
        receipt.exports().next().unwrap().receipt().origin(),
        ExportOrigin::DeclaredWrite
    );
    let out3 = observed(&d, &c, &arena, set);
    oracle(&source3.values, &out3, 0.08, 32);
    assert_ne!(out2[0][0], out3[0][0]);
    source3.verify(&d, &c);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    let old_ticket = arena.ticket(set, 0).unwrap();
    // Next owner submission does not inherit the previous control stamp. OFF
    // uses only actual original input, regardless of optional prior allocation.
    let source4 = Sources::new(&d, ep, 4);
    let rows4 = source4.bindings(&arena, set);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 4, Some(&arena), &rows4) },
        Err(GraphError::InvalidFogControls(ON, PASS))
    ));
    let off_rows = [source4.input(0)];
    let receipt = unsafe { graph.execute_frame(OFF, ep, 4, None, &off_rows).unwrap() };
    assert!(receipt.logical().bypass());
    assert_eq!(
        receipt.exports().next().unwrap().receipt().origin(),
        ExportOrigin::OriginalInput
    );
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&source4.inputs[0].texture)
    );
    exact(
        &read_color(&d, &c, &source4.inputs[0].texture),
        &source4.values.map(|p| p.original),
    );
    assert_eq!(
        unsafe { control.update(&c, ep, 5, &controls(f32::from_bits(1), 16)) },
        Err(FogControlError::InvalidControls)
    );
    let source5 = Sources::new(&d, ep, 5);
    let rows5 = source5.bindings(&arena, set);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 5, Some(&arena), &rows5) },
        Err(GraphError::InvalidFogControls(ON, PASS))
    ));
    let off_rows = [source5.input(0)];
    let receipt = unsafe { graph.execute_frame(OFF, ep, 5, None, &off_rows).unwrap() };
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&source5.inputs[0].texture)
    );
    assert_eq!(observed(&d, &c, &arena, set), out3);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    assert!(matches!(
        unsafe { graph.execute_frame(OFF, epoch(ep.resource_generation + 1), 6, None, &off_rows) },
        Err(GraphError::Logical(ExecutionError::ForeignEpoch))
    ));
    arena.suspend();
    assert!(matches!(
        arena.view(old_ticket),
        Err(ArenaError::StaleTicket)
    ));
    assert_eq!(arena.stats().allocations, 0);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    unsafe {
        d.GetDeviceRemovedReason().unwrap();
    }
    reduced_fixture::exercise(&d, &c, &shader);
    local_fixture::exercise(&d, &c, &shader);
    density_fixture::exercise(&d, &c, &shader);
}

#[path = "fog_graph_density/mod.rs"]
mod density_fixture;
#[path = "fog_graph_local/mod.rs"]
mod local_fixture;
#[path = "profiled_single_support/mod.rs"]
mod profiled_single;
#[path = "fog_graph_reduced/mod.rs"]
mod reduced_fixture;
#[test]
fn actual_profiled_single_g07_closed_marker_and_owner_consumer() {
    use gge_gfx_d3d11::graph_executor::ProfileError;
    use gge_profiler::frame_query::d3d11::Admission;
    use profiled_single::{Expected, consumer, copy_boundary, drain_recorded, expect_lane};
    let (d, c) = device();
    let mut arena = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 3]).unwrap() else {
        panic!("actual fog arena")
    };
    let ep = epoch(set.generation());
    let shader = shader(&d);
    let control = unsafe { FogConstants::new(&c, ep, EXTENT).unwrap() };
    let recipe = PassRecipe::FogVolume(FogRecipe {
        plan: ON,
        pass: PASS,
        shader: &shader,
        constants: &control,
    });
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, ep, plans(), &[recipe]).unwrap() };
    let state = sentinel(&d, &c, &shader);
    let output = consumer(&d, EXTENT);
    for (_, uav) in outputs(&arena, set) {
        unsafe {
            c.ClearUnorderedAccessViewFloat(uav, &[-1.; 4]);
        }
    }
    let poison = observed(&d, &c, &arena, set);
    let s1 = Sources::new(&d, ep, 1);
    let b1 = s1.bindings(&arena, set);
    let mut profiler = unsafe { graph.create_profiler(&[OFF, ON], 1).unwrap() };
    expect_lane(&profiler, 7);
    assert!(matches!(
        unsafe { graph.execute_profiled_frame(ON, ep, 1, Some(&arena), &b1, &mut profiler) },
        Err(ProfileError::Graph {
            error: GraphError::InvalidFogControls(ON, PASS),
            timing: None
        })
    ));
    assert_eq!(
        (profiler.pending_count(), graph.issued_dispatches()),
        (0, 0)
    );
    assert_eq!(observed(&d, &c, &arena, set), poison);
    assert_eq!(snapshot(&c), state);
    // A rightful same-submission current upload still succeeds; invalid
    // admission never consumed either graph stamp or timing slot.
    unsafe {
        control.update(&c, ep, 1, &controls(0.05, 16)).unwrap();
    }
    s1.verify(&d, &c);
    let frame =
        unsafe { graph.execute_profiled_frame(ON, ep, 1, Some(&arena), &b1, &mut profiler) }
            .unwrap();
    let first = copy_boundary(
        &c,
        &profiler,
        &frame,
        Expected {
            epoch: ep,
            plan: ON,
            submission: 1,
            texture: outputs(&arena, set)[0].0,
            bypass: false,
        },
        &output,
    );
    assert_eq!(first.admission(), Admission::Recorded);
    assert_eq!(profiler.pending_count(), 1);
    let actual = observed(&d, &c, &arena, set);
    oracle(&s1.values, &actual, 0.05, 16);
    exact(&read_color(&d, &c, &output), &actual[0]);
    s1.verify(&d, &c);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (1, 0));
    let s2 = Sources::new(&d, ep, 2);
    let b2 = s2.bindings(&arena, set);
    unsafe {
        control.update(&c, ep, 2, &controls(0.08, 32)).unwrap();
    }
    let frame =
        unsafe { graph.execute_profiled_frame(ON, ep, 2, Some(&arena), &b2, &mut profiler) }
            .unwrap();
    let second = copy_boundary(
        &c,
        &profiler,
        &frame,
        Expected {
            epoch: ep,
            plan: ON,
            submission: 2,
            texture: outputs(&arena, set)[0].0,
            bypass: false,
        },
        &output,
    );
    assert_eq!(second.admission(), Admission::Full);
    assert_eq!(profiler.pending_count(), 1);
    let actual = observed(&d, &c, &arena, set);
    oracle(&s2.values, &actual, 0.08, 32);
    exact(&read_color(&d, &c, &output), &actual[0]);
    s2.verify(&d, &c);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    // OFF selected while the one real query slot remains occupied: only a
    // current owned original and separately verified actual consumer, no CB
    // upload or effect command. No invented aggregate or additional marker.
    let original = color(&d, &chart().map(|p| p.original), 0);
    let rows = [NativeBinding {
        id: ResourceId(0),
        declared_backing: Some(11),
        source: Source::Input {
            texture: &original.texture,
            srv: &original.srv,
            producer_epoch: ep,
            producer_submission: 3,
        },
    }];
    let frame =
        unsafe { graph.execute_profiled_frame(OFF, ep, 3, None, &rows, &mut profiler) }.unwrap();
    let off = copy_boundary(
        &c,
        &profiler,
        &frame,
        Expected {
            epoch: ep,
            plan: OFF,
            submission: 3,
            texture: &original.texture,
            bypass: true,
        },
        &output,
    );
    assert_eq!(off.admission(), Admission::NoDispatch);
    assert_eq!(profiler.pending_count(), 1);
    exact(&read_color(&d, &c, &output), &chart().map(|p| p.original));
    assert_eq!(observed(&d, &c, &arena, set), actual);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    drain_recorded(&mut profiler, first, second, off, 7);
}

#[path = "fog_graph_intent/mod.rs"]
mod intent_fixture;

#[path = "depth_hierarchy_graph/mod.rs"]
mod depth_hierarchy_graph;
