//! Explicit developer-owned post-UI presentation event route. The owner
//! creates the actual swapchain, renders the final color, consumes the
//! optional color loan, invokes native Present and reports its raw result.
//! No external event registration, interception, window discovery or game.
use super::{
    BridgeError, ColorGenerationToken, GenerationEnd, OfferStage, OwnedColorBridge,
    PresentationChoice, PresentationError, PresentationFrame, PresentationFrameError,
    PresentationGeneration, PresentationReceipt, PresentationSetup, RTV, SRV, health,
    qualify_original,
};
use crate::{hazards, host_events::Subject};
use std::num::NonZeroU64;
use windows::{
    Win32::{
        Foundation::{DXGI_STATUS_OCCLUDED, S_OK},
        Graphics::{
            Direct3D11::{
                D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11DeviceContext,
                ID3D11Texture2D,
            },
            Dxgi::{
                Common::DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SWAP_EFFECT_FLIP_DISCARD,
                DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGISwapChain1,
            },
        },
    },
    core::HRESULT,
};

pub struct EventSetup<'a> {
    pub chain: &'a IDXGISwapChain1,
    pub presentation: PresentationSetup<'a>,
}

#[derive(Clone, Copy)]
pub struct EventFrame<'a> {
    pub chain: &'a IDXGISwapChain1,
    pub frame: PresentationFrame<'a>,
}

/// A prepared owner color loan, not a native Present or GPU completion.
/// Fields are private and scoped by the current owner generation; no COM
/// handle or pointer is exported. A copied stamp cannot be consumed twice.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreparedStamp {
    generation: ColorGenerationToken,
    submission: NonZeroU64,
}
impl PreparedStamp {
    pub fn generation(self) -> ColorGenerationToken {
        self.generation
    }
    pub fn submission(self) -> NonZeroU64 {
        self.submission
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EventError {
    Presentation(PresentationError),
    WrongChain,
    PendingPresent,
    NoPendingPresent,
    WrongStamp,
    Retired,
    ReceiptMismatch,
}
impl From<PresentationError> for EventError {
    fn from(error: PresentationError) -> Self {
        Self::Presentation(error)
    }
}
impl From<BridgeError> for EventError {
    fn from(error: BridgeError) -> Self {
        Self::Presentation(error.into())
    }
}
#[derive(Debug, Eq, PartialEq)]
pub enum BeforePresentError<E> {
    Refused(EventError),
    Color(PresentationFrameError<E>),
}

/// Classification of the HRESULT explicitly supplied by the actual owner.
/// It does not assert independent verification that another program called
/// Present, display scanout, completion, timing or game effect application.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnerReportedStatus {
    Ok,
    Occluded,
    Failure,
    UnqualifiedPositiveStatus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PostPresentReceipt {
    pub stamp: PreparedStamp,
    pub owner_reported_hresult: i32,
    pub owner_reported_status: OwnerReportedStatus,
    /// Independently observed actual device health, not an interpretation
    /// of the owner's supplied HRESULT.
    pub device_error: Option<i32>,
}

fn chain_identity(chain: &IDXGISwapChain1) -> Result<usize, PresentationError> {
    hazards::identity(chain).map_err(|_| BridgeError::MissingNativeObject.into())
}

/// Inspect only this exact explicitly owned chain and a short current
/// buffer reference. Neither is acquired from/matched by a window.
/// The reference is dropped before returning the scalar identity; no
/// acquisition or retention survives owner consumption/Present/resize.
fn qualify_chain(
    chain: &IDXGISwapChain1,
    device_id: usize,
    extent: [u32; 2],
    original_id: usize,
) -> Result<usize, PresentationError> {
    let native = |e: windows::core::Error| BridgeError::Native(e.code().0);
    // SAFETY: explicitly owned live native chain, getter-only operations.
    let actual_device: ID3D11Device = unsafe { chain.GetDevice() }.map_err(native)?;
    if hazards::identity(&actual_device).map_err(|_| BridgeError::MissingNativeObject)? != device_id
    {
        return Err(BridgeError::ForeignDevice.into());
    }
    let desc = unsafe { chain.GetDesc1() }.map_err(native)?;
    if [desc.Width, desc.Height] != extent
        || desc.Format != DXGI_FORMAT_R8G8B8A8_UNORM
        || desc.SampleDesc.Count != 1
        || desc.SampleDesc.Quality != 0
        || desc.BufferUsage != DXGI_USAGE_RENDER_TARGET_OUTPUT
        || desc.BufferCount != 2
        || desc.SwapEffect != DXGI_SWAP_EFFECT_FLIP_DISCARD
        || desc.Flags != 0
    {
        return Err(PresentationError::InvalidTexture);
    }
    let back: ID3D11Texture2D = unsafe { chain.GetBuffer(0) }.map_err(native)?;
    hazards::check_device(&back, device_id).map_err(|error| match error {
        hazards::Hazard::ForeignDevice => BridgeError::ForeignDevice.into(),
        _ => PresentationError::InvalidTexture,
    })?;
    let mut actual = D3D11_TEXTURE2D_DESC::default();
    unsafe { back.GetDesc(&mut actual) };
    // This is the actual copy destination, not the original RTV-only
    // producer. Allow an ordinary RTV or RTV+SRV destination, not
    // unknown bindings/imported/shared or other resource families.
    if [actual.Width, actual.Height] != extent
        || actual.Format != DXGI_FORMAT_R8G8B8A8_UNORM
        || actual.MipLevels != 1
        || actual.ArraySize != 1
        || actual.SampleDesc.Count != 1
        || actual.SampleDesc.Quality != 0
        || actual.Usage != D3D11_USAGE_DEFAULT
        || actual.BindFlags & RTV == 0
        || actual.BindFlags & !(RTV | SRV) != 0
        || actual.CPUAccessFlags != 0
        || actual.MiscFlags != 0
    {
        return Err(PresentationError::InvalidTexture);
    }
    let id = hazards::identity(&back).map_err(|_| BridgeError::MissingNativeObject)?;
    if id == original_id {
        return Err(PresentationError::Aliased);
    }
    Ok(id)
}

impl OwnedColorBridge {
    /// Explicit event adapter for this developer's actual owned ordinary
    /// two-buffer flip-discard chain, with a separate exact RTV-only final
    /// display source which already includes its authored UI. Gain on this
    /// route may affect that UI; it is NOT the paired pre-HUD route.
    ///
    /// # Safety
    /// All `with_presentation_gain_generation` requirements apply except
    /// that this specifically attested stage is *after* UI composition.
    /// The exact owned chain, device, canonical immediate context and
    /// original source remain live/exclusive for the entire scope. The
    /// owner ends the generation before replacing, resizing or resetting
    /// any source or chain. No game, external provider or imported device.
    pub unsafe fn with_post_ui_event_generation<T>(
        &mut self,
        subject: Subject,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        setup: EventSetup<'_>,
        work: impl for<'loan, 'scope, 'native> FnOnce(&mut EventGeneration<'loan, 'scope, 'native>) -> T,
    ) -> Result<GenerationEnd<T>, EventError> {
        if self.shutdown {
            return Err(BridgeError::ShutDown.into());
        }
        if subject != Subject::OwnedSyntheticHost {
            return Err(BridgeError::UnverifiedSource.into());
        }
        let EventSetup {
            chain,
            presentation,
        } = setup;
        let extent = presentation.extent;
        if extent.contains(&0) {
            return Err(BridgeError::Suspended.into());
        }
        if extent.into_iter().any(|axis| axis > super::MAX_AXIS) {
            return Err(BridgeError::InvalidExtent.into());
        }
        let device_id = hazards::identity(device).map_err(|_| BridgeError::MissingNativeObject)?;
        health(device)?;
        let original_id =
            qualify_original(presentation.original, presentation.rtv, device_id, extent)?;
        let chain_id = chain_identity(chain)?;
        qualify_chain(chain, device_id, extent, original_id)?;
        // SAFETY: both sources are the exact cooperating owner's live
        // device/chain, and the underlying generation also verifies the
        // canonical immediate context before optional setup.
        let end = unsafe {
            self.with_presentation_generation(subject, device, context, presentation, |inner| {
                let mut generation = EventGeneration {
                    inner,
                    chain,
                    chain_id,
                    pending: None,
                    last_notified: None,
                };
                let value = work(&mut generation);
                // Abandoning a prepared frame never claims a native call
                // occurred, and cannot authorize another generation.
                if generation.pending.take().is_some() {
                    generation.inner.retired.set(true);
                }
                value
            })
        }?;
        Ok(end)
    }
}

/// Scoped native event adapter. Only the exact post-UI preparation and
/// separate notification are exposed; the plain/PreHUD submission API
/// cannot be used to bypass a pending native owner call.
pub struct EventGeneration<'loan, 'scope, 'native> {
    inner: &'loan mut PresentationGeneration<'scope, 'native>,
    chain: &'loan IDXGISwapChain1,
    chain_id: usize,
    pending: Option<PreparedStamp>,
    last_notified: Option<NonZeroU64>,
}
impl EventGeneration<'_, '_, '_> {
    pub fn token(&self) -> ColorGenerationToken {
        self.inner.token()
    }
    pub fn issued_copies(&self) -> u64 {
        self.inner.issued_copies()
    }
    pub fn issued_draws(&self) -> u64 {
        self.inner.issued_draws()
    }
    /// Last exact color preparation, not a Present notification.
    pub fn last_prepared(&self) -> Option<NonZeroU64> {
        self.inner.last_accepted()
    }
    pub fn pending(&self) -> Option<PreparedStamp> {
        self.pending
    }
    /// A notification may describe a failed native call, never scanout.
    pub fn last_notified(&self) -> Option<NonZeroU64> {
        self.last_notified
    }
    fn exact_chain(&self, chain: &IDXGISwapChain1) -> Result<(), EventError> {
        if chain_identity(chain)? != self.chain_id {
            return Err(EventError::WrongChain);
        }
        Ok(())
    }

    /// Prepare one owner frame, with exact current chain/backbuffer
    /// qualification inside the existing monotonic native attempt. OFF
    /// loans the original without optional copy/draw. ON applies gain to
    /// the already-composited UI and world together.
    ///
    /// # Safety
    /// Caller attests the actual current final post-UI image; stage is
    /// never inferred. The synchronous consumer writes only its separate
    /// actual current owner backbuffer, releases all temporary refs and
    /// does NOT call Present. Do not retain a borrowed result as later
    /// authority. The owner must report/cancel the exact pending stamp.
    pub unsafe fn before_present<T, E>(
        &mut self,
        offered: EventFrame<'_>,
        choice: PresentationChoice,
        consume: impl for<'frame> FnOnce(PresentationReceipt<'frame>) -> Result<T, E>,
    ) -> Result<(PreparedStamp, T), BeforePresentError<E>> {
        let refuse = BeforePresentError::Refused;
        if self.inner.retired.get() || self.inner.gain.is_retired() {
            return Err(refuse(EventError::Retired));
        }
        if self.pending.is_some() {
            return Err(refuse(EventError::PendingPresent));
        }
        self.exact_chain(offered.chain).map_err(refuse)?;
        let device_id = self.inner.device_id;
        let original_id = self.inner.original_id;
        let extent = self.inner.extent;
        let frozen_chain = self.chain;
        let token = self.inner.token();
        let submission = NonZeroU64::new(offered.frame.offer.submission);
        // SAFETY: exact actual chain before admission. The extra qualifier
        // supplies the real owner destination's scalar current identity
        // to the existing full getter-only unbound/alias scan on OFF/ON.
        let value = unsafe {
            self.inner.submit_checked(
                offered.frame,
                choice,
                OfferStage::PostUi,
                || qualify_chain(frozen_chain, device_id, extent, original_id).map(Some),
                consume,
            )
        }
        .map_err(BeforePresentError::Color)?;
        let Some(submission) = submission.filter(|sub| self.inner.last_accepted() == Some(*sub))
        else {
            self.inner.retired.set(true);
            return Err(refuse(EventError::ReceiptMismatch));
        };
        let stamp = PreparedStamp {
            generation: token,
            submission,
        };
        self.pending = Some(stamp);
        Ok((stamp, value))
    }

    fn exact_pending(
        &self,
        chain: &IDXGISwapChain1,
        stamp: PreparedStamp,
    ) -> Result<(), EventError> {
        let pending = self.pending.ok_or(EventError::NoPendingPresent)?;
        if pending != stamp || stamp.generation != self.token() {
            return Err(EventError::WrongStamp);
        }
        self.exact_chain(chain)
    }

    /// Explicit post-call owner notification. It consumes only the exact
    /// pending stamp and actual chain, once. Duplicate/foreign/stale
    /// notifications never change the valid pending frame.
    ///
    /// # Safety
    /// All provided native chains must be live, explicitly owned, serialized
    /// resources. For an exact accepted stamp the cooperating owner actually
    /// called native Present on that chain and supplies its exact raw HRESULT;
    /// it did not resize/replace the chain while pending. Foreign, stale or
    /// duplicate notifications may be refused without consuming the stamp.
    /// This is owner provenance, not independent evidence of a foreign app
    /// call or display. No native Present is issued by this helper.
    pub unsafe fn after_present(
        &mut self,
        chain: &IDXGISwapChain1,
        stamp: PreparedStamp,
        owner_hresult: HRESULT,
    ) -> Result<PostPresentReceipt, EventError> {
        self.exact_pending(chain, stamp)?;
        self.pending = None;
        let status = if owner_hresult == S_OK {
            OwnerReportedStatus::Ok
        } else if owner_hresult == DXGI_STATUS_OCCLUDED {
            OwnerReportedStatus::Occluded
        } else if owner_hresult.0 < 0 {
            OwnerReportedStatus::Failure
        } else {
            OwnerReportedStatus::UnqualifiedPositiveStatus
        };
        // SAFETY: independent getter on the actual live owned device,
        // never infer native health from a reported HRESULT alone.
        let device_error = unsafe { self.inner.device.GetDeviceRemovedReason() }
            .err()
            .map(|error| error.code().0);
        self.last_notified = Some(stamp.submission);
        if device_error.is_some()
            || !matches!(
                status,
                OwnerReportedStatus::Ok | OwnerReportedStatus::Occluded
            )
        {
            self.inner.retired.set(true);
        }
        Ok(PostPresentReceipt {
            stamp,
            owner_reported_hresult: owner_hresult.0,
            owner_reported_status: status,
            device_error,
        })
    }

    /// The owner never called native Present for this exact prepared stamp.
    /// Retire the scope without producing any post-call receipt.
    pub fn cancel_before_present(
        &mut self,
        chain: &IDXGISwapChain1,
        stamp: PreparedStamp,
    ) -> Result<(), EventError> {
        self.exact_pending(chain, stamp)?;
        self.pending = None;
        self.inner.retired.set(true);
        Ok(())
    }
}
