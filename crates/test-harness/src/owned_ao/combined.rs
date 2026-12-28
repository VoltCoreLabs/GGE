//! One checked, owned G02 -> G01 graph and one RuntimeOwner ACK. No borrowed
//! game data, no HUD, no separate effect peer or intermediate consumer ACK.
mod profile;
pub use profile::{
    CombinedProfileProgress, CombinedProfileReport, CombinedProfileRow, MAX_COMBINED_PROFILE_FRAMES,
};

use super::*;
use crate::owned_exposure::ExposureProgram;
use gge_gfx_d3d11::{
    graph_scratch::Writer,
    graph_storage::{GraphStorageArena, GraphStorageFamily, StorageError, StorageVariant},
};

const AO_ONLY: PlanId = PlanId(1);
const AUTO_COLD: PlanId = PlanId(2);
const AUTO_WARM: PlanId = PlanId(3);
const BOTH_COLD: PlanId = PlanId(4);
const BOTH_WARM: PlanId = PlanId(5);
const PLANS: [PlanId; 6] = [OFF, AO_ONLY, AUTO_COLD, AUTO_WARM, BOTH_COLD, BOTH_WARM];
const ARENA_ALLOCATIONS: usize = 15;
const ARENA_LOGICAL_BYTES: u64 = W as u64 * H as u64 * (4 + 7 * 16 + 4) + 2 * 1024 + 4 * 16;
// Meter resolve (60/61) writes only the explicit NextHistory extra.
const AO_WRITERS: [(PassId, Writer); 4] = [
    (PassId(10), Writer::Fullscreen),
    (PassId(20), Writer::Compute),
    (PassId(30), Writer::Compute),
    (PassId(40), Writer::Compute),
];
const AUTO_WRITERS: [(PassId, Writer); 2] = [
    (PassId(50), Writer::Compute),
    (PassId(70), Writer::Fullscreen),
];
const BOTH_WRITERS: [(PassId, Writer); 6] = [
    AO_WRITERS[0],
    AO_WRITERS[1],
    AO_WRITERS[2],
    AO_WRITERS[3],
    AUTO_WRITERS[0],
    AUTO_WRITERS[1],
];
fn storage_error(error: StorageError) -> Error {
    match error {
        StorageError::Arena(error) => Error::Arena(error),
        _ => Error::Plan,
    }
}
fn writers(which: PlanId) -> Result<&'static [(PassId, Writer)], Error> {
    match which {
        OFF => Ok(&[]),
        AO_ONLY => Ok(&AO_WRITERS),
        AUTO_COLD | AUTO_WARM => Ok(&AUTO_WRITERS),
        BOTH_COLD | BOTH_WARM => Ok(&BOTH_WRITERS),
        _ => Err(Error::Plan),
    }
}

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
    fn histogram(self) -> ResourceId {
        ResourceId(self.ids().1)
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
        let r = if i < DECL.len() {
            DECL[i]
        } else {
            EXTRA[i - DECL.len()]
        };
        // Only the two actual gather outputs are transient here. They are
        // fully consumed by the cold resolve and never exported, read back
        // or lent as a previous/next history resource.
        if matches!(r.id.0, 5 | 6) {
            Resource {
                storage: Storage::Transient,
                ..r
            }
        } else {
            r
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
    ticket: Ticket,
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
// Extras are independently allocated physical backing only. Their actual
// previous/next authority remains the selected checked plan, current epoch
// and previously accepted stream-local meter receipt.
#[derive(Clone, Copy)]
struct HistoryTickets {
    depth: Ticket,
    normal: Ticket,
    resolved_ao: Ticket,
    original_meters: [Ticket; 2],
    ao_meters: [Ticket; 2],
}
impl HistoryTickets {
    fn new(arena: &GraphStorageArena) -> Result<Self, Error> {
        let extra = |index| arena.extra_ticket(index).map_err(storage_error);
        Ok(Self {
            depth: extra(0)?,
            normal: extra(1)?,
            resolved_ao: extra(2)?,
            original_meters: [extra(3)?, extra(4)?],
            ao_meters: [extra(5)?, extra(6)?],
        })
    }

    fn meters(self, stream: Stream) -> [Ticket; 2] {
        match stream {
            Stream::Original => self.original_meters,
            Stream::Ao => self.ao_meters,
        }
    }
}

fn qualify_storage(arena: &GraphStorageArena, history: HistoryTickets) -> Result<(), Error> {
    let plan = |id| {
        arena
            .plans()
            .iter()
            .find(|plan| plan.id() == id)
            .ok_or(Error::Plan)
    };
    let ao = plan(AO_ONLY)?;
    let auto = plan(AUTO_COLD)?;
    let both = plan(BOTH_COLD)?;
    let scratch = |plan, id| {
        arena
            .scratch_ticket(plan, ResourceId(id))
            .map_err(storage_error)
    };
    let retained = |plan, id| {
        arena
            .retained_ticket(plan, ResourceId(id))
            .map_err(storage_error)
    };
    let gather = [(5, scratch(ao, 5)?), (6, scratch(ao, 6)?)];
    let ao_output = [
        (4, retained(ao, 4)?),
        (8, retained(ao, 8)?),
        (9, retained(ao, 9)?),
    ];
    let original_hist = retained(auto, 13)?;
    let ao_hist = retained(both, 16)?;
    let display = retained(auto, 19)?;
    // OwnedResources independently checks all native backings are distinct
    // at allocation. These exact typed tickets prove the mapping accounts
    // for every one of those allocations without duplicate roles.
    let all = [
        gather[0].1,
        gather[1].1,
        ao_output[0].1,
        ao_output[1].1,
        ao_output[2].1,
        original_hist,
        ao_hist,
        display,
        history.depth,
        history.normal,
        history.resolved_ao,
        history.original_meters[0],
        history.original_meters[1],
        history.ao_meters[0],
        history.ao_meters[1],
    ];
    if all
        .iter()
        .enumerate()
        .any(|(i, ticket)| all[..i].contains(ticket))
    {
        return Err(Error::Plan);
    }
    // Same physical scratch/retained ticket across the real mutually
    // exclusive variants, and no authority at all for inactive IDs.
    for member in arena.plans() {
        let which = member.id();
        for (id, ticket) in gather {
            let resource = ResourceId(id);
            let expected = if has_ao(which) {
                Ok(ticket)
            } else {
                Err(StorageError::NotScratch(resource))
            };
            if arena.scratch_ticket(member, resource) != expected {
                return Err(Error::Plan);
            }
        }
        for (id, ticket) in ao_output {
            let resource = ResourceId(id);
            let expected = if has_ao(which) {
                Ok(ticket)
            } else {
                Err(StorageError::NotRetained(resource))
            };
            if arena.retained_ticket(member, resource) != expected {
                return Err(Error::Plan);
            }
        }
        for (id, ticket, active) in [
            (13, original_hist, stream(which) == Some(Stream::Original)),
            (16, ao_hist, stream(which) == Some(Stream::Ao)),
            (19, display, stream(which).is_some()),
        ] {
            let resource = ResourceId(id);
            let expected = if active {
                Ok(ticket)
            } else {
                Err(StorageError::NotRetained(resource))
            };
            if arena.retained_ticket(member, resource) != expected {
                return Err(Error::Plan);
            }
        }
    }
    let stats = arena.arena().stats();
    if !stats.active
        || stats.allocations != ARENA_ALLOCATIONS
        || stats.logical_bytes != ARENA_LOGICAL_BYTES
    {
        return Err(Error::Plan);
    }
    Ok(())
}

pub struct Setup {
    device: ID3D11Device,
    epoch: GraphEpoch,
    arena: GraphStorageArena,
    history: HistoryTickets,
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
        let plans = PLANS
            .into_iter()
            .map(checked_plan)
            .collect::<Result<Vec<_>, _>>()?;
        let variants = plans
            .iter()
            .map(|plan| {
                Ok(StorageVariant {
                    plan,
                    writers: writers(plan.id())?,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let meter = ResourceDesc::Texture {
            width: 1,
            height: 1,
            format: TextureFormat::Rgba32Float,
            role: TextureRole::Storage,
        };
        let [depth, normal, _, _, _, resolved_ao, ..] = ao_descriptors();
        let extras = [depth, normal, resolved_ao, meter, meter, meter, meter];
        let family = GraphStorageFamily::new(&variants, &extras).map_err(storage_error)?;
        if family.scratch_descriptors().len() != 2
            || family.retained_descriptors().len() != 6
            || family.logical_bytes() != ARENA_LOGICAL_BYTES
        {
            return Err(Error::Plan);
        }
        let arena = unsafe { family.allocate(device, NonZeroU64::new(1_000_000).unwrap()) }
            .map_err(storage_error)?;
        let history = HistoryTickets::new(&arena)?;
        qualify_storage(&arena, history)?;
        let epoch = GraphEpoch {
            device_owner: owner,
            device_generation: generation,
            resource_generation: arena.generation(),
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
            history,
            original,
            ambient,
            hdr_consumer,
            sdr_consumer,
            ao,
            exposure,
            palettes,
        })
    }
    fn require_current_generation(&self) -> Result<(), Error> {
        if self
            .arena
            .arena()
            .current()
            .is_none_or(|set| set.generation() != self.epoch.resource_generation)
        {
            return Err(Error::Arena(ArenaError::StaleTicket));
        }
        Ok(())
    }

    /// Retire the exact owned storage after the graph/consumer lease ended.
    /// A healthy bound-resource refusal keeps the exact current generation;
    /// successful retirement is terminal, even for an OFF-only reattach.
    /// # Safety
    /// Same actual exclusive canonical owning immediate context, no loan or
    /// independent owner mutations. No implicit unbind, flush or wait.
    pub unsafe fn retire_storage_checked(
        &mut self,
        context: &ID3D11DeviceContext,
    ) -> Result<Stats, CheckedRetireError> {
        unsafe { self.arena.retire_layout_unbound(context) }?;
        let stats = self.arena.arena().stats();
        if stats.active
            || stats.allocations != 0
            || stats.native_refs != 0
            || stats.logical_bytes != 0
            || !matches!(
                self.arena.arena().view(self.history.depth),
                Err(ArenaError::StaleTicket)
            )
            || !matches!(
                self.require_current_generation(),
                Err(Error::Arena(ArenaError::StaleTicket))
            )
        {
            return Err(CheckedRetireError::Arena(ArenaError::NativeMismatch));
        }
        Ok(stats)
    }

    /// # Safety
    /// One exclusive serialized immediate owner context on the same live
    /// device. No independent private resource use for the whole Lab lease;
    /// no alias/interleaved native mutations during actual graph/consumer work.
    pub unsafe fn attach<'a>(
        &'a mut self,
        context: &'a ID3D11DeviceContext,
    ) -> Result<Lab<'a>, Error> {
        self.require_current_generation()?;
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
        let graph = unsafe {
            GraphExecutor::attach_mixed(context, self.epoch, self.arena.plans().to_vec(), &recipes)
        }?;
        Ok(Lab {
            setup: self,
            context,
            profile: None,
            profile_started: false,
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
    profile: Option<profile::Capture<'a>>,
    profile_started: bool,
    graph: GraphExecutor<'a>,
    last: Option<Submission>,
    session: Option<SessionTicket>,
    runtime_session: Option<SessionId>,
    previous: Option<PreviousMeter>,
    poisoned: bool,
}
impl<'a> Lab<'a> {
    pub fn counts(&self) -> (u64, u64) {
        (self.graph.issued_dispatches(), self.graph.issued_draws())
    }
    pub fn arena_stats(&self) -> Stats {
        self.setup.arena.arena().stats()
    }
    pub fn latest(&self) -> Option<Submission> {
        self.last
    }
    pub fn bundle_manifest_sha256(&self) -> &str {
        &self.setup.ao.manifest_sha256
    }
    /// One explicit finite graph-only capture on the actual same owner,
    /// after its first accepted Original. No ordinary peer opens queries.
    pub fn start_combined_profile(
        &mut self,
        backend: gge_ipc::diagnostics::Backend,
        target: u8,
    ) -> Result<(), Error> {
        if self.poisoned
            || self.profile_started
            || self.runtime_session.is_none()
            || !self.last.is_some_and(|r| {
                r.frame() == 1 && r.revision() == 0 && r.route() == Route::Original
            })
        {
            return Err(Error::ProfileCapture);
        }
        self.setup.require_current_generation()?;
        native(unsafe { self.setup.device.GetDeviceRemovedReason() })?;
        // SAFETY: this exact exclusive Lab lease already owns the graph
        // and serialized immediate context, with no overlapping bracket.
        let capture =
            unsafe { profile::Capture::new(&self.graph, &self.setup.device, backend, target) }?;
        native(unsafe { self.setup.device.GetDeviceRemovedReason() })?;
        self.profile = Some(capture);
        self.profile_started = true;
        Ok(())
    }

    pub fn combined_profile_progress(&self) -> Option<CombinedProfileProgress> {
        self.profile.as_ref().map(profile::Capture::progress)
    }

    /// Explicit shutdown-side bounded collection, after the peer owner loop
    /// and endpoint stopped. No additional submitted frames, Flush or Map.
    pub fn finish_combined_profile(&mut self) -> Result<CombinedProfileReport, Error> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        native(unsafe { self.setup.device.GetDeviceRemovedReason() })?;
        let report = self.profile.take().ok_or(Error::ProfileCapture)?.finish()?;
        native(unsafe { self.setup.device.GetDeviceRemovedReason() })?;
        Ok(report)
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
        if let Some(capture) = &mut self.profile {
            capture.poll();
        }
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
                if let Some(capture) = &mut self.profile {
                    capture.reject_current();
                }
            }
            return Err(error);
        }
        if runtime.submitted_frames() != frame || submitted.is_none() {
            self.poisoned = true;
            if let Some(capture) = &mut self.profile {
                capture.reject_current();
            }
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
        if let Some(capture) = &mut self.profile
            && let Err(error) = capture.settle(receipt)
        {
            self.poisoned = true;
            return Err(error);
        }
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
                let pair = s.history.meters(stream);
                let ticket = if warm(which) {
                    let prior = self.previous.ok_or(Error::Receipt)?;
                    if prior.stream != stream {
                        return Err(Error::Receipt);
                    }
                    if prior.ticket == pair[0] {
                        pair[1]
                    } else if prior.ticket == pair[1] {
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
                    ticket,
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
        let selected_plan = self.graph.plan(which).ok_or(Error::Plan)?;
        let planned = selected_plan.resources();
        let n = planned.len();
        if n > bindings.len() {
            return Err(Error::Plan);
        }
        for (slot, p) in bindings.iter_mut().zip(planned) {
            let id = p.resource.id.0;
            let (ticket, backing) = match id {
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
                2 => (s.history.depth, None),
                3 => (s.history.normal, None),
                7 => (s.history.resolved_ao, None),
                5 | 6 => (
                    s.arena
                        .scratch_ticket(selected_plan, p.resource.id)
                        .map_err(storage_error)?,
                    None,
                ),
                4 | 8 | 9 | 13 | 16 | 19 => (
                    s.arena
                        .retained_ticket(selected_plan, p.resource.id)
                        .map_err(storage_error)?,
                    None,
                ),
                14 | 17 => {
                    let prior = self.previous.ok_or(Error::Receipt)?;
                    if stream != Some(prior.stream)
                        || prior.stream.ids().2 != id
                        || !s.history.meters(prior.stream).contains(&prior.ticket)
                    {
                        return Err(Error::Receipt);
                    }
                    (prior.ticket, Some(100 + u64::from(id)))
                }
                15 | 18 => {
                    let next = meter.ok_or(Error::Receipt)?;
                    if stream != Some(next.stream)
                        || next.stream.ids().3 != id
                        || !s.history.meters(next.stream).contains(&next.ticket)
                    {
                        return Err(Error::Receipt);
                    }
                    (next.ticket, None)
                }
                _ => return Err(Error::Plan),
            };
            *slot = NativeBinding {
                id: ResourceId(id),
                declared_backing: backing,
                source: Source::Arena { ticket },
            };
        }
        let (expected, target, format) = if which == OFF {
            (
                &s.original.texture,
                &s.hdr_consumer,
                DXGI_FORMAT_R32G32B32A32_FLOAT,
            )
        } else {
            let id = ResourceId(if stream.is_some() { 19 } else { 9 });
            let ticket = s
                .arena
                .retained_ticket(selected_plan, id)
                .map_err(storage_error)?;
            let NativeView::Texture { texture, .. } = s.arena.arena().view(ticket)?.native else {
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
                profile::execute(
                    self.profile.as_mut(),
                    &mut self.graph,
                    route,
                    s.epoch,
                    frame,
                    (which != OFF).then_some(s.arena.arena()),
                    &bindings[..n],
                )
            }?;
            consume(
                receipt.native(),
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
fn texture_at(s: &Setup, ticket: Ticket) -> Result<&ID3D11Texture2D, Error> {
    match s.arena.arena().view(ticket)?.native {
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
        let plan = self.graph.plan(receipt.route.plan()).ok_or(Error::Plan)?;
        let (d, c) = (&s.device, self.context);
        let read4 =
            |t: &ID3D11Texture2D| capture::read::<4>(d, c, t, DXGI_FORMAT_R32G32B32A32_FLOAT);
        let depth = if receipt.route.ao_strength().is_some() {
            Some(
                capture::read::<1>(
                    d,
                    c,
                    texture_at(s, s.history.depth)?,
                    DXGI_FORMAT_R32_TYPELESS,
                )?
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
                let ticket = s
                    .arena
                    .retained_ticket(plan, ResourceId(9))
                    .map_err(storage_error)?;
                read4(texture_at(s, ticket)?)?
            } else {
                read4(&s.original.texture)?
            };
            if !s.history.meters(prior.stream).contains(&prior.ticket) {
                return Err(Error::Receipt);
            }
            let hist = s
                .arena
                .retained_ticket(plan, prior.stream.histogram())
                .map_err(storage_error)?;
            let NativeView::LuminanceHistogram { buffer, .. } = s.arena.arena().view(hist)?.native
            else {
                return Err(Error::Plan);
            };
            let bins = read_bins(d, c, buffer)?;
            let raw = capture::read_bytes(
                d,
                c,
                texture_at(s, prior.ticket)?,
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
