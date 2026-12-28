//! Actual private G07 peer. Explicit authored camera, depth planes, light and
//! virtual Clear -> Fog environment; no real weather, window or game source.
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{
    device_session::{DeviceSession, Driver},
    graph_executor::*,
    resources::*,
};
use gge_ipc::runtime::{FrameError, RuntimeOwner};
use gge_presets::{Preset, owned_intent};
use gge_shader_pack::{FogOwnedPack, ao, fog, weather_light as wl};
use std::{
    num::NonZeroU64,
    sync::atomic::{AtomicU64, Ordering},
};
use windows::{
    Win32::Graphics::{
        Direct3D::D3D_SRV_DIMENSION_TEXTURE2D,
        Direct3D11::*,
        Dxgi::{Common::*, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice},
    },
    core::{IUnknown, Interface},
};

pub mod ambient;

pub const W: u32 = 5;
pub const H: u32 = 3;
pub const COUNT: usize = (W * H) as usize;
const EXTENT: [u32; 2] = [W, H];
const OFF: PlanId = PlanId(0);
const ON: PlanId = PlanId(1);
const PASS: PassId = PassId(10);
const PROJECTION: ao::Projection = ao::Projection {
    near: 1.,
    far: 64.,
    tan_half_fov: [0.8, 0.6],
};
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
pub enum Error {
    Config,
    Native(i32),
    MissingObject,
    Capacity,
    Foreign,
    Plan,
    Receipt,
    Poisoned,
    Arena(ArenaError),
    Graph(GraphError),
    Planner(fog::Error),
    Controls(FogControlError),
    Protocol(gge_ipc::protocol::ProtocolError),
}
impl Error {
    pub fn is_request_refusal(&self) -> bool {
        matches!(self, Self::Config)
    }
}
impl From<ArenaError> for Error {
    fn from(e: ArenaError) -> Self {
        Self::Arena(e)
    }
}
impl From<GraphError> for Error {
    fn from(e: GraphError) -> Self {
        Self::Graph(e)
    }
}
impl From<fog::Error> for Error {
    fn from(e: fog::Error) -> Self {
        Self::Planner(e)
    }
}
impl From<FogControlError> for Error {
    fn from(e: FogControlError) -> Self {
        Self::Controls(e)
    }
}
fn native<T>(result: windows::core::Result<T>) -> Result<T, Error> {
    result.map_err(|e| Error::Native(e.code().0))
}
fn object<T>(value: Option<T>) -> Result<T, Error> {
    value.ok_or(Error::MissingObject)
}
fn same<A: Interface, B: Interface>(a: &A, b: &B) -> Result<bool, Error> {
    Ok(native(a.cast::<IUnknown>())?.as_raw() == native(b.cast::<IUnknown>())?.as_raw())
}
fn encoded(z: f32) -> f32 {
    (1. - PROJECTION.near / z) / (1. - PROJECTION.near / PROJECTION.far)
}
/// Explicit static foreground/background geometry. Each frame really writes the
/// current chart, and ON really clears both depth planes to these encoded depths.
pub fn chart() -> [fog::Pixel; COUNT] {
    std::array::from_fn(|i| {
        let background = [0.25, 0.5, 0.75, 0.625];
        let front = [0.75, 0.25, 0.125, [0., 0.5, 1.][i % 3]];
        fog::Pixel {
            original: fog::compose_original(background, front, true)
                .expect("exact authored composition"),
            background,
            back_depth: encoded(10.),
            front,
            front_depth: encoded(4.),
            mask: [1., 1., 1., 0.],
        }
    })
}
fn plan(id: PlanId) -> Result<CheckedExecutionPlan, Error> {
    let domains = [
        Domain::SceneLinearRec709,
        Domain::FogBackground,
        Domain::FogBackDepth,
        Domain::FogFrontLayer,
        Domain::FogFrontDepth,
        Domain::FogSurfaceMask,
        Domain::SceneLinearRec709,
        Domain::FogOpticalDiagnostic,
        Domain::FogSampleDiagnostic,
    ];
    let resources = std::array::from_fn::<_, 9, _>(|i| Resource {
        id: ResourceId(i as u16),
        shape: Shape {
            width: W,
            height: H,
            samples: 1,
            format: if matches!(i, 2 | 4) {
                Format::R32DepthFamily
            } else {
                Format::Rgba32Float
            },
            domain: domains[i],
        },
        storage: if i < 6 {
            Storage::Input {
                backing: 11 + i as u64,
            }
        } else {
            Storage::Retained
        },
    });
    let ports = resources.map(|r| Port {
        id: r.id,
        expected: r.shape,
    });
    let active = Variant::new(1).ok_or(Error::Plan)?;
    let variant = Variant::new(id.0).ok_or(Error::Plan)?;
    let passes = [Pass {
        id: PASS,
        name: "owned current G07",
        reads: &ports[..6],
        writes: &ports[6..],
        after: &[],
        variants: Variants::only(active),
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
    let compiled = compile(&resources, &passes, &exports, variant).map_err(|_| Error::Plan)?;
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
    .map_err(|_| Error::Plan)
}
fn texture(d: &ID3D11Device, format: DXGI_FORMAT, bind: u32) -> Result<ID3D11Texture2D, Error> {
    let mut out = None;
    native(unsafe {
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
            None,
            Some(&mut out),
        )
    })?;
    object(out)
}
fn descriptor(t: &ID3D11Texture2D) -> D3D11_TEXTURE2D_DESC {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { t.GetDesc(&mut desc) };
    desc
}
fn exact_shape(d: D3D11_TEXTURE2D_DESC, format: DXGI_FORMAT) -> bool {
    (
        d.Width,
        d.Height,
        d.MipLevels,
        d.ArraySize,
        d.Format,
        d.SampleDesc.Count,
        d.SampleDesc.Quality,
    ) == (W, H, 1, 1, format, 1, 0)
}
struct Input {
    srv: ID3D11ShaderResourceView,
    dsv: Option<ID3D11DepthStencilView>,
    texture: ID3D11Texture2D,
}
impl Input {
    fn new(d: &ID3D11Device, depth: bool) -> Result<Self, Error> {
        let bind = D3D11_BIND_SHADER_RESOURCE.0 as u32;
        let texture = if depth {
            texture(
                d,
                DXGI_FORMAT_R32_TYPELESS,
                bind | D3D11_BIND_DEPTH_STENCIL.0 as u32,
            )?
        } else {
            texture(d, DXGI_FORMAT_R32G32B32A32_FLOAT, bind)?
        };
        let mut srv = None;
        let mut dsv = None;
        if depth {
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
            if dsv.is_none() {
                return Err(Error::MissingObject);
            }
        } else {
            native(unsafe { d.CreateShaderResourceView(&texture, None, Some(&mut srv)) })?;
        }
        Ok(Self {
            srv: object(srv)?,
            dsv,
            texture,
        })
    }
    fn view(&self, device: &ID3D11Device) -> Result<ao::View, Error> {
        let depth = self.dsv.is_some();
        let texture_format = if depth {
            DXGI_FORMAT_R32_TYPELESS
        } else {
            DXGI_FORMAT_R32G32B32A32_FLOAT
        };
        let srv_format = if depth {
            DXGI_FORMAT_R32_FLOAT
        } else {
            texture_format
        };
        let desc = descriptor(&self.texture);
        let mut srv = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
        unsafe { self.srv.GetDesc(&mut srv) };
        let bind = D3D11_BIND_SHADER_RESOURCE.0 as u32
            | if depth {
                D3D11_BIND_DEPTH_STENCIL.0 as u32
            } else {
                0
            };
        if !exact_shape(desc, texture_format)
            || desc.Usage != D3D11_USAGE_DEFAULT
            || desc.BindFlags != bind
            || desc.CPUAccessFlags != 0
            || desc.MiscFlags != 0
            || srv.Format != srv_format
            || srv.ViewDimension != D3D_SRV_DIMENSION_TEXTURE2D
            || unsafe {
                srv.Anonymous.Texture2D.MostDetailedMip != 0
                    || srv.Anonymous.Texture2D.MipLevels != 1
            }
            || !same(&native(unsafe { self.srv.GetResource() })?, &self.texture)?
            || !same(&native(unsafe { self.texture.GetDevice() })?, device)?
            || !same(&native(unsafe { self.srv.GetDevice() })?, device)?
        {
            return Err(Error::Foreign);
        }
        if let Some(dsv) = &self.dsv {
            let mut view = D3D11_DEPTH_STENCIL_VIEW_DESC::default();
            unsafe { dsv.GetDesc(&mut view) };
            if view.Format != DXGI_FORMAT_D32_FLOAT
                || view.ViewDimension != D3D11_DSV_DIMENSION_TEXTURE2D
                || view.Flags != 0
                || unsafe { view.Anonymous.Texture2D.MipSlice != 0 }
                || !same(&native(unsafe { dsv.GetResource() })?, &self.texture)?
                || !same(&native(unsafe { dsv.GetDevice() })?, device)?
            {
                return Err(Error::Foreign);
            }
        }
        let identity = native(self.texture.cast::<IUnknown>())?;
        // Ephemeral canonical identity while the full native resource set is held.
        Ok(ao::View {
            resource: NonZeroU64::new(identity.as_raw() as usize as u64).ok_or(Error::Foreign)?,
            format: if depth {
                ao::Format::DepthR32Float
            } else {
                ao::Format::Float4
            },
            extent: EXTENT,
            samples: 1,
            mip: 0,
            slice: 0,
        })
    }
    fn upload(&self, c: &ID3D11DeviceContext, values: &[[f32; 4]; COUNT]) -> Result<(), Error> {
        // Private color-only input, fixed matching descriptor; never use this
        // operation on a depth-stencil allocation.
        if self.dsv.is_some() {
            return Err(Error::Receipt);
        }
        unsafe { c.UpdateSubresource(&self.texture, 0, None, values.as_ptr().cast(), W * 16, 0) };
        Ok(())
    }
    fn clear(&self, c: &ID3D11DeviceContext, depth: f32) -> Result<(), Error> {
        let dsv = self.dsv.as_ref().ok_or(Error::Receipt)?;
        unsafe { c.ClearDepthStencilView(dsv, D3D11_CLEAR_DEPTH.0, depth, 0) };
        Ok(())
    }
}
struct Setup {
    device: ID3D11Device,
    epoch: GraphEpoch,
    arena: OwnedResources,
    set: ResourceSet,
    inputs: [Input; 6],
    consumer: ID3D11Texture2D,
    shader: ID3D11ComputeShader,
    controls: FogConstants,
}
impl Setup {
    fn new(
        d: &ID3D11Device,
        c: &ID3D11DeviceContext,
        generation: u64,
        pack: &FogOwnedPack,
    ) -> Result<Self, Error> {
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| Error::Capacity)?;
        if generation == 0 {
            return Err(Error::Foreign);
        }
        let mut arena = unsafe {
            OwnedResources::new(
                d,
                NonZeroU64::new(u64::from(W * H * 16 * 3)).ok_or(Error::Capacity)?,
            )
        }?;
        let Configured::Allocated(set) = arena.configure(
            &[ResourceDesc::Texture {
                width: W,
                height: H,
                format: TextureFormat::Rgba32Float,
                role: TextureRole::Storage,
            }; 3],
        )?
        else {
            return Err(Error::Plan);
        };
        let epoch = GraphEpoch {
            device_owner: owner,
            device_generation: generation,
            resource_generation: set.generation(),
        };
        let inputs = [
            Input::new(d, false)?,
            Input::new(d, false)?,
            Input::new(d, true)?,
            Input::new(d, false)?,
            Input::new(d, true)?,
            Input::new(d, false)?,
        ];
        let consumer = texture(d, DXGI_FORMAT_R32G32B32A32_FLOAT, 0)?;
        let mut shader = None;
        native(unsafe {
            d.CreateComputeShader(&pack.volume, None::<&ID3D11ClassLinkage>, Some(&mut shader))
        })?;
        let controls = unsafe { FogConstants::new(c, epoch, EXTENT) }?;
        let setup = Self {
            device: d.clone(),
            epoch,
            arena,
            set,
            inputs,
            consumer,
            shader: object(shader)?,
            controls,
        };
        let stats = setup.arena.stats();
        if !stats.active
            || (stats.allocations, stats.logical_bytes) != (3, u64::from(W * H * 16 * 3))
        {
            return Err(Error::Receipt);
        }
        // Actual native identities, not descriptor equality or made-up roles.
        for (i, input) in setup.inputs.iter().enumerate() {
            input.view(d)?;
            if same(&input.texture, &setup.consumer)? {
                return Err(Error::Foreign);
            }
            for prior in &setup.inputs[..i] {
                if same(&input.texture, &prior.texture)? {
                    return Err(Error::Foreign);
                }
            }
        }
        native(unsafe { d.GetDeviceRemovedReason() })?;
        Ok(setup)
    }
    fn attach<'a>(&'a self, context: &'a ID3D11DeviceContext) -> Result<Lab<'a>, Error> {
        let recipe = PassRecipe::FogVolume(FogRecipe {
            plan: ON,
            pass: PASS,
            shader: &self.shader,
            constants: &self.controls,
        });
        let graph = unsafe {
            GraphExecutor::attach_mixed(context, self.epoch, vec![plan(OFF)?, plan(ON)?], &[recipe])
        }?;
        Ok(Lab {
            setup: self,
            context,
            graph,
            planner: fog::Planner::default(),
            active: 0,
            last: None,
            last_session: None,
            runtime_session: None,
            poisoned: false,
        })
    }
}
/// Trusted development pack only. Actual render thread and explicit driver
/// selected privately. The owner endpoint must stop before `work` returns.
/// # Safety
/// Caller attests the unchanged exact G07 program from the trusted offline SDK
/// pack (test-only exact FXC source in the native fixture), not merely arbitrary
/// bytes with a self-asserted manifest. Work stays on this owner thread.
pub unsafe fn with_owner<T>(
    driver: Driver,
    pack: &FogOwnedPack,
    work: impl for<'a> FnOnce(&mut Lab<'a>) -> Result<T, String>,
) -> Result<T, String> {
    with_owned_device(driver, "owned fog", |generation, d, c| {
        let mut setup = Setup::new(d, c, generation, pack).map_err(|e| format!("{e:?}"))?;
        let output = {
            let mut lab = setup.attach(c).map_err(|e| format!("{e:?}"))?;
            work(&mut lab)
        };
        // Clean success only: exact getter-only arena retirement, not a claim
        // about native backing destruction or a substitute for health failure.
        if output.is_ok() {
            unsafe { setup.arena.retire_layout_unbound(setup.set, c) }
                .map_err(|e| format!("{e:?}"))?;
            let stats = setup.arena.stats();
            if stats.active
                || (stats.allocations, stats.native_refs, stats.logical_bytes) != (0, 0, 0)
            {
                return Err("owned fog arena did not retire".into());
            }
        }
        output
    })
}

// Private fixed native owner only; callers never receive a device or context
// through the public lab API. Preserve the existing actual qualification and
// shutdown order for each separate authored effect owner.
fn with_owned_device<T>(
    driver: Driver,
    scope: &str,
    work: impl FnOnce(u64, &ID3D11Device, &ID3D11DeviceContext) -> Result<T, String>,
) -> Result<T, String> {
    let mut device = DeviceSession::<()>::new().map_err(|e| format!("{e:?}"))?;
    let ticket = device
        .start_with(driver, |_, _| Ok::<(), String>(()))
        .map_err(|e| format!("{e:?}"))?;
    let result = device.with_current(ticket, |_, d, c| -> Result<T, String> {
        let dxgi = d.cast::<IDXGIDevice>().map_err(|e| e.to_string())?;
        let adapter: IDXGIAdapter1 = unsafe { dxgi.GetAdapter() }
            .map_err(|e| e.to_string())?
            .cast()
            .map_err(|e| e.to_string())?;
        if (unsafe { adapter.GetDesc1() }
            .map_err(|e| e.to_string())?
            .Flags
            & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32
            != 0)
            != (driver == Driver::Warp)
        {
            return Err(format!("{scope} actual adapter class mismatch"));
        }
        work(ticket.generation(), d, c)
    });
    device.shutdown();
    result.map_err(|e| format!("{e:?}"))?
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Submission {
    pub frame: u64,
    pub revision: u64,
    /// Actual selected/committed authored work, None for exact Original.
    /// This is not a native authority, physical metric or game weather reading.
    pub work: Option<fog::Work>,
}
pub struct Lab<'a> {
    setup: &'a Setup,
    context: &'a ID3D11DeviceContext,
    graph: GraphExecutor<'a>,
    planner: fog::Planner,
    active: u64,
    last: Option<Submission>,
    last_session: Option<SessionTicket>,
    runtime_session: Option<gge_ipc::protocol::SessionId>,
    poisoned: bool,
}
impl Lab<'_> {
    pub fn counts(&self) -> (u64, u64) {
        (self.graph.issued_dispatches(), self.graph.issued_draws())
    }
    pub fn latest(&self) -> Option<Submission> {
        self.last
    }
    pub fn submit_frame(&mut self, runtime: &mut RuntimeOwner) -> Result<Submission, Error> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        if self
            .runtime_session
            .is_some_and(|id| id != runtime.session())
            || runtime.submitted_frames() != self.last.map_or(0, |r| r.frame)
        {
            return Err(Error::Foreign);
        }
        let frame = runtime
            .submitted_frames()
            .checked_add(1)
            .ok_or(Error::Capacity)?;
        let mut selected = None;
        let result = runtime.submit_frame(|preset: &Preset| -> Result<(), Error> {
            let enabled = owned_intent::fog_requested(preset).map_err(|_| Error::Config)?;
            self.poisoned = true;
            selected = Some(self.render(frame, enabled)?);
            Ok(())
        });
        if let Err(why) = result {
            let error = match why {
                FrameError::Submit(error) => error,
                FrameError::Capacity => Error::Capacity,
                FrameError::Protocol(error) => Error::Protocol(error),
            };
            if !error.is_request_refusal() {
                self.poisoned = true;
            }
            return Err(error);
        }
        if runtime.submitted_frames() != frame || selected.is_none() {
            return Err(Error::Receipt);
        }
        let receipt = Submission {
            frame,
            revision: runtime.revision(),
            work: selected.expect("actual native callback"),
        };
        self.runtime_session = Some(runtime.session());
        self.last = Some(receipt);
        self.poisoned = false;
        Ok(receipt)
    }
    fn render(&mut self, frame: u64, enabled: bool) -> Result<Option<fog::Work>, Error> {
        let s = self.setup;
        let seq = NonZeroU64::new(frame).ok_or(Error::Capacity)?;
        let active = if enabled {
            self.active.checked_add(1).ok_or(Error::Capacity)?
        } else {
            0
        };
        let stamp = ao::Stamp {
            generation: NonZeroU64::new(s.epoch.resource_generation).ok_or(Error::Capacity)?,
            frame: seq,
            submission: seq,
        };
        let f = fog::Frame {
            weather: wl::Frame {
                geometry: ao::Frame {
                    stamp,
                    extent: EXTENT,
                    space: ao::Space::OwnedForwardPerspectiveFixedAxes,
                    origin: [0.; 3],
                    clock_ns: frame.checked_mul(wl::SECOND_NS).ok_or(Error::Capacity)?,
                    camera_cut: false,
                    projection: PROJECTION,
                    // Common geometry ABI validates these inert settings; no AO work.
                    settings: ao::Settings {
                        radius_m: 1.,
                        angular_bias: 0.,
                        strength: 0.,
                        quality: ao::Quality::Low,
                    },
                },
                solar_ns: 12 * 3600 * wl::SECOND_NS,
                target: Some(if active <= 2 {
                    wl::Weather::Clear
                } else {
                    wl::Weather::Fog
                }),
                duration_ns: 4 * wl::SECOND_NS,
            },
            settings: fog::Settings {
                density_scale: 1.,
                max_distance: 30.,
                base_height: 0.,
                anisotropy: 0.,
                quality: fog::Quality::Balanced,
            },
            light: fog::Light {
                to_sun: [0., 0., 1.],
                direct: [1., 0.5, 0.25],
                ambient: [0.125, 0.25, 0.375],
            },
        };
        native(unsafe { s.device.GetDeviceRemovedReason() })?;
        let pixels = chart();
        s.inputs[0].view(&s.device)?;
        s.inputs[0].upload(self.context, &pixels.map(|p| p.original))?;
        let inputs = if enabled {
            // Actual current producers: depths use real D32 DSV clears on the
            // two exact distinct resources, never CPU UpdateSubresource on DSV.
            let roles = [
                fog::Role::Original,
                fog::Role::Background,
                fog::Role::BackDepth,
                fog::Role::Front,
                fog::Role::FrontDepth,
                fog::Role::Mask,
            ];
            let mut proven = [fog::Proven {
                stamp,
                role: roles[0],
                view: s.inputs[0].view(&s.device)?,
            }; 6];
            for (i, p) in proven.iter_mut().enumerate() {
                *p = fog::Proven {
                    stamp,
                    role: roles[i],
                    view: s.inputs[i].view(&s.device)?,
                };
            }
            s.inputs[1].upload(self.context, &pixels.map(|p| p.background))?;
            s.inputs[2].clear(self.context, pixels[0].back_depth)?;
            s.inputs[3].upload(self.context, &pixels.map(|p| p.front))?;
            s.inputs[4].clear(self.context, pixels[0].front_depth)?;
            s.inputs[5].upload(self.context, &pixels.map(|p| p.mask))?;
            native(unsafe { s.device.GetDeviceRemovedReason() })?;
            Some(fog::Inputs {
                original: proven[0],
                background: proven[1],
                back_depth: proven[2],
                front: proven[3],
                front_depth: proven[4],
                mask: proven[5],
            })
        } else {
            None
        };
        let work = match self.planner.plan(enabled, f, inputs)? {
            fog::Action::Original if !enabled => None,
            fog::Action::Apply(work) if enabled => {
                unsafe {
                    s.controls
                        .update(self.context, s.epoch, frame, &work.constants())
                }?;
                Some(work)
            }
            _ => return Err(Error::Receipt),
        };
        let mut bindings = [NativeBinding {
            id: ResourceId(0),
            declared_backing: Some(11),
            source: Source::Input {
                texture: &s.inputs[0].texture,
                srv: &s.inputs[0].srv,
                producer_epoch: s.epoch,
                producer_submission: frame,
            },
        }; 9];
        let before = self.counts();
        let bypass = work.is_none();
        let (plan, expected, length) = if bypass {
            (OFF, &s.inputs[0].texture, 1)
        } else {
            for (i, binding) in bindings[..6].iter_mut().enumerate() {
                *binding = NativeBinding {
                    id: ResourceId(i as u16),
                    declared_backing: Some(11 + i as u64),
                    source: Source::Input {
                        texture: &s.inputs[i].texture,
                        srv: &s.inputs[i].srv,
                        producer_epoch: s.epoch,
                        producer_submission: frame,
                    },
                };
            }
            for (i, binding) in bindings[6..].iter_mut().enumerate() {
                *binding = NativeBinding {
                    id: ResourceId((i + 6) as u16),
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: s.arena.ticket(s.set, i)?,
                    },
                };
            }
            let NativeView::Texture { texture, .. } =
                s.arena.view(s.arena.ticket(s.set, 0)?)?.native
            else {
                return Err(Error::Receipt);
            };
            (ON, texture, bindings.len())
        };
        let session = {
            let receipt = unsafe {
                self.graph.execute_frame(
                    plan,
                    s.epoch,
                    frame,
                    (!bypass).then_some(&s.arena),
                    &bindings[..length],
                )
            }?;
            let logical = receipt.logical();
            if (
                logical.epoch(),
                logical.plan(),
                logical.submission(),
                logical.bypass(),
            ) != (s.epoch, plan, frame, bypass)
                || self.last_session.is_some_and(|id| id != logical.session())
                || receipt.exports().len() != 1
            {
                return Err(Error::Receipt);
            }
            let export = receipt.exports().next().ok_or(Error::Receipt)?;
            if export.receipt().submission() != frame
                || export.receipt().origin()
                    != if bypass {
                        ExportOrigin::OriginalInput
                    } else {
                        ExportOrigin::DeclaredWrite
                    }
                || !same(export.texture(), expected)?
                || same(export.texture(), &s.consumer)?
                || !same(
                    &native(unsafe { export.srv().GetResource() })?,
                    export.texture(),
                )?
                || !same(&native(unsafe { export.texture().GetDevice() })?, &s.device)?
                || !same(&native(unsafe { s.consumer.GetDevice() })?, &s.device)?
                || !exact_shape(descriptor(export.texture()), DXGI_FORMAT_R32G32B32A32_FLOAT)
                || !exact_shape(descriptor(&s.consumer), DXGI_FORMAT_R32G32B32A32_FLOAT)
            {
                return Err(Error::Receipt);
            }
            unsafe {
                self.context.CopyResource(&s.consumer, export.texture());
                self.context.Flush();
            }
            native(unsafe { s.device.GetDeviceRemovedReason() })?;
            logical.session()
        };
        let dispatches = before
            .0
            .checked_add(u64::from(!bypass))
            .ok_or(Error::Capacity)?;
        if self.counts() != (dispatches, before.1) {
            return Err(Error::Receipt);
        }
        if let Some(w) = work {
            self.planner.commit(w)?;
        }
        if self.planner.committed() != work {
            return Err(Error::Receipt);
        }
        self.active = active;
        self.last_session = Some(session);
        Ok(work)
    }
    /// Explicit potentially blocking native readback only outside submissions.
    pub fn readback(&self) -> Result<[[f32; 4]; COUNT], Error> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        self.last.ok_or(Error::Receipt)?;
        let s = self.setup;
        readback_hdr(&s.device, self.context, &s.consumer)
    }
}

// Same explicit outside-submission diagnostic, on the same fixed HDR extent.
fn readback_hdr(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    consumer: &ID3D11Texture2D,
) -> Result<[[f32; 4]; COUNT], Error> {
    let mut staging = None;
    native(unsafe {
        device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                ..descriptor(consumer)
            },
            None,
            Some(&mut staging),
        )
    })?;
    let staging = object(staging)?;
    unsafe { context.CopyResource(&staging, consumer) };
    struct Mapped<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
    impl Drop for Mapped<'_> {
        fn drop(&mut self) {
            unsafe { self.0.Unmap(self.1, 0) }
        }
    }
    let mut data = D3D11_MAPPED_SUBRESOURCE::default();
    native(unsafe { context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut data)) })?;
    let _mapped = Mapped(context, &staging);
    if data.pData.is_null() || data.RowPitch < W * 16 {
        return Err(Error::Receipt);
    }
    let mut pixels = [[0.; 4]; COUNT];
    for (y, row) in pixels
        .as_chunks_mut::<{ W as usize }>()
        .0
        .iter_mut()
        .enumerate()
    {
        let offset = y
            .checked_mul(data.RowPitch as usize)
            .ok_or(Error::Capacity)?;
        let bytes = unsafe {
            std::slice::from_raw_parts(data.pData.cast::<u8>().add(offset), W as usize * 16)
        };
        for (dst, src) in row
            .as_flattened_mut()
            .iter_mut()
            .zip(bytes.as_chunks::<4>().0)
        {
            *dst = f32::from_le_bytes(*src);
        }
    }
    native(unsafe { device.GetDeviceRemovedReason() })?;
    Ok(pixels)
}
