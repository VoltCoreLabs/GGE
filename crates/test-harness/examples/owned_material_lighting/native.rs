//! One actual owned material frame, fixed known chart and no imported source.
//! All optional effect resources are created only after the validated v2 gate.
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{graph_executor::*, resources::*};
use gge_presets::{Preset, owned_intent};
use gge_shader_pack::{
    ao, material, sha256_hex, verify_material_clear_coat_owned_bundle, verify_material_owned_bundle,
};
use gge_test_harness::owned_surface_intent;
use std::{ffi::OsString, num::NonZeroU64, path::PathBuf};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{Fxc::D3DReflect, *},
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::{IUnknown, Interface, PCSTR},
};

const USAGE: &str = "owned_material_lighting --warp|--hardware --preset-json <v2 JSON> [--material-bundle <TRUSTED_ABSOLUTE_DEVELOPMENT_DIRECTORY> | --material-clear-coat-bundle <TRUSTED_ABSOLUTE_DEVELOPMENT_DIRECTORY>] [--inspect]\nActive G10 requires the trusted bundle. OFF ignores the optional bundle. --inspect checks and emits only bounded current native raw pixels; never GTA or FPS.";
type Result<T> = std::result::Result<T, String>;
fn native<T>(r: windows::core::Result<T>) -> Result<T> {
    r.map_err(|e| format!("native HRESULT {:#010x}", e.code().0))
}
fn checked<T, E: std::fmt::Debug>(r: std::result::Result<T, E>) -> Result<T> {
    r.map_err(|e| format!("{e:?}"))
}
fn missing<T>(v: Option<T>) -> Result<T> {
    v.ok_or_else(|| "missing native object".into())
}
fn ensure(ok: bool, why: &'static str) -> Result<()> {
    if ok { Ok(()) } else { Err(why.into()) }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Driver {
    Warp,
    Hardware,
}
struct Options {
    driver: Driver,
    preset: Preset,
    bundle: Option<PathBuf>,
    coated: bool,
    inspect: bool,
}
fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Option<Options>> {
    let (mut driver, mut preset, mut bundle, mut inspect) = (None, None, None, false);
    let mut coated = false;
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--warp") if driver.is_none() => driver = Some(Driver::Warp),
            Some("--hardware") if driver.is_none() => driver = Some(Driver::Hardware),
            Some("--preset-json") if preset.is_none() => {
                let v = args.next().ok_or("missing --preset-json")?;
                let raw = v.to_str().ok_or("preset must be UTF-8")?.as_bytes();
                ensure(
                    raw.len() <= gge_presets::MAX_DOCUMENT_BYTES,
                    "preset exceeds bounded document size",
                )?;
                preset =
                    Some(Preset::from_json(raw).map_err(|_| "invalid validated preset document")?);
            }
            Some("--material-bundle") if bundle.is_none() => {
                let path = PathBuf::from(args.next().ok_or("missing --material-bundle")?);
                ensure(
                    path.is_absolute(),
                    "material bundle must be an absolute path",
                )?;
                bundle = Some(path);
            }
            Some("--material-clear-coat-bundle") if bundle.is_none() => {
                let path =
                    PathBuf::from(args.next().ok_or("missing --material-clear-coat-bundle")?);
                ensure(
                    path.is_absolute(),
                    "clear-coat bundle must be an absolute path",
                )?;
                bundle = Some(path);
                coated = true;
            }
            Some("--inspect") if !inspect => inspect = true,
            Some("--help" | "-h") => {
                println!("{USAGE}");
                return Ok(None);
            }
            _ => return Err("unknown, duplicate or conflicting argument".into()),
        }
    }
    Ok(Some(Options {
        driver: driver.ok_or("choose exactly one --warp or --hardware")?,
        preset: preset.ok_or("--preset-json required")?,
        bundle,
        coated,
        inspect,
    }))
}
pub(super) fn run_cli(args: impl Iterator<Item = OsString>) -> Result<()> {
    let Some(options) = parse(args)? else {
        return Ok(());
    };
    render_owned_material_frame(options)
}

const W: u32 = 7;
const H: u32 = 3;
const EXTENT: [u32; 2] = [W, H];
const COUNT: usize = (W * H) as usize;
const NEAR: f32 = 0.1;
const FAR: f32 = 40.;
const TAN: [f32; 2] = [0.9, 0.7];
const STRENGTH: f32 = 0.8;
const DIRECT: [f32; 3] = [1.25, 0.75, 0.5];
const AMBIENT: [f32; 3] = [0.3, 0.5, 0.75];
const OFF: PlanId = PlanId(0);
const ON: PlanId = PlanId(1);
const PASS: PassId = PassId(10);
const SUBMISSION: u64 = 1;
const COLOR: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
const HDR: Shape = Shape {
    width: W,
    height: H,
    samples: 1,
    format: Format::Rgba32Float,
    domain: Domain::SceneLinearRec709,
};
const INPUT_DOMAINS: [Domain; 8] = [
    Domain::SceneLinearRec709,
    Domain::MaterialDeviceDepth,
    Domain::MaterialWorldNormal,
    Domain::MaterialClassMask,
    Domain::MaterialAlbedo,
    Domain::MaterialOldDirect,
    Domain::MaterialOldAmbient,
    Domain::MaterialSkinProfile,
];
const OUTPUT_DOMAINS: [Domain; 4] = [
    Domain::SceneLinearRec709,
    Domain::MaterialDirectTarget,
    Domain::MaterialAmbientTarget,
    Domain::MaterialDiagnostic,
];
fn plan(which: PlanId, coated: bool) -> Result<CheckedExecutionPlan> {
    let v = Variant::new(which.0).ok_or("invalid owned material plan")?;
    let mut decl: Vec<Resource> = (0..12)
        .map(|i| Resource {
            id: ResourceId(i as u16),
            shape: Shape {
                domain: if i < 8 {
                    INPUT_DOMAINS[i]
                } else {
                    OUTPUT_DOMAINS[i - 8]
                },
                format: if i == 1 {
                    Format::R32DepthFamily
                } else {
                    Format::Rgba32Float
                },
                ..HDR
            },
            storage: if i < 8 {
                Storage::Input {
                    backing: 100 + i as u64,
                }
            } else {
                Storage::Retained
            },
        })
        .collect();
    if coated {
        decl.push(Resource {
            id: ResourceId(12),
            shape: Shape {
                domain: Domain::MaterialClearCoat,
                ..HDR
            },
            storage: Storage::Input { backing: 112 },
        });
    }
    let port = |i: usize| Port {
        id: decl[i].id,
        expected: decl[i].shape,
    };
    let mut reads: Vec<_> = (0..8).map(port).collect();
    if coated {
        reads.push(port(12));
    }
    let writes: [Port; 4] = std::array::from_fn(|i| port(i + 8));
    let passes = [Pass {
        id: PASS,
        name: "exact owned material component replacement",
        reads: &reads,
        writes: &writes,
        after: &[],
        variants: Variants::only(Variant::new(1).expect("fixed active variant")),
    }];
    let (mode, export) = if which == OFF {
        (
            Mode::Bypass {
                original: ResourceId(0),
            },
            [ResourceId(0)],
        )
    } else {
        (Mode::Execute, [ResourceId(8)])
    };
    let compiled = checked(compile(&decl, &passes, &export, v))?;
    checked(CheckedExecutionPlan::new(
        which,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports: &export,
            history: &[],
            variant: v,
        },
        &compiled,
    ))
}
fn create(driver: Driver) -> Result<(ID3D11Device, ID3D11DeviceContext, DXGI_ADAPTER_DESC1)> {
    let (mut d, mut c) = (None, None);
    // SAFETY: fresh private immediate device, explicitly selected driver.
    native(unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            if driver == Driver::Warp {
                D3D_DRIVER_TYPE_WARP
            } else {
                D3D_DRIVER_TYPE_HARDWARE
            },
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut d),
            None,
            Some(&mut c),
        )
    })?;
    let (d, c) = (missing(d)?, missing(c)?);
    let dxgi: IDXGIDevice = native(d.cast())?;
    let adapter: IDXGIAdapter1 = native(unsafe { dxgi.GetAdapter() })?
        .cast()
        .map_err(|_| "adapter identity unavailable")?;
    let info = native(unsafe { adapter.GetDesc1() })?;
    ensure(
        (info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0) == (driver == Driver::Warp),
        "observed adapter class mismatch",
    )?;
    ensure(
        unsafe { d.GetFeatureLevel() } == D3D_FEATURE_LEVEL_11_0,
        "unexpected feature level",
    )?;
    Ok((d, c, info))
}
fn id<T: Interface>(v: &T) -> Result<usize> {
    Ok(native(v.cast::<IUnknown>())?.as_raw() as usize)
}
fn desc(format: DXGI_FORMAT, bind: u32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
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
    }
}
fn texture(
    d: &ID3D11Device,
    desc: &D3D11_TEXTURE2D_DESC,
    data: Option<&D3D11_SUBRESOURCE_DATA>,
) -> Result<ID3D11Texture2D> {
    let mut t = None;
    native(unsafe { d.CreateTexture2D(desc, data.map(|v| v as *const _), Some(&mut t)) })?;
    missing(t)
}
struct Input {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
}
impl Input {
    fn color(d: &ID3D11Device, p: &[[f32; 4]]) -> Result<Self> {
        ensure(p.len() == COUNT, "wrong chart extent")?;
        let texture = texture(
            d,
            &desc(COLOR, D3D11_BIND_SHADER_RESOURCE.0 as u32),
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: p.as_ptr().cast(),
                SysMemPitch: W * 16,
                SysMemSlicePitch: 0,
            }),
        )?;
        let mut srv = None;
        native(unsafe { d.CreateShaderResourceView(&texture, None, Some(&mut srv)) })?;
        Ok(Self {
            texture,
            srv: missing(srv)?,
        })
    }
    fn depth(d: &ID3D11Device, c: &ID3D11DeviceContext, depth: f32) -> Result<Self> {
        let texture = texture(
            d,
            &desc(
                DXGI_FORMAT_R32_TYPELESS,
                (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_DEPTH_STENCIL).0 as u32,
            ),
            None,
        )?;
        let (mut srv, mut dsv) = (None, None);
        native(unsafe {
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
        })?;
        native(unsafe {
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
        })?;
        let dsv = missing(dsv)?;
        ensure(
            id(&native(unsafe { dsv.GetResource() })?)? == id(&texture)?,
            "D32 producer backing mismatch",
        )?;
        // SAFETY: actual owned D32 view and exact authored metric plane depth.
        unsafe { c.ClearDepthStencilView(&dsv, D3D11_CLEAR_DEPTH.0, depth, 0) };
        Ok(Self {
            texture,
            srv: missing(srv)?,
        })
    }
    fn binding(&self, index: usize, epoch: GraphEpoch) -> NativeBinding<'_> {
        NativeBinding {
            id: ResourceId(index as u16),
            declared_backing: Some(100 + index as u64),
            source: Source::Input {
                texture: &self.texture,
                srv: &self.srv,
                producer_epoch: epoch,
                producer_submission: SUBMISSION,
            },
        }
    }
    fn proof(
        &self,
        d: &ID3D11Device,
        stamp: ao::Stamp,
        role: material::Role,
        depth: bool,
    ) -> Result<material::Proven> {
        let mut td = D3D11_TEXTURE2D_DESC::default();
        let mut sd = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
        unsafe {
            self.texture.GetDesc(&mut td);
            self.srv.GetDesc(&mut sd)
        }
        let backing = id(&self.texture)?;
        ensure(
            id(&native(unsafe { self.srv.GetResource() })?)? == backing
                && id(&native(unsafe { self.texture.GetDevice() })?)? == id(d)?,
            "native material input foreign/mismatched backing",
        )?;
        ensure(
            (
                td.Width,
                td.Height,
                td.MipLevels,
                td.ArraySize,
                td.SampleDesc.Count,
                td.SampleDesc.Quality,
            ) == (W, H, 1, 1, 1, 0)
                && td.Format
                    == if depth {
                        DXGI_FORMAT_R32_TYPELESS
                    } else {
                        COLOR
                    },
            "native material input shape/format",
        )?;
        ensure(
            sd.ViewDimension == D3D_SRV_DIMENSION_TEXTURE2D
                && sd.Format == if depth { DXGI_FORMAT_R32_FLOAT } else { COLOR },
            "native material SRV format",
        )?;
        // SAFETY: exact verified view dimension.
        let mip = unsafe { sd.Anonymous.Texture2D };
        ensure(
            mip.MostDetailedMip == 0 && mip.MipLevels == 1,
            "native material SRV mip",
        )?;
        Ok(material::Proven {
            stamp,
            role,
            view: ao::View {
                resource: NonZeroU64::new(backing as u64).ok_or("null native material identity")?,
                format: if depth {
                    ao::Format::DepthR32Float
                } else {
                    ao::Format::Float4
                },
                extent: EXTENT,
                samples: 1,
                mip: 0,
                slice: 0,
            },
        })
    }
}
fn base(i: usize) -> [f32; 4] {
    let a = 0.25 + (i % 9) as f32 * 0.05;
    if i.is_multiple_of(W as usize) {
        [-0., f32::from_bits(1), 0.35, a]
    } else {
        [0.45, 0.4, 0.35, a]
    }
}
fn chart(i: usize, depth: f32) -> material::Pixel {
    let x = i % W as usize;
    // Explicit owner classes. Column 0 is unknown; column 4 has a known
    // invalid decomposition and must preserve original, not invent lighting.
    let m = match x {
        0 => [0.; 4],
        1 | 4 => [1., 0.5, 0., 1.],
        2 => [2., 0.35, 1., 1.],
        3 => [3., 0.6, 0., 1.],
        5 => [1., 0.9, 0., 1.],
        _ => [3., 0.8, 0., 1.],
    };
    material::Pixel {
        base: base(i),
        depth,
        normal: [0., 0., -1., 1.],
        material: m,
        albedo: if x == 2 {
            [0.75, 0.5, 0.25, 0.]
        } else {
            [0.65, 0.4, 0.3, 0.]
        },
        old_direct: if x == 4 {
            [1., 0.15, 0.1, 0.]
        } else {
            [0.2, 0.15, 0.1, 0.]
        },
        old_ambient: [0.1, 0.1, 0.1, 0.],
        skin: if x == 3 || x == 6 {
            [0.8, 0.4, 0.2, 0.6]
        } else {
            [0.; 4]
        },
    }
}
/// Explicit owned lacquer chart (not a scene-color or GTA material guess).
/// Retain all original classes, with known active, inactive and invalid coat.
fn coat_chart(i: usize) -> [f32; 4] {
    match (i % W as usize, i / W as usize) {
        (1, 0) => [0.5, 0.3, 0., 1.],
        (1, 1) => [1., 0.3, 0., 1.],
        (2, 0) => [1., 0.35, 0., 1.],
        (2, 1) => [0.5, 0.6, 0., 1.],
        (5, 0) => [1., 0.2, 0., 1.],
        (5, 1) => [f32::from_bits(1), 0.5, 0., 1.],
        (3, 0) => [1., 0.3, 0., 1.], // forbidden on skin
        (4, _) => [1., 0.3, 0., 1.], // separate invalid decomposition
        (6, 0) => [1., 0.3, 1., 1.], // forbidden reserved field
        _ => [0.; 4],
    }
}
fn owner_frame(epoch: GraphEpoch) -> Result<material::Frame> {
    let one = NonZeroU64::MIN;
    Ok(material::Frame {
        geometry: ao::Frame {
            stamp: ao::Stamp {
                generation: NonZeroU64::new(epoch.resource_generation)
                    .ok_or("zero owned generation")?,
                frame: one,
                submission: one,
            },
            extent: EXTENT,
            space: ao::Space::OwnedForwardPerspectiveFixedAxes,
            origin: [0.; 3],
            clock_ns: 20_000_000,
            camera_cut: true,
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
        strength: STRENGTH,
        light: material::Light {
            to_light: [0., 0., -1.],
            direct: DIRECT,
            ambient: AMBIENT,
        },
    })
}

// Verified development bytes are explicitly trusted, not publisher-authenticated.
// Reflection qualifies the complete native ABI before creating the shader.
fn qualify(bytes: &[u8], coated: bool) -> Result<()> {
    let mut raw = std::ptr::null_mut();
    // SAFETY: genuine checked DXBC bytes and exact requested reflection IID.
    native(unsafe {
        D3DReflect(
            bytes.as_ptr().cast(),
            bytes.len(),
            &ID3D11ShaderReflection::IID,
            &mut raw,
        )
    })?;
    ensure(!raw.is_null(), "missing material reflection")?;
    let r = unsafe { ID3D11ShaderReflection::from_raw(raw) };
    let mut d = D3D11_SHADER_DESC::default();
    native(unsafe { r.GetDesc(&mut d) })?;
    let (mut x, mut y, mut z) = (0, 0, 0);
    ensure(
        (d.Version, d.ConstantBuffers, d.BoundResources)
            == (0x0005_0050, 1, if coated { 14 } else { 13 })
            && unsafe { r.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) } == 64
            && (x, y, z) == (8, 8, 1),
        "unexpected material shader stage/ABI",
    )?;
    let cb = missing(unsafe { r.GetConstantBufferByIndex(0) })?;
    let mut bd = D3D11_SHADER_BUFFER_DESC::default();
    native(unsafe { cb.GetDesc(&mut bd) })?;
    fn name(p: PCSTR) -> Result<String> {
        ensure(!p.is_null(), "null reflection name")?;
        unsafe { p.to_string() }.map_err(|_| "invalid reflection name encoding".into())
    }
    ensure(
        name(bd.Name)? == "MaterialLighting" && bd.Size == 80 && bd.Variables == 5,
        "unexpected material b0 layout",
    )?;
    for (i, n) in [
        "Projection",
        "ToLightStrength",
        "DirectRadiance",
        "AmbientIrradiance",
        "ExtentReserved",
    ]
    .into_iter()
    .enumerate()
    {
        let v = missing(unsafe { cb.GetVariableByIndex(i as u32) })?;
        let mut vd = D3D11_SHADER_VARIABLE_DESC::default();
        native(unsafe { v.GetDesc(&mut vd) })?;
        let t = missing(unsafe { v.GetType() })?;
        let mut td = D3D11_SHADER_TYPE_DESC::default();
        native(unsafe { t.GetDesc(&mut td) })?;
        ensure(
            name(vd.Name)? == n
                && (vd.StartOffset, vd.Size) == (i as u32 * 16, 16)
                && (
                    td.Class,
                    td.Type,
                    td.Rows,
                    td.Columns,
                    td.Elements,
                    td.Members,
                ) == (
                    D3D_SVC_VECTOR,
                    if i == 4 { D3D_SVT_UINT } else { D3D_SVT_FLOAT },
                    1,
                    4,
                    0,
                    0,
                ),
            "unexpected material b0 field",
        )?;
    }
    let mut reads = vec![
        "Original",
        "DeviceDepth",
        "WorldNormal",
        "OwnedMaterial",
        "OwnedAlbedo",
        "OwnedOldDirect",
        "OwnedOldAmbient",
        "OwnedSkinProfile",
    ];
    if coated {
        reads.push("OwnedClearCoat");
    }
    let writes = [
        "MaterialColor",
        "DirectTarget",
        "AmbientTarget",
        "Diagnostic",
    ];
    let (mut srvs, mut uavs, mut b0) = (0u32, 0u32, false);
    for i in 0..d.BoundResources {
        let mut bind = D3D11_SHADER_INPUT_BIND_DESC::default();
        native(unsafe { r.GetResourceBindingDesc(i, &mut bind) })?;
        ensure(bind.BindCount == 1, "unexpected material binding array")?;
        if bind.Type == D3D_SIT_CBUFFER {
            ensure(
                !b0 && bind.BindPoint == 0 && name(bind.Name)? == "MaterialLighting",
                "unexpected material constant binding",
            )?;
            b0 = true;
            continue;
        }
        let (slots, seen): (&[&str], &mut u32) = match bind.Type {
            D3D_SIT_TEXTURE => (&reads, &mut srvs),
            D3D_SIT_UAV_RWTYPED => (&writes, &mut uavs),
            _ => return Err("unexpected material resource type".into()),
        };
        let slot = bind.BindPoint as usize;
        ensure(
            slot < slots.len()
                && *seen & (1 << slot) == 0
                && name(bind.Name)? == slots[slot]
                && (bind.Dimension, bind.ReturnType)
                    == (D3D_SRV_DIMENSION_TEXTURE2D, D3D_RETURN_TYPE_FLOAT),
            "unexpected material native resource slot",
        )?;
        *seen |= 1 << slot;
    }
    let expected_srvs = if coated { 511 } else { 255 };
    ensure(
        b0 && srvs == expected_srvs && uavs == 15,
        "incomplete material program binding",
    )
}
fn arena_texture(a: &OwnedResources, t: Ticket) -> Result<&ID3D11Texture2D> {
    match checked(a.view(t))?.native {
        NativeView::Texture { texture, .. } => Ok(texture),
        _ => Err("wrong material arena role".into()),
    }
}
fn consume(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    receipt: &NativeFrameReceipt<'_>,
    epoch: GraphEpoch,
    which: PlanId,
    expected: &ID3D11Texture2D,
    consumer: &ID3D11Texture2D,
) -> Result<()> {
    let logical = receipt.logical();
    let bypass = which == OFF;
    ensure(
        (
            logical.epoch(),
            logical.plan(),
            logical.submission(),
            logical.bypass(),
        ) == (epoch, which, SUBMISSION, bypass)
            && receipt.exports().len() == 1,
        "material native receipt mismatch",
    )?;
    let export = receipt.exports().next().ok_or("missing native export")?;
    let origin = if bypass {
        ExportOrigin::OriginalInput
    } else {
        ExportOrigin::DeclaredWrite
    };
    let expected_id = id(expected)?;
    ensure(
        export.receipt().submission() == SUBMISSION
            && export.receipt().origin() == origin
            && export.receipt().binding().id == ResourceId(if bypass { 0 } else { 8 })
            && id(export.texture())? == expected_id
            && id(&native(unsafe { export.srv().GetResource() })?)? == expected_id
            && id(consumer)? != expected_id
            && id(&native(unsafe { consumer.GetDevice() })?)? == id(d)?,
        "material consumer provenance mismatch",
    )?;
    for t in [export.texture(), consumer] {
        let mut td = D3D11_TEXTURE2D_DESC::default();
        unsafe { t.GetDesc(&mut td) }
        ensure(
            (
                td.Width,
                td.Height,
                td.Format,
                td.MipLevels,
                td.ArraySize,
                td.SampleDesc.Count,
                td.SampleDesc.Quality,
            ) == (W, H, COLOR, 1, 1, 1, 0),
            "material consumer shape mismatch",
        )?;
    }
    // SAFETY: distinct private same-device/same-format consumer, actual graph
    // has restored bindings before this native consumer boundary.
    unsafe {
        c.CopyResource(consumer, export.texture());
        c.Flush()
    }
    native(unsafe { d.GetDeviceRemovedReason() })
}

fn readback<const N: usize>(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    t: &ID3D11Texture2D,
) -> Result<Vec<[f32; N]>> {
    let mut td = D3D11_TEXTURE2D_DESC::default();
    unsafe { t.GetDesc(&mut td) }
    ensure(
        (
            td.Width,
            td.Height,
            td.MipLevels,
            td.ArraySize,
            td.SampleDesc.Count,
            td.SampleDesc.Quality,
        ) == (W, H, 1, 1, 1, 0)
            && ((N == 4 && td.Format == COLOR)
                || (N == 1 && td.Format == DXGI_FORMAT_R32_TYPELESS)),
        "unexpected diagnostic native texture shape",
    )?;
    td.Usage = D3D11_USAGE_STAGING;
    td.BindFlags = 0;
    td.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    let stage = texture(d, &td, None)?;
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe { c.CopyResource(&stage, t) }
    native(unsafe { c.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) })?;
    struct Unmap<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
    impl Drop for Unmap<'_> {
        fn drop(&mut self) {
            unsafe { self.0.Unmap(self.1, 0) }
        }
    }
    let _unmap = Unmap(c, &stage);
    let row = W as usize * N * 4;
    ensure(
        !mapped.pData.is_null() && mapped.RowPitch as usize >= row,
        "invalid diagnostic mapped row",
    )?;
    let mut out = vec![[0.; N]; COUNT];
    for y in 0..H as usize {
        let offset = y
            .checked_mul(mapped.RowPitch as usize)
            .ok_or("invalid diagnostic row offset")?;
        // SAFETY: native mapped row pitch qualified, copy only initialized bounded row.
        unsafe {
            std::ptr::copy_nonoverlapping(
                mapped.pData.cast::<u8>().add(offset),
                out.as_mut_ptr().add(y * W as usize).cast(),
                row,
            )
        }
    }
    native(unsafe { d.GetDeviceRemovedReason() })?;
    Ok(out)
}
fn exact<const N: usize>(a: &[[f32; N]], b: &[[f32; N]]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits))
}
fn raw(p: &[[f32; 4]]) -> Vec<u8> {
    p.iter()
        .flatten()
        .flat_map(|x| x.to_bits().to_le_bytes())
        .collect()
}
fn diagnostic_line(original: &[[f32; 4]], output: &[[f32; 4]], counts: [usize; 3]) -> String {
    use std::fmt::Write as _;
    let bytes = raw(output);
    let mut hex = String::with_capacity(bytes.len() * 2);
    for b in &bytes {
        write!(&mut hex, "{b:02x}").expect("memory output");
    }
    format!(
        "GGE_OWNED_MATERIAL_INSPECT,source_sha256={},consumer_sha256={},width={W},height={H},dielectric={},metal={},skin={},raw_rgba32f_le={hex}",
        sha256_hex(&raw(original)),
        sha256_hex(&bytes),
        counts[0],
        counts[1],
        counts[2]
    )
}
#[derive(Clone, Copy)]
enum ActiveWork<'a> {
    Base(material::Work),
    Coat(material::CoatWork, &'a Input, &'a [[f32; 4]]),
}
impl ActiveWork<'_> {
    fn constants(self) -> [u8; MATERIAL_CONSTANT_BYTES] {
        match self {
            Self::Base(w) => w.constants(),
            Self::Coat(w, ..) => w.constants(),
        }
    }
}
fn inspect_active(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    inputs: [&Input; 8],
    chart: &[material::Pixel],
    outputs: [&ID3D11Texture2D; 4],
    work: ActiveWork<'_>,
) -> Result<String> {
    let original = readback::<4>(d, c, &inputs[0].texture)?;
    let depth = readback::<1>(d, c, &inputs[1].texture)?;
    let fields: [fn(&material::Pixel) -> [f32; 4]; 6] = [
        |p| p.normal,
        |p| p.material,
        |p| p.albedo,
        |p| p.old_direct,
        |p| p.old_ambient,
        |p| p.skin,
    ];
    let actual_fields = fields
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let pixels = readback::<4>(d, c, &inputs[i + 2].texture)?;
            ensure(
                exact(&pixels, &chart.iter().map(f).collect::<Vec<_>>()),
                "actual material source field differs from owner chart",
            )?;
            Ok(pixels)
        })
        .collect::<Result<Vec<_>>>()?;
    ensure(
        exact(&original, &chart.iter().map(|p| p.base).collect::<Vec<_>>())
            && depth
                .iter()
                .zip(chart)
                .all(|(d, p)| d[0].to_bits() == p.depth.to_bits()),
        "actual material original/depth differs from owner chart",
    )?;
    let images = outputs
        .iter()
        .map(|t| readback::<4>(d, c, t))
        .collect::<Result<Vec<_>>>()?;
    let coat = match work {
        ActiveWork::Base(_) => None,
        ActiveWork::Coat(_, input, expected) => {
            let actual = readback::<4>(d, c, &input.texture)?;
            ensure(
                exact(&actual, expected),
                "actual coat source differs from native authored chart",
            )?;
            Some(actual)
        }
    };
    let mut coated_count = 0usize;
    let mut counts = [0usize; 3];
    for i in 0..COUNT {
        let p = material::Pixel {
            base: original[i],
            depth: depth[i][0],
            normal: actual_fields[0][i],
            material: actual_fields[1][i],
            albedo: actual_fields[2][i],
            old_direct: actual_fields[3][i],
            old_ambient: actual_fields[4][i],
            skin: actual_fields[5][i],
        };
        let px = [i as u32 % W, i as u32 / W];
        let expected = match work {
            ActiveWork::Base(w) => checked(material::evaluate(w, px, p))?,
            ActiveWork::Coat(w, ..) => checked(material::evaluate_coat(
                w,
                px,
                p,
                coat.as_ref().expect("coat inventory")[i],
            ))?,
        };
        if let Some(coat) = &coat
            && expected.diagnostic[3] == 1.
            && coat[i][0] >= f32::MIN_POSITIVE
        {
            coated_count += 1;
        }
        for (image, wanted) in images.iter().zip([
            expected.color,
            expected.direct,
            expected.ambient,
            expected.diagnostic,
        ]) {
            ensure(
                image[i]
                    .into_iter()
                    .zip(wanted)
                    .all(|(got, want)| got.is_finite() && (f64::from(got) - want).abs() <= 4e-4),
                "native material f64 oracle mismatch",
            )?;
        }
        ensure(
            images[0][i][3].to_bits() == p.base[3].to_bits(),
            "material changed alpha",
        )?;
        if expected.diagnostic[3] == 0. {
            ensure(
                images[0][i].map(f32::to_bits) == p.base.map(f32::to_bits)
                    && images[1][i] == [0.; 4]
                    && images[2][i] == [0.; 4]
                    && images[3][i] == [0.; 4],
                "unqualified material source changed",
            )?;
        } else {
            ensure(
                images[3][i][0] == expected.diagnostic[0] as f32
                    && images[3][i][3] == 1.
                    && images[1][i][..3].iter().any(|&v| v > 0.),
                "missing actual qualified class response",
            )?;
            counts[expected.diagnostic[0] as usize - 1] += 1;
        }
    }
    ensure(
        counts.iter().all(|&n| n > 0),
        "missing actual material class witness",
    )?;
    let diag = diagnostic_line(&original, &images[0], counts);
    if let Some(coat) = coat {
        ensure(
            coated_count > 0,
            "missing actual qualified clear-coat witness",
        )?;
        Ok(format!(
            "{},coated={coated_count},coat_source_sha256={}",
            diag.replacen(
                "GGE_OWNED_MATERIAL_INSPECT",
                "GGE_OWNED_MATERIAL_CLEAR_COAT_INSPECT",
                1
            ),
            sha256_hex(&raw(&coat))
        ))
    } else {
        Ok(diag)
    }
}

fn render_owned_material_frame(options: Options) -> Result<()> {
    // All v2/schema/intent/optional bundle qualification before any device.
    let enabled = checked(owned_intent::materials_requested(&options.preset))?;
    let pack = if enabled {
        let path = options
            .bundle
            .as_deref()
            .ok_or("active material request needs trusted --material-bundle")?;
        ensure(
            path.is_absolute(),
            "active material bundle must be an absolute path",
        )?;
        let shader = if options.coated {
            verify_material_clear_coat_owned_bundle(path)
                .map_err(|_| "trusted clear-coat bundle verification refused")?
                .material
        } else {
            verify_material_owned_bundle(path)
                .map_err(|_| "trusted material bundle verification refused")?
                .material
        };
        qualify(&shader, options.coated)?;
        Some(shader)
    } else {
        None
    };
    let (d, c, info) = create(options.driver)?;
    let original_pixels = (0..COUNT).map(base).collect::<Vec<_>>();
    let original = Input::color(&d, &original_pixels)?;
    let consumer = texture(&d, &desc(COLOR, 0), None)?;
    ensure(
        id(&consumer)? != id(&original.texture)?,
        "material original/consumer alias",
    )?;
    let mut planner = material::Planner::default();
    let mut coat_planner = material::CoatPlanner::default();
    let (dispatches, shader, diagnostic) = if let Some(shader_bytes) = pack {
        let mut cs = None;
        native(unsafe {
            d.CreateComputeShader(&shader_bytes, None::<&ID3D11ClassLinkage>, Some(&mut cs))
        })?;
        let cs = missing(cs)?;
        let mut arena =
            checked(unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()) })?;
        let storage = ResourceDesc::Texture {
            width: W,
            height: H,
            format: TextureFormat::Rgba32Float,
            role: TextureRole::Storage,
        };
        let Configured::Allocated(set) = checked(arena.configure(&[storage; 4]))? else {
            return Err("missing actual material scratch".into());
        };
        let tickets = [
            checked(arena.ticket(set, 0))?,
            checked(arena.ticket(set, 1))?,
            checked(arena.ticket(set, 2))?,
            checked(arena.ticket(set, 3))?,
        ];
        let epoch = GraphEpoch {
            device_owner: 1,
            device_generation: 1,
            resource_generation: set.generation(),
        };
        let depth = (1. - NEAR / 4.) / (1. - NEAR / FAR);
        let chart = (0..COUNT).map(|i| chart(i, depth)).collect::<Vec<_>>();
        let color = |f: fn(&material::Pixel) -> [f32; 4]| {
            Input::color(&d, &chart.iter().map(f).collect::<Vec<_>>())
        };
        let optional = [
            Input::depth(&d, &c, depth)?,
            color(|p| p.normal)?,
            color(|p| p.material)?,
            color(|p| p.albedo)?,
            color(|p| p.old_direct)?,
            color(|p| p.old_ambient)?,
            color(|p| p.skin)?,
        ];
        let inputs: [&Input; 8] = [
            &original,
            &optional[0],
            &optional[1],
            &optional[2],
            &optional[3],
            &optional[4],
            &optional[5],
            &optional[6],
        ];
        let coat_values = options
            .coated
            .then(|| (0..COUNT).map(coat_chart).collect::<Vec<_>>());
        let coat_input = coat_values
            .as_ref()
            .map(|pixels| Input::color(&d, pixels))
            .transpose()?;
        let frame = owner_frame(epoch)?;
        let proof = |i: usize, role| inputs[i].proof(&d, frame.geometry.stamp, role, i == 1);
        use material::Role as R;
        let proofs = material::Inputs {
            original: proof(0, R::Original)?,
            depth: proof(1, R::Depth)?,
            normal: proof(2, R::Normal)?,
            material: proof(3, R::Material)?,
            albedo: proof(4, R::Albedo)?,
            old_direct: proof(5, R::OldDirect)?,
            old_ambient: proof(6, R::OldAmbient)?,
            skin: proof(7, R::Skin)?,
        };
        let work = if let (Some(coat_input), Some(coat_values)) = (&coat_input, &coat_values) {
            let coat = coat_input.proof(&d, frame.geometry.stamp, R::ClearCoat, false)?;
            let material::CoatAction::Apply(work) =
                checked(owned_surface_intent::material_clear_coat(
                    &mut coat_planner,
                    &options.preset,
                    frame,
                    Some(material::CoatInputs { base: proofs, coat }),
                ))?
            else {
                return Err("active coat intent unexpectedly bypassed".into());
            };
            ActiveWork::Coat(work, coat_input, coat_values)
        } else {
            let material::Action::Apply(work) = checked(owned_surface_intent::materials(
                &mut planner,
                &options.preset,
                frame,
                Some(proofs),
            ))?
            else {
                return Err("active material intent unexpectedly bypassed".into());
            };
            ActiveWork::Base(work)
        };
        let constants = checked(unsafe { MaterialConstants::new(&c, epoch, EXTENT) })?;
        checked(unsafe { constants.update(&c, epoch, SUBMISSION, &work.constants()) })?;
        let recipe = if options.coated {
            PassRecipe::MaterialClearCoat(MaterialClearCoatRecipe {
                plan: ON,
                pass: PASS,
                shader: &cs,
                constants: &constants,
            })
        } else {
            PassRecipe::MaterialLighting(MaterialRecipe {
                plan: ON,
                pass: PASS,
                shader: &cs,
                constants: &constants,
            })
        };
        let mut graph = checked(unsafe {
            GraphExecutor::attach_mixed(&c, epoch, vec![plan(ON, options.coated)?], &[recipe])
        })?;
        let mut bindings = inputs
            .iter()
            .enumerate()
            .map(|(i, v)| v.binding(i, epoch))
            .collect::<Vec<_>>();
        if let Some(coat) = &coat_input {
            bindings.push(coat.binding(12, epoch));
        }
        bindings.extend(tickets.iter().enumerate().map(|(i, &t)| NativeBinding {
            id: ResourceId((8 + i) as u16),
            declared_backing: None,
            source: Source::Arena { ticket: t },
        }));
        {
            let receipt = checked(unsafe {
                graph.execute_frame(ON, epoch, SUBMISSION, Some(&arena), &bindings)
            })?;
            consume(
                &d,
                &c,
                &receipt,
                epoch,
                ON,
                arena_texture(&arena, tickets[0])?,
                &consumer,
            )?;
        }
        ensure(
            (graph.issued_dispatches(), graph.issued_draws()) == (1, 0),
            "unexpected actual material work count",
        )?;
        // Consumer boundary, not a game/render completion ACK.
        match work {
            ActiveWork::Base(w) => checked(planner.commit(w))?,
            ActiveWork::Coat(w, ..) => checked(coat_planner.commit(w))?,
        }
        let diagnostic = if options.inspect {
            Some(inspect_active(
                &d,
                &c,
                inputs,
                &chart,
                [
                    &consumer,
                    arena_texture(&arena, tickets[1])?,
                    arena_texture(&arena, tickets[2])?,
                    arena_texture(&arena, tickets[3])?,
                ],
                work,
            )?)
        } else {
            None
        };
        (
            graph.issued_dispatches(),
            sha256_hex(&shader_bytes),
            diagnostic,
        )
    } else {
        let epoch = GraphEpoch {
            device_owner: 1,
            device_generation: 1,
            resource_generation: 1,
        };
        if options.coated {
            ensure(
                checked(owned_surface_intent::material_clear_coat(
                    &mut coat_planner,
                    &options.preset,
                    owner_frame(epoch)?,
                    None,
                ))? == material::CoatAction::Original,
                "disabled coat intent was not original",
            )?;
        } else {
            ensure(
                checked(owned_surface_intent::materials(
                    &mut planner,
                    &options.preset,
                    owner_frame(epoch)?,
                    None,
                ))? == material::Action::Original,
                "disabled material intent was not original",
            )?;
        }
        // No shader, optional source, arena, constant buffer or active recipe.
        let mut graph = checked(unsafe {
            GraphExecutor::attach_mixed(&c, epoch, vec![plan(OFF, options.coated)?], &[])
        })?;
        {
            let bindings = [original.binding(0, epoch)];
            let receipt =
                checked(unsafe { graph.execute_frame(OFF, epoch, SUBMISSION, None, &bindings) })?;
            consume(&d, &c, &receipt, epoch, OFF, &original.texture, &consumer)?;
        }
        ensure(
            (graph.issued_dispatches(), graph.issued_draws()) == (0, 0)
                && planner.committed().is_none()
                && coat_planner.committed().is_none(),
            "disabled material submitted optional work",
        )?;
        let diagnostic = if options.inspect {
            let source = readback::<4>(&d, &c, &original.texture)?;
            let output = readback::<4>(&d, &c, &consumer)?;
            ensure(
                exact(&source, &original_pixels) && exact(&source, &output),
                "disabled material changed native original",
            )?;
            let diag = diagnostic_line(&source, &output, [0; 3]);
            Some(if options.coated {
                diag.replacen(
                    "GGE_OWNED_MATERIAL_INSPECT",
                    "GGE_OWNED_MATERIAL_CLEAR_COAT_INSPECT",
                    1,
                )
            } else {
                diag
            })
        } else {
            None
        };
        (0, "none".into(), diagnostic)
    };
    native(unsafe { d.GetDeviceRemovedReason() })?;
    if let Some(diagnostic) = diagnostic {
        println!("{diagnostic}");
    }
    println!(
        "{} driver={} adapter_vendor={} adapter_device={} adapter_subsys={} adapter_revision={} feature_level={:#x} software={} route={} dispatches={dispatches} draw=0 shader_sha256={shader} diagnostic_readback={} scope=owned_synthetic_not_game effects_applied=false",
        if options.coated {
            "GGE_OWNED_MATERIAL_CLEAR_COAT_OK"
        } else {
            "GGE_OWNED_MATERIAL_OK"
        },
        if options.driver == Driver::Warp {
            "warp"
        } else {
            "hardware"
        },
        info.VendorId,
        info.DeviceId,
        info.SubSysId,
        info.Revision,
        unsafe { d.GetFeatureLevel() }.0,
        info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
        if enabled {
            if options.coated {
                "material_clear_coat"
            } else {
                "material"
            }
        } else {
            "original"
        },
        options.inspect
    );
    Ok(())
}
