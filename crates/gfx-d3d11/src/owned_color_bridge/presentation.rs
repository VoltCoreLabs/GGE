//! Explicit RTV-only final-color loan for the developer's own D3D11 host.
//! No external acquisition, interop, FFI, plugin or game route.
use super::{
    BridgeError, Choice, ColorFrame, ColorGeneration, ColorGenerationToken, ColorMeaning,
    FrameError, GenerationEnd, LdrGainSetup, MAX_AXIS, MAX_BYTES, OwnedColorBridge, UnwindLatch,
};
use crate::{hazards, host_events::Subject, resources::NativeView};
use std::{cell::Cell, num::NonZeroU64};
use windows::Win32::Graphics::{
    Direct3D::{D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1, D3D_SRV_DIMENSION_TEXTURE2D},
    Direct3D11::*,
    Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC},
};

const OFFER_VERSION: u32 = 1;
const OFFER_BYTES: u32 = 40;
const OWNED_SYNTHETIC: u32 = 1;
const FINAL_SRGB_WITHOUT_HUD: u32 = 1;
const PRE_HUD_OFFER_BYTES: u32 = 48;
const PRE_UI_WORLD_SRGB: u32 = 2;
const POST_UI_DISPLAY_SRGB: u32 = 3;
const OWNED_HUD_DISPLAY_STRAIGHT_ALPHA: u32 = 1;
const RTV: u32 = D3D11_BIND_RENDER_TARGET.0 as u32;
const SRV: u32 = D3D11_BIND_SHADER_RESOURCE.0 as u32;

pub mod backbuffer;
pub mod events;

#[derive(Clone, Copy)]
enum OfferStage {
    FinalNoHud,
    PostUi,
}

/// Closed, fixed-width own-host offer, not an external ABI or permission.
/// Format and contents alone never establish currentness, transfer or stage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct HostOfferV1 {
    pub version: u32,
    pub byte_len: u32,
    pub source_tag: u32,
    pub stage_tag: u32,
    pub width: u32,
    pub height: u32,
    pub generation: u64,
    pub submission: u64,
}
const _: [(); OFFER_BYTES as usize] = [(); size_of::<HostOfferV1>()];

impl HostOfferV1 {
    pub fn owned_final_srgb_no_hud(
        extent: [u32; 2],
        generation: ColorGenerationToken,
        submission: NonZeroU64,
    ) -> Self {
        Self::owned_stage(extent, generation, submission, OfferStage::FinalNoHud)
    }

    /// The cooperating owner already composed its complete UI. This
    /// separate meaning is admitted only by the explicit post-UI owner
    /// routes; it is not the earlier pre-HUD or HUD-preserving contract.
    pub fn owned_post_ui_srgb(
        extent: [u32; 2],
        generation: ColorGenerationToken,
        submission: NonZeroU64,
    ) -> Self {
        Self::owned_stage(extent, generation, submission, OfferStage::PostUi)
    }

    fn owned_stage(
        [width, height]: [u32; 2],
        generation: ColorGenerationToken,
        submission: NonZeroU64,
        stage: OfferStage,
    ) -> Self {
        Self {
            version: OFFER_VERSION,
            byte_len: OFFER_BYTES,
            source_tag: OWNED_SYNTHETIC,
            stage_tag: match stage {
                OfferStage::FinalNoHud => FINAL_SRGB_WITHOUT_HUD,
                OfferStage::PostUi => POST_UI_DISPLAY_SRGB,
            },
            width,
            height,
            generation: generation.generation(),
            submission: submission.get(),
        }
    }
}

pub struct PresentationSetup<'a> {
    pub original: &'a ID3D11Texture2D,
    pub rtv: &'a ID3D11RenderTargetView,
    pub extent: [u32; 2],
    pub gain: LdrGainSetup<'a>,
}

#[derive(Clone, Copy)]
pub struct PresentationFrame<'a> {
    pub subject: Subject,
    pub generation: ColorGenerationToken,
    pub offer: HostOfferV1,
    pub original: &'a ID3D11Texture2D,
    pub rtv: &'a ID3D11RenderTargetView,
}

/// Separate closed own-host stage declaration. The world is already encoded
/// display color, before this host's independently authored straight-alpha
/// HUD. Neither tag is inferred from texture format or visual contents.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct HostPreHudOfferV1 {
    pub version: u32,
    pub byte_len: u32,
    pub source_tag: u32,
    pub world_tag: u32,
    pub hud_tag: u32,
    pub width: u32,
    pub height: u32,
    pub reserved: u32,
    pub generation: u64,
    pub submission: u64,
}
const _: [(); PRE_HUD_OFFER_BYTES as usize] = [(); size_of::<HostPreHudOfferV1>()];

impl HostPreHudOfferV1 {
    pub fn owned_world_and_hud(
        [width, height]: [u32; 2],
        generation: ColorGenerationToken,
        submission: NonZeroU64,
    ) -> Self {
        Self {
            version: OFFER_VERSION,
            byte_len: PRE_HUD_OFFER_BYTES,
            source_tag: OWNED_SYNTHETIC,
            world_tag: PRE_UI_WORLD_SRGB,
            hud_tag: OWNED_HUD_DISPLAY_STRAIGHT_ALPHA,
            width,
            height,
            reserved: 0,
            generation: generation.generation(),
            submission: submission.get(),
        }
    }
}

pub struct PreHudSetup<'a> {
    pub world: PresentationSetup<'a>,
    pub hud: &'a ID3D11Texture2D,
    pub hud_srv: &'a ID3D11ShaderResourceView,
}

/// An independently produced HUD for the same actual owned boundary.
/// The owner attests currentness; a native resource or matching stamp alone
/// cannot discover source semantics or restore pixels from another frame.
#[derive(Clone, Copy)]
pub struct HudFrame<'a> {
    pub subject: Subject,
    pub generation: ColorGenerationToken,
    pub submission: NonZeroU64,
    pub texture: &'a ID3D11Texture2D,
    pub srv: &'a ID3D11ShaderResourceView,
}

#[derive(Clone, Copy)]
pub struct PreHudFrame<'a> {
    pub offer: HostPreHudOfferV1,
    pub world: PresentationFrame<'a>,
    pub hud: HudFrame<'a>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PresentationChoice {
    Off,
    Gain,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PresentationRoute {
    Original,
    Gain,
}

/// A short owner-consumer loan, not an assertion of GPU completion or Present.
/// Original-only offers never fabricate a graph receipt or an SRV.
#[derive(Clone, Copy)]
pub struct PresentationReceipt<'frame> {
    texture: &'frame ID3D11Texture2D,
    generation: ColorGenerationToken,
    submission: NonZeroU64,
    route: PresentationRoute,
}
impl<'frame> PresentationReceipt<'frame> {
    pub fn texture(self) -> &'frame ID3D11Texture2D {
        self.texture
    }
    pub fn generation(self) -> ColorGenerationToken {
        self.generation
    }
    pub fn submission(self) -> NonZeroU64 {
        self.submission
    }
    pub fn route(self) -> PresentationRoute {
        self.route
    }
}

/// Both exact current loans, valid only during the synchronous owner
/// composition. No claim is made that the owner composed/presented them.
#[derive(Clone, Copy)]
pub struct PreHudReceipt<'frame> {
    world: PresentationReceipt<'frame>,
    hud: &'frame ID3D11Texture2D,
    hud_srv: &'frame ID3D11ShaderResourceView,
}
impl<'frame> PreHudReceipt<'frame> {
    pub fn world(self) -> PresentationReceipt<'frame> {
        self.world
    }
    pub fn hud(self) -> &'frame ID3D11Texture2D {
        self.hud
    }
    pub fn hud_srv(self) -> &'frame ID3D11ShaderResourceView {
        self.hud_srv
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PresentationError {
    Bridge(BridgeError),
    InvalidOffer,
    WrongOriginal,
    WrongHud,
    InvalidTexture,
    Budget,
    Aliased,
    StillBound,
    UnqualifiedState,
    CounterExhausted,
}
impl From<BridgeError> for PresentationError {
    fn from(error: BridgeError) -> Self {
        Self::Bridge(error)
    }
}
#[derive(Debug, Eq, PartialEq)]
pub enum PresentationFrameError<E> {
    Rejected(PresentationError),
    ConsumerFailed { error: E, device_error: Option<i32> },
    DeviceAfterConsumer(i32),
}
enum GainConsumerError<E> {
    WrongReceipt,
    Consumer(E),
}

fn health(device: &ID3D11Device) -> Result<(), PresentationError> {
    // SAFETY: this is the live, explicitly owned device lent for the generation.
    unsafe { device.GetDeviceRemovedReason() }.map_err(|e| BridgeError::Native(e.code().0).into())
}

fn descriptor([width, height]: [u32; 2], bind: u32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind,
        ..Default::default()
    }
}

fn qualify_texture(
    texture: &ID3D11Texture2D,
    device_id: usize,
    extent: [u32; 2],
    bind: u32,
) -> Result<usize, PresentationError> {
    hazards::check_device(texture, device_id).map_err(|error| match error {
        hazards::Hazard::ForeignDevice => BridgeError::ForeignDevice.into(),
        _ => PresentationError::InvalidTexture,
    })?;
    let mut actual = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: the owner lent a live, ordinary native texture.
    unsafe { texture.GetDesc(&mut actual) };
    let expected = descriptor(extent, bind);
    if actual.Width != expected.Width
        || actual.Height != expected.Height
        || actual.MipLevels != 1
        || actual.ArraySize != 1
        || actual.Format != expected.Format
        || actual.SampleDesc.Count != 1
        || actual.SampleDesc.Quality != 0
        || actual.Usage != D3D11_USAGE_DEFAULT
        || actual.BindFlags != bind
        || actual.CPUAccessFlags != 0
        || actual.MiscFlags != 0
    {
        return Err(PresentationError::InvalidTexture);
    }
    hazards::identity(texture).map_err(|_| PresentationError::InvalidTexture)
}

fn qualify_original(
    texture: &ID3D11Texture2D,
    rtv: &ID3D11RenderTargetView,
    device_id: usize,
    extent: [u32; 2],
) -> Result<usize, PresentationError> {
    let id = qualify_texture(texture, device_id, extent, RTV)?;
    hazards::check_device(rtv, device_id).map_err(|error| match error {
        hazards::Hazard::ForeignDevice => BridgeError::ForeignDevice.into(),
        _ => PresentationError::InvalidTexture,
    })?;
    let mut desc = D3D11_RENDER_TARGET_VIEW_DESC::default();
    // SAFETY: this is the live native view of the offered owner source.
    unsafe { rtv.GetDesc(&mut desc) };
    if hazards::resource(rtv).ok() != Some(id)
        || desc.Format != DXGI_FORMAT_R8G8B8A8_UNORM
        || desc.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE2D
    {
        return Err(PresentationError::InvalidTexture);
    }
    // SAFETY: the exact texture2D union arm was established above.
    if unsafe { desc.Anonymous.Texture2D.MipSlice } != 0 {
        return Err(PresentationError::InvalidTexture);
    }
    Ok(id)
}

fn qualify_shader_source(
    texture: &ID3D11Texture2D,
    srv: &ID3D11ShaderResourceView,
    device_id: usize,
    extent: [u32; 2],
) -> Result<usize, PresentationError> {
    let id = qualify_texture(texture, device_id, extent, SRV)?;
    qualify_shader_view(srv, device_id, id)?;
    Ok(id)
}

fn qualify_shader_view(
    srv: &ID3D11ShaderResourceView,
    device_id: usize,
    id: usize,
) -> Result<(), PresentationError> {
    let mut desc = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
    // SAFETY: this is a live native view of the offered owner source.
    unsafe { srv.GetDesc(&mut desc) };
    if hazards::resource(srv).ok() != Some(id)
        || hazards::check_device(srv, device_id).is_err()
        || desc.ViewDimension != D3D_SRV_DIMENSION_TEXTURE2D
        || desc.Format != DXGI_FORMAT_R8G8B8A8_UNORM
    {
        return Err(PresentationError::InvalidTexture);
    }
    // SAFETY: exact native Texture2D view dimension was established above.
    let range = unsafe { desc.Anonymous.Texture2D };
    if range.MostDetailedMip != 0 || range.MipLevels != 1 {
        return Err(PresentationError::InvalidTexture);
    }
    Ok(())
}

struct Normalization {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    id: usize,
}
impl Normalization {
    fn create(
        device: &ID3D11Device,
        device_id: usize,
        extent: [u32; 2],
    ) -> Result<Self, PresentationError> {
        let native = |e: windows::core::Error| BridgeError::Native(e.code().0);
        let mut texture = None;
        // SAFETY: fixed ordinary same-extent default texture, no shared backing.
        unsafe { device.CreateTexture2D(&descriptor(extent, SRV), None, Some(&mut texture)) }
            .map_err(native)?;
        let texture = texture.ok_or(BridgeError::MissingNativeObject)?;
        let id = qualify_texture(&texture, device_id, extent, SRV)?;
        let mut srv = None;
        // SAFETY: default view of the exact one-level, single-layer typed texture.
        unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut srv)) }
            .map_err(native)?;
        let srv = srv.ok_or(BridgeError::MissingNativeObject)?;
        qualify_shader_view(&srv, device_id, id)?;
        health(device)?;
        Ok(Self { texture, srv, id })
    }
}

fn gain_output_id(gain: &ColorGeneration<'_>) -> Result<usize, PresentationError> {
    let (arena, output) = gain
        .arena
        .zip(gain.output)
        .ok_or(BridgeError::GainUnavailable)?;
    let NativeView::Texture { texture, .. } =
        arena.view(output).map_err(BridgeError::Arena)?.native
    else {
        return Err(BridgeError::WrongReceipt.into());
    };
    hazards::identity(texture).map_err(|_| BridgeError::MissingNativeObject.into())
}

fn validate_unbound(
    context: &ID3D11DeviceContext,
    slots: usize,
    resources: &[usize],
) -> Result<(), PresentationError> {
    let mut ids = hazards::Ids::default();
    for &id in resources {
        ids.push_unique(id)
            .map_err(|_| PresentationError::Aliased)?;
    }
    let qualify = |error| match error {
        hazards::Hazard::Conflict => PresentationError::StillBound,
        _ => PresentationError::UnqualifiedState,
    };
    hazards::reject_bound_reads(context, &ids).map_err(qualify)?;
    // Read-only native getter refs are dropped before the call that copies.
    let outputs = hazards::Outputs::capture(context, slots).map_err(qualify)?;
    outputs.reject_overlaps(&ids).map_err(qualify)?;
    outputs.qualify_graphics().map_err(qualify)
}

impl OwnedColorBridge {
    /// A cooperating own host explicitly lends the current pre-UI world and
    /// a distinct, same-extent authored HUD. Optional GGE work touches only
    /// the world. The owner remains responsible for compositing the two
    /// exact loans into a separate destination and its native submission.
    ///
    /// # Safety
    /// All `with_presentation_gain_generation` requirements apply. The HUD
    /// is an ordinary, same-device SRV-only straight-alpha display-encoded
    /// RGBA8 texture authored by this owner for the exact same submission.
    /// No inferred UI, external producer, game route or concurrent native
    /// access. Both native sources stay live until the scope ends.
    pub unsafe fn with_pre_hud_gain_generation<T>(
        &mut self,
        subject: Subject,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        setup: PreHudSetup<'_>,
        work: impl for<'loan, 'scope, 'native> FnOnce(
            &mut PreHudGeneration<'loan, 'scope, 'native>,
        ) -> T,
    ) -> Result<GenerationEnd<T>, PresentationError> {
        if self.shutdown {
            return Err(BridgeError::ShutDown.into());
        }
        if subject != Subject::OwnedSyntheticHost {
            return Err(BridgeError::UnverifiedSource.into());
        }
        let PreHudSetup {
            world,
            hud,
            hud_srv,
        } = setup;
        let extent = world.extent;
        if extent.contains(&0) {
            return Err(BridgeError::Suspended.into());
        }
        if extent.into_iter().any(|axis| axis > MAX_AXIS) {
            return Err(BridgeError::InvalidExtent.into());
        }
        let device_id = hazards::identity(device).map_err(|_| BridgeError::MissingNativeObject)?;
        health(device)?;
        let world_id = qualify_original(world.original, world.rtv, device_id, extent)?;
        let hud_id = qualify_shader_source(hud, hud_srv, device_id, extent)?;
        if world_id == hud_id {
            return Err(PresentationError::Aliased);
        }
        // SAFETY: both owned sources stay borrowed throughout the same
        // actual canonical context generation. Base validates that context.
        let end = unsafe {
            self.with_presentation_gain_generation(subject, device, context, world, |inner| {
                if inner
                    .normalization
                    .as_ref()
                    .is_some_and(|(source, output)| [source.id, *output].contains(&hud_id))
                {
                    return Err(PresentationError::Aliased);
                }
                let mut generation = PreHudGeneration {
                    inner,
                    hud,
                    hud_srv,
                    hud_id,
                };
                Ok(work(&mut generation))
            })
        }?;
        Ok(GenerationEnd {
            value: end.value?,
            token: end.token,
            rejected_or_faulted: end.rejected_or_faulted,
            retired_arena: end.retired_arena,
        })
    }

    /// Own-host counterpart of the gain generation for a fixed actual RTV-only
    /// source. A nonidentity generation budgets one SRV normalization texture
    /// and the existing gain result/CB before allocating setup resources.
    ///
    /// # Safety
    /// All `with_gain_generation` requirements apply. The actual original is
    /// owned by this developer host and is the current final display-encoded
    /// sRGB image before any HUD. Descriptors and the offer do not prove this.
    /// The caller serializes native use, ends the closure before replacing the
    /// source, resizing or resetting, and never opens an external/game route.
    pub unsafe fn with_presentation_gain_generation<T>(
        &mut self,
        subject: Subject,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        setup: PresentationSetup<'_>,
        work: impl for<'scope, 'native> FnOnce(&mut PresentationGeneration<'scope, 'native>) -> T,
    ) -> Result<GenerationEnd<T>, PresentationError> {
        // SAFETY: this public route explicitly attests the pre-HUD original
        // and admits only its no-HUD frame tag.
        unsafe { self.with_presentation_generation(subject, device, context, setup, work) }
    }

    // Shared actual resource lifetime only. The public owning route must
    // explicitly establish its own distinct display stage on every frame.
    // Do not invoke the public no-HUD contract for the post-UI events route.
    unsafe fn with_presentation_generation<T>(
        &mut self,
        subject: Subject,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        setup: PresentationSetup<'_>,
        work: impl for<'scope, 'native> FnOnce(&mut PresentationGeneration<'scope, 'native>) -> T,
    ) -> Result<GenerationEnd<T>, PresentationError> {
        if self.shutdown {
            return Err(BridgeError::ShutDown.into());
        }
        if subject != Subject::OwnedSyntheticHost {
            return Err(BridgeError::UnverifiedSource.into());
        }
        let PresentationSetup {
            original,
            rtv,
            extent,
            gain,
        } = setup;
        let [width, height] = extent;
        if width == 0 || height == 0 {
            return Err(BridgeError::Suspended.into());
        }
        if width > MAX_AXIS || height > MAX_AXIS {
            return Err(BridgeError::InvalidExtent.into());
        }
        let active = !gain.gain.is_identity();
        let texture_bytes = u64::from(width) * u64::from(height) * 4;
        if active && 2 * texture_bytes + 16 > MAX_BYTES {
            return Err(PresentationError::Budget);
        }
        let device_id = hazards::identity(device).map_err(|_| BridgeError::MissingNativeObject)?;
        let original_id = qualify_original(original, rtv, device_id, extent)?;
        // SAFETY: query this actual native device, without changing its state.
        let slots = match unsafe { device.GetFeatureLevel() } {
            D3D_FEATURE_LEVEL_11_0 => D3D11_PS_CS_UAV_REGISTER_COUNT as usize,
            D3D_FEATURE_LEVEL_11_1 => hazards::UAV,
            _ => return Err(PresentationError::UnqualifiedState),
        };
        // SAFETY: original remains live throughout; base generation separately
        // validates the exact canonical immediate context and device health.
        let end = unsafe {
            self.with_gain_generation(subject, device, context, extent, gain, |gain| {
                let normalization = if active {
                    let normalization = Normalization::create(device, device_id, extent)?;
                    let output = gain_output_id(gain)?;
                    if normalization.id == original_id
                        || output == original_id
                        || output == normalization.id
                    {
                        return Err(PresentationError::Aliased);
                    }
                    Some((normalization, output))
                } else {
                    None
                };
                let mut generation = PresentationGeneration {
                    gain,
                    device,
                    context,
                    original,
                    rtv,
                    original_id,
                    device_id,
                    extent,
                    slots,
                    normalization,
                    last_attempt: None,
                    last_accepted: None,
                    copies: 0,
                    retired: Cell::new(false),
                };
                let value = work(&mut generation);
                Ok((value, generation.retired.get()))
            })
        }?;
        let (value, rejected) = end.value?;
        Ok(GenerationEnd {
            value,
            token: end.token,
            rejected_or_faulted: rejected || end.rejected_or_faulted,
            retired_arena: end.retired_arena,
        })
    }
}

/// Scope which can submit only the jointly qualified PreUI world/HUD pair,
/// never the plain presentation path with a missing HUD.
pub struct PreHudGeneration<'loan, 'scope, 'native> {
    inner: &'loan mut PresentationGeneration<'scope, 'native>,
    hud: &'loan ID3D11Texture2D,
    hud_srv: &'loan ID3D11ShaderResourceView,
    hud_id: usize,
}
impl PreHudGeneration<'_, '_, '_> {
    pub fn token(&self) -> ColorGenerationToken {
        self.inner.token()
    }
    pub fn issued_copies(&self) -> u64 {
        self.inner.issued_copies()
    }
    pub fn issued_draws(&self) -> u64 {
        self.inner.issued_draws()
    }
    pub fn last_accepted(&self) -> Option<NonZeroU64> {
        self.inner.last_accepted()
    }

    /// # Safety
    /// The two explicit same-generation stamps describe the actual current
    /// independently produced world and HUD. The synchronous owner callback
    /// may read both for composition into its separate destination, never
    /// change them, retain them or claim that this function performs Present.
    pub unsafe fn submit<T, E>(
        &mut self,
        frame: PreHudFrame<'_>,
        choice: PresentationChoice,
        consume: impl for<'frame> FnOnce(PreHudReceipt<'frame>) -> Result<T, E>,
    ) -> Result<T, PresentationFrameError<E>> {
        let Self {
            inner,
            hud,
            hud_srv,
            hud_id,
        } = self;
        let PreHudFrame {
            offer,
            world,
            hud: frame_hud,
        } = frame;
        let token = inner.token();
        let extent = inner.extent;
        let device_id = inner.device_id;
        // SAFETY: the base performs its normal monotonic/health admission.
        // Our second qualification runs inside that same attempt latch,
        // before any normalization/copy/draw or original callback.
        unsafe {
            inner.submit_checked(
                world,
                choice,
                OfferStage::FinalNoHud,
                || {
                    if frame_hud.subject != Subject::OwnedSyntheticHost
                        || frame_hud.generation != token
                        || frame_hud.submission.get() != world.offer.submission
                        || offer
                            != HostPreHudOfferV1::owned_world_and_hud(
                                extent,
                                token,
                                frame_hud.submission,
                            )
                    {
                        return Err(PresentationError::InvalidOffer);
                    }
                    let id =
                        qualify_shader_source(frame_hud.texture, frame_hud.srv, device_id, extent)?;
                    if id != *hud_id || !super::same(*hud_srv, frame_hud.srv)? {
                        return Err(PresentationError::WrongHud);
                    }
                    Ok(Some(id))
                },
                |world| {
                    consume(PreHudReceipt {
                        world,
                        hud,
                        hud_srv,
                    })
                },
            )
        }
    }
}

pub struct PresentationGeneration<'scope, 'native> {
    gain: &'scope mut ColorGeneration<'native>,
    device: &'scope ID3D11Device,
    context: &'scope ID3D11DeviceContext,
    original: &'scope ID3D11Texture2D,
    rtv: &'scope ID3D11RenderTargetView,
    original_id: usize,
    device_id: usize,
    extent: [u32; 2],
    slots: usize,
    normalization: Option<(Normalization, usize)>,
    last_attempt: Option<NonZeroU64>,
    last_accepted: Option<NonZeroU64>,
    copies: u64,
    retired: Cell<bool>,
}
impl PresentationGeneration<'_, '_> {
    pub fn token(&self) -> ColorGenerationToken {
        self.gain.token()
    }
    pub fn issued_copies(&self) -> u64 {
        self.copies
    }
    pub fn issued_draws(&self) -> u64 {
        self.gain.issued_draws()
    }
    pub fn last_accepted(&self) -> Option<NonZeroU64> {
        self.last_accepted
    }

    /// The original path does not copy, create a view, or execute a graph.
    /// Active ON uses one fixed private CopyResource and the existing gain
    /// pass. Issuance is not completion; a later failure retires the loan.
    ///
    /// # Safety
    /// The exact owned current offered frame is fully produced and its timing
    /// and no-HUD stage are attested by its legitimate producer. No alias
    /// changes may happen before consumption. The synchronous callback may
    /// use only its separate owner destination after admission/execution,
    /// never write the original or keep a later COM clone as authority.
    pub unsafe fn submit<T, E>(
        &mut self,
        frame: PresentationFrame<'_>,
        choice: PresentationChoice,
        consume: impl for<'frame> FnOnce(PresentationReceipt<'frame>) -> Result<T, E>,
    ) -> Result<T, PresentationFrameError<E>> {
        // SAFETY: unchanged owned final-color loan; no additional HUD
        // qualification is requested on this original public route.
        unsafe { self.submit_checked(frame, choice, OfferStage::FinalNoHud, || Ok(None), consume) }
    }

    unsafe fn submit_checked<T, E>(
        &mut self,
        frame: PresentationFrame<'_>,
        choice: PresentationChoice,
        stage: OfferStage,
        qualify_extra: impl FnOnce() -> Result<Option<usize>, PresentationError>,
        consume: impl for<'frame> FnOnce(PresentationReceipt<'frame>) -> Result<T, E>,
    ) -> Result<T, PresentationFrameError<E>> {
        let reject = PresentationFrameError::Rejected;
        if self.retired.get() || self.gain.is_retired() {
            return Err(reject(BridgeError::Retired.into()));
        }
        let token = self.gain.token();
        if frame.generation != token {
            return Err(reject(BridgeError::StaleGeneration.into()));
        }
        let Some(submission) = NonZeroU64::new(frame.offer.submission) else {
            self.retired.set(true);
            return Err(reject(PresentationError::InvalidOffer));
        };
        if self.last_attempt.is_some_and(|last| submission <= last) {
            return Err(reject(BridgeError::OlderFrame.into()));
        }
        self.last_attempt = Some(submission);
        let Self {
            gain,
            device,
            context,
            original,
            rtv,
            original_id,
            device_id,
            extent,
            slots,
            normalization,
            last_accepted,
            copies,
            retired,
            ..
        } = self;
        let mut unwind = UnwindLatch {
            retired,
            armed: true,
        };
        let result = (|| {
            if frame.subject != Subject::OwnedSyntheticHost
                || frame.offer != HostOfferV1::owned_stage(*extent, token, submission, stage)
            {
                return Err(reject(PresentationError::InvalidOffer));
            }
            health(device).map_err(reject)?;
            let id =
                qualify_original(frame.original, frame.rtv, *device_id, *extent).map_err(reject)?;
            if id != *original_id || !super::same(*rtv, frame.rtv).map_err(|e| reject(e.into()))? {
                return Err(reject(PresentationError::WrongOriginal));
            }
            let extra = qualify_extra().map_err(reject)?;
            let Some((normalized, output)) = normalization
                .as_ref()
                .filter(|_| choice == PresentationChoice::Gain)
            else {
                if let Some(additional) = extra {
                    // Paired owner paths require the actual additional
                    // native resource even on OFF. Getter-only admission,
                    // no optional GGE work.
                    let unbound = validate_unbound(context, *slots, &[id, additional]);
                    health(device).map_err(reject)?;
                    unbound.map_err(reject)?;
                }
                let value = consume(PresentationReceipt {
                    texture: original,
                    generation: token,
                    submission,
                    route: PresentationRoute::Original,
                });
                // SAFETY: actual retained device; even failed consumption checks health.
                let device_error = unsafe { device.GetDeviceRemovedReason() }
                    .err()
                    .map(|error| error.code().0);
                return match (value, device_error) {
                    (Err(error), device_error) => Err(PresentationFrameError::ConsumerFailed {
                        error,
                        device_error,
                    }),
                    (Ok(_), Some(code)) => Err(PresentationFrameError::DeviceAfterConsumer(code)),
                    (Ok(value), None) => Ok(value),
                };
            };

            let unbound = match extra {
                Some(additional) => {
                    validate_unbound(context, *slots, &[id, normalized.id, *output, additional])
                }
                None => validate_unbound(context, *slots, &[id, normalized.id, *output]),
            };
            health(device).map_err(reject)?;
            unbound.map_err(reject)?;

            let next = copies
                .checked_add(1)
                .ok_or(reject(PresentationError::CounterExhausted))?;
            // SAFETY: actual ordinary unbound distinct current resources,
            // same actual device/native size/format; the serialized owner
            // attests completion of source production. The source is not written.
            unsafe { context.CopyResource(&normalized.texture, frame.original) };
            *copies = next;
            health(device).map_err(reject)?;
            let frame = ColorFrame {
                generation: token,
                submission,
                subject: Subject::OwnedSyntheticHost,
                meaning: ColorMeaning::OwnedFinalDisplayEncodedSrgb,
                texture: &normalized.texture,
                srv: &normalized.srv,
            };
            // SAFETY: the copied private texture is the current owned input;
            // original RTV-only storage is not rebound or exported by the graph.
            match unsafe {
                gain.submit(frame, Choice::LdrGain, |receipt| {
                    let selected = receipt
                        .exports()
                        .next()
                        .ok_or(GainConsumerError::WrongReceipt)?;
                    consume(PresentationReceipt {
                        texture: selected.texture(),
                        generation: token,
                        submission,
                        route: PresentationRoute::Gain,
                    })
                    .map_err(GainConsumerError::Consumer)
                })
            } {
                Ok(value) => Ok(value),
                Err(FrameError::UseOriginal(error)) => Err(reject(error.into())),
                Err(FrameError::ConsumerFailed {
                    error: GainConsumerError::WrongReceipt,
                    device_error,
                }) => Err(reject(
                    device_error
                        .map_or(BridgeError::WrongReceipt, BridgeError::Native)
                        .into(),
                )),
                Err(FrameError::ConsumerFailed {
                    error: GainConsumerError::Consumer(error),
                    device_error,
                }) => Err(PresentationFrameError::ConsumerFailed {
                    error,
                    device_error,
                }),
                Err(FrameError::DeviceAfterConsumer(code)) => {
                    Err(PresentationFrameError::DeviceAfterConsumer(code))
                }
            }
        })();
        unwind.armed = false;
        if result.is_ok() {
            *last_accepted = Some(submission);
        } else {
            retired.set(true);
        }
        result
    }
}
