//! A cooperating owner's actual current backbuffer, not a separate final-color
//! source. Only an explicitly owned host may call this scoped native backend.
//! No external acquisition, loader, Present, game/mode inference or IPC.
use super::{
    BridgeError, Choice, ColorFrame, ColorGeneration, ColorGenerationToken, ColorMeaning,
    FrameError, GenerationEnd, HostOfferV1, LdrGainSetup, MAX_AXIS, MAX_BYTES, Normalization,
    OfferStage, OwnedColorBridge, PresentationChoice, PresentationError, RTV, SRV, UnwindLatch,
    gain_output_id, health, qualify_shader_source, qualify_texture, validate_unbound,
};
use crate::{hazards, host_events::Subject};
use std::{cell::Cell, num::NonZeroU64};
use windows::Win32::Graphics::{
    Direct3D::{D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1},
    Direct3D11::{
        D3D11_PS_CS_UAV_REGISTER_COUNT, D3D11_TEXTURE2D_DESC, ID3D11Device, ID3D11DeviceContext,
        ID3D11Texture2D,
    },
    Dxgi::{
        Common::DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SWAP_EFFECT_FLIP_DISCARD,
        DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGISwapChain1,
    },
};

pub struct BackbufferSetup<'a> {
    pub chain: &'a IDXGISwapChain1,
    pub extent: [u32; 2],
    pub gain: LdrGainSetup<'a>,
}

#[derive(Clone, Copy)]
pub struct BackbufferFrame<'a> {
    pub chain: &'a IDXGISwapChain1,
    pub subject: Subject,
    pub generation: ColorGenerationToken,
    pub offer: HostOfferV1,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackbufferRoute {
    OriginalUntouched,
    GainCopybackIssued,
}

/// Successful scoped preparation only. Counts are actual CPU-issued native
/// commands for this preparation, not GPU completion, Present or scanout.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackbufferSubmission {
    generation: ColorGenerationToken,
    submission: NonZeroU64,
    route: BackbufferRoute,
    snapshot_copies: u64,
    draws: u64,
    copybacks: u64,
}
impl BackbufferSubmission {
    pub fn generation(self) -> ColorGenerationToken {
        self.generation
    }
    pub fn submission(self) -> NonZeroU64 {
        self.submission
    }
    pub fn route(self) -> BackbufferRoute {
        self.route
    }
    pub fn snapshot_copies(self) -> u64 {
        self.snapshot_copies
    }
    pub fn draws(self) -> u64 {
        self.draws
    }
    pub fn copybacks(self) -> u64 {
        self.copybacks
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackbufferError {
    WrongChain,
    /// The bridge did not issue a write to the actual backbuffer. This is
    /// not a successful owner submission or a guarantee of device health.
    BeforeCopyback {
        error: PresentationError,
        device_error: Option<i32>,
    },
    /// A native copyback was already issued. The owner's image may have
    /// changed; retire this generation, never claim rollback or retry.
    CopybackIssued {
        error: PresentationError,
        device_error: Option<i32>,
    },
}
impl From<PresentationError> for BackbufferError {
    fn from(error: PresentationError) -> Self {
        Self::BeforeCopyback {
            error,
            device_error: None,
        }
    }
}
impl From<BridgeError> for BackbufferError {
    fn from(error: BridgeError) -> Self {
        PresentationError::from(error).into()
    }
}

fn chain_identity(chain: &IDXGISwapChain1) -> Result<usize, PresentationError> {
    hazards::identity(chain).map_err(|_| BridgeError::MissingNativeObject.into())
}

/// Only the exact live cooperating owner's ordinary D3D11 flip chain. The
/// current reference belongs to this single prepare call, never a generation
/// cache or a window/process lookup. Encoding/stage is a separate host fact.
fn current_backbuffer(
    chain: &IDXGISwapChain1,
    device_id: usize,
    extent: [u32; 2],
) -> Result<(ID3D11Texture2D, usize), PresentationError> {
    let native = |e: windows::core::Error| BridgeError::Native(e.code().0);
    // SAFETY: explicitly owned live chain, getter-only inspection.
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
    let mut actual = D3D11_TEXTURE2D_DESC::default();
    unsafe { back.GetDesc(&mut actual) };
    if actual.BindFlags & RTV == 0 || actual.BindFlags & !(RTV | SRV) != 0 {
        return Err(PresentationError::InvalidTexture);
    }
    // Same exact native shape/device/default usage and no CPU/shared backing
    // are mandatory, not inferred from the swapchain description alone.
    let id = qualify_texture(&back, device_id, extent, actual.BindFlags)?;
    Ok((back, id))
}

impl OwnedColorBridge {
    /// Apply the existing exact LDR gain to the cooperating host's ACTUAL
    /// current post-UI backbuffer. Identity setup has no optional native
    /// resources. Nonidentity setup owns one SRV snapshot, the existing
    /// distinct graph output and immutable 16-byte CB, within the same cap.
    ///
    /// # Safety
    /// All `with_gain_generation` requirements apply. The actual owner
    /// controls this chain, canonical immediate context and its synchronous
    /// final display-encoded sRGB post-UI producer. No other native use,
    /// Present or resize can intervene during preparation. This is not a
    /// route for external/game/imported native objects. End this closure
    /// before the owner resizes/replaces/destroys the chain or changes gain.
    /// The owner separately performs native Present, and must stop this
    /// generation on any non-S_OK presentation or device-health failure.
    pub unsafe fn with_backbuffer_gain_generation<T>(
        &mut self,
        subject: Subject,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        setup: BackbufferSetup<'_>,
        work: impl for<'scope, 'native> FnOnce(&mut BackbufferGeneration<'scope, 'native>) -> T,
    ) -> Result<GenerationEnd<T>, BackbufferError> {
        if self.shutdown {
            return Err(BridgeError::ShutDown.into());
        }
        if subject != Subject::OwnedSyntheticHost {
            return Err(BridgeError::UnverifiedSource.into());
        }
        let BackbufferSetup {
            chain,
            extent,
            gain,
        } = setup;
        let [width, height] = extent;
        if extent.contains(&0) {
            return Err(BridgeError::Suspended.into());
        }
        if width > MAX_AXIS || height > MAX_AXIS {
            return Err(BridgeError::InvalidExtent.into());
        }
        let active = !gain.gain.is_identity();
        let texture_bytes = u64::from(width) * u64::from(height) * 4;
        if active && 2 * texture_bytes + 16 > MAX_BYTES {
            return Err(PresentationError::Budget.into());
        }
        health(device)?;
        let device_id = hazards::identity(device).map_err(|_| BridgeError::MissingNativeObject)?;
        let chain_id = chain_identity(chain)?;
        let slots = match unsafe { device.GetFeatureLevel() } {
            D3D_FEATURE_LEVEL_11_0 => D3D11_PS_CS_UAV_REGISTER_COUNT as usize,
            D3D_FEATURE_LEVEL_11_1 => hazards::UAV,
            _ => return Err(PresentationError::UnqualifiedState.into()),
        };
        // Short setup observation; don't freeze a buffer handle or identity
        // across frames. The native base qualifies the actual immediate
        // context before any optional allocation.
        let (_, initial_id) = current_backbuffer(chain, device_id, extent)?;
        health(device)?;
        // SAFETY: exact explicitly owned native inputs remain live and
        // serialized for the whole generation.
        let end = unsafe {
            self.with_gain_generation(subject, device, context, extent, gain, |gain| {
                let normalization = if active {
                    let normalization = Normalization::create(device, device_id, extent)?;
                    let output = gain_output_id(gain)?;
                    if normalization.id == initial_id
                        || output == initial_id
                        || output == normalization.id
                    {
                        return Err(PresentationError::Aliased);
                    }
                    Some((normalization, output))
                } else {
                    None
                };
                let mut generation = BackbufferGeneration {
                    gain,
                    device,
                    context,
                    chain,
                    chain_id,
                    device_id,
                    extent,
                    slots,
                    normalization,
                    last_attempt: None,
                    last_prepared: None,
                    snapshot_copies: 0,
                    copybacks: 0,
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

/// No native backbuffer reference is retained in this generation.
pub struct BackbufferGeneration<'scope, 'native> {
    gain: &'scope mut ColorGeneration<'native>,
    device: &'scope ID3D11Device,
    context: &'scope ID3D11DeviceContext,
    chain: &'scope IDXGISwapChain1,
    chain_id: usize,
    device_id: usize,
    extent: [u32; 2],
    slots: usize,
    normalization: Option<(Normalization, usize)>,
    last_attempt: Option<NonZeroU64>,
    last_prepared: Option<NonZeroU64>,
    snapshot_copies: u64,
    copybacks: u64,
    retired: Cell<bool>,
}

impl BackbufferGeneration<'_, '_> {
    pub fn token(&self) -> ColorGenerationToken {
        self.gain.token()
    }
    pub fn last_prepared(&self) -> Option<NonZeroU64> {
        self.last_prepared
    }
    pub fn issued_snapshot_copies(&self) -> u64 {
        self.snapshot_copies
    }
    pub fn issued_draws(&self) -> u64 {
        self.gain.issued_draws()
    }
    pub fn issued_copybacks(&self) -> u64 {
        self.copybacks
    }

    /// The current owner has fully produced the actual backbuffer; OFF
    /// leaves it untouched. ON snapshots into a distinct private resource,
    /// executes one checked gain draw, then writes the selected result back
    /// once, only after the graph's state guard has ended.
    ///
    /// # Safety
    /// The owner serialized the current native objects and attests the
    /// explicit post-UI encoded sRGB stage, not guessed from a descriptor.
    /// All actual backbuffer references from this function end before it
    /// returns. Only the owner may invoke Present after a successful
    /// preparation; any refused/failed admitted native attempt requires
    /// ending the generation, not retrying or claiming rollback.
    pub unsafe fn prepare(
        &mut self,
        frame: BackbufferFrame<'_>,
        choice: PresentationChoice,
    ) -> Result<BackbufferSubmission, BackbufferError> {
        if self.retired.get() || self.gain.is_retired() {
            return Err(BridgeError::Retired.into());
        }
        let token = self.gain.token();
        if frame.generation != token {
            return Err(BridgeError::StaleGeneration.into());
        }
        if chain_identity(frame.chain)? != self.chain_id {
            return Err(BackbufferError::WrongChain);
        }
        let Some(submission) = NonZeroU64::new(frame.offer.submission) else {
            self.retired.set(true);
            return Err(PresentationError::InvalidOffer.into());
        };
        if self.last_attempt.is_some_and(|last| submission <= last) {
            return Err(BridgeError::OlderFrame.into());
        }
        self.last_attempt = Some(submission);
        let Self {
            gain,
            device,
            context,
            chain,
            device_id,
            extent,
            slots,
            normalization,
            last_prepared,
            snapshot_copies,
            copybacks,
            retired,
            ..
        } = self;
        let mut unwind = UnwindLatch {
            retired,
            armed: true,
        };
        let result = (|| {
            if frame.subject != Subject::OwnedSyntheticHost
                || frame.offer
                    != HostOfferV1::owned_stage(*extent, token, submission, OfferStage::PostUi)
            {
                return Err(PresentationError::InvalidOffer.into());
            }
            health(device)?;
            let (back, back_id) = current_backbuffer(chain, *device_id, *extent)?;
            if normalization
                .as_ref()
                .is_some_and(|(normalized, output)| back_id == normalized.id || back_id == *output)
            {
                return Err(PresentationError::Aliased.into());
            }
            let Some((normalized, output)) = normalization
                .as_ref()
                .filter(|_| choice == PresentationChoice::Gain)
            else {
                // Getter-only current qualification; no graph invocation,
                // snapshot, copyback, private binding or native draw.
                let unbound = validate_unbound(context, *slots, &[back_id]);
                health(device)?;
                unbound?;
                return Ok(BackbufferSubmission {
                    generation: token,
                    submission,
                    route: BackbufferRoute::OriginalUntouched,
                    snapshot_copies: 0,
                    draws: 0,
                    copybacks: 0,
                });
            };
            let normalized_id =
                qualify_shader_source(&normalized.texture, &normalized.srv, *device_id, *extent)?;
            if normalized_id != normalized.id || gain_output_id(gain)? != *output {
                return Err(BridgeError::WrongReceipt.into());
            }
            let ids = [back_id, normalized_id, *output];
            let next_snapshot = snapshot_copies
                .checked_add(1)
                .ok_or(PresentationError::CounterExhausted)?;
            let next_copyback = copybacks
                .checked_add(1)
                .ok_or(PresentationError::CounterExhausted)?;
            let next_draw = gain
                .issued_draws()
                .checked_add(1)
                .ok_or(PresentationError::CounterExhausted)?;
            let unbound = validate_unbound(context, *slots, &ids);
            health(device)?;
            unbound?;
            // SAFETY: actual current, same-device, ordinary equal-format
            // distinct resources, full getter-only admission before copy.
            unsafe { context.CopyResource(&normalized.texture, &back) };
            *snapshot_copies = next_snapshot;
            health(device)?;
            let copied = ColorFrame {
                generation: token,
                submission,
                subject: Subject::OwnedSyntheticHost,
                meaning: ColorMeaning::OwnedFinalDisplayEncodedSrgb,
                texture: &normalized.texture,
                srv: &normalized.srv,
            };
            let mut copyback_issued = false;
            // SAFETY: the actual private copy is the current graph input;
            // no host resource is bound by the graph. The selected native
            // result is consumed only after the graph's state restoration.
            let executed = unsafe {
                gain.submit(copied, Choice::LdrGain, |receipt| {
                    let selected = receipt.exports().next().ok_or(BridgeError::WrongReceipt)?;
                    let selected_id =
                        qualify_texture(selected.texture(), *device_id, *extent, RTV | SRV)?;
                    if selected_id != *output {
                        return Err(BridgeError::WrongReceipt.into());
                    }
                    let (current, current_id) = current_backbuffer(chain, *device_id, *extent)?;
                    if current_id != back_id {
                        return Err(PresentationError::WrongOriginal);
                    }
                    let unbound = validate_unbound(context, *slots, &ids);
                    health(device)?;
                    unbound?;
                    // Actual same current buffer, never the private graph
                    // input. Preserve the old color until this last command.
                    context.CopyResource(&current, selected.texture());
                    *copybacks = next_copyback;
                    copyback_issued = true;
                    Ok::<(), PresentationError>(())
                })
            };
            // Both the original short GetBuffer reference and the consumer's
            // reacquired reference are local to this function. The base checks
            // actual device health even after a consumer failure.
            let classify = |error, device_error| {
                if copyback_issued {
                    BackbufferError::CopybackIssued {
                        error,
                        device_error,
                    }
                } else {
                    BackbufferError::BeforeCopyback {
                        error,
                        device_error,
                    }
                }
            };
            match executed {
                Ok(()) => {}
                Err(FrameError::UseOriginal(error)) => return Err(classify(error.into(), None)),
                Err(FrameError::ConsumerFailed {
                    error,
                    device_error,
                }) => {
                    return Err(classify(error, device_error));
                }
                Err(FrameError::DeviceAfterConsumer(code)) => {
                    return Err(classify(BridgeError::Native(code).into(), Some(code)));
                }
            }
            if !copyback_issued || gain.issued_draws() != next_draw {
                return Err(classify(BridgeError::WrongReceipt.into(), None));
            }
            Ok(BackbufferSubmission {
                generation: token,
                submission,
                route: BackbufferRoute::GainCopybackIssued,
                snapshot_copies: 1,
                draws: 1,
                copybacks: 1,
            })
        })();
        unwind.armed = false;
        if result.is_ok() {
            *last_prepared = Some(submission);
        } else {
            retired.set(true);
        }
        result
    }
}
