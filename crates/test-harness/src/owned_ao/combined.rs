//! One checked, owned G02 -> G01 graph and one RuntimeOwner ACK. No borrowed
//! game data, no HUD, no separate effect peer or intermediate consumer ACK.
use super::*;
use crate::owned_exposure::ExposureProgram;

const AO_ONLY: PlanId = PlanId(1);
const AUTO_COLD: PlanId = PlanId(2);
const AUTO_WARM: PlanId = PlanId(3);
const BOTH_COLD: PlanId = PlanId(4);
const BOTH_WARM: PlanId = PlanId(5);
const PLANS: [PlanId; 6] = [OFF, AO_ONLY, AUTO_COLD, AUTO_WARM, BOTH_COLD, BOTH_WARM];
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
    domain: Domain::ExposureMeter,
    ..HDR
};
const DISPLAY: Shape = Shape {
    format: Format::Rgba8Unorm,
    domain: Domain::DisplayEncodedSrgb,
    ..HDR
};
const EXTRA: [Resource; 7] = [
    resource(13, HIST, Storage::Retained),
    resource(14, METER, Storage::PreviousHistory { backing: 114 }),
    resource(15, METER, Storage::NextHistory),
    resource(16, HIST, Storage::Retained),
    resource(17, METER, Storage::PreviousHistory { backing: 117 }),
    resource(18, METER, Storage::NextHistory),
    resource(19, DISPLAY, Storage::Retained),
];
const METERS: [HistoryLink; 2] = [
    HistoryLink {
        key: HistoryKey(4),
        previous: ResourceId(14),
        next: ResourceId(15),
    },
    HistoryLink {
        key: HistoryKey(5),
        previous: ResourceId(17),
        next: ResourceId(18),
    },
];
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Stream {
    Original,
    Ao,
}
impl Stream {
    fn ids(self) -> (u16, u16, u16, u16) {
        // HDR source, histogram, prior meter, next meter. Distinct lineage
        // keys even though both streams use the same physical format/extent.
        match self {
            Self::Original => (0, 13, 14, 15),
            Self::Ao => (9, 16, 17, 18),
        }
    }
    fn physical(self) -> (usize, [usize; 2]) {
        match self {
            Self::Original => (8, [9, 10]),
            Self::Ao => (11, [12, 13]),
        }
    }
}
fn stream(which: PlanId) -> Option<Stream> {
    match which {
        AUTO_COLD | AUTO_WARM => Some(Stream::Original),
        BOTH_COLD | BOTH_WARM => Some(Stream::Ao),
        _ => None,
    }
}
fn has_ao(which: PlanId) -> bool {
    matches!(which, AO_ONLY | BOTH_COLD | BOTH_WARM)
}
fn warm(which: PlanId) -> bool {
    matches!(which, AUTO_WARM | BOTH_WARM)
}

fn checked_plan(which: PlanId) -> Result<CheckedExecutionPlan, Error> {
    if !PLANS.contains(&which) {
        return Err(Error::Plan);
    }
    let v = Variant::new(which.0).ok_or(Error::Plan)?;
    let active = Variants::only(v);
    let decl: [Resource; 20] = std::array::from_fn(|i| {
        if i < DECL.len() {
            DECL[i]
        } else {
            EXTRA[i - DECL.len()]
        }
    });
    let history: [HistoryLink; 5] = std::array::from_fn(|i| {
        if i < HISTORY.len() {
            HISTORY[i]
        } else {
            METERS[i - HISTORY.len()]
        }
    });
    let geometry = [port(3, NORMAL), port(4, MOTION), port(2, DEPTH)];
    let gather_r = [port(2, DEPTH), port(3, NORMAL)];
    let gather_w = [port(5, AO), port(6, POSITION)];
    let resolve_r = [port(5, AO), port(6, POSITION), port(3, NORMAL)];
    let resolve_w = [port(7, AO), port(8, DIAG)];
    let ao_r = [port(0, HDR), port(1, AMBIENT), port(7, AO)];
    let ao_w = [port(9, HDR)];
    let (source, hist, prior, meter) = stream(which).unwrap_or(Stream::Original).ids();
    let hist_r = [port(source, HDR)];
    let hist_w = [port(hist, HIST)];
    let meter_r = [port(hist, HIST), port(prior, METER)];
    let meter_w = [port(meter, METER)];
    let preview_r = [port(source, HDR), port(meter, METER)];
    let preview_w = [port(19, DISPLAY)];
    let mut passes = Vec::with_capacity(7);
    if has_ao(which) {
        passes.extend([
            Pass {
                id: PassId(10),
                name: "actual analytic geometry",
                reads: &[],
                writes: &geometry,
                after: &[],
                variants: active,
            },
            Pass {
                id: PassId(20),
                name: "metric AO gather",
                reads: &gather_r,
                writes: &gather_w,
                after: &[],
                variants: active,
            },
            Pass {
                id: PassId(30),
                name: "AO cold resolve",
                reads: &resolve_r,
                writes: &resolve_w,
                after: &[],
                variants: active,
            },
            Pass {
                id: PassId(40),
                name: "actual owned ambient HDR",
                reads: &ao_r,
                writes: &ao_w,
                after: &[],
                variants: active,
            },
        ]);
    }
    if stream(which).is_some() {
        passes.extend([
            Pass {
                id: PassId(50),
                name: "exact current HDR histogram",
                reads: &hist_r,
                writes: &hist_w,
                after: &[],
                variants: active,
            },
            Pass {
                id: PassId(if warm(which) { 61 } else { 60 }),
                name: "exact same-stream exposure resolve",
                reads: &meter_r[..if warm(which) { 2 } else { 1 }],
                writes: &meter_w,
                after: &[],
                variants: active,
            },
            Pass {
                id: PassId(70),
                name: "exact current HDR SDR preview",
                reads: &preview_r,
                writes: &preview_w,
                after: &[],
                variants: active,
            },
        ]);
    }
    let (mode, export): (_, &[_]) = match which {
        OFF => (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &[ResourceId(0)],
        ),
        AO_ONLY => (Mode::Execute, &[ResourceId(9)]),
        _ => (Mode::Execute, &[ResourceId(19)]),
    };
    let compiled = compile(&decl, &passes, export, v).map_err(|_| Error::Plan)?;
    CheckedExecutionPlan::new(
        which,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports: export,
            history: &history,
            variant: v,
        },
        &compiled,
    )
    .map_err(|_| Error::Plan)
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MeterMode {
    Cold,
    Warm,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Route {
    Original,
    Ao { strength: f32 },
    Auto { meter: MeterMode },
    AoAuto { strength: f32, meter: MeterMode },
}
impl Route {
    fn plan(self) -> PlanId {
        match self {
            Self::Original => OFF,
            Self::Ao { .. } => AO_ONLY,
            Self::Auto {
                meter: MeterMode::Cold,
            } => AUTO_COLD,
            Self::Auto {
                meter: MeterMode::Warm,
            } => AUTO_WARM,
            Self::AoAuto {
                meter: MeterMode::Cold,
                ..
            } => BOTH_COLD,
            Self::AoAuto {
                meter: MeterMode::Warm,
                ..
            } => BOTH_WARM,
        }
    }
    pub fn ao_strength(self) -> Option<f32> {
        match self {
            Self::Ao { strength } | Self::AoAuto { strength, .. } => Some(strength),
            _ => None,
        }
    }
    pub fn meter(self) -> Option<MeterMode> {
        match self {
            Self::Auto { meter } | Self::AoAuto { meter, .. } => Some(meter),
            _ => None,
        }
    }
}
/// The exclusive standalone owner decides which actual current producer and
/// consumer it supplies for this frame. This is not a preset, remote command,
/// hardware capability assertion or external/game input authorization.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedFrameOffer {
    Complete,
    WithoutAmbientProducer,
    WithoutDisplayConsumer,
    OriginalOnly,
}
impl OwnedFrameOffer {
    fn has_ambient(self) -> bool {
        matches!(self, Self::Complete | Self::WithoutDisplayConsumer)
    }
    fn has_display(self) -> bool {
        matches!(self, Self::Complete | Self::WithoutAmbientProducer)
    }
}
/// An otherwise active request could not run because its exact current
/// owned-frame producer or output consumer was not offered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedUnavailableReason {
    AmbientProducerAbsentThisFrame,
    DisplayConsumerAbsentThisFrame,
}
#[derive(Clone, Copy)]
struct CurrentInput<'a> {
    input: &'a Input,
    pixels: &'a [[f32; 4]],
}
struct CurrentOffer<'a> {
    original: CurrentInput<'a>,
    ambient: Option<CurrentInput<'a>>,
    display: Option<&'a ID3D11Texture2D>,
}
struct Selection {
    route: Route,
    ao_unavailable: Option<OwnedUnavailableReason>,
    g01_unavailable: Option<OwnedUnavailableReason>,
}
#[derive(Clone, Copy)]
struct PreviousMeter {
    stream: Stream,
    strength_bits: Option<u32>,
    frame: u64,
    index: usize,
}
fn select(
    p: &Preset,
    frame: u64,
    prior: Option<PreviousMeter>,
    offer: &CurrentOffer<'_>,
) -> Result<Selection, Error> {
    // Both independent v2 gates before *any* producer/native step: an absent
    // producer/consumer must never turn malformed or unsupported intent into
    // a successful fallback.
    let ao = owned_intent::ao(p).map_err(Error::Intent)?;
    let auto = owned_intent::auto_exposure(p).map_err(Error::ExposureIntent)?;
    let (strength, ao_unavailable) = match ao {
        AoRoute::Original => (None, None),
        AoRoute::Active { .. } if offer.ambient.is_none() => (
            None,
            Some(OwnedUnavailableReason::AmbientProducerAbsentThisFrame),
        ),
        AoRoute::Active { strength } => (Some(strength), None),
    };
    let g01_unavailable = (auto == owned_intent::ExposureRoute::Auto && offer.display.is_none())
        .then_some(OwnedUnavailableReason::DisplayConsumerAbsentThisFrame);
    let route = if auto == owned_intent::ExposureRoute::Original || g01_unavailable.is_some() {
        strength.map_or(Route::Original, |strength| Route::Ao { strength })
    } else {
        let source = if strength.is_some() {
            Stream::Ao
        } else {
            Stream::Original
        };
        let meter = if prior.is_some_and(|p| {
            p.stream == source
                && p.frame.checked_add(1) == Some(frame)
                && p.strength_bits == strength.map(f32::to_bits)
        }) {
            MeterMode::Warm
        } else {
            MeterMode::Cold
        };
        strength.map_or(Route::Auto { meter }, |strength| Route::AoAuto {
            strength,
            meter,
        })
    };
    Ok(Selection {
        route,
        ao_unavailable,
        g01_unavailable,
    })
}

struct Palette {
    original: Box<[[f32; 4]]>,
    ambient: Box<[[f32; 4]]>,
}
impl Palette {
    fn new(scale: f32) -> Self {
        // Existing connected analytic AO histogram-boundary chart, with
        // explicit synthetic luminance changes to exercise real adaptation.
        let base = 0.52847f32 * scale;
        let light = 0.3f32 * scale;
        Self {
            original: vec![[base, base, base, 0.7]; PIXELS].into_boxed_slice(),
            ambient: vec![[light, light, light, 0.]; PIXELS].into_boxed_slice(),
        }
    }
}
pub struct Setup {
    device: ID3D11Device,
    epoch: GraphEpoch,
    arena: OwnedResources,
    tickets: [Ticket; 15],
    original: Input,
    ambient: Input,
    hdr_consumer: ID3D11Texture2D,
    sdr_consumer: ID3D11Texture2D,
    ao: Program,
    exposure: ExposureProgram,
    palettes: [Palette; 3],
}
impl Setup {
    fn current_offer(&self, frame: u64, selected: OwnedFrameOffer) -> CurrentOffer<'_> {
        let palette = &self.palettes[((frame - 1) % 3) as usize];
        CurrentOffer {
            original: CurrentInput {
                input: &self.original,
                pixels: &palette.original,
            },
            ambient: selected.has_ambient().then_some(CurrentInput {
                input: &self.ambient,
                pixels: &palette.ambient,
            }),
            display: selected.has_display().then_some(&self.sdr_consumer),
        }
    }

    /// # Safety
    /// Actual standalone owner-thread device and explicitly trusted offline
    /// developer AO bundle. No other owner, imported backing or external input.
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
        let ao = Program::new(device, bundle)?;
        let exposure =
            unsafe { ExposureProgram::prepare(device) }.map_err(Error::ExposureProgram)?;
        let mut arena =
            unsafe { OwnedResources::new(device, NonZeroU64::new(1_000_000).unwrap()) }?;
        let meter = ResourceDesc::Texture {
            width: 1,
            height: 1,
            format: TextureFormat::Rgba32Float,
            role: TextureRole::Storage,
        };
        let display = ResourceDesc::Texture {
            width: W,
            height: H,
            format: TextureFormat::Rgba8Unorm,
            role: TextureRole::Color,
        };
        let mut descriptors = ao_descriptors().to_vec();
        // Truly distinct original/AO meter and histogram native backings.
        descriptors.extend([
            ResourceDesc::LuminanceHistogram,
            meter,
            meter,
            ResourceDesc::LuminanceHistogram,
            meter,
            meter,
            display,
        ]);
        let Configured::Allocated(set) = arena.configure(&descriptors)? else {
            return Err(Error::Plan);
        };
        let mut tickets = [arena.ticket(set, 0)?; 15];
        for (i, t) in tickets.iter_mut().enumerate() {
            *t = arena.ticket(set, i)?;
        }
        let epoch = GraphEpoch {
            device_owner: owner,
            device_generation: generation,
            resource_generation: set.generation(),
        };
        let palettes = [Palette::new(1.), Palette::new(0.5), Palette::new(2.)];
        let original = Input::new(device, palettes[0].original[0])?;
        let ambient = Input::new(device, palettes[0].ambient[0])?;
        let hdr_consumer = f4_texture(device, None)?;
        let mut sdr_consumer = None;
        native(unsafe {
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: W,
                    Height: H,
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
                Some(&mut sdr_consumer),
            )
        })?;
        let sdr_consumer = object(sdr_consumer)?;
        let resources = [
            &original.texture,
            &ambient.texture,
            &hdr_consumer,
            &sdr_consumer,
        ];
        for (i, a) in resources.iter().enumerate() {
            for b in &resources[..i] {
                if same(*a, *b)? {
                    return Err(Error::Foreign);
                }
            }
        }
        Ok(Self {
            device: device.clone(),
            epoch,
            arena,
            tickets,
            original,
            ambient,
            hdr_consumer,
            sdr_consumer,
            ao,
            exposure,
            palettes,
        })
    }
    /// # Safety
    /// One exclusive serialized immediate owner context on the same live
    /// device. No independent private resource use for the whole Lab lease;
    /// no alias/interleaved native mutations during actual graph/consumer work.
    pub unsafe fn attach<'a>(
        &'a mut self,
        context: &'a ID3D11DeviceContext,
    ) -> Result<Lab<'a>, Error> {
        if !same(&self.device, &native(unsafe { context.GetDevice() })?)? {
            return Err(Error::Foreign);
        }
        let mut recipes = Vec::with_capacity(24);
        for id in PLANS {
            if has_ao(id) {
                recipes.extend(self.ao.recipes_for(id));
            }
            if stream(id).is_some() {
                recipes.extend(self.exposure.recipes_for(
                    id,
                    [
                        PassId(50),
                        PassId(if warm(id) { 61 } else { 60 }),
                        PassId(70),
                    ],
                    warm(id),
                ));
            }
        }
        let plans = PLANS
            .into_iter()
            .map(checked_plan)
            .collect::<Result<Vec<_>, _>>()?;
        let graph = unsafe { GraphExecutor::attach_mixed(context, self.epoch, plans, &recipes) }?;
        Ok(Lab {
            setup: self,
            context,
            graph,
            last: None,
            session: None,
            runtime_session: None,
            previous: None,
            poisoned: false,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Submission {
    frame: u64,
    revision: u64,
    route: Route,
    ao_unavailable: Option<OwnedUnavailableReason>,
    g01_unavailable: Option<OwnedUnavailableReason>,
}
impl Submission {
    pub fn frame(self) -> u64 {
        self.frame
    }
    pub fn revision(self) -> u64 {
        self.revision
    }
    pub fn route(self) -> Route {
        self.route
    }
    pub const fn ao_unavailable(self) -> Option<OwnedUnavailableReason> {
        self.ao_unavailable
    }
    pub const fn g01_unavailable(self) -> Option<OwnedUnavailableReason> {
        self.g01_unavailable
    }
}
pub struct Lab<'a> {
    setup: &'a Setup,
    context: &'a ID3D11DeviceContext,
    graph: GraphExecutor<'a>,
    last: Option<Submission>,
    session: Option<SessionTicket>,
    runtime_session: Option<SessionId>,
    previous: Option<PreviousMeter>,
    poisoned: bool,
}
impl Lab<'_> {
    pub fn counts(&self) -> (u64, u64) {
        (self.graph.issued_dispatches(), self.graph.issued_draws())
    }
    pub fn latest(&self) -> Option<Submission> {
        self.last
    }
    pub fn bundle_manifest_sha256(&self) -> &str {
        &self.setup.ao.manifest_sha256
    }
    pub fn submit_frame(&mut self, runtime: &mut RuntimeOwner) -> Result<Submission, Error> {
        self.submit_frame_with_owned_offer(runtime, OwnedFrameOffer::Complete)
    }

    /// Only the exclusive owned laboratory caller supplies this frame offer.
    /// Omitted current inputs/outputs are not written/read as effect inputs,
    /// even if older backing exists in the fixed setup. No native failure is
    /// downgraded or retried. The requested preset remains unchanged.
    pub fn submit_frame_with_owned_offer(
        &mut self,
        runtime: &mut RuntimeOwner,
        offer: OwnedFrameOffer,
    ) -> Result<Submission, Error> {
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
        if let Err(why) = runtime.submit_frame(|p| {
            submitted = Some(self.render(frame, p, offer)?);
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
        let (selection, previous) = submitted.expect("actual checked callback and consumer");
        let receipt = Submission {
            frame,
            revision: runtime.revision(),
            route: selection.route,
            ao_unavailable: selection.ao_unavailable,
            g01_unavailable: selection.g01_unavailable,
        };
        self.runtime_session = Some(runtime.session());
        self.last = Some(receipt);
        // Only after this exact owner callback, actual distinct consumer and
        // RuntimeOwner acceptance may a meter become the next warm authority.
        self.previous = previous;
        Ok(receipt)
    }
    fn render(
        &mut self,
        frame: u64,
        preset: &Preset,
        selected: OwnedFrameOffer,
    ) -> Result<(Selection, Option<PreviousMeter>), Error> {
        let s = self.setup;
        let offer = s.current_offer(frame, selected);
        let selection = select(preset, frame, self.previous, &offer)?;
        let route = selection.route;
        let which = route.plan();
        // Availability is a healthy owner preflight, not a way to recover
        // from failed native work. Preserve the original full-offer path.
        if selection.ao_unavailable.is_some() || selection.g01_unavailable.is_some() {
            native(unsafe { s.device.GetDeviceRemovedReason() })?;
        }
        let strength = route.ao_strength();
        let active_ambient = if strength.is_some() {
            Some(offer.ambient.ok_or(Error::Receipt)?)
        } else {
            None
        };
        let wire = strength
            .map(|v| {
                make_frame(s.epoch, frame, v)?
                    .march_constants()
                    .map_err(|_| Error::Geometry)
            })
            .transpose()?;
        let stream = stream(which);
        let active_display = if stream.is_some() {
            Some(offer.display.ok_or(Error::Receipt)?)
        } else {
            None
        };
        let meter = stream
            .map(|stream| {
                let (_, pair) = stream.physical();
                let index = if warm(which) {
                    let prior = self.previous.ok_or(Error::Receipt)?;
                    if prior.index == pair[0] {
                        pair[1]
                    } else if prior.index == pair[1] {
                        pair[0]
                    } else {
                        return Err(Error::Receipt);
                    }
                } else {
                    pair[0]
                };
                Ok(PreviousMeter {
                    stream,
                    strength_bits: strength.map(f32::to_bits),
                    frame,
                    index,
                })
            })
            .transpose()?;
        let before = self.counts();
        self.poisoned = true;
        // A changed lineage/strength never consumes the old meter. AO itself
        // is always cold; do NOT invalidate the same accepted G01 warm stream.
        if stream.is_some() && !warm(which) {
            self.graph.invalidate_history()?;
        }
        unsafe {
            self.context.UpdateSubresource(
                &offer.original.input.texture,
                0,
                None,
                offer.original.pixels.as_ptr().cast(),
                W * 16,
                0,
            );
            if let (Some(wire), Some(ambient)) = (wire, active_ambient) {
                self.context.UpdateSubresource(
                    &ambient.input.texture,
                    0,
                    None,
                    ambient.pixels.as_ptr().cast(),
                    W * 16,
                    0,
                );
                self.context.UpdateSubresource(
                    s.ao.gather_cb[0].as_ref().ok_or(Error::Plan)?,
                    0,
                    None,
                    wire.as_ptr().cast(),
                    0,
                    0,
                );
            }
        }
        native(unsafe { s.device.GetDeviceRemovedReason() })?;
        let original = offer.original.input.binding(0, s.epoch, frame);
        let mut bindings = [original; 20];
        let planned = self.graph.plan(which).ok_or(Error::Plan)?.resources();
        let n = planned.len();
        if n > bindings.len() {
            return Err(Error::Plan);
        }
        for (slot, p) in bindings.iter_mut().zip(planned) {
            let id = p.resource.id.0;
            let (index, backing) = match id {
                0 => {
                    *slot = original;
                    continue;
                }
                1 => {
                    *slot = active_ambient
                        .ok_or(Error::Receipt)?
                        .input
                        .binding(1, s.epoch, frame);
                    continue;
                }
                2..=9 => (usize::from(id - 2), None),
                13 => (8, None),
                16 => (11, None),
                14 | 17 => (
                    self.previous.ok_or(Error::Receipt)?.index,
                    Some(100 + u64::from(id)),
                ),
                15 | 18 => (meter.ok_or(Error::Receipt)?.index, None),
                19 => (14, None),
                _ => return Err(Error::Plan),
            };
            *slot = NativeBinding {
                id: ResourceId(id),
                declared_backing: backing,
                source: Source::Arena {
                    ticket: s.tickets[index],
                },
            };
        }
        let (expected, target, format) = if which == OFF {
            (
                &s.original.texture,
                &s.hdr_consumer,
                DXGI_FORMAT_R32G32B32A32_FLOAT,
            )
        } else {
            let index = if stream.is_some() { 14 } else { 7 };
            let NativeView::Texture { texture, .. } = s.arena.view(s.tickets[index])?.native else {
                return Err(Error::Plan);
            };
            if stream.is_some() {
                (
                    texture,
                    active_display.ok_or(Error::Receipt)?,
                    DXGI_FORMAT_R8G8B8A8_UNORM,
                )
            } else {
                (texture, &s.hdr_consumer, DXGI_FORMAT_R32G32B32A32_FLOAT)
            }
        };
        let owner = {
            let receipt = unsafe {
                self.graph.execute_frame(
                    which,
                    s.epoch,
                    frame,
                    (which != OFF).then_some(&s.arena),
                    &bindings[..n],
                )
            }?;
            consume(
                &receipt,
                Consumer {
                    device: &s.device,
                    context: self.context,
                    epoch: s.epoch,
                    plan: which,
                    frame,
                    session: self.session,
                    bypass: which == OFF,
                    expected,
                    target,
                    original: &s.original.texture,
                    ambient: &s.ambient.texture,
                    format,
                },
            )?
        };
        let ao = u64::from(strength.is_some());
        let g01 = u64::from(stream.is_some());
        if self.counts()
            != (
                before
                    .0
                    .checked_add(3 * ao + 2 * g01)
                    .ok_or(Error::Capacity)?,
                before.1.checked_add(ao + g01).ok_or(Error::Capacity)?,
            )
        {
            return Err(Error::Receipt);
        }
        self.session = Some(owner);
        self.poisoned = false;
        Ok((selection, meter))
    }
}

/// Diagnostic readback from the latest actual accepted owner only. Different
/// output formats stay distinct; a scene-linear F4 is never retagged as SDR.
pub enum Pixels {
    Linear(Vec<[f32; 4]>),
    Encoded(Vec<[u8; 4]>),
}
pub struct Capture {
    receipt: Submission,
    pixels: Pixels,
    depth: Option<Vec<f32>>,
    /// Actual current native HDR before G01, physical bins and meter.
    exposure: Option<ExposureCapture>,
}
pub struct ExposureCapture {
    hdr: Vec<[f32; 4]>,
    bins: [u32; 256],
    meter: [f32; 4],
}
impl Capture {
    pub fn receipt(&self) -> Submission {
        self.receipt
    }
    pub fn pixels(&self) -> &Pixels {
        &self.pixels
    }
    pub fn depth(&self) -> Option<&[f32]> {
        self.depth.as_deref()
    }
    pub fn exposure(&self) -> Option<&ExposureCapture> {
        self.exposure.as_ref()
    }
}
impl ExposureCapture {
    pub fn hdr(&self) -> &[[f32; 4]] {
        &self.hdr
    }
    pub fn bins(&self) -> &[u32; 256] {
        &self.bins
    }
    pub fn meter(&self) -> [f32; 4] {
        self.meter
    }
}
fn texture_at(s: &Setup, index: usize) -> Result<&ID3D11Texture2D, Error> {
    match s.arena.view(s.tickets[index])?.native {
        NativeView::Texture { texture, .. } | NativeView::Depth { texture, .. } => Ok(texture),
        _ => Err(Error::Plan),
    }
}
fn read_bins(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    buffer: &ID3D11Buffer,
) -> Result<[u32; 256], Error> {
    let mut desc = D3D11_BUFFER_DESC::default();
    unsafe {
        buffer.GetDesc(&mut desc);
    }
    if desc.ByteWidth != 1024
        || desc.Usage != D3D11_USAGE_DEFAULT
        || desc.MiscFlags != 0
        || desc.StructureByteStride != 0
    {
        return Err(Error::Receipt);
    }
    let mut stage = None;
    native(unsafe {
        device.CreateBuffer(
            &D3D11_BUFFER_DESC {
                ByteWidth: 1024,
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut stage),
        )
    })?;
    let staging = object(stage)?;
    let mut data = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context.CopyResource(&staging, buffer);
    }
    native(unsafe { context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut data)) })?;
    struct Unmap<'a>(&'a ID3D11DeviceContext, &'a ID3D11Buffer);
    impl Drop for Unmap<'_> {
        fn drop(&mut self) {
            unsafe {
                self.0.Unmap(self.1, 0);
            }
        }
    }
    let _guard = Unmap(context, &staging);
    if data.pData.is_null() {
        return Err(Error::Receipt);
    }
    let mut bins = [0u32; 256];
    unsafe {
        std::ptr::copy_nonoverlapping(data.pData.cast::<u8>(), bins.as_mut_ptr().cast(), 1024);
    }
    native(unsafe { device.GetDeviceRemovedReason() })?;
    Ok(bins)
}
impl Lab<'_> {
    /// Diagnostic-only, may allocate/block. Ordinary live submissions never
    /// call this function. Inactive histories are not exposed as fresh data.
    pub fn readback(&self) -> Result<Capture, Error> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        let receipt = self.last.ok_or(Error::Receipt)?;
        let s = self.setup;
        let (d, c) = (&s.device, self.context);
        let read4 =
            |t: &ID3D11Texture2D| capture::read::<4>(d, c, t, DXGI_FORMAT_R32G32B32A32_FLOAT);
        let depth = if receipt.route.ao_strength().is_some() {
            Some(
                capture::read::<1>(d, c, texture_at(s, 0)?, DXGI_FORMAT_R32_TYPELESS)?
                    .into_iter()
                    .map(|p| p[0])
                    .collect(),
            )
        } else {
            None
        };
        let (pixels, exposure) = if receipt.route.meter().is_some() {
            let prior = self.previous.ok_or(Error::Receipt)?;
            if prior.frame != receipt.frame
                || prior.stream != stream(receipt.route.plan()).ok_or(Error::Receipt)?
                || prior.strength_bits != receipt.route.ao_strength().map(f32::to_bits)
            {
                return Err(Error::Receipt);
            }
            let hdr = if prior.stream == Stream::Ao {
                read4(texture_at(s, 7)?)?
            } else {
                read4(&s.original.texture)?
            };
            let (hist, pair) = prior.stream.physical();
            if !pair.contains(&prior.index) {
                return Err(Error::Receipt);
            }
            let NativeView::LuminanceHistogram { buffer, .. } =
                s.arena.view(s.tickets[hist])?.native
            else {
                return Err(Error::Plan);
            };
            let bins = read_bins(d, c, buffer)?;
            let raw = capture::read_bytes(
                d,
                c,
                texture_at(s, prior.index)?,
                DXGI_FORMAT_R32G32B32A32_FLOAT,
                [1, 1],
            )?;
            let meter = std::array::from_fn(|i| {
                f32::from_le_bytes(raw[i * 4..i * 4 + 4].try_into().unwrap())
            });
            let output =
                capture::read_bytes(d, c, &s.sdr_consumer, DXGI_FORMAT_R8G8B8A8_UNORM, [W, H])?;
            (
                Pixels::Encoded(output.as_chunks::<4>().0.to_vec()),
                Some(ExposureCapture { hdr, bins, meter }),
            )
        } else {
            (Pixels::Linear(read4(&s.hdr_consumer)?), None)
        };
        Ok(Capture {
            receipt,
            pixels,
            depth,
            exposure,
        })
    }
}
