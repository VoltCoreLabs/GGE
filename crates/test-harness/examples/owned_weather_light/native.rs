//! Explicit, private scene-linear sources. No borrowed host context, inferred
//! time/weather, exposure, fog, cloud multiplication or game/gameplay claim.
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{
    device_session::{DeviceSession, Driver},
    graph_executor::{
        AtmosphereConstants, AtmosphereRecipe, GraphExecutor, NativeBinding, PassRecipe, Source,
        WeatherConstants, WeatherRecipe,
    },
    resources::{
        Configured, NativeView, OwnedResources, ResourceDesc, ResourceSet, TextureFormat,
        TextureRole,
    },
};
use gge_presets::{DayPhase, Preset, WeatherKind};
use gge_shader_pack::{
    ao, sha256_hex, verify_weather_atmosphere_owned_bundle, verify_weather_light_bundle,
    weather_light::{
        self as wl, Action, DAY_NS, Lighting, Planner, Role, SECOND_NS, SolarPhase, Weather,
    },
};
use std::{ffi::OsString, num::NonZeroU64, path::PathBuf};
use windows::{
    Win32::Graphics::{
        Direct3D::{Fxc::D3DReflect, *},
        Direct3D11::*,
        Dxgi::Common::*,
    },
    core::{IUnknown, Interface, s},
};

type Result<T> = std::result::Result<T, String>;
fn checked<T, E: std::fmt::Debug>(r: std::result::Result<T, E>) -> Result<T> {
    r.map_err(|e| format!("{e:?}"))
}
fn missing<T>(v: Option<T>) -> Result<T> {
    v.ok_or_else(|| "missing native object".into())
}
fn ensure(ok: bool, why: &'static str) -> Result<()> {
    if ok { Ok(()) } else { Err(why.into()) }
}
fn n(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).expect("positive bounded owner identity")
}
const USAGE: &str = "owned_weather_light --warp|--hardware --from-preset-json <v2 JSON> --to-preset-json <v2 JSON> --seconds <1..600> --samples <2..32> [--weather-bundle <TRUSTED_ABSOLUTE_DEV_DIRECTORY> | --atmosphere-bundle <TRUSTED_ABSOLUTE_DEV_DIRECTORY>] [--inspect]\nExplicit virtual owner clock, never wall time or game. Both active gates select a smooth forward solar/weather transition. OFF is exact original.";

#[derive(Clone, Copy, Debug)]
struct Intent {
    enabled: bool,
    phase: SolarPhase,
    weather: Weather,
}
impl Intent {
    fn parse(value: OsString) -> Result<Self> {
        let raw = value.to_str().ok_or("expected UTF-8 v2 preset JSON")?;
        ensure(
            raw.len() <= gge_presets::MAX_DOCUMENT_BYTES,
            "preset exceeds document bound",
        )?;
        let p = Preset::from_json(raw.as_bytes()).map_err(|_| "invalid preset JSON")?;
        ensure(
            p.schema_version() == gge_presets::SCHEMA_VERSION,
            "explicit v2 weather intent required",
        )?;
        let w = &p.effects().ok_or("missing v2 effects")?.weather;
        Ok(Self {
            enabled: p.master_requested() && w.enabled,
            phase: match w.phase {
                DayPhase::Night => SolarPhase::Night,
                DayPhase::Dawn => SolarPhase::Dawn,
                DayPhase::Morning => SolarPhase::Morning,
                DayPhase::Day => SolarPhase::Day,
                DayPhase::Sunset => SolarPhase::Sunset,
                DayPhase::Evening => SolarPhase::Evening,
            },
            weather: match w.weather {
                WeatherKind::Clear => Weather::Clear,
                WeatherKind::Overcast => Weather::Overcast,
                WeatherKind::Rain => Weather::Rain,
                WeatherKind::Storm => Weather::Storm,
                WeatherKind::Fog => Weather::Fog,
                WeatherKind::Snow => Weather::Snow,
            },
        })
    }
    fn solar(self) -> u64 {
        self.phase.anchor_seconds() * SECOND_NS
    }
}
struct Options {
    driver: Driver,
    from: Intent,
    to: Intent,
    duration: u64,
    samples: u64,
    bundle: Option<PathBuf>,
    atmosphere: bool,
    inspect: bool,
}
fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Option<Options>> {
    let (mut driver, mut from, mut to, mut seconds, mut samples, mut bundle, mut inspect) =
        (None, None, None, None, None, None, false);
    let mut atmosphere = false;
    fn bounded(raw: Option<OsString>, lo: u64, hi: u64) -> Result<u64> {
        let raw = raw.ok_or("missing integer operand")?;
        let s = raw.to_str().ok_or("invalid integer operand")?;
        let v = s.parse::<u64>().map_err(|_| "invalid integer operand")?;
        ensure(
            (lo..=hi).contains(&v) && v.to_string() == s,
            "integer operand outside closed bounds",
        )?;
        Ok(v)
    }
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--warp") if driver.is_none() => driver = Some(Driver::Warp),
            Some("--hardware") if driver.is_none() => driver = Some(Driver::Hardware),
            Some("--from-preset-json") if from.is_none() => {
                from = Some(Intent::parse(args.next().ok_or("missing from preset")?)?)
            }
            Some("--to-preset-json") if to.is_none() => {
                to = Some(Intent::parse(args.next().ok_or("missing to preset")?)?)
            }
            Some("--seconds") if seconds.is_none() => seconds = Some(bounded(args.next(), 1, 600)?),
            Some("--samples") if samples.is_none() => samples = Some(bounded(args.next(), 2, 32)?),
            Some("--weather-bundle") if bundle.is_none() => {
                let p = PathBuf::from(args.next().ok_or("missing bundle path")?);
                ensure(p.is_absolute(), "bundle must be absolute")?;
                bundle = Some(p);
            }
            Some("--atmosphere-bundle") if bundle.is_none() => {
                let p = PathBuf::from(args.next().ok_or("missing atmosphere bundle path")?);
                ensure(p.is_absolute(), "atmosphere bundle must be absolute")?;
                bundle = Some(p);
                atmosphere = true;
            }
            Some("--inspect") if !inspect => inspect = true,
            Some("--help" | "-h") => {
                println!("{USAGE}");
                return Ok(None);
            }
            _ => return Err("unknown, duplicate or conflicting argument".into()),
        }
    }
    let from = from.ok_or("choose --from-preset-json")?;
    let to = to.ok_or("choose --to-preset-json")?;
    let duration = seconds.ok_or("choose --seconds")? * SECOND_NS;
    let samples = samples.ok_or("choose --samples")?;
    if from.enabled || to.enabled {
        ensure(
            bundle.is_some(),
            "active weather requires trusted development bundle",
        )?;
    }
    if from.enabled && to.enabled {
        ensure(
            u128::from(solar_delta(from, to)) <= u128::from(duration) * wl::MAX_SOLAR_RATE,
            "chosen forward solar transition exceeds 128x virtual owner rate",
        )?;
    }
    Ok(Some(Options {
        driver: driver.ok_or("choose exactly one --warp or --hardware")?,
        from,
        to,
        duration,
        samples,
        bundle,
        atmosphere,
        inspect,
    }))
}
fn solar_delta(from: Intent, to: Intent) -> u64 {
    (to.solar() + DAY_NS - from.solar()) % DAY_NS
}

#[derive(Clone, Copy)]
struct Step {
    clock: u64,
    solar: u64,
    intent: Intent,
    progress: f64,
    weather: Lighting,
}
fn schedule(o: &Options) -> Vec<Step> {
    let mut frames = Vec::with_capacity(o.samples as usize + 2);
    let initial = Step {
        clock: 0,
        solar: o.from.solar(),
        intent: o.from,
        progress: 1.,
        weather: o.from.weather.profile(),
    };
    frames.push(initial);
    for k in 0..o.samples {
        let clock = o.duration * k / (o.samples - 1);
        let smooth = o.from.enabled && o.to.enabled;
        let solar = if smooth {
            // Derive the forward arc from the exact authored integer clock;
            // this preserves the bounded rate even when sample division rounds.
            (o.from.solar()
                + ((u128::from(solar_delta(o.from, o.to)) * u128::from(clock))
                    / u128::from(o.duration)) as u64)
                % DAY_NS
        } else {
            o.to.solar()
        };
        let progress = if smooth && o.from.weather != o.to.weather {
            clock as f64 / o.duration as f64
        } else {
            1.
        };
        let weather = if smooth {
            blend(o.from.weather.profile(), o.to.weather.profile(), progress)
        } else {
            o.to.weather.profile()
        };
        frames.push(Step {
            clock,
            solar,
            intent: o.to,
            progress,
            weather,
        });
    }
    let last = *frames.last().expect("bounded schedule");
    // A real original owner boundary after the transition, not a preset write.
    frames.push(Step {
        intent: Intent {
            enabled: false,
            ..last.intent
        },
        ..last
    });
    frames
}
fn blend(a: Lighting, b: Lighting, t: f64) -> Lighting {
    let s = t * t * (3. - 2. * t);
    let lerp = |x: [f32; 3], y: [f32; 3]| {
        std::array::from_fn(|k| (f64::from(x[k]) + (f64::from(y[k]) - f64::from(x[k])) * s) as f32)
    };
    Lighting::new(
        lerp(a.direct, b.direct),
        lerp(a.ambient, b.ambient),
        lerp(a.sky, b.sky),
    )
}
fn product(a: Lighting, b: Lighting) -> Lighting {
    let mul = |x: [f32; 3], y: [f32; 3]| {
        std::array::from_fn(|k| (f64::from(x[k]) * f64::from(y[k])) as f32)
    };
    Lighting::new(
        mul(a.direct, b.direct),
        mul(a.ambient, b.ambient),
        mul(a.sky, b.sky),
    )
}

const W: u32 = 5;
const H: u32 = 3;
const EXTENT: [u32; 2] = [W, H];
const COUNT: usize = (W * H) as usize;
const OFF: PlanId = PlanId(0);
const ON: PlanId = PlanId(1);
const PASS: PassId = PassId(10);
const F4: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
const DOMAINS: [Domain; 8] = [
    Domain::SceneLinearRec709,
    Domain::WeatherDirect,
    Domain::WeatherAmbient,
    Domain::WeatherSky,
    Domain::WeatherSurfaceMask,
    Domain::WeatherDeviceDepth,
    Domain::SceneLinearRec709,
    Domain::WeatherDiagnostic,
];
fn plan(id: PlanId, atmosphere: bool) -> Result<CheckedExecutionPlan> {
    let mut resources: Vec<Resource> = (0..8)
        .map(|i| Resource {
            id: ResourceId(i as u16),
            shape: Shape {
                width: W,
                height: H,
                samples: 1,
                domain: DOMAINS[i],
                format: if i == 5 {
                    Format::R32DepthFamily
                } else {
                    Format::Rgba32Float
                },
            },
            storage: if i < 6 {
                Storage::Input {
                    backing: i as u64 + 1,
                }
            } else {
                Storage::Retained
            },
        })
        .collect();
    if atmosphere {
        resources[3].shape.domain = Domain::WeatherBoundarySky;
        resources.push(Resource {
            id: ResourceId(8),
            shape: Shape {
                width: W,
                height: H,
                samples: 1,
                domain: Domain::WeatherSkyRay,
                format: Format::Rgba32Float,
            },
            storage: Storage::Input { backing: 9 },
        });
    }
    let mut reads: Vec<Port> = (0..6)
        .map(|i| Port {
            id: resources[i].id,
            expected: resources[i].shape,
        })
        .collect();
    if atmosphere {
        reads.push(Port {
            id: resources[8].id,
            expected: resources[8].shape,
        });
    }
    let writes: [Port; 2] = std::array::from_fn(|i| Port {
        id: resources[i + 6].id,
        expected: resources[i + 6].shape,
    });
    let on = Variant::new(1).expect("fixed variant");
    let variant = if id == ON {
        on
    } else {
        Variant::new(0).expect("fixed variant")
    };
    let passes = [Pass {
        id: PASS,
        name: "owned G11 weather",
        reads: &reads,
        writes: &writes,
        after: &[],
        variants: Variants::only(on),
    }];
    let (exports, mode) = if id == ON {
        ([ResourceId(6)], Mode::Execute)
    } else {
        (
            [ResourceId(0)],
            Mode::Bypass {
                original: ResourceId(0),
            },
        )
    };
    let compiled = checked(compile(&resources, &passes, &exports, variant))?;
    checked(CheckedExecutionPlan::new(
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
    ))
}

// The trusted development manifest validates exact selected artifact bytes;
// actual compiled ABI is independently reflected before creating the shader.
// No D3DCompile or runtime HLSL(source) path exists here.
fn shader(device: &ID3D11Device, bytes: &[u8], atmosphere: bool) -> Result<ID3D11ComputeShader> {
    let mut raw = std::ptr::null_mut();
    // SAFETY: verified bounded bytecode and exact COM IID/output; returned
    // reflection stays alive for all its borrowed buffer/variable interfaces.
    checked(unsafe {
        D3DReflect(
            bytes.as_ptr().cast(),
            bytes.len(),
            &ID3D11ShaderReflection::IID,
            &mut raw,
        )
    })?;
    ensure(!raw.is_null(), "missing G11 reflection")?;
    let reflection = unsafe { ID3D11ShaderReflection::from_raw(raw) };
    let mut desc = D3D11_SHADER_DESC::default();
    checked(unsafe { reflection.GetDesc(&mut desc) })?;
    ensure(
        (desc.Version, desc.ConstantBuffers, desc.BoundResources)
            == (0x0005_0050, 1, if atmosphere { 10 } else { 9 }),
        "unexpected G11 SM5 resource contract",
    )?;
    let (mut x, mut y, mut z) = (0, 0, 0);
    let total = unsafe { reflection.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) };
    ensure(
        (x, y, z, total) == (8, 8, 1, 64),
        "unexpected G11 group size",
    )?;
    let mut reads = vec![
        s!("LinearBase"),
        s!("OwnedDirect"),
        s!("OwnedAmbient"),
        if atmosphere {
            s!("OwnedBoundarySky")
        } else {
            s!("OwnedSky")
        },
        s!("SurfaceMask"),
        s!("DeviceDepth"),
    ];
    if atmosphere {
        reads.push(s!("OwnedSkyRay"));
    }
    let writes = [s!("WeatherColor"), s!("Diagnostic")];
    let count = reads.len() + writes.len();
    let mut seen = vec![false; count + 1];
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        checked(unsafe { reflection.GetResourceBindingDesc(i, &mut b) })?;
        ensure(
            b.BindCount == 1 && !b.Name.is_null(),
            "unexpected G11 binding",
        )?;
        let j = b.BindPoint as usize;
        let (index, name) = match b.Type {
            D3D_SIT_CBUFFER if j == 0 => (count, s!("WeatherLight")),
            D3D_SIT_TEXTURE if j < reads.len() => (j, reads[j]),
            D3D_SIT_UAV_RWTYPED if j < writes.len() => (reads.len() + j, writes[j]),
            _ => return Err("unexpected G11 resource kind/slot".into()),
        };
        ensure(
            !seen[index] && unsafe { b.Name.as_bytes() == name.as_bytes() },
            "unexpected G11 binding identity",
        )?;
        if index < count {
            ensure(
                b.Dimension == D3D_SRV_DIMENSION_TEXTURE2D && b.ReturnType == D3D_RETURN_TYPE_FLOAT,
                "unexpected G11 texture type",
            )?;
        }
        seen[index] = true;
    }
    ensure(seen.into_iter().all(|v| v), "incomplete G11 ABI")?;
    let cb = missing(unsafe { reflection.GetConstantBufferByName(s!("WeatherLight")) })?;
    let mut bd = D3D11_SHADER_BUFFER_DESC::default();
    checked(unsafe { cb.GetDesc(&mut bd) })?;
    ensure(
        (bd.Size, bd.Variables) == if atmosphere { (112, 7) } else { (64, 4) },
        "unexpected G11 CB",
    )?;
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
        let var = missing(unsafe { cb.GetVariableByName(name) })?;
        let mut vd = D3D11_SHADER_VARIABLE_DESC::default();
        checked(unsafe { var.GetDesc(&mut vd) })?;
        ensure(
            (vd.StartOffset, vd.Size) == (i as u32 * 16, 16),
            "unexpected G11 CB offsets",
        )?;
        let ty = missing(unsafe { var.GetType() })?;
        let mut td = D3D11_SHADER_TYPE_DESC::default();
        checked(unsafe { ty.GetDesc(&mut td) })?;
        ensure(
            td.Class == D3D_SVC_VECTOR
                && td.Type == if i == 3 { D3D_SVT_UINT } else { D3D_SVT_FLOAT }
                && td.Rows == 1
                && td.Columns == 4
                && td.Elements == 0,
            "unexpected G11 CB word type",
        )?;
    }
    let mut cs = None;
    checked(unsafe {
        device.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut cs))
    })?;
    missing(cs)
}

fn chart() -> [wl::Pixel; COUNT] {
    let geometry = wl::Pixel {
        base: [1., 2., 3., 0.75],
        direct: [0.125, 0.25, 0.5, 0.],
        ambient: [0.25, 0.5, 0.25, 0.],
        sky: [0.; 4],
        mask: [1., 0., 1., 0.],
        depth: 0.5,
    };
    let sky = wl::Pixel {
        base: [1., 2., 3., 0.5],
        direct: [0.; 4],
        ambient: [0.; 4],
        sky: [0.5, 0.25, 0.125, 0.],
        mask: [0., 1., 1., 0.],
        depth: 1.,
    };
    std::array::from_fn(|i| match i % 7 {
        0 => geometry,
        1 => sky,
        2 => wl::Pixel {
            base: [f32::from_bits(3), -0., 1., -0.],
            mask: [0.; 4],
            ..geometry
        },
        3 => wl::Pixel {
            direct: [2., 0.25, 0.5, 0.],
            ..geometry
        },
        4 => wl::Pixel { depth: 0.75, ..sky },
        5 => wl::Pixel {
            direct: [0.; 4],
            ambient: [0.; 4],
            ..geometry
        },
        _ => wl::Pixel {
            base: [-1., 2., 3., 1.],
            ..geometry
        },
    })
}
/// Distinct owned boundary chart; the original sky content is never inferred
/// or silently retagged. The explicit test owner chooses these far sources.
fn atmosphere_chart() -> ([wl::Pixel; COUNT], [[f32; 4]; COUNT]) {
    let mut values = chart();
    let boundary = wl::Pixel {
        base: [0.6, 0.8, 1., 0.5],
        sky: [0.12, 0.16, 0.25, 0.],
        mask: [0., 1., 1., 0.],
        depth: 1.,
        direct: [0.; 4],
        ambient: [0.; 4],
    };
    for i in [1, 5, 8, 9, 10] {
        values[i] = boundary;
    }
    let mut rays = [[0.; 4]; COUNT];
    rays[1] = [0., 0., 1., 1.]; // horizon forward
    rays[5] = [0., 1., 0., 1.]; // zenith
    rays[8] = [0., 0., -1., 0.75]; // horizon away
    rays[10] = [1., 0., 0., 1.]; // east
    rays[0] = [0., 1., 0., 1.]; // invalid geometry authority
    rays[4] = [0., 1., 0., 1.]; // invalid sky depth
    (values, rays)
}
#[derive(Clone, Copy)]
enum ActiveWork {
    Base(wl::Work),
    Atmosphere(wl::AtmosphereWork),
}
impl ActiveWork {
    fn frame(self) -> wl::Frame {
        match self {
            Self::Base(w) => w.frame(),
            Self::Atmosphere(w) => w.frame(),
        }
    }
    fn progress(self) -> f64 {
        match self {
            Self::Base(w) => w.progress(),
            Self::Atmosphere(w) => w.progress(),
        }
    }
    fn lighting(self) -> Lighting {
        match self {
            Self::Base(w) => w.lighting(),
            Self::Atmosphere(w) => w.lighting(),
        }
    }
    fn solar(self) -> Lighting {
        match self {
            Self::Base(w) => w.solar(),
            Self::Atmosphere(w) => w.solar(),
        }
    }
    fn weather(self) -> Lighting {
        match self {
            Self::Base(w) => w.weather(),
            Self::Atmosphere(w) => w.weather(),
        }
    }
}
enum NativeControls {
    Base(WeatherConstants),
    Atmosphere(AtmosphereConstants),
}
fn identity<T: Interface>(v: &T) -> Result<NonZeroU64> {
    let v: IUnknown = checked(v.cast())?;
    NonZeroU64::new(v.as_raw() as usize as u64).ok_or("null native identity".into())
}
fn descriptor(format: DXGI_FORMAT, bind: u32) -> D3D11_TEXTURE2D_DESC {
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
    let mut out = None;
    checked(unsafe { d.CreateTexture2D(desc, data.map(|s| s as *const _), Some(&mut out)) })?;
    missing(out)
}
struct Input {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    _dsv: Option<ID3D11DepthStencilView>,
}
impl Input {
    fn color(d: &ID3D11Device, p: &[[f32; 4]; COUNT]) -> Result<Self> {
        Self::new(d, p.as_ptr().cast(), false)
    }
    fn depth(d: &ID3D11Device, p: &[f32; COUNT]) -> Result<Self> {
        Self::new(d, p.as_ptr().cast(), true)
    }
    fn new(d: &ID3D11Device, values: *const std::ffi::c_void, depth: bool) -> Result<Self> {
        let format = if depth { DXGI_FORMAT_R32_TYPELESS } else { F4 };
        let bind = D3D11_BIND_SHADER_RESOURCE.0 as u32
            | if depth {
                D3D11_BIND_DEPTH_STENCIL.0 as u32
            } else {
                0
            };
        let t = texture(
            d,
            &descriptor(format, bind),
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: values,
                SysMemPitch: W * if depth { 4 } else { 16 },
                SysMemSlicePitch: 0,
            }),
        )?;
        let mut srv = None;
        checked(unsafe {
            d.CreateShaderResourceView(
                &t,
                Some(&D3D11_SHADER_RESOURCE_VIEW_DESC {
                    Format: if depth { DXGI_FORMAT_R32_FLOAT } else { F4 },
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
        let mut dsv = None;
        if depth {
            checked(unsafe {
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
            })?;
            ensure(dsv.is_some(), "missing actual D32 view")?;
        }
        Ok(Self {
            texture: t,
            srv: missing(srv)?,
            _dsv: dsv,
        })
    }
    fn binding(&self, i: usize, epoch: GraphEpoch, submission: u64) -> NativeBinding<'_> {
        NativeBinding {
            id: ResourceId(i as u16),
            declared_backing: Some(i as u64 + 1),
            source: Source::Input {
                texture: &self.texture,
                srv: &self.srv,
                producer_epoch: epoch,
                producer_submission: submission,
            },
        }
    }
    fn evidence(&self, d: &ID3D11Device, stamp: ao::Stamp, role: Role) -> Result<wl::Proven> {
        let mut td = D3D11_TEXTURE2D_DESC::default();
        let mut vd = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
        unsafe {
            self.texture.GetDesc(&mut td);
            self.srv.GetDesc(&mut vd);
        }
        let id = identity(&self.texture)?;
        let depth = role == Role::Depth;
        ensure(
            identity(&checked(unsafe { self.srv.GetResource() })?)? == id
                && identity(&checked(unsafe { self.texture.GetDevice() })?)? == identity(d)?
                && identity(&checked(unsafe { self.srv.GetDevice() })?)? == identity(d)?
                && (
                    td.Width,
                    td.Height,
                    td.MipLevels,
                    td.ArraySize,
                    td.SampleDesc.Count,
                    td.SampleDesc.Quality,
                ) == (W, H, 1, 1, 1, 0)
                && td.Format == if depth { DXGI_FORMAT_R32_TYPELESS } else { F4 }
                && vd.Format == if depth { DXGI_FORMAT_R32_FLOAT } else { F4 }
                && vd.ViewDimension == D3D_SRV_DIMENSION_TEXTURE2D,
            "weather actual source identity/format mismatch",
        )?;
        let mip = unsafe { vd.Anonymous.Texture2D };
        ensure(
            (mip.MostDetailedMip, mip.MipLevels) == (0, 1),
            "weather actual source mip mismatch",
        )?;
        Ok(wl::Proven {
            stamp,
            role,
            view: ao::View {
                resource: id,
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
fn frame(step: Step, epoch: GraphEpoch, submission: u64, duration: u64) -> wl::Frame {
    wl::Frame {
        geometry: ao::Frame {
            stamp: ao::Stamp {
                generation: n(epoch.resource_generation),
                frame: n(submission),
                submission: n(submission),
            },
            extent: EXTENT,
            space: ao::Space::OwnedForwardPerspectiveFixedAxes,
            origin: [0.; 3],
            clock_ns: step.clock,
            camera_cut: false,
            projection: ao::Projection {
                near: 1.,
                far: 64.,
                tan_half_fov: [0.8, 0.6],
            },
            settings: ao::Settings {
                radius_m: 1.,
                angular_bias: 0.1,
                strength: 1.,
                quality: ao::Quality::Low,
            },
        },
        solar_ns: step.solar,
        target: Some(step.intent.weather),
        duration_ns: duration,
    }
}
fn output(arena: &OwnedResources, set: ResourceSet, i: usize) -> Result<&ID3D11Texture2D> {
    match checked(arena.view(checked(arena.ticket(set, i))?))?.native {
        NativeView::Texture { texture, .. } => Ok(texture),
        _ => Err("missing native weather output".into()),
    }
}
fn arr_desc() -> ResourceDesc {
    ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    }
}
fn consumer(d: &ID3D11Device) -> Result<ID3D11Texture2D> {
    texture(d, &descriptor(F4, 0), None)
}

fn read<const N: usize>(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    t: &ID3D11Texture2D,
) -> Result<[[f32; N]; COUNT]> {
    let mut td = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        t.GetDesc(&mut td);
    }
    ensure(
        (
            td.Width,
            td.Height,
            td.MipLevels,
            td.ArraySize,
            td.SampleDesc.Count,
            td.SampleDesc.Quality,
        ) == (W, H, 1, 1, 1, 0)
            && ((N == 4 && td.Format == F4) || (N == 1 && td.Format == DXGI_FORMAT_R32_TYPELESS)),
        "unexpected readback shape",
    )?;
    td.Usage = D3D11_USAGE_STAGING;
    td.BindFlags = 0;
    td.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    let stage = texture(d, &td, None)?;
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        c.CopyResource(&stage, t);
        checked(c.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut mapped)))?;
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
    let row = W as usize * N * 4;
    ensure(
        !mapped.pData.is_null() && mapped.RowPitch as usize >= row,
        "invalid mapped weather row",
    )?;
    let mut out = [[0.; N]; COUNT];
    for y in 0..H as usize {
        let offset = y
            .checked_mul(mapped.RowPitch as usize)
            .ok_or("mapped row offset")?;
        // SAFETY: same-shaped native staging map, qualified row width/pitch, bounded output.
        unsafe {
            std::ptr::copy_nonoverlapping(
                mapped.pData.cast::<u8>().add(offset),
                out.as_mut_ptr().add(y * W as usize).cast(),
                row,
            );
        }
    }
    Ok(out)
}
fn exact<const N: usize>(a: &[[f32; N]; COUNT], b: &[[f32; N]; COUNT]) -> bool {
    a.iter()
        .zip(b)
        .all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits))
}
fn hash(p: &[[f32; 4]; COUNT]) -> String {
    sha256_hex(
        &p.iter()
            .flatten()
            .flat_map(|x| x.to_bits().to_le_bytes())
            .collect::<Vec<_>>(),
    )
}
fn inspect(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    consumer: &ID3D11Texture2D,
    diag: Option<&ID3D11Texture2D>,
    source: (&[wl::Pixel; COUNT], Option<&[[f32; 4]; COUNT]>, bool),
    work: Option<ActiveWork>,
    submission: u64,
) -> Result<()> {
    let (values, rays, atmosphere) = source;
    let actual = read::<4>(d, c, consumer)?;
    let original = values.map(|p| p.base);
    let mut lanes = [0u32; 3];
    let mut changed = 0;
    if let (Some(work), Some(diag)) = (work, diag) {
        let diagnostics = read::<4>(d, c, diag)?;
        for (i, p) in values.iter().copied().enumerate() {
            let lighting = work.lighting();
            let expected = match work {
                ActiveWork::Base(_) => wl::apply(lighting, p),
                ActiveWork::Atmosphere(w) => {
                    wl::apply_atmosphere(w, p, rays.ok_or("missing current sky rays")?[i])
                }
            };
            let old_branch = match work {
                ActiveWork::Base(_) => true,
                ActiveWork::Atmosphere(w) => {
                    let settings = w.settings();
                    (settings.rayleigh_density == 0. && settings.mie_density == 0.)
                        || rays.ok_or("missing ray inventory")?[i]
                            .into_iter()
                            .all(|v| v.to_bits() & 0x7fff_ffff == 0)
                }
            };
            let want = expected.color.map(|x| x as f32);
            let lane = expected.diagnostic[1] as usize;
            // The changed bit describes the exact actual binary32 result,
            // not a f64 rounding tie. The independent f64 oracle still
            // checks every color; invalid/lane and actual raw-change metadata
            // are separately exact.
            let rgb_changed = (0..3).any(|k| actual[i][k].to_bits() != p.base[k].to_bits());
            let diagnostic = [
                expected.diagnostic[0] as f32,
                lane as f32,
                if lane == 0 {
                    0.
                } else {
                    f32::from(u8::from(rgb_changed))
                },
                0.,
            ];
            ensure(
                diagnostics[i] == diagnostic,
                "actual weather diagnostic/lane/raw change mismatch",
            )?;
            for k in 0..4 {
                let a = actual[i][k];
                let w = want[k];
                // The shader explicitly preserves raw inactive channels at a
                // zero/underflowed binary32 delta. Don't mistake a f64 result
                // rounding to the same f32 for proof of that exact condition.
                let inactive = old_branch && k < 3 && lane != 0 && {
                    let delta = if lane == 1 {
                        p.direct[k] * (lighting.direct[k] - 1.)
                            + p.ambient[k] * (lighting.ambient[k] - 1.)
                    } else {
                        p.sky[k] * (lighting.sky[k] - 1.)
                    };
                    delta.abs() < f32::MIN_POSITIVE
                };
                if k == 3 || lane == 0 || inactive {
                    ensure(
                        a.to_bits()
                            == if inactive {
                                p.base[k].to_bits()
                            } else {
                                w.to_bits()
                            },
                        "actual weather changed raw inactive/invalid/alpha bits",
                    )?;
                } else {
                    ensure(
                        a.is_finite() && (f64::from(a) - expected.color[k]).abs() <= 3e-5,
                        "actual weather independent color mismatch",
                    )?;
                }
            }
            lanes[lane] += 1;
            changed += u32::from(actual[i].map(f32::to_bits) != p.base.map(f32::to_bits));
        }
    } else {
        ensure(
            work.is_none() && diag.is_none() && exact(&actual, &original),
            "weather OFF changed actual original",
        )?;
    }
    let raw = actual
        .iter()
        .flatten()
        .flat_map(|x| x.to_bits().to_le_bytes())
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    println!(
        "{},submission={submission},source_sha256={},consumer_sha256={},geometry={},sky={},invalid={},changed={changed},raw_rgba32f_le={raw}",
        if atmosphere {
            "GGE_WEATHER_ATMOSPHERE_INSPECT"
        } else {
            "GGE_WEATHER_INSPECT"
        },
        hash(&original),
        hash(&actual),
        lanes[1],
        lanes[2],
        lanes[0]
    );
    Ok(())
}

pub(super) fn run(args: impl Iterator<Item = OsString>) -> Result<()> {
    let Some(o) = parse(args)? else {
        return Ok(());
    };
    let steps = schedule(&o);
    let active = o.from.enabled || o.to.enabled;
    // Explicit bundle only with an active intent. All-OFF never opens it.
    let pack = if active {
        let path = o.bundle.as_deref().ok_or("missing active bundle")?;
        Some(if o.atmosphere {
            checked(verify_weather_atmosphere_owned_bundle(path))?.color
        } else {
            checked(verify_weather_light_bundle(path))?.color
        })
    } else {
        None
    };
    let mut owner = checked(DeviceSession::<()>::new())?;
    let ticket = checked(owner.start_with(o.driver, |_, _| Ok::<_, String>(())))?;
    let result = checked(owner.with_current(ticket, |_, d, c| {
        execute(&o, &steps, pack.as_deref(), d, c, ticket.generation())
    }))?;
    owner.shutdown();
    result
}
fn execute(
    o: &Options,
    steps: &[Step],
    bytes: Option<&[u8]>,
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    device_generation: u64,
) -> Result<()> {
    let backend = match o.driver {
        Driver::Warp => gge_profiler::report::Backend::Warp,
        Driver::Hardware => gge_profiler::report::Backend::Hardware,
    };
    let observed = checked(gge_profiler::d3d11::describe_adapter(d, backend))?;
    let adapter = observed.metadata();
    let (values, ray_values) = if o.atmosphere {
        let (v, r) = atmosphere_chart();
        (v, Some(r))
    } else {
        (chart(), None)
    };
    let base = Input::color(d, &values.map(|p| p.base))?;
    let copy = consumer(d)?;
    let others = if bytes.is_some() {
        Some([
            Input::color(d, &values.map(|p| p.direct))?,
            Input::color(d, &values.map(|p| p.ambient))?,
            Input::color(d, &values.map(|p| p.sky))?,
            Input::color(d, &values.map(|p| p.mask))?,
            Input::depth(d, &values.map(|p| p.depth))?,
        ])
    } else {
        None
    };
    let ray_input = if bytes.is_some() {
        ray_values
            .as_ref()
            .map(|r| Input::color(d, r))
            .transpose()?
    } else {
        None
    };
    let mut arena = if bytes.is_some() {
        Some(checked(unsafe { OwnedResources::new(d, n(64 * 1024)) })?)
    } else {
        None
    };
    let set = if let Some(arena) = &mut arena {
        let Configured::Allocated(set) = checked(arena.configure(&[arr_desc(), arr_desc()]))?
        else {
            return Err("missing native weather arena".into());
        };
        Some(set)
    } else {
        None
    };
    let epoch = GraphEpoch {
        device_owner: 1,
        device_generation,
        resource_generation: set.map_or(1, ResourceSet::generation),
    };
    let cs = bytes.map(|b| shader(d, b, o.atmosphere)).transpose()?;
    let constants = if cs.is_some() {
        Some(if o.atmosphere {
            NativeControls::Atmosphere(checked(unsafe {
                AtmosphereConstants::new(c, epoch, EXTENT)
            })?)
        } else {
            NativeControls::Base(checked(unsafe { WeatherConstants::new(c, epoch, EXTENT) })?)
        })
    } else {
        None
    };
    let mut plans = vec![plan(OFF, o.atmosphere)?];
    let mut recipes = Vec::new();
    if let (Some(cs), Some(constants)) = (&cs, &constants) {
        plans.push(plan(ON, o.atmosphere)?);
        recipes.push(match constants {
            NativeControls::Base(constants) => PassRecipe::WeatherLight(WeatherRecipe {
                plan: ON,
                pass: PASS,
                shader: cs,
                constants,
            }),
            NativeControls::Atmosphere(constants) => {
                PassRecipe::WeatherAtmosphere(AtmosphereRecipe {
                    plan: ON,
                    pass: PASS,
                    shader: cs,
                    constants,
                })
            }
        });
    }
    let mut graph = checked(unsafe { GraphExecutor::attach_mixed(c, epoch, plans, &recipes) })?;
    let verify_source = || -> Result<()> {
        ensure(
            exact(&read::<4>(d, c, &base.texture)?, &values.map(|p| p.base)),
            "actual weather source changed",
        )?;
        if let Some(inputs) = &others {
            for (input, expected) in inputs[..4].iter().zip([
                values.map(|p| p.direct),
                values.map(|p| p.ambient),
                values.map(|p| p.sky),
                values.map(|p| p.mask),
            ]) {
                ensure(
                    exact(&read::<4>(d, c, &input.texture)?, &expected),
                    "actual weather component changed",
                )?;
            }
            ensure(
                exact(
                    &read::<1>(d, c, &inputs[4].texture)?,
                    &values.map(|p| [p.depth]),
                ),
                "actual weather depth changed",
            )?;
        }
        if let (Some(input), Some(values)) = (&ray_input, &ray_values) {
            ensure(
                exact(&read::<4>(d, c, &input.texture)?, values),
                "actual current atmosphere ray source changed",
            )?;
        }
        Ok(())
    };
    if o.inspect {
        verify_source()?;
    }
    let mut planner = Planner::default();
    let mut atmosphere_planner = wl::AtmospherePlanner::default();
    let mut submitted = 0u64;
    let mut original = 0u64;
    for (i, &step) in steps.iter().enumerate() {
        let submission = i as u64 + 1;
        let frame = frame(step, epoch, submission, o.duration);
        let input = if step.intent.enabled {
            let other = others.as_ref().ok_or("missing active weather source")?;
            let stamp = frame.geometry.stamp;
            Some(wl::Inputs {
                base: base.evidence(d, stamp, Role::Base)?,
                direct: other[0].evidence(d, stamp, Role::Direct)?,
                ambient: other[1].evidence(d, stamp, Role::Ambient)?,
                sky: other[2].evidence(
                    d,
                    stamp,
                    if o.atmosphere {
                        Role::BoundarySky
                    } else {
                        Role::ExplicitSky
                    },
                )?,
                mask: other[3].evidence(d, stamp, Role::Mask)?,
                depth: other[4].evidence(d, stamp, Role::Depth)?,
            })
        } else {
            None
        };
        let work = if o.atmosphere {
            let atmosphere_input = if let Some(base) = input {
                Some(wl::AtmosphereInputs {
                    base,
                    ray: ray_input
                        .as_ref()
                        .ok_or("missing current atmosphere ray")?
                        .evidence(d, frame.geometry.stamp, Role::SkyRay)?,
                })
            } else {
                None
            };
            let settings = if step.intent.enabled {
                Some(wl::AtmosphereSettings {
                    to_sun: checked(wl::authored_sun_direction(step.solar))?,
                    rayleigh_density: 1.,
                    sun_irradiance: [3.1, 2.7, 2.2],
                    mie_density: 0.65,
                    ambient_radiance: [0.25, 0.35, 0.55],
                })
            } else {
                None
            };
            match checked(atmosphere_planner.plan(
                step.intent.enabled,
                frame,
                settings,
                atmosphere_input,
            ))? {
                wl::AtmosphereAction::Original => None,
                wl::AtmosphereAction::Apply(w) => Some(ActiveWork::Atmosphere(w)),
            }
        } else {
            match checked(planner.plan(step.intent.enabled, frame, input))? {
                Action::Original => None,
                Action::Apply(w) => Some(ActiveWork::Base(w)),
            }
        };
        ensure(
            work.is_some() == step.intent.enabled,
            "weather admission differs from explicit owner gate",
        )?;
        let id = if let Some(work) = work {
            let solar = checked(wl::solar_profile(step.solar))?;
            ensure(
                work.frame() == frame
                    && work.progress().to_bits() == step.progress.to_bits()
                    && work.weather() == step.weather
                    && work.solar() == solar
                    && work.lighting() == product(solar, step.weather),
                "weather planner differs from explicit timeline",
            )?;
            match (work, constants.as_ref().ok_or("missing active controls")?) {
                (ActiveWork::Base(w), NativeControls::Base(cbs)) => {
                    checked(unsafe { cbs.update(c, epoch, submission, &checked(w.constants())?) })?
                }
                (ActiveWork::Atmosphere(w), NativeControls::Atmosphere(cbs)) => {
                    checked(unsafe { cbs.update(c, epoch, submission, &checked(w.constants())?) })?
                }
                _ => return Err("wrong current weather control route".into()),
            };
            submitted += 1;
            ON
        } else {
            original += 1;
            OFF
        };
        let expected = if id == ON {
            output(
                arena.as_ref().ok_or("missing arena")?,
                set.ok_or("missing set")?,
                0,
            )?
        } else {
            &base.texture
        };
        let base_binding = base.binding(0, epoch, submission);
        let active_bindings = if id == ON {
            let other = others.as_ref().ok_or("missing active sources")?;
            let a = arena.as_ref().ok_or("missing arena")?;
            let s = set.ok_or("missing set")?;
            let mut rows = vec![
                base_binding,
                other[0].binding(1, epoch, submission),
                other[1].binding(2, epoch, submission),
                other[2].binding(3, epoch, submission),
                other[3].binding(4, epoch, submission),
                other[4].binding(5, epoch, submission),
                NativeBinding {
                    id: ResourceId(6),
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: checked(a.ticket(s, 0))?,
                    },
                },
                NativeBinding {
                    id: ResourceId(7),
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: checked(a.ticket(s, 1))?,
                    },
                },
            ];
            if let Some(ray) = &ray_input {
                rows.push(ray.binding(8, epoch, submission));
            }
            Some(rows)
        } else {
            None
        };
        let off = [base_binding];
        let bindings = active_bindings
            .as_ref()
            .map_or(off.as_slice(), |a| a.as_slice());
        {
            // SAFETY: exact serialized private graph, current fixed owned source
            // attested each submitted boundary; all native bindings locally owned.
            let r = checked(unsafe {
                graph.execute_frame(
                    id,
                    epoch,
                    submission,
                    if id == ON { arena.as_ref() } else { None },
                    bindings,
                )
            })?;
            let logical = r.logical();
            let mut exports = r.exports();
            let e = exports.next().ok_or("missing actual weather export")?;
            ensure(
                exports.next().is_none()
                    && logical.plan() == id
                    && logical.epoch() == epoch
                    && logical.submission() == submission
                    && logical.bypass() == (id == OFF)
                    && e.receipt().submission() == submission
                    && e.receipt().origin()
                        == if id == ON {
                            ExportOrigin::DeclaredWrite
                        } else {
                            ExportOrigin::OriginalInput
                        }
                    && e.receipt().binding().id
                        == if id == ON {
                            ResourceId(6)
                        } else {
                            ResourceId(0)
                        }
                    && identity(e.texture())? == identity(expected)?
                    && identity(expected)? != identity(&copy)?,
                "weather wrong actual export/consumer",
            )?;
            // The checked graph's short context lease ended before this distinct consumer.
            unsafe {
                c.CopyResource(&copy, e.texture());
                c.Flush();
            }
            checked(unsafe { d.GetDeviceRemovedReason() })?;
        }
        match work {
            Some(ActiveWork::Base(w)) => {
                checked(planner.commit(w))?;
                ensure(
                    planner.committed() == Some(w),
                    "weather actual owner did not commit",
                )?;
            }
            Some(ActiveWork::Atmosphere(w)) => {
                checked(atmosphere_planner.commit(w))?;
                ensure(
                    atmosphere_planner.committed() == Some(w),
                    "atmosphere actual owner did not commit",
                )?;
            }
            None => ensure(
                planner.committed().is_none() && atmosphere_planner.committed().is_none(),
                "OFF retained weather anchor",
            )?,
        }
        ensure(
            graph.issued_dispatches() == submitted && graph.issued_draws() == 0,
            "unexpected actual weather work count",
        )?;
        if o.inspect {
            let diag = if id == ON {
                Some(output(
                    arena.as_ref().ok_or("missing arena")?,
                    set.ok_or("missing set")?,
                    1,
                )?)
            } else {
                None
            };
            inspect(
                d,
                c,
                &copy,
                diag,
                (&values, ray_values.as_ref(), o.atmosphere),
                work,
                submission,
            )?;
        }
        println!(
            "{},submission={submission},virtual_ns={},solar_ns={},route={},weather={:?},progress={:.6},dispatches={submitted}",
            if o.atmosphere {
                "GGE_WEATHER_ATMOSPHERE_FRAME"
            } else {
                "GGE_WEATHER_FRAME"
            },
            step.clock,
            step.solar,
            if id == ON {
                if o.atmosphere {
                    "weather_atmosphere"
                } else {
                    "weather"
                }
            } else {
                "original"
            },
            step.intent.weather,
            if work.is_some() { step.progress } else { 0. }
        );
    }
    if o.inspect {
        verify_source()?;
    }
    checked(unsafe { d.GetDeviceRemovedReason() })?;
    println!(
        "{} driver={backend:?} software={} feature_level={:?} frames={} active={submitted} off={original} dispatches={} draw=0 shader_sha256={} inspect={} scope=owned_synthetic_not_game effects_applied=false",
        if o.atmosphere {
            "GGE_WEATHER_ATMOSPHERE_OK"
        } else {
            "GGE_WEATHER_OK"
        },
        adapter.software,
        adapter.feature_level,
        steps.len(),
        graph.issued_dispatches(),
        bytes.map_or_else(|| "none".into(), sha256_hex),
        o.inspect
    );
    Ok(())
}
