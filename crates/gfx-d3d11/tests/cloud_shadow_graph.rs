#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual owned G08 native graph, sparse shader slots and original P06.1
//! cloud march. Exact original HLSL + real FXC include; independent f64
//! extinction/receiver chart. No real Legacy/effect/FPS/physical claim.
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{
    graph_executor::{
        CLOUD_SHADOW_RECEIVER_BYTES, CLOUD_SHADOW_VOLUME_BYTES, CloudShadowConstants,
        CloudShadowControlError, CloudShadowRecipe, ComputeRecipe, GraphError, GraphExecutor,
        NativeBinding, PassRecipe, Source,
    },
    pass_state::{Bindings, Compute, PassError, PassOutcome, PassScope, Range, Shader},
    resources::{
        ArenaError, Configured, NativeView, OwnedResources, ResourceDesc, ResourceSet,
        TextureFormat, TextureRole,
    },
};
use std::{
    cell::Cell,
    ffi::{CStr, c_void},
    num::NonZeroU64,
};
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
    core::{Error, HRESULT, IUnknown, Interface, PCSTR, s},
};
#[path = "cloud_shadow_graph/self_shadow.rs"]
mod self_shadow_fixture;
const W: u32 = 5;
const H: u32 = 3;
const EXTENT: [u32; 2] = [W, H];
const COUNT: usize = (W * H) as usize;
const OFF: PlanId = PlanId(0);
const ON: PlanId = PlanId(1);
const PASS: PassId = PassId(10);
const SHADOW: &[u8] = include_bytes!("../../../shaders/cloud/cloud_shadow_cs.hlsl");
const VOLUME: &[u8] = include_bytes!("../../../shaders/cloud/cloud_volume_cs.hlsl");
fn shape(domain: Domain) -> Shape {
    Shape {
        width: W,
        height: H,
        samples: 1,
        format: if domain == Domain::CloudShadowDepth {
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
    SwapComponentRoles,
    ExternalOutput,
}
fn plan(id: PlanId, mutation: Mutation) -> CheckedExecutionPlan {
    let mut resources = [
        Domain::SceneLinearRec709,
        Domain::CloudShadowDirect,
        Domain::CloudShadowDepth,
        Domain::CloudShadowNormal,
        Domain::CloudShadowReceiverMask,
        Domain::SceneLinearRec709,
        Domain::CloudShadowOptical,
        Domain::CloudShadowDiagnostic,
    ]
    .map(shape)
    .into_iter()
    .enumerate()
    .map(|(i, shape)| Resource {
        id: ResourceId(i as u16),
        shape,
        storage: if i < 5 {
            Storage::Input {
                backing: i as u64 + 11,
            }
        } else {
            Storage::Retained
        },
    })
    .collect::<Vec<_>>();
    if matches!(mutation, Mutation::ExternalOutput) {
        resources[5].storage = Storage::ExternalOutput { backing: 90 };
    }
    let mut reads = resources[..5]
        .iter()
        .map(|r| Port {
            id: r.id,
            expected: r.shape,
        })
        .collect::<Vec<_>>();
    if matches!(mutation, Mutation::SwapComponentRoles) {
        reads.swap(1, 3);
    }
    let writes = resources[5..]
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
        name: "owned G08 cloud shadow",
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
        ([ResourceId(5)], Mode::Execute)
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

struct ExactInclude {
    opened: Cell<u32>,
    closed: Cell<u32>,
}
impl ID3DInclude_Impl for ExactInclude {
    fn Open(
        &self,
        kind: D3D_INCLUDE_TYPE,
        name: &PCSTR,
        _parent: *const c_void,
        data: *mut *mut c_void,
        len: *mut u32,
    ) -> windows::core::Result<()> {
        if kind != D3D_INCLUDE_LOCAL
            || name.is_null()
            || data.is_null()
            || len.is_null()
            || unsafe { CStr::from_ptr(name.as_ptr().cast()) }.to_bytes() != b"cloud_volume_cs.hlsl"
        {
            return Err(Error::from_hresult(HRESULT(0x80004005u32 as i32)));
        }
        // Exactly the immutable reviewed source bytes; no disk or arbitrary paths.
        unsafe {
            *data = VOLUME.as_ptr().cast_mut().cast();
            *len = VOLUME.len() as u32;
        }
        self.opened.set(self.opened.get() + 1);
        Ok(())
    }
    fn Close(&self, data: *const c_void) -> windows::core::Result<()> {
        if data != VOLUME.as_ptr().cast() || self.closed.get() >= self.opened.get() {
            return Err(Error::from_hresult(HRESULT(0x80004005u32 as i32)));
        }
        self.closed.set(self.closed.get() + 1);
        Ok(())
    }
}
fn shader(d: &ID3D11Device, shadow: bool) -> ID3D11ComputeShader {
    let exact = ExactInclude {
        opened: Cell::new(0),
        closed: Cell::new(0),
    };
    let include = ID3DInclude::new(&exact);
    let macros = [
        D3D_SHADER_MACRO {
            Name: s!("GGE_CLOUD_WEATHER_REFERENCE"),
            Definition: s!("1"),
        },
        D3D_SHADER_MACRO {
            Name: s!("GGE_CLOUD_TEMPORAL_MARCH"),
            Definition: s!("1"),
        },
        D3D_SHADER_MACRO::default(),
    ];
    let (source, name, entry, defines, loader) = if shadow {
        (
            SHADOW,
            s!("cloud_shadow_cs.hlsl"),
            s!("CSCloudShadow"),
            None,
            Some(&*include),
        )
    } else {
        (
            VOLUME,
            s!("cloud_volume_cs.hlsl"),
            s!("CSCloudTemporalMarch"),
            Some(macros.as_ptr()),
            None,
        )
    };
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            name,
            defines,
            loader,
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
        panic!("actual original G08 FXC {entry:?}: {e:?} {detail:?}");
    }
    assert_eq!(exact.opened.get(), exact.closed.get());
    assert_eq!(exact.opened.get() > 0, shadow);
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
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
    let (reads, writes, offset, cb_count): (&[&str], &[&str], usize, u32) = if shadow {
        (
            &[
                "OwnedOriginal",
                "OwnedSunDirect",
                "NativeDepth",
                "NativeNormal",
                "ReceiverMask",
            ],
            &["ShadowColor", "ShadowOptical", "ShadowDiagnostic"],
            2,
            2,
        )
    } else {
        (
            &["Background", "RayDepth"],
            &["Composite", "ScatterT", "CloudGeometry"],
            0,
            1,
        )
    };
    assert_eq!(
        (desc.Version, desc.ConstantBuffers, desc.BoundResources),
        (
            0x0005_0050,
            cb_count,
            (reads.len() + writes.len()) as u32 + cb_count
        )
    );
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { reflection.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        64
    );
    assert_eq!([x, y, z], [8, 8, 1]);
    let mut seen = std::collections::HashSet::new();
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            reflection.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        assert_eq!(b.BindCount, 1);
        let name = unsafe { CStr::from_ptr(b.Name.as_ptr().cast()) }
            .to_str()
            .unwrap();
        assert!(seen.insert((b.Type.0, b.BindPoint)));
        match b.Type {
            D3D_SIT_CBUFFER => assert_eq!(
                name,
                ["CloudReference", "ShadowReceiver"][b.BindPoint as usize]
            ),
            D3D_SIT_TEXTURE => {
                assert_eq!(name, reads[b.BindPoint as usize - offset]);
                assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
                assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
            }
            D3D_SIT_UAV_RWTYPED => {
                assert_eq!(name, writes[b.BindPoint as usize - offset]);
                assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
                assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
            }
            other => panic!("unexpected native cloud binding {other:?}"),
        }
    }
    for (name, size, variables) in [
        (s!("CloudReference"), 144u32, 9u32),
        (s!("ShadowReceiver"), 32, 2),
    ]
    .into_iter()
    .take(cb_count as usize)
    {
        let cb = unsafe { reflection.GetConstantBufferByName(name) }.unwrap();
        let mut d = D3D11_SHADER_BUFFER_DESC::default();
        unsafe {
            cb.GetDesc(&mut d).unwrap();
        }
        assert_eq!((d.Size, d.Variables), (size, variables));
        for n in 0..variables {
            let v = unsafe { cb.GetVariableByIndex(n) }.unwrap();
            let mut vd = D3D11_SHADER_VARIABLE_DESC::default();
            unsafe {
                v.GetDesc(&mut vd).unwrap();
            }
            assert_eq!((vd.StartOffset, vd.Size), (n * 16, 16));
        }
    }
    let mut shader = None;
    unsafe {
        d.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut shader))
            .unwrap();
    }
    shader.unwrap()
}
const ORIGIN: [f32; 3] = [0.; 3];
const LOW: [f32; 3] = [-20., 5., 0.];
const HIGH: [f32; 3] = [20., 15., 20.];
const SUN: [f32; 3] = [0., 1., 0.];
const WIND: [f32; 3] = [1., 0., -0.5];
const SCALE: f32 = 0.1;
const VARIATION: f32 = 0.5;
const EXTINCTION: f32 = 0.1;
const SEED: u32 = 0x1234;
const WEATHER: [f32; 4] = [1., 1., 0.1875, 0.15625];
const NEAR: f32 = 1.;
const FAR: f32 = 64.;
const TAN: [f32; 2] = [0.2, 0.2];
fn wire(
    time: f32,
    steps: u32,
    strength: f32,
) -> (
    [u8; CLOUD_SHADOW_VOLUME_BYTES],
    [u8; CLOUD_SHADOW_RECEIVER_BYTES],
) {
    let f = [
        ORIGIN[0], ORIGIN[1], ORIGIN[2], time, LOW[0], LOW[1], LOW[2], EXTINCTION, HIGH[0],
        HIGH[1], HIGH[2], VARIATION, WIND[0], WIND[1], WIND[2], SCALE, SUN[0], SUN[1], SUN[2], 0.,
        1., 0.5, 0.25, 0., 0.125, 0.25, 0.375, 0.,
    ];
    let mut words = [0u32; 36];
    for (dst, value) in words[..28].iter_mut().zip(f) {
        *dst = value.to_bits();
    }
    words[28..32].copy_from_slice(&[W, H, steps, SEED]);
    for (dst, value) in words[32..].iter_mut().zip(WEATHER) {
        *dst = value.to_bits();
    }
    let mut volume = [0u8; CLOUD_SHADOW_VOLUME_BYTES];
    for (dst, w) in volume.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *dst = w.to_le_bytes();
    }
    let mut receiver = [0u8; CLOUD_SHADOW_RECEIVER_BYTES];
    for (dst, v) in receiver
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip([NEAR, FAR, TAN[0], TAN[1], strength, 0., 0., 0.])
    {
        *dst = v.to_bits().to_le_bytes();
    }
    (volume, receiver)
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
    // writable native DSV. Authored current owner ground receiver depth, not inferred game sky.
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
    (FAR / (FAR - NEAR)) * (1. - NEAR / z)
}
#[derive(Clone, Copy)]
struct Pixel {
    base: [f32; 4],
    direct: [f32; 4],
    depth: f32,
    normal: [f32; 4],
    mask: [f32; 4],
    class: u8,
    base_valid: bool,
}
fn chart() -> [Pixel; COUNT] {
    // class 0 invalid/unqualified,1 qualified finite ray hit,2 qualified miss.
    let p = Pixel {
        base: [1., 2., 3., 0.625],
        direct: [0.25, 0.5, 0.75, 0.],
        depth: encoded(10.),
        normal: [0., 1., 0., 1.],
        mask: [1., 0., 1., 0.],
        class: 1,
        base_valid: true,
    };
    [
        p,
        p,
        p,
        p,
        p,
        p,
        Pixel {
            depth: encoded(30.),
            class: 2,
            ..p
        }, // upward ray outside cloud z extent
        Pixel {
            mask: [0.; 4],
            class: 0,
            ..p
        },
        Pixel {
            depth: 1.,
            class: 0,
            ..p
        },
        Pixel {
            normal: [0., -1., 0., 1.],
            class: 0,
            ..p
        },
        Pixel {
            direct: [1.25, 0.5, 0.75, 0.],
            class: 0,
            ..p
        },
        Pixel {
            direct: [0.; 4],
            class: 0,
            ..p
        },
        Pixel {
            base: [-1., 2., 3., 1.],
            class: 0,
            base_valid: false,
            ..p
        },
        Pixel {
            base: [f32::from_bits(1), -0., 3., -0.],
            direct: [0., 0., 0.75, 0.],
            ..p
        },
        Pixel {
            direct: [f32::from_bits(0x80000001), 0.5, 0.75, 0.],
            class: 0,
            ..p
        },
    ]
}
struct Sources {
    values: [Pixel; COUNT],
    inputs: [Input; 5],
}
impl Sources {
    fn new(d: &ID3D11Device) -> Self {
        let values = chart();
        let inputs = [
            color(d, &values.map(|p| p.base), 0),
            color(
                d,
                &values.map(|p| p.direct),
                D3D11_BIND_UNORDERED_ACCESS.0 as u32,
            ),
            depth(d, &values.map(|p| p.depth)),
            color(d, &values.map(|p| p.normal), 0),
            color(d, &values.map(|p| p.mask), 0),
        ];
        Self { values, inputs }
    }
    fn input(&self, id: usize, epoch: GraphEpoch, submission: u64) -> NativeBinding<'_> {
        let v = &self.inputs[id];
        NativeBinding {
            id: ResourceId(id as u16),
            declared_backing: Some(id as u64 + 11),
            source: Source::Input {
                texture: &v.texture,
                srv: &v.srv,
                producer_epoch: epoch,
                producer_submission: submission,
            },
        }
    }
    fn bindings(
        &self,
        arena: &OwnedResources,
        set: ResourceSet,
        epoch: GraphEpoch,
        submission: u64,
    ) -> Vec<NativeBinding<'_>> {
        let mut result = (0..5)
            .map(|id| self.input(id, epoch, submission))
            .collect::<Vec<_>>();
        for id in 5..8 {
            result.push(NativeBinding {
                id: ResourceId(id as u16),
                declared_backing: None,
                source: Source::Arena {
                    ticket: arena.ticket(set, id - 5).unwrap(),
                },
            });
        }
        result
    }
    fn verify(&self, d: &ID3D11Device, c: &ID3D11DeviceContext) {
        for (i, values) in [
            (0, self.values.map(|p| p.base)),
            (1, self.values.map(|p| p.direct)),
            (3, self.values.map(|p| p.normal)),
            (4, self.values.map(|p| p.mask)),
        ] {
            exact(&read_color(d, c, &self.inputs[i].texture), &values);
        }
        assert_eq!(
            read_depth(d, c, &self.inputs[2].texture)
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
            self.values.map(|p| p.depth.to_bits())
        );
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
            _ => panic!("actual owned shadow output"),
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

fn smooth(x: f64) -> f64 {
    let v = x.clamp(0., 1.);
    v * v * (3. - 2. * v)
}
fn lattice(cell: [i32; 3]) -> f64 {
    let [x, y, z] = cell.map(|v| v as u32);
    let mut h =
        SEED ^ x.wrapping_mul(0x9e3779b9) ^ y.wrapping_mul(0x85ebca6b) ^ z.wrapping_mul(0xc2b2ae35);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    f64::from(h >> 8) / 16777215.
}
fn noise(point: [f64; 3]) -> f64 {
    let cell = point.map(|v| v.floor() as i32);
    let w = std::array::from_fn::<_, 3, _>(|i| smooth(point[i] - f64::from(cell[i])));
    // Independent tensor-product interpolation, not the shader's ordered lerp.
    let mut sum = 0.;
    for x in 0..=1 {
        for y in 0..=1 {
            for z in 0..=1 {
                let f = |i: usize, b: i32| if b == 0 { 1. - w[i] } else { w[i] };
                sum +=
                    lattice([cell[0] + x, cell[1] + y, cell[2] + z]) * f(0, x) * f(1, y) * f(2, z);
            }
        }
    }
    sum
}
fn density(p: [f64; 3], time: f32) -> f64 {
    let q =
        std::array::from_fn(|i| (p[i] - f64::from(WIND[i]) * f64::from(time)) * f64::from(SCALE));
    let [coverage, gain, feather, taper] = WEATHER.map(f64::from);
    let broad = noise([q[0] * 0.25, 11., q[2] * 0.25]);
    let mask = smooth((broad - (1. - coverage)) / feather);
    let height = ((p[1] - f64::from(LOW[1])) / f64::from(HIGH[1] - LOW[1])).clamp(0., 1.);
    let shape = smooth(height / taper) * smooth((1. - height) / taper);
    let detail = smooth((noise(q) - 0.2) / 0.6);
    let v = f64::from(VARIATION);
    f64::from(EXTINCTION) * gain * mask * shape * ((1. - v) + v * detail)
}
fn world(i: usize, depth: f32) -> [f64; 3] {
    let z = f64::from(NEAR) / (1. - f64::from(depth) * (1. - f64::from(NEAR) / f64::from(FAR)));
    let x = ((i % W as usize) as f64 + 0.5) / f64::from(W) * 2. - 1.;
    let y = 1. - ((i / W as usize) as f64 + 0.5) / f64::from(H) * 2.;
    [x * f64::from(TAN[0]) * z, y * f64::from(TAN[1]) * z, z]
}
fn exact_outputs(a: &[Vec<[f32; 4]>; 3], b: &[Vec<[f32; 4]>; 3]) {
    for (x, y) in a.iter().zip(b) {
        exact(x, y);
    }
}
fn oracle(
    values: &[Pixel; COUNT],
    actual: &[Vec<[f32; 4]>; 3],
    time: f32,
    steps: u32,
    strength: f32,
) -> Vec<usize> {
    let mut positive = Vec::new();
    for (i, p) in values.iter().enumerate() {
        let color = actual[0][i];
        let optical = actual[1][i];
        let diag = actual[2][i];
        if p.class != 1 {
            let expected = if p.base_valid { p.base } else { [0.; 4] };
            assert_eq!(
                color.map(f32::to_bits),
                expected.map(f32::to_bits),
                "fallback pixel {i}"
            );
            assert_eq!(optical, [0., 0., 1., 0.]);
            assert_eq!(diag, [f32::from(u8::from(p.class == 2)), 0., 0., 0.]);
            continue;
        }
        let origin = world(i, p.depth);
        let entry = f64::from(LOW[1]) - origin[1];
        let exit = f64::from(HIGH[1]) - origin[1];
        assert!(
            (f64::from(LOW[0])..=f64::from(HIGH[0])).contains(&origin[0])
                && (f64::from(LOW[2])..=f64::from(HIGH[2])).contains(&origin[2])
        );
        let dt = (exit - entry) / f64::from(steps);
        let tau = (0..steps)
            .map(|k| {
                density(
                    [
                        origin[0],
                        origin[1] + entry + (f64::from(k) + 0.5) * dt,
                        origin[2],
                    ],
                    time,
                ) * dt
            })
            .sum::<f64>();
        let tr = (-tau).exp();
        let opacity = 1. - tr;
        for (v, w) in optical.into_iter().zip([entry, exit, tr, f64::from(steps)]) {
            close(v, w, 8e-4);
        }
        let mut changed = false;
        for (k, actual_color) in color.iter().take(3).copied().enumerate() {
            let delta = f64::from(p.direct[k]) * opacity * f64::from(strength);
            if delta < f64::from(f32::MIN_POSITIVE) {
                assert_eq!(actual_color.to_bits(), p.base[k].to_bits());
            } else {
                close(actual_color, (f64::from(p.base[k]) - delta).max(0.), 8e-4);
            }
            changed |= actual_color.to_bits() != p.base[k].to_bits();
        }
        assert_eq!(color[3].to_bits(), p.base[3].to_bits());
        assert_eq!(diag, [1., 1., f32::from(u8::from(changed)), 0.]);
        if tr < 0.999 && changed {
            positive.push(i);
        }
    }
    assert!(
        positive.len() >= 3,
        "non-vacuous positive actual direct-only attenuation: {positive:?}"
    );
    positive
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
        let mut cb = [None, None];
        let mut reads: [Option<ID3D11ShaderResourceView>; 7] = std::array::from_fn(|_| None);
        let mut writes: [Option<ID3D11UnorderedAccessView>; 5] = std::array::from_fn(|_| None);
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
fn buffer(d: &ID3D11Device, bytes: u32, bind: u32, structured: bool) -> ID3D11Buffer {
    let mut b = None;
    unsafe {
        d.CreateBuffer(
            &D3D11_BUFFER_DESC {
                ByteWidth: bytes,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: bind,
                MiscFlags: if structured {
                    D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32
                } else {
                    0
                },
                StructureByteStride: if structured { 4 } else { 0 },
                ..Default::default()
            },
            None,
            Some(&mut b),
        )
        .unwrap();
    }
    b.unwrap()
}
fn uav(d: &ID3D11Device, t: &Input) -> ID3D11UnorderedAccessView {
    let mut u = None;
    unsafe {
        d.CreateUnorderedAccessView(&t.texture, None, Some(&mut u))
            .unwrap();
    }
    u.unwrap()
}
fn read_counter(d: &ID3D11Device, c: &ID3D11DeviceContext, u: &ID3D11UnorderedAccessView) -> u32 {
    let b = buffer(d, 4, 0, false);
    let mut staging = None;
    unsafe {
        d.CreateBuffer(
            &D3D11_BUFFER_DESC {
                ByteWidth: 4,
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut staging),
        )
        .unwrap();
    }
    let staging = staging.unwrap();
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        c.CopyStructureCount(&b, 0, u);
        c.CopyResource(&staging, &b);
        c.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
            .unwrap();
        assert!(!map.pData.is_null());
        let count = map.pData.cast::<u32>().read_unaligned();
        c.Unmap(&staging, 0);
        count
    }
}
struct Sentinel {
    prefix: [Input; 2],
    prefix_color: Input,
    prefix_uav: ID3D11UnorderedAccessView,
    counter: ID3D11UnorderedAccessView,
    touched_write: Input,
    state: State,
}
impl Sentinel {
    fn new(d: &ID3D11Device, c: &ID3D11DeviceContext, shader: &ID3D11ComputeShader) -> Self {
        let prefix = [
            color(d, &[[0.125; 4]; COUNT], 0),
            color(d, &[[0.25; 4]; COUNT], 0),
        ];
        let prefix_color = color(
            d,
            &[[0.625; 4]; COUNT],
            D3D11_BIND_UNORDERED_ACCESS.0 as u32,
        );
        let prefix_uav = uav(d, &prefix_color);
        let touched_read = color(d, &[[0.375; 4]; COUNT], 0);
        let touched_write = color(
            d,
            &[[0.875; 4]; COUNT],
            D3D11_BIND_UNORDERED_ACCESS.0 as u32,
        );
        let touched_uav = uav(d, &touched_write);
        let b = buffer(d, 64, D3D11_BIND_UNORDERED_ACCESS.0 as u32, true);
        let mut counter = None;
        unsafe {
            d.CreateUnorderedAccessView(
                &b,
                Some(&D3D11_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_UNKNOWN,
                    ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D11_BUFFER_UAV {
                            FirstElement: 0,
                            NumElements: 16,
                            Flags: D3D11_BUFFER_UAV_FLAG_COUNTER.0 as u32,
                        },
                    },
                }),
                Some(&mut counter),
            )
            .unwrap();
        }
        let counter = counter.unwrap();
        let cb = [
            Some(buffer(d, 16, D3D11_BIND_CONSTANT_BUFFER.0 as u32, false)),
            Some(buffer(d, 32, D3D11_BIND_CONSTANT_BUFFER.0 as u32, false)),
        ];
        unsafe {
            c.CSSetShader(shader, None);
            c.CSSetConstantBuffers(0, Some(&cb));
            c.CSSetShaderResources(
                0,
                Some(&[Some(prefix[0].srv.clone()), Some(prefix[1].srv.clone())]),
            );
            c.CSSetShaderResources(6, Some(&[Some(touched_read.srv)]));
            c.CSSetUnorderedAccessViews(
                0,
                2,
                Some([Some(counter.clone()), Some(prefix_uav.clone())].as_ptr()),
                Some([7, u32::MAX].as_ptr()),
            );
            c.CSSetUnorderedAccessViews(4, 1, Some([Some(touched_uav)].as_ptr()), None);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_LINELIST);
        }
        let state = snapshot(c);
        assert!(state.cb.iter().all(|v| *v != 0));
        assert_ne!(state.srvs[0], 0);
        assert_ne!(state.srvs[1], 0);
        assert_ne!(state.srvs[6], 0);
        assert_ne!(state.uavs[0], 0);
        assert_ne!(state.uavs[1], 0);
        assert_ne!(state.uavs[4], 0);
        Self {
            prefix,
            prefix_color,
            prefix_uav,
            counter,
            touched_write,
            state,
        }
    }
    fn verify(&self, d: &ID3D11Device, c: &ID3D11DeviceContext) {
        assert_eq!(snapshot(c), self.state);
        assert_eq!(read_counter(d, c, &self.counter), 7);
        exact(
            &read_color(d, c, &self.prefix[0].texture),
            &[[0.125; 4]; COUNT],
        );
        exact(
            &read_color(d, c, &self.prefix[1].texture),
            &[[0.25; 4]; COUNT],
        );
        exact(
            &read_color(d, c, &self.prefix_color.texture),
            &[[0.625; 4]; COUNT],
        );
        exact(
            &read_color(d, c, &self.touched_write.texture),
            &[[0.875; 4]; COUNT],
        );
    }
}
/// Actual original P06.1 temporal march on independent explicit ray source,
/// not the cloud shadow shader or an inferred result. Same volume wire except
/// camera origin replaced by exact authored receiver position. Same extent
/// and all identical sun/wind/time/seed/weather/quality/box/extinction bytes.
fn compare_original_march(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    march: &ID3D11ComputeShader,
    volume: [u8; CLOUD_SHADOW_VOLUME_BYTES],
    source: &Sources,
    shadow_hits: (&[Vec<[f32; 4]>; 3], &[usize]),
    sentinel: &Sentinel,
) {
    let (shadow, hits) = shadow_hits;
    let base = color(d, &[[0., 0., 0., 1.]; COUNT], 0);
    let ray = color(d, &[[SUN[0], SUN[1], SUN[2], 100000.]; COUNT], 0);
    let output = [
        color(d, &[[0.; 4]; COUNT], D3D11_BIND_UNORDERED_ACCESS.0 as u32),
        color(d, &[[0.; 4]; COUNT], D3D11_BIND_UNORDERED_ACCESS.0 as u32),
        color(d, &[[0.; 4]; COUNT], D3D11_BIND_UNORDERED_ACCESS.0 as u32),
    ];
    let cb = buffer(
        d,
        CLOUD_SHADOW_VOLUME_BYTES as u32,
        D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        false,
    );
    let reads = [Some(base.srv), Some(ray.srv)];
    let writes = output.each_ref().map(|t| Some(uav(d, t)));
    let constants = [Some(cb.clone())];
    let pass = Compute {
        shader: Shader {
            shader: march,
            classes: &[],
        },
        bindings: Bindings {
            constants: Range {
                start: 0,
                values: &constants,
            },
            reads: Range {
                start: 0,
                values: &reads,
            },
            samplers: Range::default(),
        },
        outputs: Range {
            start: 0,
            values: &writes,
        },
        groups: [1, 1, 1],
    };
    for &i in hits.iter().take(3) {
        let mut wire = volume;
        let receiver = world(i, source.values[i].depth).map(|v| v as f32);
        for (dst, v) in wire[..12].as_chunks_mut::<4>().0.iter_mut().zip(receiver) {
            *dst = v.to_bits().to_le_bytes();
        }
        assert_eq!(&wire[12..], &volume[12..]);
        unsafe {
            c.UpdateSubresource(&cb, 0, None, wire.as_ptr().cast(), 0, 0);
        }
        {
            let mut scope = unsafe { PassScope::attach(c).unwrap() };
            assert_eq!(
                unsafe { scope.with_compute(true, &pass, |op| op.dispatch()) },
                Ok(PassOutcome::Executed(()))
            );
        }
        let st = read_color(d, c, &output[1].texture);
        let geo = read_color(d, c, &output[2].texture);
        for (st, geo) in st.into_iter().zip(geo) {
            close(st[3], f64::from(shadow[1][i][2]), 8e-4);
            close(geo[1], f64::from(shadow[1][i][0]), 8e-4);
            close(geo[2], f64::from(shadow[1][i][1]), 8e-4);
            assert_eq!(geo[3], 100000.);
            assert!(st[3] < 1.);
        }
        sentinel.verify(d, c);
    }
}
#[test]
fn checked_sparse_cloud_shadow_graph_original_march_equivalence_and_prefix_guard() {
    let (d, c) = device();
    let source = Sources::new(&d);
    let mut off = unsafe {
        GraphExecutor::attach_mixed(&c, epoch(1), vec![plan(OFF, Mutation::None)], &[]).unwrap()
    };
    let off_rows = [source.input(0, epoch(1), 0)];
    let initial = snapshot(&c);
    let receipt = unsafe {
        off.execute_frame(OFF, epoch(1), 0, None, &off_rows)
            .unwrap()
    };
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&source.inputs[0].texture)
    );
    assert_eq!((off.issued_dispatches(), off.issued_draws()), (0, 0));
    assert_eq!(snapshot(&c), initial);
    drop(off);
    let mut arena = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 3]).unwrap() else {
        panic!("actual shadow output arena")
    };
    let ep = epoch(set.generation());
    let shadow_shader = shader(&d, true);
    let march = shader(&d, false);
    let control = unsafe { CloudShadowConstants::new(&c, ep, EXTENT).unwrap() };
    let recipe = PassRecipe::CloudShadow(CloudShadowRecipe {
        plan: ON,
        pass: PASS,
        shader: &shadow_shader,
        constants: &control,
    });
    for mutation in [Mutation::SwapComponentRoles, Mutation::ExternalOutput] {
        assert!(matches!(
            unsafe { GraphExecutor::attach_mixed(&c, ep, vec![plan(ON, mutation)], &[recipe]) },
            Err(GraphError::InvalidRecipe(ON, PASS))
        ));
    }
    let generic = PassRecipe::Compute(ComputeRecipe {
        plan: ON,
        pass: PASS,
        shader: &shadow_shader,
        classes: &[],
        constants: &[],
        samplers: &[],
        threads: [8, 8],
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, ep, plans(), &[generic]) },
        Err(GraphError::InvalidRecipe(ON, PASS))
    ));
    let (other, foreign_context) = device();
    let foreign_source = Sources::new(&other);
    let foreign = unsafe { CloudShadowConstants::new(&foreign_context, ep, EXTENT).unwrap() };
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                ep,
                plans(),
                &[PassRecipe::CloudShadow(CloudShadowRecipe {
                    plan: ON,
                    pass: PASS,
                    shader: &shadow_shader,
                    constants: &foreign,
                })],
            )
        },
        Err(GraphError::InvalidRecipe(ON, PASS))
    ));
    let mut graph = unsafe { GraphExecutor::attach_mixed(&c, ep, plans(), &[recipe]).unwrap() };
    let sentinel = Sentinel::new(&d, &c, &shadow_shader);
    for (_, uav) in outputs(&arena, set) {
        unsafe {
            c.ClearUnorderedAccessViewFloat(uav, &[-1.; 4]);
        }
    }
    let poison = observed(&d, &c, &arena, set);
    assert!(poison.iter().flatten().all(|p| *p == [-1.; 4]));
    source.verify(&d, &c);
    let (volume, receiver) = wire(2., 16, 0.75);
    let rows = source.bindings(&arena, set, ep, 1);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 1, Some(&arena), &rows) },
        Err(GraphError::InvalidCloudShadowControls(ON, PASS))
    ));
    // Actual dual-CB stale/malformed attempts publish no proof.
    for (submission, (is_volume, word, bits)) in [
        (true, 28, W + 1),
        (true, 32, 0),
        (true, 7, 1),
        (true, 17, 0),
        (true, 30, 17),
        (false, 4, 0),
        (false, 6, 1),
        (false, 0, f32::NAN.to_bits()),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, v)| (i as u64 + 1, v))
    {
        let (mut v, mut r) = (volume, receiver);
        let bytes = if is_volume {
            v.as_mut_slice()
        } else {
            r.as_mut_slice()
        };
        bytes[word * 4..word * 4 + 4].copy_from_slice(&bits.to_le_bytes());
        if is_volume && word == 17 {
            v[64..68].copy_from_slice(&1.0f32.to_bits().to_le_bytes());
        }

        assert_eq!(
            unsafe { control.update(&c, ep, submission, &v, &r) },
            Err(CloudShadowControlError::InvalidControls)
        );
        let rows = source.bindings(&arena, set, ep, submission);
        assert!(matches!(
            unsafe { graph.execute_frame(ON, ep, submission, Some(&arena), &rows) },
            Err(GraphError::InvalidCloudShadowControls(ON, PASS))
        ));
    }
    exact_outputs(&observed(&d, &c, &arena, set), &poison);
    sentinel.verify(&d, &c);
    assert_eq!(graph.issued_dispatches(), 0);
    unsafe {
        control.update(&c, ep, 9, &volume, &receiver).unwrap();
    }
    assert_eq!(
        unsafe { control.update(&c, ep, 9, &volume, &receiver) },
        Err(CloudShadowControlError::StaleSubmission)
    );
    let rows = source.bindings(&arena, set, ep, 9);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 9, Some(&arena), &rows) },
        Err(GraphError::InvalidCloudShadowControls(ON, PASS))
    ));
    unsafe {
        control.update(&c, ep, 10, &volume, &receiver).unwrap();
    }
    let rows = source.bindings(&arena, set, ep, 10);
    let mut alias = rows.clone();
    alias[3].source = alias[1].source;
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 10, Some(&arena), &alias) },
        Err(GraphError::Logical(ExecutionError::Aliased(..)))
    ));
    let mut stale = rows.clone();
    stale[4] = source.input(4, ep, 9);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 10, Some(&arena), &stale) },
        Err(GraphError::ForeignEpoch(ResourceId(4)))
    ));
    let mut foreign_rows = rows.clone();
    foreign_rows[3] = foreign_source.input(3, ep, 10);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 10, Some(&arena), &foreign_rows) },
        Err(GraphError::ForeignDevice(ResourceId(3)))
    ));

    exact_outputs(&observed(&d, &c, &arena, set), &poison);
    sentinel.verify(&d, &c);
    assert_eq!(graph.issued_dispatches(), 0);
    let receipt = unsafe {
        graph
            .execute_frame(ON, ep, 10, Some(&arena), &rows)
            .unwrap()
    };
    assert_eq!(
        (
            receipt.logical().epoch(),
            receipt.logical().plan(),
            receipt.logical().submission(),
            receipt.logical().bypass()
        ),
        (ep, ON, 10, false)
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
        identity(&source.inputs[0].texture)
    );
    let first = observed(&d, &c, &arena, set);
    let hits = oracle(&source.values, &first, 2., 16, 0.75);
    sentinel.verify(&d, &c);
    source.verify(&d, &c);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (1, 0));
    compare_original_march(&d, &c, &march, volume, &source, (&first, &hits), &sentinel);
    let (v, r) = wire(8., 32, 0.5);
    let rows = source.bindings(&arena, set, ep, 11);
    assert_eq!(
        unsafe { control.update(&foreign_context, ep, 11, &v, &r) },
        Err(CloudShadowControlError::ForeignContext)
    );
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 11, Some(&arena), &rows) },
        Err(GraphError::InvalidCloudShadowControls(ON, PASS))
    ));
    exact_outputs(&observed(&d, &c, &arena, set), &first);
    sentinel.verify(&d, &c);
    unsafe {
        control.update(&c, ep, 11, &v, &r).unwrap();
    }
    let receipt = unsafe {
        graph
            .execute_frame(ON, ep, 11, Some(&arena), &rows)
            .unwrap()
    };
    assert_eq!(receipt.logical().submission(), 11);
    let second = observed(&d, &c, &arena, set);
    let hits = oracle(&source.values, &second, 8., 32, 0.5);
    source.verify(&d, &c);
    assert_ne!(first[0], second[0]);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    sentinel.verify(&d, &c);
    compare_original_march(&d, &c, &march, v, &source, (&second, &hits), &sentinel);
    let missing = source.bindings(&arena, set, ep, 12);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 12, Some(&arena), &missing) },
        Err(GraphError::InvalidCloudShadowControls(ON, PASS))
    ));
    let off_rows = [source.input(0, ep, 12)];
    let receipt = unsafe { graph.execute_frame(OFF, ep, 12, None, &off_rows).unwrap() };
    assert!(receipt.logical().bypass());
    assert_eq!(
        receipt.exports().next().unwrap().receipt().origin(),
        ExportOrigin::OriginalInput
    );
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&source.inputs[0].texture)
    );
    exact_outputs(&observed(&d, &c, &arena, set), &second);
    sentinel.verify(&d, &c);
    assert_eq!(graph.issued_dispatches(), 2);
    // Actual native alias in untouched sparse prefix t0 must refuse BEFORE
    // changing any native binding or output. A failed native guard may poison
    // the logical frame; use a separate graph for the opposite direction.
    unsafe {
        control.update(&c, ep, 13, &v, &r).unwrap();
    }
    let rows = source.bindings(&arena, set, ep, 13);
    let ticket = arena.ticket(set, 0).unwrap();
    let NativeView::Texture { srv, .. } = arena.view(ticket).unwrap().native else {
        panic!("actual output srv")
    };
    unsafe {
        c.CSSetShaderResources(0, Some(&[Some(srv.clone())]));
    }
    let alias_state = snapshot(&c);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 13, Some(&arena), &rows) },
        Err(GraphError::Guard(PassError::Aliased))
    ));
    assert_eq!(snapshot(&c), alias_state);
    assert_eq!(graph.issued_dispatches(), 2);
    exact_outputs(&observed(&d, &c, &arena, set), &second);
    unsafe {
        c.CSSetShaderResources(0, Some(&[Some(sentinel.prefix[0].srv.clone())]));
    }
    sentinel.verify(&d, &c);
    drop(graph);
    let mut next = unsafe { GraphExecutor::attach_mixed(&c, ep, plans(), &[recipe]).unwrap() };
    unsafe {
        control.update(&c, ep, 14, &v, &r).unwrap();
    }
    let rows = source.bindings(&arena, set, ep, 14);
    let direct_uav = uav(&d, &source.inputs[1]);
    unsafe {
        c.CSSetUnorderedAccessViews(1, 1, Some([Some(direct_uav)].as_ptr()), None);
    }
    let alias_state = snapshot(&c);
    assert!(matches!(
        unsafe { next.execute_frame(ON, ep, 14, Some(&arena), &rows) },
        Err(GraphError::Guard(PassError::Aliased))
    ));
    assert_eq!(snapshot(&c), alias_state);
    assert_eq!(next.issued_dispatches(), 0);
    exact_outputs(&observed(&d, &c, &arena, set), &second);
    unsafe {
        c.CSSetUnorderedAccessViews(
            1,
            1,
            Some([Some(sentinel.prefix_uav.clone())].as_ptr()),
            None,
        );
    }
    sentinel.verify(&d, &c);
    source.verify(&d, &c);
    arena.suspend();
    assert!(matches!(arena.view(ticket), Err(ArenaError::StaleTicket)));
    self_shadow_fixture::run(&d, &c, &march, &sentinel);
    assert_eq!(arena.stats().allocations, 0);
    unsafe {
        d.GetDeviceRemovedReason().unwrap();
    }
}
