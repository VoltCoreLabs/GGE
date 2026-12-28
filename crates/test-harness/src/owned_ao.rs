//! Explicit standalone trusted-development G02 owner. Current synthetic
//! analytic D32/normal/motion are actually drawn by the checked graph; no
//! game data, native hook, runtime shader compilation or performance claim.
mod abi;
pub mod adaptive;
mod capture;
pub mod combined;
pub use capture::Capture;

use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{graph_executor::*, resources::*};
use gge_ipc::{
    protocol::{ProtocolError, SessionId},
    runtime::{FrameError, RuntimeOwner},
};
use gge_presets::{
    Preset,
    owned_intent::{self, AoRefusal, AoRoute},
};
use gge_shader_pack::ao;
use std::{
    num::NonZeroU64,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};
use windows::{
    Win32::Graphics::{Direct3D11::*, Dxgi::Common::*},
    core::{IUnknown, Interface},
};

pub const W: u32 = 33;
pub const H: u32 = 25;
pub const PIXELS: usize = (W * H) as usize;
pub const NEAR: f32 = 0.1;
pub const FAR: f32 = 40.;
pub const TAN: [f32; 2] = [0.9, 0.7];
pub const RADIUS: f32 = 1.4;
pub const BIAS: f32 = 0.04;
pub const COLOR: [f32; 4] = [0.8, 0.5, 0.3, 0.7];
pub const LIGHT: [f32; 4] = [0.2, 0.15, 0.1, 0.];
const OFF: PlanId = PlanId(0);
const COLD: PlanId = PlanId(1);
const HDR: Shape = Shape {
    width: W,
    height: H,
    samples: 1,
    format: Format::Rgba32Float,
    domain: Domain::SceneLinearRec709,
};
const AMBIENT: Shape = Shape {
    domain: Domain::DiffuseAmbient,
    ..HDR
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
const AO: Shape = Shape {
    domain: Domain::AmbientOcclusionFactor,
    ..HDR
};
const POSITION: Shape = Shape {
    domain: Domain::MetricViewPosition,
    ..HDR
};
const DIAG: Shape = Shape {
    domain: Domain::AmbientOcclusionDiagnostic,
    ..HDR
};

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
pub enum Error {
    ShaderPack,
    ShaderAbi,
    MissingObject,
    Native(i32),
    Graph(GraphError),
    Profile(ProfileError),
    ProfileCapture,
    Arena(ArenaError),
    Plan,
    Foreign,
    Capacity,
    Intent(AoRefusal),
    ExposureIntent(gge_presets::owned_intent::ExposureRefusal),
    ExposureProgram(crate::owned_exposure::Error),
    Geometry,
    Poisoned,
    Receipt,
    Protocol(ProtocolError),
}
impl From<GraphError> for Error {
    fn from(v: GraphError) -> Self {
        Self::Graph(v)
    }
}
impl From<ArenaError> for Error {
    fn from(v: ArenaError) -> Self {
        Self::Arena(v)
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
impl Error {
    pub fn is_request_refusal(&self) -> bool {
        matches!(self, Self::Intent(_) | Self::ExposureIntent(_))
    }
}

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
// The same closed G02 lineage as the existing checked fixture. Previous
// history declarations are necessary for the typed family, but the live
// owner deliberately registers only cold resolve (no physical prior loan).
const DECL: [Resource; 13] = [
    resource(0, HDR, Storage::Input { backing: 100 }),
    resource(1, AMBIENT, Storage::Input { backing: 101 }),
    resource(2, DEPTH, Storage::NextHistory),
    resource(3, NORMAL, Storage::NextHistory),
    resource(4, MOTION, Storage::Retained),
    resource(5, AO, Storage::Retained),
    resource(6, POSITION, Storage::Retained),
    resource(7, AO, Storage::NextHistory),
    resource(8, DIAG, Storage::Retained),
    resource(9, HDR, Storage::Retained),
    resource(10, DEPTH, Storage::PreviousHistory { backing: 102 }),
    resource(11, NORMAL, Storage::PreviousHistory { backing: 103 }),
    resource(12, AO, Storage::PreviousHistory { backing: 104 }),
];
const HISTORY: [HistoryLink; 3] = [
    HistoryLink {
        key: HistoryKey(1),
        previous: ResourceId(10),
        next: ResourceId(2),
    },
    HistoryLink {
        key: HistoryKey(2),
        previous: ResourceId(11),
        next: ResourceId(3),
    },
    HistoryLink {
        key: HistoryKey(3),
        previous: ResourceId(12),
        next: ResourceId(7),
    },
];
fn plan(which: PlanId) -> Result<CheckedExecutionPlan, Error> {
    let v = |n| Variant::new(n).expect("fixed AO variant");
    let active = Variants::only(v(1));
    let passes = [
        Pass {
            id: PassId(10),
            name: "actual owned D32/MRT geometry",
            reads: &[],
            writes: &[port(3, NORMAL), port(4, MOTION), port(2, DEPTH)],
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(20),
            name: "metric AO gather",
            reads: &[port(2, DEPTH), port(3, NORMAL)],
            writes: &[port(5, AO), port(6, POSITION)],
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(30),
            name: "AO cold resolve explicit null t3..6",
            reads: &[port(5, AO), port(6, POSITION), port(3, NORMAL)],
            writes: &[port(7, AO), port(8, DIAG)],
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(40),
            name: "explicit owned ambient composite",
            reads: &[port(0, HDR), port(1, AMBIENT), port(7, AO)],
            writes: &[port(9, HDR)],
            after: &[],
            variants: active,
        },
    ];
    let (mode, exports): (_, &[_]) = match which {
        OFF => (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &[ResourceId(0)],
        ),
        COLD => (Mode::Execute, &[ResourceId(9)]),
        _ => return Err(Error::Plan),
    };
    let compiled = compile(&DECL, &passes, exports, v(which.0)).map_err(|_| Error::Plan)?;
    CheckedExecutionPlan::new(
        which,
        mode,
        PlanSpec {
            resources: &DECL,
            passes: &passes,
            exports,
            history: &HISTORY,
            variant: v(which.0),
        },
        &compiled,
    )
    .map_err(|_| Error::Plan)
}
fn constants(device: &ID3D11Device, words: &[u32]) -> Result<ID3D11Buffer, Error> {
    let mut buffer = None;
    native(unsafe {
        device.CreateBuffer(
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
    })?;
    object(buffer)
}
fn make_frame(epoch: GraphEpoch, submission: u64, strength: f32) -> Result<ao::Frame, Error> {
    make_frame_quality(epoch, submission, strength, ao::Quality::Balanced)
}
fn make_frame_quality(
    epoch: GraphEpoch,
    submission: u64,
    strength: f32,
    quality: ao::Quality,
) -> Result<ao::Frame, Error> {
    let stamp = NonZeroU64::new(submission).ok_or(Error::Capacity)?;
    Ok(ao::Frame {
        stamp: ao::Stamp {
            generation: NonZeroU64::new(epoch.resource_generation).ok_or(Error::Capacity)?,
            frame: stamp,
            submission: stamp,
        },
        extent: [W, H],
        space: ao::Space::OwnedForwardPerspectiveFixedAxes,
        origin: [0.; 3],
        clock_ns: submission.checked_mul(16_000_000).ok_or(Error::Capacity)?,
        camera_cut: true,
        projection: ao::Projection {
            near: NEAR,
            far: FAR,
            tan_half_fov: TAN,
        },
        settings: ao::Settings {
            radius_m: RADIUS,
            angular_bias: BIAS,
            strength,
            quality,
        },
    })
}
struct Program {
    manifest_sha256: String,
    vs: ID3D11VertexShader,
    geometry: ID3D11PixelShader,
    gather: ID3D11ComputeShader,
    resolve: ID3D11ComputeShader,
    compose: ID3D11ComputeShader,
    geometry_cb: [Option<ID3D11Buffer>; 1],
    gather_cb: [Option<ID3D11Buffer>; 1],
    resolve_cb: [Option<ID3D11Buffer>; 1],
}
impl Program {
    fn new(device: &ID3D11Device, bundle: &Path) -> Result<Self, Error> {
        // The development owner explicitly chooses and trusts this offline
        // directory. Hash checks + reflection are not source/publisher proof.
        let pack =
            gge_shader_pack::verify_ao_runtime_bundle(bundle).map_err(|_| Error::ShaderPack)?;
        abi::qualify(&pack)?;
        let vs = gge_shader_pack::verify_fullscreen_slices(
            include_bytes!("../../../shaders/post/reference-sm5/manifest.json"),
            include_bytes!("../../../shaders/post/reference-sm5/fullscreen_vs.dxbc"),
            include_bytes!("../../../shaders/post/reference-sm5/copy_ps.dxbc"),
        )
        .map_err(|_| Error::ShaderPack)?;
        let (mut vertex, mut geometry) = (None, None);
        native(unsafe {
            device.CreateVertexShader(vs, None::<&ID3D11ClassLinkage>, Some(&mut vertex))
        })?;
        native(unsafe {
            device.CreatePixelShader(
                &pack.geometry,
                None::<&ID3D11ClassLinkage>,
                Some(&mut geometry),
            )
        })?;
        let mut compute = [None, None, None];
        for (dest, bytes) in
            compute
                .iter_mut()
                .zip([&pack.reconstruct, &pack.temporal, &pack.composite])
        {
            native(unsafe {
                device.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(dest))
            })?;
        }
        let [gather, resolve, compose] = compute;
        Ok(Self {
            manifest_sha256: gge_shader_pack::sha256_hex(&pack.manifest),
            vs: object(vertex)?,
            geometry: object(geometry)?,
            gather: object(gather)?,
            resolve: object(resolve)?,
            compose: object(compose)?,
            geometry_cb: [Some(constants(device, &[W, H, 0, 0])?)],
            gather_cb: [Some(constants(device, &[0; 12])?)],
            // Current/prior camera fields are fixed owned chart values. The
            // cold path binds no actual prior resources and History=0.
            resolve_cb: [Some(constants(
                device,
                &[
                    NEAR.to_bits(),
                    FAR.to_bits(),
                    TAN[0].to_bits(),
                    TAN[1].to_bits(),
                    0,
                    0,
                    0,
                    0.75f32.to_bits(),
                    0,
                    0,
                    0,
                    0,
                    W,
                    H,
                    0,
                    0,
                ],
            )?)],
        })
    }
    fn recipes(&self) -> [PassRecipe<'_>; 4] {
        self.recipes_for(COLD)
    }
    fn recipes_for(&self, plan: PlanId) -> [PassRecipe<'_>; 4] {
        let r = |pass, shader, constants| ComputeRecipe {
            plan,
            pass: PassId(pass),
            shader,
            classes: &[],
            constants,
            samplers: &[],
            threads: [8, 8],
        };
        [
            PassRecipe::Fullscreen(GraphicsRecipe {
                plan,
                pass: PassId(10),
                vertex: &self.vs,
                vertex_classes: &[],
                vertex_constants: &[],
                vertex_samplers: &[],
                vertex_reads: 0,
                pixel: &self.geometry,
                pixel_classes: &[],
                pixel_constants: &self.geometry_cb,
                pixel_samplers: &[],
            }),
            PassRecipe::AmbientOcclusionGather(r(20, &self.gather, &self.gather_cb)),
            PassRecipe::AmbientOcclusionResolve(r(30, &self.resolve, &self.resolve_cb)),
            PassRecipe::AmbientOcclusionComposite(r(40, &self.compose, &[])),
        ]
    }
}
fn f4_texture(device: &ID3D11Device, initial: Option<[f32; 4]>) -> Result<ID3D11Texture2D, Error> {
    let pixels = initial.map(|p| vec![p; PIXELS]);
    let data = pixels.as_ref().map(|p| D3D11_SUBRESOURCE_DATA {
        pSysMem: p.as_ptr().cast(),
        SysMemPitch: W * 16,
        SysMemSlicePitch: 0,
    });
    let mut out = None;
    native(unsafe {
        device.CreateTexture2D(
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
                // Existing checked graph requires DEFAULT usage. Original and
                // ambient are initialized once and never changed by this owner.
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: if initial.is_some() {
                    D3D11_BIND_SHADER_RESOURCE.0 as u32
                } else {
                    0
                },
                ..Default::default()
            },
            data.as_ref().map(|d| d as *const _),
            Some(&mut out),
        )
    })?;
    object(out)
}
struct Input {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
}
impl Input {
    fn new(device: &ID3D11Device, value: [f32; 4]) -> Result<Self, Error> {
        let texture = f4_texture(device, Some(value))?;
        let mut srv = None;
        native(unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut srv)) })?;
        Ok(Self {
            texture,
            srv: object(srv)?,
        })
    }
    fn binding(&self, id: u16, epoch: GraphEpoch, frame: u64) -> NativeBinding<'_> {
        NativeBinding {
            id: ResourceId(id),
            declared_backing: Some(100 + u64::from(id)),
            source: Source::Input {
                texture: &self.texture,
                srv: &self.srv,
                producer_epoch: epoch,
                producer_submission: frame,
            },
        }
    }
}

fn ao_descriptors() -> [ResourceDesc; 8] {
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
    [
        depth, color, color, storage, storage, storage, storage, storage,
    ]
}
/// Exact private owned generation, preallocated once. OFF uses the fixed, initialized
/// original only, without any optional geometry, buffer upload or dispatch.
pub struct Setup {
    device: ID3D11Device,
    epoch: GraphEpoch,
    arena: OwnedResources,
    tickets: [Ticket; 8],
    original: Input,
    ambient: Input,
    consumer: ID3D11Texture2D,
    program: Program,
}
impl Setup {
    /// # Safety
    /// The live device is actually owned by this standalone owner thread.
    /// The explicit offline bundle is trusted developer code, not an
    /// arbitrary downloaded artifact or a cryptographically authenticated
    /// release. Native reflection qualifies only the fixed ABI.
    pub unsafe fn new(
        device: &ID3D11Device,
        generation: u64,
        bundle: &Path,
    ) -> Result<Self, Error> {
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| Error::Capacity)?;
        if generation == 0 {
            return Err(Error::Foreign);
        }
        let program = Program::new(device, bundle)?;
        let mut arena =
            unsafe { OwnedResources::new(device, NonZeroU64::new(1_000_000).unwrap()) }?;
        let Configured::Allocated(set) = arena.configure(&ao_descriptors())? else {
            return Err(Error::Plan);
        };
        let mut tickets = [arena.ticket(set, 0)?; 8];
        for (i, t) in tickets.iter_mut().enumerate() {
            *t = arena.ticket(set, i)?;
        }
        let epoch = GraphEpoch {
            device_owner: owner,
            device_generation: generation,
            resource_generation: set.generation(),
        };
        let original = Input::new(device, COLOR)?;
        let ambient = Input::new(device, LIGHT)?;
        let consumer = f4_texture(device, None)?;
        if same(&original.texture, &ambient.texture)?
            || same(&original.texture, &consumer)?
            || same(&ambient.texture, &consumer)?
        {
            return Err(Error::Foreign);
        }
        Ok(Self {
            device: device.clone(),
            epoch,
            arena,
            tickets,
            original,
            ambient,
            consumer,
            program,
        })
    }
    /// # Safety
    /// Exclusive serialized immediate context on this owned device. No alias
    /// mutation during graph/consumer work or independent private resource
    /// use during this entire Lab lease. Exclusive Setup borrow prohibits
    /// another graph owner using the same physical backings.
    pub unsafe fn attach<'a>(
        &'a mut self,
        context: &'a ID3D11DeviceContext,
    ) -> Result<Lab<'a>, Error> {
        if !same(&self.device, &native(unsafe { context.GetDevice() })?)? {
            return Err(Error::Foreign);
        }
        let graph = unsafe {
            GraphExecutor::attach_mixed(
                context,
                self.epoch,
                vec![plan(OFF)?, plan(COLD)?],
                &self.program.recipes(),
            )
        }?;
        Ok(Lab {
            setup: self,
            context,
            graph,
            last: None,
            session: None,
            runtime_session: None,
            poisoned: false,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Submission {
    frame: u64,
    revision: u64,
    route: AoRoute,
}
impl Submission {
    pub fn frame(self) -> u64 {
        self.frame
    }
    pub fn revision(self) -> u64 {
        self.revision
    }
    pub fn route(self) -> AoRoute {
        self.route
    }
}
pub struct Lab<'a> {
    setup: &'a Setup,
    context: &'a ID3D11DeviceContext,
    graph: GraphExecutor<'a>,
    last: Option<Submission>,
    session: Option<SessionTicket>,
    runtime_session: Option<SessionId>,
    poisoned: bool,
}
impl Lab<'_> {
    /// Digest of the exact verified original manifest binding all four
    /// loaded program bytes; not a signature or publisher claim.
    pub fn bundle_manifest_sha256(&self) -> &str {
        &self.setup.program.manifest_sha256
    }
    pub fn counts(&self) -> (u64, u64) {
        (self.graph.issued_dispatches(), self.graph.issued_draws())
    }
    pub fn latest(&self) -> Option<Submission> {
        self.last
    }
    /// Native callback and actual consumer publication precede RuntimeOwner
    /// revision/frame adoption. Known request refusal performs no native work.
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
        let mut submitted = None;
        if let Err(why) = runtime.submit_frame(|preset| {
            submitted = Some(self.render(frame, preset)?);
            Ok(())
        }) {
            let error = match why {
                FrameError::Submit(e) => e,
                FrameError::Capacity => Error::Capacity,
                FrameError::Protocol(e) => Error::Protocol(e),
            };
            if !error.is_request_refusal() {
                self.poisoned = true;
            }
            return Err(error);
        }
        if runtime.submitted_frames() != frame || submitted.is_none() {
            self.poisoned = true;
            return Err(Error::Receipt);
        }
        let receipt = Submission {
            frame,
            revision: runtime.revision(),
            route: submitted.expect("actual checked callback"),
        };
        self.runtime_session = Some(runtime.session());
        self.last = Some(receipt);
        Ok(receipt)
    }
    fn render(&mut self, frame: u64, preset: &Preset) -> Result<AoRoute, Error> {
        let route = owned_intent::ao(preset).map_err(Error::Intent)?;
        self.render_quality(frame, route, ao::Quality::Balanced, true)
    }
    // Only the explicit standalone adaptive owner may select another typed
    // kernel or defer its owner Flush until the aggregate End is issued.
    fn render_quality(
        &mut self,
        frame: u64,
        route: AoRoute,
        quality: ao::Quality,
        owner_flush: bool,
    ) -> Result<AoRoute, Error> {
        let current = match route {
            AoRoute::Original => None,
            AoRoute::Active { strength } => Some(
                make_frame_quality(self.setup.epoch, frame, strength, quality)?
                    .march_constants()
                    .map_err(|_| Error::Geometry)?,
            ),
        };
        let which = if current.is_some() { COLD } else { OFF };
        let bypass = which == OFF;
        let s = self.setup;
        self.poisoned = true;
        let before = self.counts();
        if let Some(wire) = current {
            // Independently authored camera and explicitly selected kernel,
            // actual generated D32. Every active frame is COLD, with no stale
            // strength/quality history or previous resources.
            self.graph.invalidate_history()?;
            unsafe {
                self.context.UpdateSubresource(
                    s.program.gather_cb[0].as_ref().ok_or(Error::Plan)?,
                    0,
                    None,
                    wire.as_ptr().cast(),
                    0,
                    0,
                );
            }
            native(unsafe { s.device.GetDeviceRemovedReason() })?;
        }
        let available = [
            s.original.binding(0, s.epoch, frame),
            s.ambient.binding(1, s.epoch, frame),
            NativeBinding {
                id: ResourceId(2),
                declared_backing: None,
                source: Source::Arena {
                    ticket: s.tickets[0],
                },
            },
            NativeBinding {
                id: ResourceId(3),
                declared_backing: None,
                source: Source::Arena {
                    ticket: s.tickets[1],
                },
            },
            NativeBinding {
                id: ResourceId(4),
                declared_backing: None,
                source: Source::Arena {
                    ticket: s.tickets[2],
                },
            },
            NativeBinding {
                id: ResourceId(5),
                declared_backing: None,
                source: Source::Arena {
                    ticket: s.tickets[3],
                },
            },
            NativeBinding {
                id: ResourceId(6),
                declared_backing: None,
                source: Source::Arena {
                    ticket: s.tickets[4],
                },
            },
            NativeBinding {
                id: ResourceId(7),
                declared_backing: None,
                source: Source::Arena {
                    ticket: s.tickets[5],
                },
            },
            NativeBinding {
                id: ResourceId(8),
                declared_backing: None,
                source: Source::Arena {
                    ticket: s.tickets[6],
                },
            },
            NativeBinding {
                id: ResourceId(9),
                declared_backing: None,
                source: Source::Arena {
                    ticket: s.tickets[7],
                },
            },
        ];
        let mut bindings = [available[0]; 10];
        let planned = self.graph.plan(which).ok_or(Error::Plan)?.resources();
        let count = planned.len();
        if count > bindings.len() {
            return Err(Error::Plan);
        }
        for (row, p) in bindings.iter_mut().zip(planned) {
            *row = *available.get(p.resource.id.0 as usize).ok_or(Error::Plan)?;
        }
        let expected = if bypass {
            &s.original.texture
        } else {
            let NativeView::Texture { texture, .. } = s.arena.view(s.tickets[7])?.native else {
                return Err(Error::Plan);
            };
            texture
        };
        let owner = {
            let receipt = unsafe {
                self.graph.execute_frame(
                    which,
                    s.epoch,
                    frame,
                    (!bypass).then_some(&s.arena),
                    &bindings[..count],
                )
            }?;
            consume_boundary(
                &receipt,
                Consumer {
                    device: &s.device,
                    context: self.context,
                    epoch: s.epoch,
                    plan: which,
                    frame,
                    session: self.session,
                    bypass,
                    expected,
                    target: &s.consumer,
                    original: &s.original.texture,
                    ambient: &s.ambient.texture,
                    format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                },
                owner_flush,
            )?
        };
        let want = if bypass {
            before
        } else {
            (
                before.0.checked_add(3).ok_or(Error::Capacity)?,
                before.1.checked_add(1).ok_or(Error::Capacity)?,
            )
        };
        if self.counts() != want {
            return Err(Error::Receipt);
        }
        self.session = Some(owner);
        self.poisoned = false;
        Ok(route)
    }
}

// The final native consumer boundary is shared by the standalone AO and
// combined owner only; never loan a native receipt to another graph or ACK
// it without the actual checked same-format consumer submission.
struct Consumer<'a> {
    device: &'a ID3D11Device,
    context: &'a ID3D11DeviceContext,
    epoch: GraphEpoch,
    plan: PlanId,
    frame: u64,
    session: Option<SessionTicket>,
    bypass: bool,
    expected: &'a ID3D11Texture2D,
    target: &'a ID3D11Texture2D,
    original: &'a ID3D11Texture2D,
    ambient: &'a ID3D11Texture2D,
    format: DXGI_FORMAT,
}
fn consume(receipt: &NativeFrameReceipt<'_>, c: Consumer<'_>) -> Result<SessionTicket, Error> {
    consume_boundary(receipt, c, true)
}
fn consume_boundary(
    receipt: &NativeFrameReceipt<'_>,
    c: Consumer<'_>,
    owner_flush: bool,
) -> Result<SessionTicket, Error> {
    let logical = receipt.logical();
    if (
        logical.epoch(),
        logical.plan(),
        logical.submission(),
        logical.bypass(),
    ) != (c.epoch, c.plan, c.frame, c.bypass)
        || c.session.is_some_and(|old| old != logical.session())
        || receipt.exports().len() != 1
    {
        return Err(Error::Receipt);
    }
    let export = receipt.exports().next().ok_or(Error::Receipt)?;
    if export.receipt().submission() != c.frame
        || export.receipt().origin()
            != if c.bypass {
                ExportOrigin::OriginalInput
            } else {
                ExportOrigin::DeclaredWrite
            }
        || !same(export.texture(), c.expected)?
        || same(export.texture(), c.target)?
        || (!c.bypass
            && (same(export.texture(), c.original)? || same(export.texture(), c.ambient)?))
        || !same(
            &native(unsafe { export.srv().GetResource() })?,
            export.texture(),
        )?
        || !same(&native(unsafe { c.target.GetDevice() })?, c.device)?
    {
        return Err(Error::Receipt);
    }
    let (mut a, mut b) = (
        D3D11_TEXTURE2D_DESC::default(),
        D3D11_TEXTURE2D_DESC::default(),
    );
    unsafe {
        export.texture().GetDesc(&mut a);
        c.target.GetDesc(&mut b);
    }
    let shape = |d: D3D11_TEXTURE2D_DESC| {
        (
            d.Width,
            d.Height,
            d.MipLevels,
            d.ArraySize,
            d.Format,
            d.SampleDesc.Count,
            d.SampleDesc.Quality,
        )
    };
    if !matches!(
        c.format,
        DXGI_FORMAT_R32G32B32A32_FLOAT | DXGI_FORMAT_R8G8B8A8_UNORM
    ) || shape(a) != shape(b)
        || shape(a) != (W, H, 1, 1, c.format, 1, 0)
    {
        return Err(Error::Receipt);
    }
    // Actual native submission; not readback, GPU completion or display ACK.
    unsafe {
        c.context.CopyResource(c.target, export.texture());
        if owner_flush {
            c.context.Flush();
        }
    }
    native(unsafe { c.device.GetDeviceRemovedReason() })?;
    Ok(logical.session())
}
