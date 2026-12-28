//! Actual local v2 RuntimeOwner -> owned graph -> native submission boundary.
//! OFF returns the real private original; ON is an exact verified reference
//! copy demo, not G01 or any applied game effect. Existing protocol capabilities
//! remain unavailable/unapplied even while the demo runs.
use gge_core::{
    execution_plan::{CheckedExecutionPlan, ExportOrigin, GraphEpoch, Mode, PlanId, PlanSpec},
    frame_graph::*,
};
use gge_gfx_d3d11::{
    device_session::{Driver, NativeOutcome, Phase},
    graph_executor::{GraphicsRecipe, PassRecipe},
    owned_lifecycle::{
        ArenaBinding, Generation, GenerationEnd, GenerationLease, GraphGeneration, Layout,
        LifecycleError, OwnedLifecycle, RenderChoice, StateTicket,
    },
    resources::{ResourceDesc, TextureFormat, TextureRole},
};
use gge_ipc::{
    protocol::ProtocolError,
    runtime::{FrameError, RuntimeOwner},
    transport::{ConsoleStop, OwnedServer},
};
use std::{
    num::NonZeroU64,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::S_OK,
        Graphics::{Direct3D11::*, Dxgi::Common::*},
    },
    core::{IUnknown, Interface},
};

const OFF: PlanId = PlanId(0);
const COPY_DEMO: PlanId = PlanId(1);
const INPUT: ResourceId = ResourceId(0);
const OUTPUT: ResourceId = ResourceId(1);
const COPY_PASS: PassId = PassId(1);
const META: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const PS: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/copy_ps.dxbc");

#[derive(Debug, Eq, PartialEq)]
enum Error {
    Lifecycle(LifecycleError),
    Native(i32),
    ShaderPack,
    Plan,
    MissingNative,
    InvalidReceipt,
    RuntimeProtocol(ProtocolError),
    Capacity,
    #[cfg(test)]
    InjectedBeforeSubmit,
}
impl std::fmt::Display for Error {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "owned runtime graph: {self:?}")
    }
}
impl std::error::Error for Error {}
impl From<LifecycleError> for Error {
    fn from(value: LifecycleError) -> Self {
        Self::Lifecycle(value)
    }
}
impl From<windows::core::Error> for Error {
    fn from(value: windows::core::Error) -> Self {
        Self::Native(value.code().0)
    }
}
impl From<ProtocolError> for Error {
    fn from(value: ProtocolError) -> Self {
        Self::RuntimeProtocol(value)
    }
}
type Result<T> = std::result::Result<T, Error>;

fn layout(width: u32, height: u32) -> Layout {
    Layout::new(width, height, TextureFormat::Rgba8Unorm).expect("fixed fixture layout")
}
fn budget() -> NonZeroU64 {
    NonZeroU64::new(1024 * 1024).expect("bounded owned fixture budget")
}
fn demo_desc(layout: Layout) -> ResourceDesc {
    let [width, height] = layout.extent();
    ResourceDesc::Texture {
        width,
        height,
        format: TextureFormat::Rgba8Unorm,
        role: TextureRole::Color,
    }
}

/// The same checked owner handoff is used by the bounded layout-cycle route
/// and the existing actual native resize/ACK fixture. A same-size rebuild
/// is a new native resource generation, not reuse of an old graph.
fn configure_demo_generation(
    lifecycle: &mut OwnedLifecycle,
    state: StateTicket,
    extent: Layout,
    previous: Option<GraphEpoch>,
) -> Result<Generation> {
    // Never use configure() as an implicit retirement of a live generation.
    if lifecycle.generation().is_some() {
        return Err(Error::InvalidReceipt);
    }
    let generation = lifecycle.configure(state, extent, &[demo_desc(extent)])?;
    let epoch = generation.epoch();
    if generation.layout() != extent
        || epoch.device_generation != state.device_generation()
        || previous.is_some_and(|prior| {
            prior.device_owner != epoch.device_owner
                || prior.device_generation != epoch.device_generation
                || prior.resource_generation >= epoch.resource_generation
        })
    {
        return Err(Error::InvalidReceipt);
    }
    Ok(generation)
}

fn checked_next<T>(ended: &GenerationEnd<T>) -> Result<StateTicket> {
    if let Some(fault) = ended.fault {
        return Err(Error::Lifecycle(LifecycleError::DeviceFault(fault)));
    }
    let retired = ended.retired_arena;
    if retired.active
        || retired.allocations != 0
        || retired.native_refs != 0
        || retired.logical_bytes != 0
    {
        return Err(Error::InvalidReceipt);
    }
    ended.next_state.ok_or(Error::InvalidReceipt)
}

fn suspend_without_layout(
    lifecycle: &mut OwnedLifecycle,
    state: StateTicket,
) -> Result<StateTicket> {
    if lifecycle.generation().is_some() {
        return Err(Error::InvalidReceipt);
    }
    let next = lifecycle.suspend_layout(state)?;
    if lifecycle.generation().is_some()
        || next.device_generation() != state.device_generation()
        || state.revision().checked_add(1) != Some(next.revision())
    {
        return Err(Error::InvalidReceipt);
    }
    Ok(next)
}

/// Explicit, healthy device-replacement boundary, separate from a real
/// removal/fault. All graph resources must already be checked-retired;
/// no implicit layout retirement, recovery, ClearState or Flush here.
fn planned_device_next<T>(
    lifecycle: &OwnedLifecycle,
    generation: Generation,
    ended: &GenerationEnd<T>,
) -> Result<StateTicket> {
    let next = checked_next(ended)?;
    if lifecycle.phase() != Phase::Active
        || lifecycle.last_fault().is_some()
        || lifecycle.state() != Some(next)
        || lifecycle.generation().is_some()
        || next.device_generation() != generation.epoch().device_generation
        || generation.state().revision().checked_add(1) != Some(next.revision())
    {
        return Err(Error::InvalidReceipt);
    }
    Ok(next)
}

fn planned_suspend_device(lifecycle: &mut OwnedLifecycle, state: StateTicket) -> Result<()> {
    if lifecycle.phase() != Phase::Active
        || lifecycle.state() != Some(state)
        || lifecycle.generation().is_some()
        || lifecycle.last_fault().is_some()
    {
        return Err(Error::InvalidReceipt);
    }
    match lifecycle.check_health(state)? {
        NativeOutcome::Forward(hr) if hr == S_OK => (),
        NativeOutcome::Retired(fault) => {
            return Err(Error::Lifecycle(LifecycleError::DeviceFault(fault)));
        }
        NativeOutcome::Forward(_) => return Err(Error::InvalidReceipt),
    }
    lifecycle.suspend_device(state)?;
    require_no_device(lifecycle)?;
    if lifecycle.check_health(state) != Err(LifecycleError::StaleState) {
        return Err(Error::InvalidReceipt);
    }
    Ok(())
}

fn require_no_device(lifecycle: &OwnedLifecycle) -> Result<()> {
    if lifecycle.phase() != Phase::Suspended
        || lifecycle.state().is_some()
        || lifecycle.generation().is_some()
        || lifecycle.last_fault().is_some()
    {
        return Err(Error::InvalidReceipt);
    }
    Ok(())
}

fn start_planned_device(
    lifecycle: &mut OwnedLifecycle,
    driver: Driver,
    previous: Option<StateTicket>,
) -> Result<StateTicket> {
    if previous.is_some() {
        require_no_device(lifecycle)?;
    } else if lifecycle.phase() != Phase::Uninitialized
        || lifecycle.state().is_some()
        || lifecycle.generation().is_some()
        || lifecycle.last_fault().is_some()
    {
        return Err(Error::InvalidReceipt);
    }
    // Actual fresh same-thread D3D11CreateDevice through DeviceSession;
    // no held previous native handle, fault retry or driver fallback.
    let state = lifecycle.start(driver, budget())?;
    if lifecycle.phase() != Phase::Active
        || lifecycle.state() != Some(state)
        || lifecycle.generation().is_some()
        || lifecycle.last_fault().is_some()
        || state.revision() != 1
        || state.device_generation() == 0
        || previous.is_some_and(|old| {
            old.device_generation().checked_add(1) != Some(state.device_generation())
        })
    {
        return Err(Error::InvalidReceipt);
    }
    Ok(state)
}

fn configure_planned_device(
    lifecycle: &mut OwnedLifecycle,
    state: StateTicket,
    extent: Layout,
    previous: Option<(StateTicket, Generation)>,
) -> Result<Generation> {
    // A genuinely new device arena may restart its resource generation.
    // The full GraphEpoch, not raw pointers or resource serial alone, fences it.
    let generation = configure_demo_generation(lifecycle, state, extent, None)?;
    if let Some((old_state, old_generation)) = previous {
        let old = old_generation.epoch();
        let current = generation.epoch();
        if old.device_owner != current.device_owner
            || old.device_generation.checked_add(1) != Some(current.device_generation)
            || lifecycle.check_health(old_state) != Err(LifecycleError::StaleState)
            || !matches!(
                lifecycle.with_generation_checked::<()>(old_generation, |_| ()),
                Err(LifecycleError::StaleGeneration)
            )
            || lifecycle.generation() != Some(generation)
        {
            return Err(Error::InvalidReceipt);
        }
    }
    Ok(generation)
}

fn plans(layout: Layout) -> Result<Vec<CheckedExecutionPlan>> {
    let [width, height] = layout.extent();
    let shape = Shape {
        width,
        height,
        samples: 1,
        format: Format::Rgba8Unorm,
        domain: Domain::DisplayEncodedSrgb,
    };
    let declarations = [
        Resource {
            id: INPUT,
            shape,
            storage: Storage::Input { backing: 10 },
        },
        Resource {
            id: OUTPUT,
            shape,
            storage: Storage::Retained,
        },
    ];
    let reads = [Port {
        id: INPUT,
        expected: shape,
    }];
    let writes = [Port {
        id: OUTPUT,
        expected: shape,
    }];
    let off = Variant::new(0).expect("fixed bypass variant");
    let on = Variant::new(1).expect("fixed copy variant");
    let passes = [Pass {
        id: COPY_PASS,
        name: "owned reference copy demo (not effect)",
        reads: &reads,
        writes: &writes,
        after: &[],
        variants: Variants::only(on),
    }];
    let mut plans = Vec::new();
    for (id, variant, mode, exported) in [
        (OFF, off, Mode::Bypass { original: INPUT }, INPUT),
        (COPY_DEMO, on, Mode::Execute, OUTPUT),
    ] {
        let exports = [exported];
        let compiled =
            compile(&declarations, &passes, &exports, variant).map_err(|_| Error::Plan)?;
        plans.push(
            CheckedExecutionPlan::new(
                id,
                mode,
                PlanSpec {
                    resources: &declarations,
                    passes: &passes,
                    exports: &exports,
                    history: &[],
                    variant,
                },
                &compiled,
            )
            .map_err(|_| Error::Plan)?,
        );
    }
    Ok(plans)
}

/// Consumer texture is a private ordinary non-bindable target for the baseline
/// owner CopyResource in BOTH modes. No staging, readback or per-frame allocation.
struct Demo {
    consumer: ID3D11Texture2D,
    extent: [u32; 2],
}
impl Demo {
    fn new(device: &ID3D11Device, extent: [u32; 2]) -> Result<Self> {
        let mut consumer = None;
        unsafe {
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: extent[0],
                    Height: extent[1],
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    ..Default::default()
                },
                None,
                Some(&mut consumer),
            )?;
        }
        Ok(Self {
            consumer: consumer.ok_or(Error::MissingNative)?,
            extent,
        })
    }
}

fn with_demo<T>(
    lease: GenerationLease<'_>,
    work: impl for<'scope, 'graph> FnOnce(&'scope mut GraphGeneration<'graph>, &Demo) -> T,
) -> Result<T> {
    let layout = lease.generation().layout();
    gge_shader_pack::verify_fullscreen_slices(META, VS, PS).map_err(|_| Error::ShaderPack)?;
    let (mut vertex, mut pixel) = (None, None);
    unsafe {
        lease
            .device()
            .CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vertex))?;
        lease
            .device()
            .CreatePixelShader(PS, None::<&ID3D11ClassLinkage>, Some(&mut pixel))?;
    }
    let (vertex, pixel) = (
        vertex.ok_or(Error::MissingNative)?,
        pixel.ok_or(Error::MissingNative)?,
    );
    let demo = Demo::new(lease.device(), layout.extent())?;
    let recipes = [PassRecipe::Fullscreen(GraphicsRecipe {
        plan: COPY_DEMO,
        pass: COPY_PASS,
        vertex: &vertex,
        vertex_classes: &[],
        vertex_constants: &[],
        vertex_samplers: &[],
        vertex_reads: 0,
        pixel: &pixel,
        pixel_classes: &[],
        pixel_constants: &[],
        pixel_samplers: &[],
    })];
    // SAFETY: explicitly owned immediate context and verified copy shader recipe,
    // complete viewport writes with no new effect/shader semantics.
    Ok(unsafe { lease.with_graph(plans(layout)?, &recipes, OFF, |graph| work(graph, &demo)) }?)
}

fn color(frame: u64) -> [u8; 4] {
    match frame % 3 {
        0 => [255, 0, 0, 255],
        1 => [0, 255, 0, 255],
        _ => [0, 0, 255, 255],
    }
}
fn identity<T: Interface>(value: &T) -> Result<IUnknown> {
    Ok(value.cast()?)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Observation {
    frame: u64,
    revision: u64,
    master_requested: bool,
    original_selected: bool,
    demo_drawn: bool,
    #[cfg(test)]
    session: gge_ipc::protocol::SessionId,
    #[cfg(test)]
    epoch: gge_core::execution_plan::GraphEpoch,
}
#[derive(Clone, Copy)]
enum SubmitMode {
    Actual,
    // Test only: candidate is already executing native graph work, but the
    // owner submission deliberately refuses before explicit Flush/ACK.
    #[cfg(test)]
    FailIfMasterRequested,
}
impl SubmitMode {
    fn injected(self, master: bool) -> Result<()> {
        match self {
            Self::Actual => {
                let _ = master;
                Ok(())
            }
            #[cfg(test)]
            Self::FailIfMasterRequested if master => Err(Error::InjectedBeforeSubmit),
            #[cfg(test)]
            Self::FailIfMasterRequested => Ok(()),
        }
    }
}

/// Exactly one real owner callback using the validated candidate or current
/// v2 config from RuntimeOwner. Only actual successful selected-copy+native
/// submit/device-health returns Ok, allowing existing RuntimeOwner adoption.
/// A failed frame is not retried on the same graph producer stamp.
fn step(
    runtime: &mut RuntimeOwner,
    graph: &mut GraphGeneration<'_>,
    demo: &Demo,
    mode: SubmitMode,
) -> Result<Observation> {
    let submission = runtime
        .submitted_frames()
        .checked_add(1)
        .ok_or(Error::Capacity)?;
    let rgba = color(submission).map(|v| f32::from(v) / 255.);
    let epoch = graph.epoch();
    let (device, context) = (graph.device().clone(), graph.context().clone());
    let original = identity(graph.original_texture())?;
    let consumer = identity(&demo.consumer)?;
    let mut admitted = None;
    let result = runtime.submit_frame(|preset| {
        if preset.schema_version() != 2 {
            return Err(Error::InvalidReceipt);
        }
        let master = preset.master_requested();
        let before = graph.issued_draws();
        let before_dispatch = graph.issued_dispatches();
        // SAFETY: sole owner, full actual private original write on the current
        // graph generation. Clear does not change host OM bindings.
        unsafe {
            graph.produce_original(submission, |ctx, output| {
                ctx.ClearRenderTargetView(output, &rgba);
                Ok::<_, Error>(())
            })
        }??;
        let bindings;
        let choice = if master {
            bindings = [ArenaBinding {
                id: OUTPUT,
                ticket: graph.effect_ticket(0)?,
            }];
            RenderChoice::On {
                plan: COPY_DEMO,
                bindings: &bindings,
            }
        } else {
            RenderChoice::Off
        };
        // SAFETY: complete owned reference copy recipe only, all other
        // resources exact current arena tickets, synchronous owned consumer.
        let original_selected = unsafe {
            graph.run_frame(submission, choice, |receipt| {
                let logical = receipt.logical();
                if logical.submission() != submission
                    || logical.epoch() != epoch
                    || logical.bypass() == master
                    || logical.plan() != if master { COPY_DEMO } else { OFF }
                    || receipt.exports().len() != 1
                {
                    return Err(Error::InvalidReceipt);
                }
                let selected = receipt.exports().next().ok_or(Error::InvalidReceipt)?;
                let provenance = selected.receipt();
                if provenance.submission() != submission
                    || provenance.origin()
                        != if master {
                            ExportOrigin::DeclaredWrite
                        } else {
                            ExportOrigin::OriginalInput
                        }
                {
                    return Err(Error::InvalidReceipt);
                }
                let actual = identity(selected.texture())?;
                let is_original = actual == original;
                if is_original == master || actual == consumer {
                    return Err(Error::InvalidReceipt);
                }
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                selected.texture().GetDesc(&mut desc);
                if [desc.Width, desc.Height] != demo.extent
                    || desc.Format != DXGI_FORMAT_R8G8B8A8_UNORM
                    || desc.MipLevels != 1
                    || desc.ArraySize != 1
                    || desc.SampleDesc.Count != 1
                {
                    return Err(Error::InvalidReceipt);
                }
                // Independent baseline consumer, same full copy in OFF/ON.
                // The selected native receipt is not itself a submission ACK.
                context.CopyResource(&demo.consumer, selected.texture());
                Ok(is_original)
            })
        }??;
        let after = graph.issued_draws();
        let expected = before
            .checked_add(u64::from(master))
            .ok_or(Error::Capacity)?;
        if after != expected || graph.issued_dispatches() != before_dispatch {
            return Err(Error::InvalidReceipt);
        }
        mode.injected(master)?;
        // Actual explicit owner offscreen submission, not GPU completion,
        // Present or arbitrary logical acknowledgement.
        unsafe {
            context.Flush();
            device.GetDeviceRemovedReason()?;
        }
        admitted = Some((master, original_selected, after != before));
        Ok(())
    });
    match result {
        Ok(()) => {
            let (master_requested, original_selected, demo_drawn) =
                admitted.ok_or(Error::InvalidReceipt)?;
            if runtime.submitted_frames() != submission {
                return Err(Error::InvalidReceipt);
            }
            Ok(Observation {
                frame: submission,
                revision: runtime.revision(),
                master_requested,
                original_selected,
                demo_drawn,
                #[cfg(test)]
                session: runtime.session(),
                #[cfg(test)]
                epoch,
            })
        }
        Err(FrameError::Submit(error)) => Err(error),
        Err(FrameError::Capacity) => Err(Error::Capacity),
        Err(FrameError::Protocol(error)) => Err(Error::RuntimeProtocol(error)),
    }
}

pub(super) fn run(driver: Driver) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let console = ConsoleStop::install()?;
    let (mut runtime, handle) = RuntimeOwner::new()?;
    let mut lifecycle = OwnedLifecycle::new().map_err(Error::from)?;
    let state = lifecycle.start(driver, budget()).map_err(Error::from)?;
    let extent = layout(64, 48);
    let generation = lifecycle
        .configure(state, extent, &[demo_desc(extent)])
        .map_err(Error::from)?;
    let ended = lifecycle.with_generation_checked(generation, |lease| {
        with_demo(lease, |graph, demo| -> std::result::Result<(), Box<dyn std::error::Error>> {
            let first = step(&mut runtime, graph, demo, SubmitMode::Actual)?;
            // No endpoint readiness until the first REAL owned frame submitted.
            let server = OwnedServer::start(handle)?;
            println!(
                "GGE owned runtime graph copy demo ready: scope=owned_harness frame={} revision={} master_requested={} original_selected={} demo_drawn={} effects_applied=false; Ctrl+C to stop",
                first.frame, first.revision, first.master_requested, first.original_selected, first.demo_drawn
            );
            let result = loop {
                if console.requested() { break Ok(()); }
                if !server.is_running() { break Err("owned local IPC worker stopped".into()); }
                if let Err(error) = step(&mut runtime, graph, demo, SubmitMode::Actual) {
                    break Err(Box::<dyn std::error::Error>::from(error));
                }
                // Pacing is only AFTER actual native owner submission.
                std::thread::sleep(Duration::from_millis(16));
            };
            let stopped = server.stop();
            result?;
            stopped?;
            Ok(())
        })
    }).map_err(Error::from)?;
    lifecycle.shutdown();
    if let Some(fault) = ended.fault {
        return Err(Error::Lifecycle(LifecycleError::DeviceFault(fault)).into());
    }
    ended.value??;
    println!(
        "GGE owned runtime graph copy demo stopped: submitted_frames={}",
        runtime.submitted_frames()
    );
    Ok(())
}

pub(super) const MAX_LAYOUT_CYCLE_FRAMES: u32 = 240;
const CYCLE_POSITIVE_LAYOUTS: u32 = 4;
const NO_LAYOUT_PAUSE: Duration = Duration::from_secs(3);

/// Explicit bounded owner-controlled layout cycle. The IPC epoch stays the
/// same while actual native resource generations change; the owner never
/// pumps RuntimeOwner during the no-layout pause.
pub(super) fn run_layout_cycle(
    driver: Driver,
    frames_per_layout: u32,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    if !(1..=MAX_LAYOUT_CYCLE_FRAMES).contains(&frames_per_layout) {
        return Err("layout-cycle frames-per-layout out of range".into());
    }
    let console = ConsoleStop::install()?;
    let (mut runtime, handle) = RuntimeOwner::new()?;
    let session = runtime.session();
    let mut handle = Some(handle);
    let mut server: Option<OwnedServer> = None;
    let mut lifecycle = OwnedLifecycle::new().map_err(Error::from)?;
    let mut state = lifecycle.start(driver, budget()).map_err(Error::from)?;
    let result = (|| -> std::result::Result<_, Box<dyn std::error::Error>> {
        let mut previous = None;
        let mut completed_layouts = 0u32;
        let mut pause_complete = false;
        let mut cancelled = false;
        let first = layout(64, 48);
        let phases = [
            Some(first),
            Some(first),
            None,
            Some(layout(83, 41)),
            Some(first),
        ];
        for phase in phases {
            if console.requested() {
                cancelled = true;
                break;
            }
            if server.as_ref().is_some_and(|s| !s.is_running()) {
                return Err("owned local IPC worker stopped".into());
            }
            let Some(extent) = phase else {
                // Both earlier native generations were checked-retired. No
                // submit_frame call, GPU producer, or fabricated IPC ACK.
                state = suspend_without_layout(&mut lifecycle, state)?;
                let active_server = server.as_ref().ok_or(Error::InvalidReceipt)?;
                let before_frame = runtime.submitted_frames();
                let before_revision = runtime.revision();
                let deadline = Instant::now() + NO_LAYOUT_PAUSE;
                loop {
                    if console.requested() {
                        cancelled = true;
                        break;
                    }
                    if !active_server.is_running() {
                        return Err("owned local IPC worker stopped during no layout".into());
                    }
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        pause_complete = true;
                        break;
                    }
                    std::thread::sleep(remaining.min(Duration::from_millis(10)));
                }
                if runtime.session() != session
                    || runtime.submitted_frames() != before_frame
                    || runtime.revision() != before_revision
                    || lifecycle.generation().is_some()
                {
                    return Err(Error::InvalidReceipt.into());
                }
                println!(
                    "OWNED_GRAPH_LAYOUT_SUSPENDED pause_complete={pause_complete} actual_submissions=0 frame={before_frame} revision={before_revision} scope=owned_offscreen"
                );
                if cancelled {
                    break;
                }
                continue;
            };

            let before_frame = runtime.submitted_frames();
            let before_revision = runtime.revision();
            let generation = configure_demo_generation(&mut lifecycle, state, extent, previous)?;
            let epoch = generation.epoch();
            let ended = lifecycle
                .with_generation_checked(generation, |lease| {
                    with_demo(lease, |graph, demo| {
                        let mut submitted = 0u32;
                        let mut last_revision = before_revision;
                        let mut cancelled = false;
                        while submitted < frames_per_layout {
                            if console.requested() {
                                cancelled = true;
                                break;
                            }
                            if server.as_ref().is_some_and(|s| !s.is_running()) {
                                return Err("owned local IPC worker stopped".into());
                            }
                            let observation = step(&mut runtime, graph, demo, SubmitMode::Actual)?;
                            submitted += 1;
                            if runtime.session() != session
                                || graph.epoch() != epoch
                                || before_frame.checked_add(u64::from(submitted))
                                    != Some(observation.frame)
                                || observation.revision != runtime.revision()
                                || (observation.revision != last_revision
                                    && last_revision.checked_add(1)
                                        != Some(observation.revision))
                            {
                                return Err(Box::<dyn std::error::Error>::from(
                                    Error::InvalidReceipt,
                                ));
                            }
                            last_revision = observation.revision;
                            // One endpoint, and only after the actual first
                            // selected native consumer submission succeeded.
                            if server.is_none() {
                                server = Some(OwnedServer::start(
                                    handle.take().ok_or(Error::InvalidReceipt)?,
                                )?);
                                println!(
                                    "GGE owned runtime graph layout cycle ready: scope=owned_offscreen frame={} revision={} effects_applied=false; Ctrl+C to stop",
                                    observation.frame, observation.revision,
                                );
                            }
                            if submitted < frames_per_layout {
                                // CPU pacing after actual owner submission.
                                std::thread::sleep(Duration::from_millis(16));
                            }
                        }
                        Ok::<_, Box<dyn std::error::Error>>((submitted, cancelled))
                    })
                })
                .map_err(Error::from)?;
            state = checked_next(&ended)?;
            let retired = ended.retired_arena;
            let (submitted, phase_cancelled) = ended.value??;
            if runtime.session() != session
                || before_frame.checked_add(u64::from(submitted))
                    != Some(runtime.submitted_frames())
                || runtime.revision() < before_revision
            {
                return Err(Error::InvalidReceipt.into());
            }
            let [width, height] = extent.extent();
            println!(
                "OWNED_GRAPH_LAYOUT_RETIRED extent={width}x{height} resource_generation={} actual_submitted={submitted} revision_before={before_revision} revision_after={} retired_allocations={} retired_native_refs={} retired_logical_bytes={} scope=owned_offscreen",
                epoch.resource_generation,
                runtime.revision(),
                retired.allocations,
                retired.native_refs,
                retired.logical_bytes,
            );
            previous = Some(epoch);
            if phase_cancelled {
                cancelled = true;
                break;
            }
            if submitted != frames_per_layout {
                return Err(Error::InvalidReceipt.into());
            }
            completed_layouts += 1;
        }
        if !cancelled
            && (!pause_complete
                || completed_layouts != CYCLE_POSITIVE_LAYOUTS
                || runtime.submitted_frames()
                    != u64::from(frames_per_layout) * u64::from(CYCLE_POSITIVE_LAYOUTS))
        {
            return Err(Error::InvalidReceipt.into());
        }
        Ok((completed_layouts, pause_complete, cancelled))
    })();

    // Stop the one endpoint before actual device shutdown, even on an
    // ordinary phase error. Never retry a failed producer/native submission.
    let stopped = match server.take() {
        Some(server) => server.stop(),
        None => Ok(()),
    };
    lifecycle.shutdown();
    let (completed_layouts, pause_complete, cancelled) = result?;
    stopped?;
    println!(
        "GGE owned runtime graph layout cycle stopped: status={} completed_layouts={completed_layouts} pause_complete={pause_complete} submitted_frames={} revision={} scope=owned_offscreen effects_applied=false",
        if cancelled { "cancelled" } else { "complete" },
        runtime.submitted_frames(),
        runtime.revision(),
    );
    Ok(())
}

const DEVICE_CYCLE_DEVICES: u32 = 3;
const NO_DEVICE_PAUSE: Duration = Duration::from_secs(3);
const DEVICE_CYCLE_LIMIT: Duration = Duration::from_secs(60);

/// Explicit bounded replacement of healthy developer-owned D3D11 device
/// generations. A single RuntimeOwner/IPC epoch is kept without native
/// submission during the no-device pause. Not device-loss/TDR recovery.
pub(super) fn run_device_cycle(
    driver: Driver,
    frames_per_device: u32,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    if !(1..=MAX_LAYOUT_CYCLE_FRAMES).contains(&frames_per_device) {
        return Err("device-cycle frames-per-device out of range".into());
    }
    let console = ConsoleStop::install()?;
    let (mut runtime, handle) = RuntimeOwner::new()?;
    let session = runtime.session();
    let mut handle = Some(handle);
    let mut server: Option<OwnedServer> = None;
    let mut lifecycle = OwnedLifecycle::new().map_err(Error::from)?;
    let deadline = Instant::now() + DEVICE_CYCLE_LIMIT;
    let result = (|| -> std::result::Result<_, Box<dyn std::error::Error>> {
        let mut previous: Option<(StateTicket, Generation)> = None;
        let mut completed_devices = 0u32;
        let mut completed_pauses = 0u32;
        let mut cancelled = false;
        let first = layout(64, 48);
        for (index, extent) in [first, first, layout(83, 41)].into_iter().enumerate() {
            if console.requested() {
                cancelled = true;
                break;
            }
            if Instant::now() >= deadline {
                return Err("owned device-cycle cooperative deadline exceeded".into());
            }
            if server.as_ref().is_some_and(|s| !s.is_running()) {
                return Err("owned local IPC worker stopped".into());
            }
            if previous.is_some() {
                require_no_device(&lifecycle)?;
                let active_server = server.as_ref().ok_or(Error::InvalidReceipt)?;
                let frame = runtime.submitted_frames();
                let revision = runtime.revision();
                let pause_until = Instant::now() + NO_DEVICE_PAUSE;
                loop {
                    if console.requested() {
                        cancelled = true;
                        break;
                    }
                    if Instant::now() >= deadline {
                        return Err("owned device-cycle cooperative deadline exceeded".into());
                    }
                    if !active_server.is_running() {
                        return Err("owned local IPC worker stopped during no device".into());
                    }
                    let remaining = pause_until.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        completed_pauses += 1;
                        break;
                    }
                    // No RuntimeOwner pump, producer, render or ACK while
                    // absent; a late still-valid request may be processed
                    // only on a later actual successful native frame.
                    std::thread::sleep(remaining.min(Duration::from_millis(10)));
                }
                require_no_device(&lifecycle)?;
                if runtime.session() != session
                    || runtime.submitted_frames() != frame
                    || runtime.revision() != revision
                {
                    return Err(Error::InvalidReceipt.into());
                }
                println!(
                    "OWNED_GRAPH_DEVICE_SUSPENDED pause_complete={} actual_submissions=0 frame={frame} revision={revision} scope=owned_offscreen",
                    !cancelled
                );
                if cancelled {
                    break;
                }
            }

            let before_frame = runtime.submitted_frames();
            let before_revision = runtime.revision();
            let state = start_planned_device(&mut lifecycle, driver, previous.map(|p| p.0))?;
            let generation = configure_planned_device(&mut lifecycle, state, extent, previous)?;
            let epoch = generation.epoch();
            let ended = lifecycle
                .with_generation_checked(generation, |lease| {
                    with_demo(lease, |graph, demo| {
                        let mut submitted = 0u32;
                        let mut last_revision = before_revision;
                        let mut cancelled = false;
                        while submitted < frames_per_device {
                            if console.requested() {
                                cancelled = true;
                                break;
                            }
                            if Instant::now() >= deadline {
                                return Err("owned device-cycle cooperative deadline exceeded".into());
                            }
                            if server.as_ref().is_some_and(|s| !s.is_running()) {
                                return Err("owned local IPC worker stopped".into());
                            }
                            let observation = step(&mut runtime, graph, demo, SubmitMode::Actual)?;
                            submitted += 1;
                            if runtime.session() != session
                                || graph.epoch() != epoch
                                || before_frame.checked_add(u64::from(submitted)) != Some(observation.frame)
                                || observation.revision != runtime.revision()
                                || (observation.revision != last_revision
                                    && last_revision.checked_add(1) != Some(observation.revision))
                            {
                                return Err(Box::<dyn std::error::Error>::from(Error::InvalidReceipt));
                            }
                            last_revision = observation.revision;
                            // Same one actual session/server; not started
                            // until the first native selected copy commits.
                            if server.is_none() {
                                server = Some(OwnedServer::start(handle.take().ok_or(Error::InvalidReceipt)?)?);
                                println!(
                                    "GGE owned runtime graph device cycle ready: scope=owned_offscreen frame={} revision={} effects_applied=false; Ctrl+C to stop",
                                    observation.frame, observation.revision,
                                );
                            }
                            if submitted < frames_per_device {
                                std::thread::sleep(Duration::from_millis(16));
                            }
                        }
                        // Scalar-only result. No COM clone or graph borrower
                        // survives checked arena retirement or device suspension.
                        Ok::<_, Box<dyn std::error::Error>>((submitted, cancelled))
                    })
                })
                .map_err(Error::from)?;
            let next = planned_device_next(&lifecycle, generation, &ended)?;
            let retired = ended.retired_arena;
            let (submitted, phase_cancelled) = ended.value??;
            if runtime.session() != session
                || before_frame.checked_add(u64::from(submitted))
                    != Some(runtime.submitted_frames())
                || runtime.revision() < before_revision
            {
                return Err(Error::InvalidReceipt.into());
            }
            let [width, height] = extent.extent();
            println!(
                "OWNED_GRAPH_DEVICE_LAYOUT_RETIRED extent={width}x{height} device_generation={} resource_generation={} state_revision={} actual_submitted={submitted} revision_before={before_revision} revision_after={} retired_allocations={} retired_native_refs={} retired_logical_bytes={} scope=owned_offscreen",
                epoch.device_generation,
                epoch.resource_generation,
                next.revision(),
                runtime.revision(),
                retired.allocations,
                retired.native_refs,
                retired.logical_bytes
            );
            if phase_cancelled || console.requested() {
                cancelled = true;
                break;
            }
            if submitted != frames_per_device {
                return Err(Error::InvalidReceipt.into());
            }
            if Instant::now() >= deadline {
                return Err("owned device-cycle cooperative deadline exceeded".into());
            }
            completed_devices += 1;
            // Interim planned release only after complete healthy checked
            // retirement, with the endpoint idle until the explicit next start.
            // Final/cancel teardown instead stops the endpoint before shutdown.
            if index + 1 < DEVICE_CYCLE_DEVICES as usize {
                planned_suspend_device(&mut lifecycle, next)?;
                previous = Some((next, generation));
            }
        }
        if !cancelled
            && (completed_devices != DEVICE_CYCLE_DEVICES
                || completed_pauses != DEVICE_CYCLE_DEVICES - 1
                || runtime.submitted_frames()
                    != u64::from(frames_per_device) * u64::from(DEVICE_CYCLE_DEVICES)
                || Instant::now() >= deadline)
        {
            return Err(Error::InvalidReceipt.into());
        }
        Ok((completed_devices, completed_pauses, cancelled))
    })();

    // Terminal on actual failure/cancellation, including a real removal
    // observed by the lifecycle itself. No retry or fabricated healthy handoff.
    let stopped = match server.take() {
        Some(server) => server.stop(),
        None => Ok(()),
    };
    lifecycle.shutdown();
    let (completed_devices, completed_pauses, cancelled) = result?;
    stopped?;
    println!(
        "GGE owned runtime graph device cycle stopped: status={} completed_devices={completed_devices} complete_no_device_pauses={completed_pauses} submitted_frames={} revision={} scope=owned_offscreen effects_applied=false",
        if cancelled { "cancelled" } else { "complete" },
        runtime.submitted_frames(),
        runtime.revision()
    );
    Ok(())
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
