//! Actual standalone owned G01 Auto exposure, not a game adapter. The private
//! HDR source is synthetic, and there is no HUD, HWND, injection or physical
//! timing. Fixed verified SM5 objects are prepared once (no runtime FXC).
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{
    graph_executor::*,
    graph_retained::{GraphRetainedArena, GraphRetainedFamily, RetainedError, RetainedVariant},
    graph_scratch::Writer,
    resources::*,
};
use gge_ipc::{
    diagnostics::Backend,
    runtime::{FrameError, RuntimeOwner},
};
pub mod post;
mod profile;
use gge_presets::{
    Preset,
    owned_intent::{self, ExposureRefusal, ExposureRoute},
};
pub use profile::{
    LiveGpuAttempt, LiveGpuFreshness, LiveGpuInterval, LiveGpuMetrics, LiveGpuState,
};
use std::{
    marker::PhantomData,
    num::NonZeroU64,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use windows::{
    Win32::Graphics::{Direct3D11::*, Dxgi::Common::*},
    core::{IUnknown, Interface},
};

pub const W: u32 = 17;
pub const H: u32 = 19;
pub const COUNT: usize = (W * H) as usize;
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
const HIST: Shape = Shape {
    width: 256,
    height: 1,
    samples: 1,
    format: Format::R32Uint,
    domain: Domain::LuminanceHistogram,
};
const METER: Shape = Shape {
    width: 1,
    height: 1,
    samples: 1,
    format: Format::Rgba32Float,
    domain: Domain::ExposureMeter,
};
const SDR: Shape = Shape {
    format: Format::Rgba8Unorm,
    domain: Domain::DisplayEncodedSrgb,
    ..HDR
};
const META: &[u8] = include_bytes!("../../../shaders/post/exposure-sm5/manifest.json");
const HCS: &[u8] = include_bytes!("../../../shaders/post/exposure-sm5/exposure_histogram_cs.dxbc");
const RESET: &[u8] = include_bytes!("../../../shaders/post/exposure-sm5/exposure_reset_cs.dxbc");
const ADAPT: &[u8] = include_bytes!("../../../shaders/post/exposure-sm5/exposure_adapt_cs.dxbc");
const PREVIEW: &[u8] =
    include_bytes!("../../../shaders/post/exposure-sm5/exposure_preview_ps.dxbc");
const COPY_META: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const COPY: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/copy_ps.dxbc");
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
pub enum Error {
    ShaderPack,
    MissingObject,
    Native(i32),
    Graph(GraphError),
    Arena(ArenaError),
    Plan,
    Foreign,
    Capacity,
    InvalidConfig,
    UnsupportedToneMapping,
    Poisoned,
    Receipt,
    Protocol(gge_ipc::protocol::ProtocolError),
    Profile(ProfileError),
    ProfileCapture,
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
impl From<RetainedError> for Error {
    fn from(v: RetainedError) -> Self {
        match v {
            RetainedError::Arena(error) => Self::Arena(error),
            _ => Self::Plan,
        }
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

/// The exact synthetic HDR chart is shared with the existing separate-HUD test.
pub fn source_pixels(frame: u64) -> [[f32; 4]; COUNT] {
    let v = [0.18, 0.045, 0.72][(frame % 3) as usize];
    std::array::from_fn(|i| [v, v, v, [1., 0.5, 0.25, 0.75][i % 4]])
}

/// Fixed verified device-owned shaders/constants, also used by the separately
/// qualified HUD fixture. No context lease or per-frame shader creation.
pub struct ExposureProgram {
    hist: ID3D11ComputeShader,
    reset: ID3D11ComputeShader,
    adapt: ID3D11ComputeShader,
    vs: ID3D11VertexShader,
    preview: ID3D11PixelShader,
    cb: [Option<ID3D11Buffer>; 1],
    _thread: PhantomData<Rc<()>>,
}
impl ExposureProgram {
    /// # Safety
    /// The caller owns this live native device and stays on its owner thread.
    pub unsafe fn prepare(device: &ID3D11Device) -> Result<Self, Error> {
        gge_shader_pack::verify_exposure_slices(META, HCS, RESET, ADAPT, PREVIEW)
            .map_err(|_| Error::ShaderPack)?;
        gge_shader_pack::verify_fullscreen_slices(COPY_META, VS, COPY)
            .map_err(|_| Error::ShaderPack)?;
        let mut shaders = [None, None, None];
        for (out, bytes) in shaders.iter_mut().zip([HCS, RESET, ADAPT]) {
            native(unsafe {
                device.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(out))
            })?;
        }
        let [hist, reset, adapt] = shaders;
        let (mut vs, mut preview) = (None, None);
        native(unsafe {
            device.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
        })?;
        native(unsafe {
            device.CreatePixelShader(PREVIEW, None::<&ID3D11ClassLinkage>, Some(&mut preview))
        })?;
        // Exact already qualified fixed synthetic adaptation step, not wall
        // clock, physical exposure settings, FPS or gameplay environment.
        let constants = [0.18f32, -6., 6., 0., 0.25, 1., 0.25, 0.];
        let mut cb = None;
        native(unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: 32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                Some(&D3D11_SUBRESOURCE_DATA {
                    pSysMem: constants.as_ptr().cast(),
                    ..Default::default()
                }),
                Some(&mut cb),
            )
        })?;
        Ok(Self {
            hist: object(hist)?,
            reset: object(reset)?,
            adapt: object(adapt)?,
            vs: object(vs)?,
            preview: object(preview)?,
            cb: [Some(object(cb)?)],
            _thread: PhantomData,
        })
    }
    pub fn vertex_shader(&self) -> &ID3D11VertexShader {
        &self.vs
    }
    /// Exactly the two validated three-pass plans. A separate HUD consumer may
    /// extend its own checked plan, but cannot change these recipes or slots.
    pub fn recipes(&self) -> [PassRecipe<'_>; 6] {
        let [a, b, c] = self.recipes_for(COLD, [PassId(10), PassId(20), PassId(30)], false);
        let [d, e, f] = self.recipes_for(WARM, [PassId(10), PassId(21), PassId(30)], true);
        [a, b, c, d, e, f]
    }
    // Same fixed verified shader/state/slot program; only the trusted
    // owned graph's compile-time plan/pass IDs and reset/adapt selection vary.
    pub(crate) fn recipes_for(
        &self,
        plan: PlanId,
        ids: [PassId; 3],
        warm: bool,
    ) -> [PassRecipe<'_>; 3] {
        [
            PassRecipe::LuminanceHistogram(ComputeRecipe {
                plan,
                pass: ids[0],
                shader: &self.hist,
                classes: &[],
                constants: &[],
                samplers: &[],
                threads: [16, 16],
            }),
            PassRecipe::ExposureResolve(ComputeRecipe {
                plan,
                pass: ids[1],
                shader: if warm { &self.adapt } else { &self.reset },
                classes: &[],
                constants: &self.cb,
                samplers: &[],
                threads: [1, 1],
            }),
            PassRecipe::ExposurePreview(GraphicsRecipe {
                plan,
                pass: ids[2],
                vertex: &self.vs,
                vertex_classes: &[],
                vertex_constants: &[],
                vertex_samplers: &[],
                vertex_reads: 0,
                pixel: &self.preview,
                pixel_classes: &[],
                pixel_constants: &[],
                pixel_samplers: &[],
            }),
        ]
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
const DECL: [Resource; 5] = [
    resource(0, HDR, Storage::Input { backing: 10 }),
    resource(1, HIST, Storage::Retained),
    resource(2, METER, Storage::PreviousHistory { backing: 12 }),
    resource(3, METER, Storage::NextHistory),
    resource(4, SDR, Storage::Retained),
];
const HISTORY: [HistoryLink; 1] = [HistoryLink {
    key: HistoryKey(1),
    previous: ResourceId(2),
    next: ResourceId(3),
}];
fn plan(which: PlanId) -> Result<CheckedExecutionPlan, Error> {
    let v = |id| Variant::new(id).unwrap();
    let active = Variants::only(v(1)).union(Variants::only(v(2)));
    let passes = [
        Pass {
            id: PassId(10),
            name: "owned HDR histogram",
            reads: &[port(0, HDR)],
            writes: &[port(1, HIST)],
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(20),
            name: "owned cold exposure",
            reads: &[port(1, HIST)],
            writes: &[port(3, METER)],
            after: &[],
            variants: Variants::only(v(1)),
        },
        Pass {
            id: PassId(21),
            name: "owned warm exposure",
            reads: &[port(1, HIST), port(2, METER)],
            writes: &[port(3, METER)],
            after: &[],
            variants: Variants::only(v(2)),
        },
        Pass {
            id: PassId(30),
            name: "owned display preview no HUD",
            reads: &[port(0, HDR), port(3, METER)],
            writes: &[port(4, SDR)],
            after: &[],
            variants: active,
        },
    ];
    let (mode, exports): (Mode, &[ResourceId]) = if which == OFF {
        (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &[ResourceId(0)],
        )
    } else {
        (Mode::Execute, &[ResourceId(4)])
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
fn texture(
    device: &ID3D11Device,
    format: DXGI_FORMAT,
    bind: u32,
) -> Result<ID3D11Texture2D, Error> {
    let mut t = None;
    native(unsafe {
        device.CreateTexture2D(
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
            Some(&mut t),
        )
    })?;
    object(t)
}

/// One private device generation of the no-HUD owner. The arena, source and
/// two explicit same-format consumers are independent native allocations.
pub struct Setup {
    device: ID3D11Device,
    epoch: GraphEpoch,
    arena: GraphRetainedArena,
    tickets: [Ticket; 4],
    source: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    hdr: ID3D11Texture2D,
    sdr: ID3D11Texture2D,
    program: ExposureProgram,
}
impl Setup {
    /// # Safety
    /// Explicit live owned device on its owner thread, no foreign/GTA resources.
    pub unsafe fn new(device: &ID3D11Device, device_generation: u64) -> Result<Self, Error> {
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| Error::Capacity)?;
        if device_generation == 0 {
            return Err(Error::Foreign);
        }
        // Prepare the actual fixed writer program and exact checked family
        // once. The same stored plans and native recipes attach the Lab.
        let program = unsafe { ExposureProgram::prepare(device) }?;
        let plans = [plan(OFF)?, plan(COLD)?, plan(WARM)?];
        let [
            PassRecipe::LuminanceHistogram(cold_hist),
            PassRecipe::ExposureResolve(cold_meter),
            PassRecipe::ExposurePreview(cold_color),
            PassRecipe::LuminanceHistogram(warm_hist),
            PassRecipe::ExposureResolve(warm_meter),
            PassRecipe::ExposurePreview(warm_color),
        ] = program.recipes()
        else {
            return Err(Error::Plan);
        };
        if [cold_hist.plan, cold_meter.plan, cold_color.plan] != [COLD; 3]
            || [warm_hist.plan, warm_meter.plan, warm_color.plan] != [WARM; 3]
        {
            return Err(Error::Plan);
        }
        let cold_writers = [
            (cold_hist.pass, Writer::Compute),
            (cold_color.pass, Writer::Fullscreen),
        ];
        let warm_writers = [
            (warm_hist.pass, Writer::Compute),
            (warm_color.pass, Writer::Fullscreen),
        ];
        // The two history meters are explicitly independent owner extras.
        // Neither the allocator nor their shape chooses previous/next.
        let meter = ResourceDesc::Texture {
            width: 1,
            height: 1,
            format: TextureFormat::Rgba32Float,
            role: TextureRole::Storage,
        };
        let family = GraphRetainedFamily::new(
            &[
                RetainedVariant {
                    plan: &plans[0],
                    writers: &[],
                },
                RetainedVariant {
                    plan: &plans[1],
                    writers: &cold_writers,
                },
                RetainedVariant {
                    plan: &plans[2],
                    writers: &warm_writers,
                },
            ],
            &[meter, meter],
        )?;
        let arena = unsafe { family.allocate(device, NonZeroU64::new(1_000_000).unwrap()) }?;
        // Preserve the established logical ticket order for the actual
        // render loop, although retained allocation order follows logical ID.
        let tickets = [
            arena.retained_ticket(&plans[1], ResourceId(1))?,
            arena.extra_ticket(0)?,
            arena.extra_ticket(1)?,
            arena.retained_ticket(&plans[1], ResourceId(4))?,
        ];
        if tickets[0] != arena.retained_ticket(&plans[2], ResourceId(1))?
            || tickets[3] != arena.retained_ticket(&plans[2], ResourceId(4))?
            || !matches!(
                arena.retained_ticket(&plans[0], ResourceId(1)),
                Err(RetainedError::NotRetained(ResourceId(1)))
            )
            || !matches!(
                arena.retained_ticket(&plans[0], ResourceId(4)),
                Err(RetainedError::NotRetained(ResourceId(4)))
            )
            || tickets
                .iter()
                .enumerate()
                .any(|(i, ticket)| tickets[..i].contains(ticket))
        {
            return Err(Error::Plan);
        }
        let epoch = GraphEpoch {
            device_owner: owner,
            device_generation,
            resource_generation: arena.generation(),
        };
        let source = texture(
            device,
            DXGI_FORMAT_R32G32B32A32_FLOAT,
            D3D11_BIND_SHADER_RESOURCE.0 as u32,
        )?;
        let mut srv = None;
        native(unsafe { device.CreateShaderResourceView(&source, None, Some(&mut srv)) })?;
        let hdr = texture(device, DXGI_FORMAT_R32G32B32A32_FLOAT, 0)?;
        let sdr = texture(device, DXGI_FORMAT_R8G8B8A8_UNORM, 0)?;
        if same(&source, &hdr)? || same(&source, &sdr)? || same(&hdr, &sdr)? {
            return Err(Error::Foreign);
        }
        Ok(Self {
            device: device.clone(),
            epoch,
            arena,
            tickets,
            source,
            srv: object(srv)?,
            hdr,
            sdr,
            program,
        })
    }
    /// Borrow the complete private setup, including both meter history
    /// backings, exclusively for the whole Lab lifetime. A second live Lab
    /// cannot overwrite committed physical history between submissions.
    /// A later reattach starts with a new checked graph and cold history.
    /// # Safety
    /// Exclusive serialized immediate context on the same owned device; no
    /// context-alias mutation during a graph/consumer callback and no other
    /// use of the private source/arena/consumers for this Lab's entire lifetime.
    /// If optional profiling is enabled, do not overlap its disjoint query
    /// intervals with any other disjoint interval, including one opened through
    /// an alias between submissions or before the Lab was attached.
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
                self.arena.plans().to_vec(),
                &self.program.recipes(),
            )
        }?;
        Ok(Lab {
            setup: self,
            context,
            graph,
            last_meter: None,
            last: None,
            session: None,
            runtime_session: None,
            profile: None,
            poisoned: false,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Original,
    Cold,
    Warm,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Submission {
    frame: u64,
    kind: Kind,
    revision: u64,
}
impl Submission {
    pub fn frame(self) -> u64 {
        self.frame
    }
    pub fn kind(self) -> Kind {
        self.kind
    }
    pub fn revision(self) -> u64 {
        self.revision
    }
}
/// The bound private consumer for the latest actually accepted native frame.
/// Bytes are a diagnostic readback only, not a game/display or timing ACK.
pub struct Capture {
    receipt: Submission,
    bytes: Vec<u8>,
}
impl Capture {
    pub fn receipt(&self) -> Submission {
        self.receipt
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}
pub struct Lab<'a> {
    setup: &'a Setup,
    context: &'a ID3D11DeviceContext,
    graph: GraphExecutor<'a>,
    last_meter: Option<usize>,
    last: Option<Submission>,
    session: Option<SessionTicket>,
    runtime_session: Option<gge_ipc::protocol::SessionId>,
    profile: Option<profile::Capture<'a>>,
    poisoned: bool,
}
impl Error {
    pub fn is_request_refusal(&self) -> bool {
        matches!(self, Self::InvalidConfig | Self::UnsupportedToneMapping)
    }
}
impl Lab<'_> {
    pub fn counts(&self) -> (u64, u64) {
        (self.graph.issued_dispatches(), self.graph.issued_draws())
    }
    /// Actual logical arena accounting, not driver memory residency.
    pub fn arena_stats(&self) -> Stats {
        self.setup.arena.arena().stats()
    }
    pub fn latest(&self) -> Option<Submission> {
        self.last
    }
    /// Current finite owned capture projection, separate from runtime wire-v1
    /// CPU metrics. Use only after the actual owner submission has settled.
    /// No new GPU queries, wait, allocation or readback; disabled capture and
    /// a poisoned owner do not supply timing values.
    pub fn gpu_metrics_snapshot(&self) -> LiveGpuMetrics {
        if self.poisoned {
            return LiveGpuMetrics::silent(
                LiveGpuState::OwnerPoisoned,
                self.profile.as_ref().map(profile::Capture::backend),
            );
        }
        self.profile.as_ref().map_or_else(
            || LiveGpuMetrics::silent(LiveGpuState::Disabled, None),
            |capture| capture.live_metrics(self.last),
        )
    }
    /// Explicit optional setup-only common-bracket capture. Never create a
    /// second ring or enable it after this owner has started submissions.
    /// # Safety
    /// The caller exclusively serializes this actual owner context and must
    /// ensure no other disjoint query interval overlaps this capture's native
    /// brackets throughout the owner/capture lifetime. In particular no
    /// external interval may remain open across an owner submission.
    pub unsafe fn enable_profile(&mut self, backend: Backend, active: u8) -> Result<(), Error> {
        if self.last.is_some() || self.profile.is_some() || self.poisoned {
            return Err(Error::ProfileCapture);
        }
        // SAFETY: this private single owner has exactly one optional ring;
        // no other disjoint intervals or context aliases are opened here.
        self.profile = Some(unsafe {
            profile::Capture::new(&self.graph, &self.setup.device, backend, active)
        }?);
        Ok(())
    }
    /// Consume the one finite report after the live owner loop stops. No
    /// synchronous staging readback or GPU wait during actual frame submission.
    pub fn write_profile(&mut self, output: impl std::io::Write) -> Result<(), Error> {
        if let Some(capture) = self.profile.take() {
            capture.write_report(output)?;
        }
        Ok(())
    }
    fn settle_profile(&mut self, accepted: Option<Submission>) {
        if let Some(capture) = &mut self.profile {
            capture.settle(accepted);
            capture.poll();
        }
    }
    /// A real typed runtime callback. Only known gate refusals may leave the
    /// prior owner usable; any attempted native/consumer failure poisons it.
    pub fn submit_frame(&mut self, runtime: &mut RuntimeOwner) -> Result<Submission, Error> {
        if self.poisoned {
            if self.runtime_session == Some(runtime.session()) {
                runtime.clear_owned_exposure_gpu_metrics();
            }
            return Err(Error::Poisoned);
        }
        if self
            .runtime_session
            .is_some_and(|id| id != runtime.session())
            || runtime.submitted_frames() != self.last.map_or(0, |r| r.frame)
        {
            // Do not touch a different runtime's slot. A divergent own
            // session cannot retain an earlier observation as current.
            if self.runtime_session == Some(runtime.session()) {
                runtime.clear_owned_exposure_gpu_metrics();
            }
            return Err(Error::Foreign);
        }
        let Some(frame) = runtime.submitted_frames().checked_add(1) else {
            runtime.clear_owned_exposure_gpu_metrics();
            return Err(Error::Capacity);
        };
        let mut submitted = None;
        let stamp = match runtime.submit_owned_exposure_frame(|p| {
            let kind = self.render(frame, p)?;
            submitted = Some(kind);
            Ok(profile::gpu_route(kind))
        }) {
            Ok(stamp) => stamp,
            Err(why) => {
                let err = match why {
                    FrameError::Submit(e) => e,
                    FrameError::Capacity => Error::Capacity,
                    FrameError::Protocol(e) => Error::Protocol(e),
                };
                if !err.is_request_refusal() {
                    self.poisoned = true;
                }
                runtime.clear_owned_exposure_gpu_metrics();
                self.settle_profile(None);
                return Err(err);
            }
        };
        if runtime.submitted_frames() != frame || submitted.is_none() {
            self.poisoned = true;
            runtime.clear_owned_exposure_gpu_metrics();
            self.settle_profile(None);
            return Err(Error::Receipt);
        }
        let receipt = Submission {
            frame,
            kind: submitted.expect("actual checked callback"),
            revision: runtime.revision(),
        };
        self.runtime_session = Some(runtime.session());
        self.last = Some(receipt);
        self.settle_profile(Some(receipt));
        // Only this actual accepted native owner and the existing post-return
        // settle/poll can publish the optional prior-frame diagnostic. It
        // cannot affect adoption, the accepted consumer or the next render.
        if let Some(snapshot) = self.gpu_metrics_snapshot().wire_snapshot(receipt) {
            let _ = runtime.publish_owned_exposure_gpu_metrics(stamp, snapshot);
        } else {
            runtime.clear_owned_exposure_gpu_metrics();
        }
        Ok(receipt)
    }
    fn render(&mut self, frame: u64, preset: &Preset) -> Result<Kind, Error> {
        let kind = match owned_intent::auto_exposure(preset) {
            Ok(ExposureRoute::Original) => Kind::Original,
            Ok(ExposureRoute::Auto) => {
                if self.last_meter.is_some() {
                    Kind::Warm
                } else {
                    Kind::Cold
                }
            }
            Err(ExposureRefusal::Schema) => {
                if let Some(capture) = &mut self.profile {
                    capture.begin(frame, None);
                }
                return Err(Error::InvalidConfig);
            }
            Err(ExposureRefusal::UnsupportedToneMapping) => {
                if let Some(capture) = &mut self.profile {
                    capture.begin(frame, None);
                }
                return Err(Error::UnsupportedToneMapping);
            }
        };
        let (which, prior, next) = match kind {
            Kind::Original => (OFF, 2, 1),
            Kind::Cold => (COLD, 2, 1),
            Kind::Warm => {
                let old = self.last_meter.ok_or(Error::Receipt)?;
                (WARM, old, if old == 1 { 2 } else { 1 })
            }
        };
        if let Some(capture) = &mut self.profile {
            capture.begin(frame, Some(kind));
        }
        self.poisoned = true;
        let before = self.counts();
        let s = self.setup;
        // Actual finite private HDR source, exact alpha chart. This writes the
        // current source only, not optional effects or readback staging.
        let image = source_pixels(frame);
        unsafe {
            self.context
                .UpdateSubresource(&s.source, 0, None, image.as_ptr().cast(), W * 16, 0);
        }
        let source = NativeBinding {
            id: ResourceId(0),
            declared_backing: Some(10),
            source: Source::Input {
                texture: &s.source,
                srv: &s.srv,
                producer_epoch: s.epoch,
                producer_submission: frame,
            },
        };
        let mut bindings = [source; 5];
        let planned = self.graph.plan(which).ok_or(Error::Plan)?.resources();
        let count = planned.len();
        for (i, p) in planned.iter().enumerate() {
            let id = p.resource.id;
            let (index, backing) = match id.0 {
                0 => {
                    bindings[i] = source;
                    continue;
                }
                1 => (0, None),
                2 => (prior, Some(12)),
                3 => (next, None),
                4 => (3, None),
                _ => return Err(Error::Plan),
            };
            bindings[i] = NativeBinding {
                id,
                declared_backing: backing,
                source: Source::Arena {
                    ticket: s.tickets[index],
                },
            };
        }
        let bypass = kind == Kind::Original;
        let (expected, consumer) = if bypass {
            (&s.source, &s.hdr)
        } else {
            let NativeView::Texture { texture, .. } = s.arena.arena().view(s.tickets[3])?.native
            else {
                return Err(Error::Plan);
            };
            (texture, &s.sdr)
        };
        let owner = {
            let result = unsafe {
                profile::execute(
                    self.profile.as_mut(),
                    &mut self.graph,
                    which,
                    s.epoch,
                    frame,
                    (!bypass).then_some(s.arena.arena()),
                    &bindings[..count],
                )
            }?;
            let receipt = result.native();
            let logical = receipt.logical();
            if (
                logical.epoch(),
                logical.plan(),
                logical.submission(),
                logical.bypass(),
            ) != (s.epoch, which, frame, bypass)
                || self.session.is_some_and(|old| old != logical.session())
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
                || same(export.texture(), consumer)?
                || !same(
                    &native(unsafe { export.srv().GetResource() })?,
                    export.texture(),
                )?
            {
                return Err(Error::Receipt);
            }
            let (mut output, mut target) = (
                D3D11_TEXTURE2D_DESC::default(),
                D3D11_TEXTURE2D_DESC::default(),
            );
            unsafe {
                export.texture().GetDesc(&mut output);
                consumer.GetDesc(&mut target);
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
            let format = if bypass {
                DXGI_FORMAT_R32G32B32A32_FLOAT
            } else {
                DXGI_FORMAT_R8G8B8A8_UNORM
            };
            if shape(output) != shape(target) || shape(output) != (W, H, 1, 1, format, 1, 0) {
                return Err(Error::Receipt);
            }
            // Actual consumer publication. No blocking readback/fake FPS or
            // GPU-completion claim in the rendering callback.
            unsafe {
                self.context.CopyResource(consumer, export.texture());
                self.context.Flush();
            }
            native(unsafe { s.device.GetDeviceRemovedReason() })?;
            logical.session()
        };
        let want = if bypass {
            before
        } else {
            (
                before.0.checked_add(2).ok_or(Error::Capacity)?,
                before.1.checked_add(1).ok_or(Error::Capacity)?,
            )
        };
        if self.counts() != want {
            return Err(Error::Receipt);
        }
        self.session = Some(owner);
        self.last_meter = (!bypass).then_some(next);
        self.poisoned = false;
        Ok(kind)
    }
    /// Explicit diagnostic readback of the latest accepted owned consumer. It
    /// may block and allocate staging; never called by the live frame loop.
    pub fn readback(&self) -> Result<Capture, Error> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        let receipt = self.last.ok_or(Error::Receipt)?;
        let source = if receipt.kind == Kind::Original {
            &self.setup.hdr
        } else {
            &self.setup.sdr
        };
        let bytes_per_pixel = if receipt.kind == Kind::Original {
            16
        } else {
            4
        };
        let bytes = self.readback_bytes(source, bytes_per_pixel)?;
        Ok(Capture { receipt, bytes })
    }
    fn readback_bytes(
        &self,
        source: &ID3D11Texture2D,
        bytes_per_pixel: usize,
    ) -> Result<Vec<u8>, Error> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            source.GetDesc(&mut desc);
        }
        let mut staging = None;
        native(unsafe {
            self.setup.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                    ..desc
                },
                None,
                Some(&mut staging),
            )
        })?;
        let staging = object(staging)?;
        unsafe {
            self.context.CopyResource(&staging, source);
        }
        struct Mapped<'a> {
            context: &'a ID3D11DeviceContext,
            texture: &'a ID3D11Texture2D,
        }
        impl Drop for Mapped<'_> {
            fn drop(&mut self) {
                unsafe {
                    self.context.Unmap(self.texture, 0);
                }
            }
        }
        let mut data = D3D11_MAPPED_SUBRESOURCE::default();
        native(unsafe {
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut data))
        })?;
        let _mapped = Mapped {
            context: self.context,
            texture: &staging,
        };
        let row = W as usize * bytes_per_pixel;
        if data.pData.is_null() || (data.RowPitch as usize) < row {
            return Err(Error::Receipt);
        }
        let mut bytes = Vec::with_capacity(row * H as usize);
        for y in 0..H as usize {
            let offset = y
                .checked_mul(data.RowPitch as usize)
                .ok_or(Error::Capacity)?;
            let range =
                unsafe { std::slice::from_raw_parts(data.pData.cast::<u8>().add(offset), row) };
            bytes.extend_from_slice(range);
        }
        native(unsafe { self.setup.device.GetDeviceRemovedReason() })?;
        Ok(bytes)
    }
}
