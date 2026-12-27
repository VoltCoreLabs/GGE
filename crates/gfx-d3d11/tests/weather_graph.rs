#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual owned G11 native graph. Exact Graphics source compiled in Windows
//! test-only FXC; genuine D32 and authored distinct light components, independent
//! f64 component oracle. No real Legacy/effect/FPS/physical claim.
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{
    graph_executor::{
        AtmosphereConstants, AtmosphereRecipe, ComputeRecipe, GraphError, GraphExecutor,
        NativeBinding, PassRecipe, ProfileError, Source, WEATHER_CONSTANT_BYTES, WeatherConstants,
        WeatherControlError, WeatherRecipe,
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
const W: u32 = 5;
const H: u32 = 3;
const EXTENT: [u32; 2] = [W, H];
const COUNT: usize = (W * H) as usize;
const OFF: PlanId = PlanId(0);
const ON: PlanId = PlanId(1);
const PASS: PassId = PassId(10);
const HLSL: &[u8] = include_bytes!("../../../shaders/weather/weather_light_cs.hlsl");
const ATMOSPHERE_HLSL: &[u8] =
    include_bytes!("../../../shaders/weather/weather_atmosphere_cs.hlsl");
fn shape(domain: Domain) -> Shape {
    Shape {
        width: W,
        height: H,
        samples: 1,
        format: if domain == Domain::WeatherDeviceDepth {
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
    weather_plan(id, mutation, false)
}
fn weather_plan(id: PlanId, mutation: Mutation, atmosphere: bool) -> CheckedExecutionPlan {
    let mut resources = [
        Domain::SceneLinearRec709,
        Domain::WeatherDirect,
        Domain::WeatherAmbient,
        Domain::WeatherSky,
        Domain::WeatherSurfaceMask,
        Domain::WeatherDeviceDepth,
        Domain::SceneLinearRec709,
        Domain::WeatherDiagnostic,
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
    if atmosphere {
        resources[3].shape.domain = Domain::WeatherBoundarySky;
        resources.push(Resource {
            id: ResourceId(8),
            shape: shape(Domain::WeatherSkyRay),
            storage: Storage::Input { backing: 19 },
        });
    }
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
    if atmosphere {
        reads.push(Port {
            id: resources[8].id,
            expected: resources[8].shape,
        });
    }
    if matches!(mutation, Mutation::SwapComponentRoles) {
        reads.swap(1, 2);
    }
    let writes = resources[6..8]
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
        name: "owned G11 weather",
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
fn shader(d: &ID3D11Device) -> ID3D11ComputeShader {
    shader_for(d, false).0
}
fn shader_for(d: &ID3D11Device, atmosphere: bool) -> (ID3D11ComputeShader, Vec<u8>) {
    let source = if atmosphere { ATMOSPHERE_HLSL } else { HLSL };
    let entry = if atmosphere {
        s!("CSWeatherAtmosphere")
    } else {
        s!("CSWeatherLight")
    };
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("gge-exact-weather-light.hlsl"),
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
        panic!("actual FXC G11 compile {e:?} {detail:?}");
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
        (0x0005_0050, 1, if atmosphere { 10 } else { 9 })
    );
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { reflection.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        64
    );
    assert_eq!([x, y, z], [8, 8, 1]);
    let mut reads = vec![
        "LinearBase",
        "OwnedDirect",
        "OwnedAmbient",
        if atmosphere {
            "OwnedBoundarySky"
        } else {
            "OwnedSky"
        },
        "SurfaceMask",
        "DeviceDepth",
    ];
    if atmosphere {
        reads.push("OwnedSkyRay");
    }
    let writes = ["WeatherColor", "Diagnostic"];
    let count = reads.len() + writes.len();
    let mut seen = vec![false; count + 1];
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
                assert_eq!((name, b.BindPoint), ("WeatherLight", 0));
                count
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
            other => panic!("unexpected actual G11 shader binding {other:?}"),
        };
        assert!(!seen[index]);
        seen[index] = true;
    }
    assert!(seen.into_iter().all(|v| v));
    let cb = unsafe { reflection.GetConstantBufferByName(s!("WeatherLight")) }.unwrap();
    let mut bd = D3D11_SHADER_BUFFER_DESC::default();
    unsafe {
        cb.GetDesc(&mut bd).unwrap();
    }
    assert_eq!(
        (bd.Size, bd.Variables),
        if atmosphere { (112, 7) } else { (64, 4) }
    );
    let mut fields = vec![
        s!("DirectCoefficient"),
        s!("AmbientCoefficient"),
        s!("SkyCoefficient"),
        s!("ExtentReserved"),
    ];
    if atmosphere {
        fields.extend([
            s!("SunDirectionRayleighDensity"),
            s!("SunIrradianceMieDensity"),
            s!("AmbientRadianceReserved"),
        ]);
    }
    for (i, name) in fields.into_iter().enumerate() {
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
    (s.unwrap(), bytes.to_vec())
}

type Gains = [[f32; 3]; 3];
const IDENTITY: Gains = [[1.; 3]; 3];
const CHANGED: Gains = [[0.5, 1.25, 2.], [1.5, 0., 1.], [0.75, 1.5, 0.]];
const ZERO: Gains = [[0.; 3]; 3];
fn controls(gains: Gains) -> [u8; WEATHER_CONSTANT_BYTES] {
    let mut words = [0u32; 16];
    for (i, values) in gains.into_iter().enumerate() {
        for (k, value) in values.into_iter().enumerate() {
            words[i * 4 + k] = value.to_bits();
        }
    }
    words[12..14].copy_from_slice(&EXTENT);
    let mut bytes = [0u8; WEATHER_CONSTANT_BYTES];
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
    // writable native DSV. Authored current owner depth, not inferred game sky.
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

#[derive(Clone, Copy)]
struct Pixel {
    base: [f32; 4],
    direct: [f32; 4],
    ambient: [f32; 4],
    sky: [f32; 4],
    mask: [f32; 4],
    depth: f32,
    // Independent authored ground-truth admission, not reimplementation of shader predicates.
    class: u8,
    base_valid: bool,
}
fn chart() -> [Pixel; COUNT] {
    let geometry = Pixel {
        base: [1., 2., 3., 0.625],
        direct: [0.25, 0.5, 0.75, 0.],
        ambient: [0.125, 0.25, 0.5, 0.],
        sky: [0.; 4],
        mask: [1., 0., 1., 0.],
        depth: 0.5,
        class: 1,
        base_valid: true,
    };
    let sky = Pixel {
        base: [1., 2., 3., 0.5],
        direct: [0.; 4],
        ambient: [0.; 4],
        sky: [0.5, 0.25, 0.125, 0.],
        mask: [0., 1., 1., 0.],
        depth: 1.,
        class: 2,
        base_valid: true,
    };
    [
        geometry,
        sky,
        Pixel {
            mask: [0.; 4],
            class: 0,
            ..geometry
        }, // unknown must preserve original
        Pixel {
            direct: [1., 0.5, 0.75, 0.],
            class: 0,
            ..geometry
        }, // direct+ambient over base
        Pixel {
            depth: 0.75,
            class: 0,
            ..sky
        }, // clear depth is not a sky guess
        Pixel {
            sky: [0.125, 0., 0., 0.],
            class: 0,
            ..geometry
        },
        Pixel {
            base: [f32::from_bits(1), -0., 1., -0.],
            direct: [0., 0., 0.25, 0.],
            ambient: [0.; 4],
            ..geometry
        }, // unchanged raw channels & alpha
        Pixel {
            direct: [f32::from_bits(0x80000001), 0.5, 0.75, 0.],
            class: 0,
            ..geometry
        },
        Pixel {
            base: [-1., 2., 3., 1.],
            class: 0,
            base_valid: false,
            ..geometry
        },
        Pixel {
            direct: [0.; 4],
            ambient: [0.; 4],
            ..geometry
        }, // wholly unclassified/emissive residual, no tint
        Pixel {
            base: [1., 2., 64., 1.],
            direct: [0., 0., 64., 0.],
            ambient: [0.; 4],
            ..geometry
        }, // positive clamp can preserve exact base
        Pixel {
            direct: [1., 0., 0., 0.],
            ambient: [f32::MIN_POSITIVE, 0., 0., 0.],
            class: 0,
            ..geometry
        },
        Pixel {
            base: [f32::from_bits(3), -0., 1., 0.25],
            mask: [0.; 4],
            class: 0,
            ..geometry
        },
        Pixel {
            sky: [2., 0.25, 0.125, 0.],
            class: 0,
            ..sky
        },
        Pixel {
            depth: 1.,
            class: 0,
            ..geometry
        },
    ]
}
struct Sources {
    values: [Pixel; COUNT],
    inputs: [Input; 6],
}
impl Sources {
    fn new(d: &ID3D11Device) -> Self {
        Self::with_values(d, chart())
    }
    fn with_values(d: &ID3D11Device, values: [Pixel; COUNT]) -> Self {
        let inputs = [
            color(d, &values.map(|p| p.base), 0),
            color(d, &values.map(|p| p.direct), 0),
            color(d, &values.map(|p| p.ambient), 0),
            color(d, &values.map(|p| p.sky), 0),
            color(d, &values.map(|p| p.mask), 0),
            depth(d, &values.map(|p| p.depth)),
        ];
        Self { values, inputs }
    }
    // Same exact static owned chart/COM sources are attested again on each
    // serial owner submission; no reuse of prior producer stamp or inference.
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
        let mut result = (0..6)
            .map(|i| self.input(i, epoch, submission))
            .collect::<Vec<_>>();
        for id in 6..8 {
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
            (0, self.values.map(|p| p.base)),
            (1, self.values.map(|p| p.direct)),
            (2, self.values.map(|p| p.ambient)),
            (3, self.values.map(|p| p.sky)),
            (4, self.values.map(|p| p.mask)),
        ] {
            exact(&read_color(d, c, &self.inputs[i].texture), &values);
        }
        assert_eq!(
            read_depth(d, c, &self.inputs[5].texture)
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
) -> [(&ID3D11Texture2D, &ID3D11UnorderedAccessView); 2] {
    std::array::from_fn(
        |i| match arena.view(arena.ticket(set, i).unwrap()).unwrap().native {
            NativeView::Texture {
                texture,
                uav: Some(uav),
                ..
            } => (texture, uav),
            _ => panic!("actual owned weather output"),
        },
    )
}
fn observed(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    arena: &OwnedResources,
    set: ResourceSet,
) -> [Vec<[f32; 4]>; 2] {
    outputs(arena, set).map(|(t, _)| read_color(d, c, t))
}
fn exact_outputs(actual: &[Vec<[f32; 4]>; 2], expected: &[Vec<[f32; 4]>; 2]) {
    for (a, b) in actual.iter().zip(expected) {
        exact(a, b);
    }
}
fn close(actual: f32, expected: f64, tol: f64) {
    assert!(
        actual.is_finite() && (f64::from(actual) - expected).abs() <= tol,
        "native {actual:?} expected {expected:?} tolerance {tol:?}"
    );
}

fn oracle(values: &[Pixel; COUNT], actual: &[Vec<[f32; 4]>; 2], gains: Gains) {
    for (i, p) in values.iter().enumerate() {
        let col = actual[0][i];
        let diag = actual[1][i];
        if p.class == 0 {
            let expected = if p.base_valid { p.base } else { [0.; 4] };
            assert_eq!(
                col.map(f32::to_bits),
                expected.map(f32::to_bits),
                "fallback pixel {i}"
            );
            assert_eq!(diag, [0.; 4]);
            continue;
        }
        let mut changed = false;
        for k in 0..3 {
            let d = if p.class == 1 {
                f64::from(p.direct[k]) * (f64::from(gains[0][k]) - 1.)
                    + f64::from(p.ambient[k]) * (f64::from(gains[1][k]) - 1.)
            } else {
                f64::from(p.sky[k]) * (f64::from(gains[2][k]) - 1.)
            };
            if d.abs() < f64::from(f32::MIN_POSITIVE) {
                assert_eq!(
                    col[k].to_bits(),
                    p.base[k].to_bits(),
                    "raw unchanged channel {i}:{k}"
                );
            } else {
                let expected = (f64::from(p.base[k]) + d).clamp(0., 64.);
                close(col[k], expected, 1e-5);
                changed |= (expected as f32).to_bits() != p.base[k].to_bits();
            }
        }
        assert_eq!(col[3].to_bits(), p.base[3].to_bits(), "raw alpha {i}");
        assert_eq!(
            diag,
            [1., f32::from(p.class), f32::from(u8::from(changed)), 0.],
            "diagnostic pixel {i}"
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
        let mut writes: [Option<ID3D11UnorderedAccessView>; 2] = std::array::from_fn(|_| None);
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
fn checked_owned_weather_graph_same_components_identity_changed_zero_and_off() {
    let (d, c) = device();
    let source = Sources::new(&d);
    let (other_device, other_context) = device();
    let foreign_source = Sources::new(&other_device);
    let mut off = unsafe {
        GraphExecutor::attach_mixed(&c, epoch(1), vec![plan(OFF, Mutation::None)], &[]).unwrap()
    };
    let before = snapshot(&c);
    let foreign_off_rows = [foreign_source.input(0, epoch(1), 0)];
    assert!(matches!(
        unsafe { off.execute_frame(OFF, epoch(1), 0, None, &foreign_off_rows,) },
        Err(GraphError::ForeignDevice(ResourceId(0)))
    ));
    let off_rows = [source.input(0, epoch(1), 0)];
    let receipt = unsafe {
        off.execute_frame(OFF, epoch(1), 0, None, &off_rows)
            .unwrap()
    };
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&source.inputs[0].texture)
    );
    exact(
        &read_color(&d, &c, &source.inputs[0].texture),
        &source.values.map(|p| p.base),
    );
    assert_eq!((off.issued_dispatches(), off.issued_draws()), (0, 0));
    assert_eq!(snapshot(&c), before);
    drop(off);
    let mut arena = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 2]).unwrap() else {
        panic!("actual two owned weather targets")
    };
    let ep = epoch(set.generation());
    let shader = shader(&d);
    let control = unsafe { WeatherConstants::new(&c, ep, EXTENT).unwrap() };
    let recipe = PassRecipe::WeatherLight(WeatherRecipe {
        plan: ON,
        pass: PASS,
        shader: &shader,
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
    let wrong = unsafe { WeatherConstants::new(&c, ep, [W + 1, H]).unwrap() };
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                ep,
                plans(),
                &[PassRecipe::WeatherLight(WeatherRecipe {
                    constants: &wrong,
                    plan: ON,
                    pass: PASS,
                    shader: &shader,
                })],
            )
        },
        Err(GraphError::InvalidRecipe(ON, PASS))
    ));
    let foreign = unsafe { WeatherConstants::new(&other_context, ep, EXTENT).unwrap() };
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                ep,
                plans(),
                &[PassRecipe::WeatherLight(WeatherRecipe {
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
    source.verify(&d, &c);
    let rows = source.bindings(&arena, set, ep, 1);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 1, Some(&arena), &rows) },
        Err(GraphError::InvalidWeatherControls(ON, PASS))
    ));
    // Actual malformed native upload attempts never produce a current proof.
    // Includes different dimensions, reserved uint bits, subnormal/negative,
    // NaN and >2 coefficient; all independent exact raw ABI positions.
    for (submission, (word, bits)) in [
        (12, W + 1),
        (15, 1),
        (3, 1.0f32.to_bits()),
        (0, 1),
        (4, 0x80000001),
        (8, f32::NAN.to_bits()),
        (1, 2.25f32.to_bits()),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, v)| (i as u64 + 1, v))
    {
        let mut bad = controls(CHANGED);
        bad[word * 4..word * 4 + 4].copy_from_slice(&bits.to_le_bytes());
        assert_eq!(
            unsafe { control.update(&c, ep, submission, &bad) },
            Err(WeatherControlError::InvalidControls)
        );
        let rows = source.bindings(&arena, set, ep, submission);
        assert!(matches!(
            unsafe { graph.execute_frame(ON, ep, submission, Some(&arena), &rows) },
            Err(GraphError::InvalidWeatherControls(ON, PASS))
        ));
    }
    exact_outputs(&observed(&d, &c, &arena, set), &poison);
    assert_eq!(snapshot(&c), state);
    assert_eq!(graph.issued_dispatches(), 0);
    // A real upload for this submission is invalidated even by an attempted
    // stale update; no old proof survives.
    unsafe {
        control.update(&c, ep, 8, &controls(IDENTITY)).unwrap();
    }
    assert_eq!(
        unsafe { control.update(&c, ep, 8, &controls(IDENTITY)) },
        Err(WeatherControlError::StaleSubmission)
    );
    let rows = source.bindings(&arena, set, ep, 8);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 8, Some(&arena), &rows) },
        Err(GraphError::InvalidWeatherControls(ON, PASS))
    ));
    exact_outputs(&observed(&d, &c, &arena, set), &poison);
    unsafe {
        control.update(&c, ep, 9, &controls(IDENTITY)).unwrap();
    }
    let rows = source.bindings(&arena, set, ep, 9);
    let mut alias = rows.clone();
    alias[2].source = alias[1].source;
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 9, Some(&arena), &alias) },
        Err(GraphError::Logical(ExecutionError::Aliased(..)))
    ));
    let mut stale = rows.clone();
    stale[4] = source.input(4, ep, 8);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 9, Some(&arena), &stale) },
        Err(GraphError::ForeignEpoch(ResourceId(4)))
    ));
    let mut foreign_rows = rows.clone();
    foreign_rows[3] = foreign_source.input(3, ep, 9);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 9, Some(&arena), &foreign_rows) },
        Err(GraphError::ForeignDevice(ResourceId(3)))
    ));
    exact_outputs(&observed(&d, &c, &arena, set), &poison);
    assert_eq!(snapshot(&c), state);
    assert_eq!(graph.issued_dispatches(), 0);
    let receipt = unsafe { graph.execute_frame(ON, ep, 9, Some(&arena), &rows).unwrap() };
    assert_eq!(
        (
            receipt.logical().epoch(),
            receipt.logical().plan(),
            receipt.logical().submission(),
            receipt.logical().bypass()
        ),
        (ep, ON, 9, false)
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
    let identity_result = observed(&d, &c, &arena, set);
    oracle(&source.values, &identity_result, IDENTITY);
    source.verify(&d, &c);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (1, 0));
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 9, Some(&arena), &rows) },
        Err(GraphError::Logical(ExecutionError::NonMonotonicSubmission))
    ));
    let rows = source.bindings(&arena, set, ep, 10);
    assert_eq!(
        unsafe { control.update(&other_context, ep, 10, &controls(CHANGED)) },
        Err(WeatherControlError::ForeignContext)
    );
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 10, Some(&arena), &rows) },
        Err(GraphError::InvalidWeatherControls(ON, PASS))
    ));
    exact_outputs(&observed(&d, &c, &arena, set), &identity_result);
    unsafe {
        control.update(&c, ep, 10, &controls(CHANGED)).unwrap();
    }
    let receipt = unsafe {
        graph
            .execute_frame(ON, ep, 10, Some(&arena), &rows)
            .unwrap()
    };
    assert_eq!(receipt.logical().submission(), 10);
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(outputs(&arena, set)[0].0)
    );
    let changed_result = observed(&d, &c, &arena, set);
    oracle(&source.values, &changed_result, CHANGED);
    assert_ne!(changed_result[0][0], identity_result[0][0]);
    assert_ne!(changed_result[0][1], identity_result[0][1]);
    assert_eq!(changed_result[0][9], source.values[9].base);
    source.verify(&d, &c);
    assert_eq!(snapshot(&c), state);
    // Valid zero gains attenuate only the known separated components, not
    // the residual or alpha. Distinguish zero gains from master-OFF.
    let mut zero = controls(ZERO);
    zero[0..4].copy_from_slice(&(-0.0f32).to_bits().to_le_bytes());
    zero[12..16].copy_from_slice(&(-0.0f32).to_bits().to_le_bytes()); // reserved float zero
    unsafe {
        control.update(&c, ep, 11, &zero).unwrap();
    }
    let rows = source.bindings(&arena, set, ep, 11);
    let receipt = unsafe {
        graph
            .execute_frame(ON, ep, 11, Some(&arena), &rows)
            .unwrap()
    };
    assert_eq!(receipt.logical().submission(), 11);
    let zero_result = observed(&d, &c, &arena, set);
    oracle(&source.values, &zero_result, ZERO);
    assert!(zero_result[0][0][0] > 0.);
    assert_eq!(zero_result[0][9], source.values[9].base);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (3, 0));
    assert_eq!(snapshot(&c), state);
    source.verify(&d, &c);
    let rows = source.bindings(&arena, set, ep, 12);
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 12, Some(&arena), &rows) },
        Err(GraphError::InvalidWeatherControls(ON, PASS))
    ));
    let off_rows = [source.input(0, ep, 12)];
    let receipt = unsafe { graph.execute_frame(OFF, ep, 12, None, &off_rows).unwrap() };
    assert_eq!(
        (receipt.logical().submission(), receipt.logical().bypass()),
        (12, true)
    );
    assert_eq!(
        receipt.exports().next().unwrap().receipt().origin(),
        ExportOrigin::OriginalInput
    );
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&source.inputs[0].texture)
    );
    exact(
        &read_color(&d, &c, &source.inputs[0].texture),
        &source.values.map(|p| p.base),
    );
    exact_outputs(&observed(&d, &c, &arena, set), &zero_result);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (3, 0));
    assert_eq!(snapshot(&c), state);
    let old_ticket = arena.ticket(set, 0).unwrap();
    let new_epoch = epoch(set.generation() + 1);
    assert_eq!(
        unsafe { control.update(&c, new_epoch, 13, &controls(CHANGED)) },
        Err(WeatherControlError::InvalidEpoch)
    );
    assert!(matches!(
        unsafe { graph.execute_frame(OFF, new_epoch, 13, None, &off_rows) },
        Err(GraphError::Logical(ExecutionError::ForeignEpoch))
    ));
    arena.suspend();
    assert!(matches!(
        arena.view(old_ticket),
        Err(ArenaError::StaleTicket)
    ));
    assert_eq!(arena.stats().allocations, 0);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (3, 0));
    unsafe {
        d.GetDeviceRemovedReason().unwrap();
    }
}

#[path = "profiled_single_support/mod.rs"]
mod profiled_single;
#[test]
fn actual_profiled_single_g11_closed_marker_and_owner_consumer() {
    use gge_gfx_d3d11::graph_executor::ProfileError;
    use gge_profiler::frame_query::d3d11::Admission;
    use profiled_single::{Expected, consumer, copy_boundary, drain_recorded, expect_lane};
    let (d, c) = device();
    let mut arena = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 2]).unwrap() else {
        panic!("actual weather arena")
    };
    let ep = epoch(set.generation());
    let shader = shader(&d);
    let control = unsafe { WeatherConstants::new(&c, ep, EXTENT).unwrap() };
    let recipe = PassRecipe::WeatherLight(WeatherRecipe {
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
    let source = Sources::new(&d);
    let b1 = source.bindings(&arena, set, ep, 1);
    let mut profiler = unsafe { graph.create_profiler(&[OFF, ON], 1).unwrap() };
    expect_lane(&profiler, 11);
    assert!(matches!(
        unsafe { graph.execute_profiled_frame(ON, ep, 1, Some(&arena), &b1, &mut profiler) },
        Err(ProfileError::Graph {
            error: GraphError::InvalidWeatherControls(ON, PASS),
            timing: None
        })
    ));
    assert_eq!(
        (profiler.pending_count(), graph.issued_dispatches()),
        (0, 0)
    );
    exact_outputs(&observed(&d, &c, &arena, set), &poison);
    assert_eq!(snapshot(&c), state);
    unsafe {
        control.update(&c, ep, 1, &controls(CHANGED)).unwrap();
    }
    source.verify(&d, &c);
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
    oracle(&source.values, &actual, CHANGED);
    exact(&read_color(&d, &c, &output), &actual[0]);
    source.verify(&d, &c);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (1, 0));
    let b2 = source.bindings(&arena, set, ep, 2);
    unsafe {
        control.update(&c, ep, 2, &controls(ZERO)).unwrap();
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
    oracle(&source.values, &actual, ZERO);
    exact(&read_color(&d, &c, &output), &actual[0]);
    source.verify(&d, &c);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    let rows = [source.input(0, ep, 3)];
    let original = &source.inputs[0].texture;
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
            texture: original,
            bypass: true,
        },
        &output,
    );
    assert_eq!(off.admission(), Admission::NoDispatch);
    assert_eq!(profiler.pending_count(), 1);
    exact(&read_color(&d, &c, &output), &source.values.map(|p| p.base));
    exact_outputs(&observed(&d, &c, &arena, set), &actual);
    source.verify(&d, &c);
    assert_eq!(snapshot(&c), state);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 0));
    drain_recorded(&mut profiler, first, second, off, 11);
}

#[path = "weather_graph_intent/mod.rs"]
mod intent_fixture;
