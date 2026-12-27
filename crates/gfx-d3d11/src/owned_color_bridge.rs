//! An explicit local-owned LDR host boundary, not a game adapter or interceptor.
//! The caller already owns and serializes the native device/context/source.
//! This bridge never acquires a swapchain/backbuffer or writes the original.
use crate::{
    graph_executor::{
        GraphError, GraphExecutor, GraphicsRecipe, NativeBinding, NativeFrameReceipt, PassRecipe,
        Source,
    },
    hazards,
    host_events::Subject,
    resources::{
        ArenaError, Configured, NativeView, OwnedResources, ResourceDesc, Stats, TextureFormat,
        TextureRole, Ticket,
    },
    shader_abi,
};
use gge_core::{
    execution_plan::{CheckedExecutionPlan, ExportOrigin, GraphEpoch, Mode, PlanId, PlanSpec},
    frame_graph::{
        Domain, Format, Pass, PassId, Port, Resource, ResourceId, Shape, Storage, Variant,
        Variants, compile,
    },
};
use gge_shader_pack::VerifiedLdrGainProgram;
use std::{
    cell::Cell,
    marker::PhantomData,
    num::NonZeroU64,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use windows::Win32::Graphics::Direct3D11::*;

pub mod presentation;

const VS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const PS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/copy_ps.dxbc");
const OFF: PlanId = PlanId(0);
const COPY: PlanId = PlanId(1);
const GAIN: PlanId = PlanId(2);
const ORIGINAL: ResourceId = ResourceId(0);
const OUTPUT: ResourceId = ResourceId(1);
const PASS: PassId = PassId(1);
const GAIN_PASS: PassId = PassId(2);
const BACKING: u64 = 1;
const MAX_AXIS: u32 = 4096;
const MAX_BYTES: u64 = 64 * 1024 * 1024;
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

/// One bridge generation, not a DXGI object, native game identity or device-loss event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ColorGenerationToken {
    owner: u64,
    generation: u64,
}
impl ColorGenerationToken {
    pub fn generation(self) -> u64 {
        self.generation
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Setup {
    OriginalOnly,
    EnableReferenceCopy,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Choice {
    Off,
    ReferenceCopy,
    /// Immutable display-linear gain of this exact generation. Identity
    /// is the actual original-only path, not a draw with a neutral CB.
    LdrGain,
}
/// Finite binary32 scalar for explicitly owned final display color only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LdrGain(f32);
impl LdrGain {
    pub fn new(value: f32) -> Result<Self, BridgeError> {
        if !value.is_finite() || !(0.5..=2.0).contains(&value) {
            return Err(BridgeError::InvalidGain);
        }
        Ok(Self(value))
    }
    pub fn value(self) -> f32 {
        self.0
    }
    pub fn is_identity(self) -> bool {
        self.0 == 1.0
    }
}
/// Explicit trusted developer setup. A nonidentity gain requires a verified
/// fixed-layout offline bundle; identity needs no program at all.
pub struct LdrGainSetup<'a> {
    pub gain: LdrGain,
    pub program: Option<&'a VerifiedLdrGainProgram>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum GainRoute {
    Unavailable,
    Identity,
    Active,
}
enum GenerationSetup<'a> {
    Reference(Setup),
    Gain(LdrGainSetup<'a>),
}
/// An explicit trusted local producer declaration, not something obtainable
/// by inspecting native format or pixel values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorMeaning {
    OwnedFinalDisplayEncodedSrgb,
    Unverified,
}

/// Exact current ordinary texture and SRV lent for one owner submission.
/// It is not a permission token. See the unsafe submission contract below.
#[derive(Clone, Copy)]
pub struct ColorFrame<'a> {
    pub generation: ColorGenerationToken,
    pub submission: NonZeroU64,
    pub subject: Subject,
    pub meaning: ColorMeaning,
    pub texture: &'a ID3D11Texture2D,
    pub srv: &'a ID3D11ShaderResourceView,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BridgeError {
    UnverifiedSource,
    ShutDown,
    GenerationExhausted,
    OwnerExhausted,
    Suspended,
    InvalidExtent,
    ForeignDevice,
    NotImmediate,
    Retired,
    StaleGeneration,
    OlderFrame,
    CopyUnavailable,
    InvalidGain,
    GainUnavailable,
    MissingGainProgram,
    ShaderAbi,
    PrivateInputAlias,
    MissingNativeObject,
    Native(i32),
    InvalidPlan,
    WrongReceipt,
    Arena(ArenaError),
    Graph(GraphError),
}
impl From<ArenaError> for BridgeError {
    fn from(value: ArenaError) -> Self {
        Self::Arena(value)
    }
}
impl From<GraphError> for BridgeError {
    fn from(value: GraphError) -> Self {
        Self::Graph(value)
    }
}

/// No error returns an optional output loan. The bridge never writes the
/// original; the actual owner decides whether it can present it or must stop.
/// Consumer failure may have changed the owner's separate destination; it is
/// not proof that the original was presented, and is never retried here.
#[derive(Debug, Eq, PartialEq)]
pub enum FrameError<E> {
    UseOriginal(BridgeError),
    ConsumerFailed { error: E, device_error: Option<i32> },
    DeviceAfterConsumer(i32),
}
pub struct GenerationEnd<T> {
    pub value: T,
    pub token: ColorGenerationToken,
    pub rejected_or_faulted: bool,
    /// This arena's tracked resources only, not host refs or physical VRAM.
    pub retired_arena: Option<Stats>,
}

/// Thread-affine deliberately local-owned session. No native handles are
/// retained outside the bounded generation closure.
pub struct OwnedColorBridge {
    owner: u64,
    sequence: u64,
    shutdown: bool,
    _thread: PhantomData<Rc<()>>,
}
impl OwnedColorBridge {
    pub fn new(subject: Subject) -> Result<Self, BridgeError> {
        if subject != Subject::OwnedSyntheticHost {
            return Err(BridgeError::UnverifiedSource);
        }
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .map_err(|_| BridgeError::OwnerExhausted)?;
        Ok(Self {
            owner,
            sequence: 0,
            shutdown: false,
            _thread: PhantomData,
        })
    }

    pub fn shutdown(&mut self) {
        self.shutdown = true;
    }

    /// The caller sets up a new generation only on its own actual current
    /// device and immediate context. Return from this closure BEFORE the
    /// caller's actual ResizeBuffers, context/device replacement or teardown.
    /// Even same-size reconfiguration obtains a fresh generation; zero extent
    /// publishes no generation and makes no native call.
    ///
    /// # Safety
    /// This is exclusively an explicitly owned synthetic/local renderer; do
    /// not use an imported, discovered, wrapped or unapproved game device.
    /// The caller controls the actual native objects on this owner thread and
    /// serializes all native use. No alias calls during bridge-native operations,
    /// no external mutation/lifetime change until this closure has returned.
    /// The host owns and operates its actual swapchain separately; there is no
    /// implicit acquisition, resize, reset, presentation or mode inference.
    pub unsafe fn with_generation<T>(
        &mut self,
        subject: Subject,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        extent: [u32; 2],
        setup: Setup,
        work: impl for<'scope, 'native> FnOnce(&'scope mut ColorGeneration<'native>) -> T,
    ) -> Result<GenerationEnd<T>, BridgeError> {
        unsafe {
            self.with_setup(
                subject,
                device,
                context,
                extent,
                GenerationSetup::Reference(setup),
                work,
            )
        }
    }

    /// An explicitly trusted developer-only final-LDR gain generation. The
    /// owner supplies a fixed immutable gain; changing it requires completing
    /// this generation and creating a fresh one. Gain 1 admits only the
    /// original path, without optional shader, CB or private target creation.
    /// # Safety
    /// All `with_generation` requirements apply. The verified program must be
    /// trusted actual offline output of the fixed first-party LDR gain shader;
    /// self-supplied manifest/hash/ABI are not publisher or algorithm proof.
    pub unsafe fn with_gain_generation<T>(
        &mut self,
        subject: Subject,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        extent: [u32; 2],
        setup: LdrGainSetup<'_>,
        work: impl for<'scope, 'native> FnOnce(&'scope mut ColorGeneration<'native>) -> T,
    ) -> Result<GenerationEnd<T>, BridgeError> {
        unsafe {
            self.with_setup(
                subject,
                device,
                context,
                extent,
                GenerationSetup::Gain(setup),
                work,
            )
        }
    }

    unsafe fn with_setup<T>(
        &mut self,
        subject: Subject,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        extent: [u32; 2],
        setup: GenerationSetup<'_>,
        work: impl for<'scope, 'native> FnOnce(&'scope mut ColorGeneration<'native>) -> T,
    ) -> Result<GenerationEnd<T>, BridgeError> {
        if self.shutdown {
            return Err(BridgeError::ShutDown);
        }
        if subject != Subject::OwnedSyntheticHost {
            return Err(BridgeError::UnverifiedSource);
        }
        self.sequence = self.sequence.checked_add(1).ok_or_else(|| {
            self.shutdown = true;
            BridgeError::GenerationExhausted
        })?;
        let token = ColorGenerationToken {
            owner: self.owner,
            generation: self.sequence,
        };
        let [width, height] = extent;
        if width == 0 || height == 0 {
            return Err(BridgeError::Suspended);
        }
        if width > MAX_AXIS || height > MAX_AXIS {
            return Err(BridgeError::InvalidExtent);
        }
        let (setup, route, gain_program) = match setup {
            GenerationSetup::Reference(setup) => (setup, GainRoute::Unavailable, None),
            GenerationSetup::Gain(LdrGainSetup { gain, .. }) if gain.is_identity() => {
                (Setup::OriginalOnly, GainRoute::Identity, None)
            }
            GenerationSetup::Gain(LdrGainSetup { gain, program }) => (
                Setup::EnableReferenceCopy,
                GainRoute::Active,
                Some((gain, program.ok_or(BridgeError::MissingGainProgram)?)),
            ),
        };
        // Read-only actual identity/health before creating any private objects.
        unsafe {
            if context.GetType() != D3D11_DEVICE_CONTEXT_IMMEDIATE {
                return Err(BridgeError::NotImmediate);
            }
            let actual = context
                .GetDevice()
                .map_err(|e| BridgeError::Native(e.code().0))?;
            if !same(device, &actual)? {
                return Err(BridgeError::ForeignDevice);
            }
            let immediate = device
                .GetImmediateContext()
                .map_err(|e| BridgeError::Native(e.code().0))?;
            if !same(context, &immediate)? {
                return Err(BridgeError::NotImmediate);
            }
            device
                .GetDeviceRemovedReason()
                .map_err(|e| BridgeError::Native(e.code().0))?;
        }
        // A nonidentity setup reflects the actual exact verified offline PS
        // before any shader object creation. No loader is touched in OFF or
        // the existing copy-only setup. The immutable CB is initialized once.
        let gain_native = if let Some((gain, program)) = gain_program {
            shader_abi::qualify_ldr_gain(program).map_err(|e| match e {
                shader_abi::Error::ShaderAbi => BridgeError::ShaderAbi,
                shader_abi::Error::Native(code) => BridgeError::Native(code),
            })?;
            let (mut pixel, mut cb) = (None, None);
            let wire = [gain.value(), 0.0, 0.0, 0.0];
            unsafe {
                device
                    .CreatePixelShader(
                        program.pixel(),
                        None::<&ID3D11ClassLinkage>,
                        Some(&mut pixel),
                    )
                    .map_err(|e| BridgeError::Native(e.code().0))?;
                device
                    .CreateBuffer(
                        &D3D11_BUFFER_DESC {
                            ByteWidth: 16,
                            Usage: D3D11_USAGE_IMMUTABLE,
                            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                            ..Default::default()
                        },
                        Some(&D3D11_SUBRESOURCE_DATA {
                            pSysMem: wire.as_ptr().cast(),
                            ..Default::default()
                        }),
                        Some(&mut cb),
                    )
                    .map_err(|e| BridgeError::Native(e.code().0))?;
            }
            Some((
                pixel.ok_or(BridgeError::MissingNativeObject)?,
                [Some(cb.ok_or(BridgeError::MissingNativeObject)?)],
            ))
        } else {
            None
        };
        // Original-only setup does not create optional shaders or an arena.
        let mut owned = if setup == Setup::EnableReferenceCopy {
            let mut arena =
                unsafe { OwnedResources::new(device, NonZeroU64::new(MAX_BYTES).unwrap()) }?;
            let Configured::Allocated(set) = arena.configure(&[ResourceDesc::Texture {
                width,
                height,
                format: TextureFormat::Rgba8Unorm,
                role: TextureRole::Color,
            }])?
            else {
                return Err(BridgeError::InvalidPlan);
            };
            let output = arena.ticket(set, 0)?;
            let (mut vertex, mut pixel) = (None, None);
            // Fixed original checked-in reference program, never a caller shader,
            // runtime compiler, tone mapper or inferred conversion.
            unsafe {
                device
                    .CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vertex))
                    .map_err(|e| BridgeError::Native(e.code().0))?;
                device
                    .CreatePixelShader(PS, None::<&ID3D11ClassLinkage>, Some(&mut pixel))
                    .map_err(|e| BridgeError::Native(e.code().0))?;
            }
            Some((
                arena,
                output,
                vertex.ok_or(BridgeError::MissingNativeObject)?,
                pixel.ok_or(BridgeError::MissingNativeObject)?,
            ))
        } else {
            None
        };
        let mut recipes = Vec::new();
        let (arena, output) = if let Some((arena, output, vertex, pixel)) = &owned {
            let reference = GraphicsRecipe {
                plan: COPY,
                pass: PASS,
                vertex,
                pixel,
                vertex_reads: 0,
                vertex_classes: &[],
                vertex_constants: &[],
                vertex_samplers: &[],
                pixel_classes: &[],
                pixel_constants: &[],
                pixel_samplers: &[],
            };
            recipes.push(PassRecipe::Fullscreen(reference));
            if let Some((pixel, constants)) = &gain_native {
                recipes.push(PassRecipe::Fullscreen(GraphicsRecipe {
                    plan: GAIN,
                    pass: GAIN_PASS,
                    pixel,
                    pixel_constants: constants,
                    ..reference
                }));
            }
            (Some(arena), Some(*output))
        } else {
            (None, None)
        };
        let epoch = GraphEpoch {
            device_owner: token.owner,
            device_generation: token.generation,
            resource_generation: output.map_or(1, Ticket::generation),
        };
        let plans = plans(extent, setup, route == GainRoute::Active)?;
        // GraphExecutor holds no perpetual native mutation lease. Fixed
        // setup objects and graph remain inside this one generation scope.
        let graph = unsafe { GraphExecutor::attach_mixed(context, epoch, plans, &recipes) }?;
        let mut generation = ColorGeneration {
            graph,
            device,
            arena,
            output,
            gain_route: route,
            epoch,
            token,
            last_attempt: None,
            retired: Cell::new(false),
        };
        let value = work(&mut generation);
        let rejected_or_faulted = generation.retired.get();
        drop(generation);
        // Release only bridge-private arena objects/device refs; never clear
        // a caller context or touch its swapchain. This accounting is local.
        let retired_arena = owned.as_mut().map(|(arena, _, _, _)| {
            arena.retire_device();
            arena.stats()
        });
        Ok(GenerationEnd {
            value,
            token,
            rejected_or_faulted,
            retired_arena,
        })
    }
}

fn same<A: windows::core::Interface, B: windows::core::Interface>(
    a: &A,
    b: &B,
) -> Result<bool, BridgeError> {
    let a = hazards::identity(a).map_err(|_| BridgeError::MissingNativeObject)?;
    let b = hazards::identity(b).map_err(|_| BridgeError::MissingNativeObject)?;
    Ok(a == b)
}

fn plans(
    [width, height]: [u32; 2],
    setup: Setup,
    gain: bool,
) -> Result<Vec<CheckedExecutionPlan>, BridgeError> {
    let shape = Shape {
        width,
        height,
        samples: 1,
        format: Format::Rgba8Unorm,
        domain: Domain::DisplayEncodedSrgb,
    };
    let declarations = [
        Resource {
            id: ORIGINAL,
            shape,
            storage: Storage::Input { backing: BACKING },
        },
        Resource {
            id: OUTPUT,
            shape,
            storage: Storage::Retained,
        },
    ];
    let reads = [Port {
        id: ORIGINAL,
        expected: shape,
    }];
    let writes = [Port {
        id: OUTPUT,
        expected: shape,
    }];
    let off = Variant::new(0).expect("fixed variant");
    let on = Variant::new(1).expect("fixed variant");
    let gain_variant = Variant::new(2).expect("fixed variant");
    let gain_passes = [Pass {
        id: GAIN_PASS,
        name: "exact owned final LDR display-linear gain",
        reads: &reads,
        writes: &writes,
        after: &[],
        variants: Variants::only(gain_variant),
    }];
    let passes = [Pass {
        id: PASS,
        name: "exact owned LDR reference identity",
        reads: &reads,
        writes: &writes,
        after: &[],
        variants: Variants::only(on),
    }];
    let make = |id, variant, mode, exported, resources: &[Resource], selected_passes: &[Pass]| {
        let exports = [exported];
        let compiled = compile(resources, selected_passes, &exports, variant)
            .map_err(|_| BridgeError::InvalidPlan)?;
        CheckedExecutionPlan::new(
            id,
            mode,
            PlanSpec {
                resources,
                passes: selected_passes,
                exports: &exports,
                history: &[],
                variant,
            },
            &compiled,
        )
        .map_err(|_| BridgeError::InvalidPlan)
    };
    let mut result = vec![make(
        OFF,
        off,
        Mode::Bypass { original: ORIGINAL },
        ORIGINAL,
        &declarations[..1],
        &[],
    )?];
    if setup == Setup::EnableReferenceCopy {
        result.push(make(
            COPY,
            on,
            Mode::Execute,
            OUTPUT,
            &declarations,
            &passes,
        )?);
    }
    if gain {
        result.push(make(
            GAIN,
            gain_variant,
            Mode::Execute,
            OUTPUT,
            &declarations,
            &gain_passes,
        )?);
    }
    Ok(result)
}

/// A caught inner unwind still retires this generation. No attempt to reset or
/// clean the caller's context after an uncertain native boundary.
struct UnwindLatch<'a> {
    retired: &'a Cell<bool>,
    armed: bool,
}
impl Drop for UnwindLatch<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.retired.set(true);
        }
    }
}

pub struct ColorGeneration<'native> {
    graph: GraphExecutor<'native>,
    device: &'native ID3D11Device,
    arena: Option<&'native OwnedResources>,
    output: Option<Ticket>,
    gain_route: GainRoute,
    epoch: GraphEpoch,
    token: ColorGenerationToken,
    last_attempt: Option<NonZeroU64>,
    retired: Cell<bool>,
}
impl ColorGeneration<'_> {
    pub fn token(&self) -> ColorGenerationToken {
        self.token
    }
    pub fn is_retired(&self) -> bool {
        self.retired.get()
    }
    pub fn private_stats(&self) -> Option<Stats> {
        self.arena.map(OwnedResources::stats)
    }
    pub fn issued_draws(&self) -> u64 {
        self.graph.issued_draws()
    }
    pub fn issued_dispatches(&self) -> u64 {
        self.graph.issued_dispatches()
    }

    /// OFF returns the exact current original receipt, no optional work.
    /// ReferenceCopy executes only the fixed equal-extent identity draw into
    /// the distinct private arena output. LdrGain uses that same output in a
    /// separate single-draw variant, with its setup-immutable gain (1 is OFF). No SDK, frame allocations, readback,
    /// wait, Flush, Present or host-context reset by this bridge.
    ///
    /// # Safety
    /// The legitimate local owner supplies the exact current fully produced,
    /// ordinary, display-encoded sRGB RGBA8 source on its own same context.
    /// Native descriptors cannot establish transfer, stage or timeliness.
    /// No interleaved producer/alias calls during execution. A successful
    /// callback must separately observe whatever actual owner submission it
    /// intends to report; its value is not a GGE/native completion receipt.
    /// It may use only the separate owner destination (never write original),
    /// after the short native guard, and must not keep an independent COM
    /// clone as later current-generation authority. On failure abandon the
    /// optional result and return from this generation before resize/rebind.
    pub unsafe fn submit<T, E>(
        &mut self,
        frame: ColorFrame<'_>,
        choice: Choice,
        consume: impl for<'frame> FnOnce(NativeFrameReceipt<'frame>) -> Result<T, E>,
    ) -> Result<T, FrameError<E>> {
        let refusal = FrameError::UseOriginal;
        if self.retired.get() {
            return Err(refusal(BridgeError::Retired));
        }
        if frame.generation != self.token {
            return Err(refusal(BridgeError::StaleGeneration));
        }
        if self
            .last_attempt
            .is_some_and(|last| frame.submission <= last)
        {
            return Err(refusal(BridgeError::OlderFrame));
        }
        if frame.subject != Subject::OwnedSyntheticHost
            || frame.meaning != ColorMeaning::OwnedFinalDisplayEncodedSrgb
        {
            self.retired.set(true);
            return Err(refusal(BridgeError::UnverifiedSource));
        }
        let (plan, ticket) = match choice {
            Choice::Off => (OFF, None),
            Choice::ReferenceCopy => (
                COPY,
                Some(self.output.ok_or(refusal(BridgeError::CopyUnavailable))?),
            ),
            Choice::LdrGain => match self.gain_route {
                GainRoute::Identity => (OFF, None),
                GainRoute::Active => (
                    GAIN,
                    Some(self.output.ok_or(refusal(BridgeError::GainUnavailable))?),
                ),
                GainRoute::Unavailable => return Err(refusal(BridgeError::GainUnavailable)),
            },
        };
        self.last_attempt = Some(frame.submission);
        let retired = &self.retired;
        let mut unwind = UnwindLatch {
            retired,
            armed: true,
        };
        let result = (|| {
            // Even OFF must not re-label this generation's private optional
            // destination as the host's current original. The graph checks
            // whole-resource aliasing for active ports too.
            if let (Some(arena), Some(output)) = (self.arena, self.output) {
                let view = arena.view(output).map_err(|e| refusal(e.into()))?;
                let NativeView::Texture { texture, .. } = view.native else {
                    return Err(refusal(BridgeError::WrongReceipt));
                };
                if same(texture, frame.texture).map_err(refusal)? {
                    return Err(refusal(BridgeError::PrivateInputAlias));
                }
            }
            let original = NativeBinding {
                id: ORIGINAL,
                declared_backing: Some(BACKING),
                source: Source::Input {
                    texture: frame.texture,
                    srv: frame.srv,
                    producer_epoch: self.epoch,
                    producer_submission: frame.submission.get(),
                },
            };
            let mut bindings = [original; 2];
            if let Some(ticket) = ticket {
                bindings[1] = NativeBinding {
                    id: OUTPUT,
                    declared_backing: None,
                    source: Source::Arena { ticket },
                };
            }
            let count = if ticket.is_some() { 2 } else { 1 };
            let receipt = unsafe {
                self.graph.execute_frame(
                    plan,
                    self.epoch,
                    frame.submission.get(),
                    if ticket.is_some() { self.arena } else { None },
                    &bindings[..count],
                )
            }
            .map_err(|e| refusal(BridgeError::Graph(e)))?;
            let logical = receipt.logical();
            let origin = if ticket.is_some() {
                ExportOrigin::DeclaredWrite
            } else {
                ExportOrigin::OriginalInput
            };
            let export = receipt
                .exports()
                .next()
                .ok_or(refusal(BridgeError::WrongReceipt))?;
            if logical.epoch() != self.epoch
                || logical.submission() != frame.submission.get()
                || logical.plan() != plan
                || logical.bypass() != ticket.is_none()
                || receipt.exports().len() != 1
                || export.receipt().origin() != origin
                || same(export.texture(), frame.texture).map_err(refusal)? != ticket.is_none()
            {
                return Err(refusal(BridgeError::WrongReceipt));
            }
            // Native graph has already ended its scoped guard. The owner
            // separately performs its actual submission; query health even
            // when the consumer reports failure.
            let value = consume(receipt);
            let device_error = unsafe { self.device.GetDeviceRemovedReason() }
                .err()
                .map(|e| e.code().0);
            match (value, device_error) {
                (Err(error), device_error) => Err(FrameError::ConsumerFailed {
                    error,
                    device_error,
                }),
                (Ok(_), Some(code)) => Err(FrameError::DeviceAfterConsumer(code)),
                (Ok(value), None) => Ok(value),
            }
        })();
        unwind.armed = false;
        if result.is_err() {
            retired.set(true);
        }
        result
    }
}
