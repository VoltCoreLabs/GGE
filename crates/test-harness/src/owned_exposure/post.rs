//! Explicit owned post peer on the existing private HDR source. Its Neutral
//! route is a separate fixed scene-linear -> encoded SDR pass, not Auto exposure.
use super::*;
use gge_gfx_d3d11::post_state::{PostError, PostScope, PreparedPost, Source as PostSource};
use gge_presets::owned_intent::PostRoute;

const SDR_META: &[u8] = include_bytes!("../../../../shaders/post/preview-sdr-sm5/manifest.json");
const SDR_PS: &[u8] =
    include_bytes!("../../../../shaders/post/preview-sdr-sm5/preview_sdr_ps.dxbc");

#[derive(Debug)]
pub enum Failure {
    Exposure(Error),
    Neutral(PostError),
}
impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Exposure(error)
    }
}
impl From<PostError> for Failure {
    fn from(error: PostError) -> Self {
        Self::Neutral(error)
    }
}
impl Failure {
    pub fn is_request_refusal(&self) -> bool {
        matches!(self, Self::Exposure(error) if error.is_request_refusal())
    }
}

struct NeutralTarget {
    program: PreparedPost,
    rtv: ID3D11RenderTargetView,
    texture: ID3D11Texture2D,
}
impl NeutralTarget {
    fn qualified(&self, setup: &Setup) -> Result<(), Error> {
        let consumer = &setup.sdr;
        if same(&self.texture, &setup.source)?
            || same(&self.texture, &setup.hdr)?
            || same(&self.texture, consumer)?
            || !same(&native(unsafe { self.rtv.GetResource() })?, &self.texture)?
            || !same(&native(unsafe { self.texture.GetDevice() })?, &setup.device)?
            || !same(&native(unsafe { consumer.GetDevice() })?, &setup.device)?
        {
            return Err(Error::Foreign);
        }
        for (resource, bind) in [
            (&self.texture, D3D11_BIND_RENDER_TARGET.0 as u32),
            (consumer, 0),
        ] {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { resource.GetDesc(&mut desc) };
            if desc.Width != W
                || desc.Height != H
                || desc.MipLevels != 1
                || desc.ArraySize != 1
                || desc.Format != DXGI_FORMAT_R8G8B8A8_UNORM
                || desc.SampleDesc.Count != 1
                || desc.SampleDesc.Quality != 0
                || desc.Usage != D3D11_USAGE_DEFAULT
                || desc.BindFlags != bind
                || desc.CPUAccessFlags != 0
                || desc.MiscFlags != 0
            {
                return Err(Error::Receipt);
            }
        }
        native(unsafe { setup.device.GetDeviceRemovedReason() })
    }
}

pub struct PostSetup {
    neutral: NeutralTarget,
    base: Setup,
}
impl PostSetup {
    /// # Safety
    /// Same private live-device, owner-thread contract as `Setup::new`.
    pub unsafe fn new(device: &ID3D11Device, generation: u64) -> Result<Self, Failure> {
        gge_shader_pack::verify_fullscreen_slices(COPY_META, VS, COPY)
            .map_err(|_| Error::ShaderPack)?;
        gge_shader_pack::verify_preview_sdr_slices(SDR_META, SDR_PS)
            .map_err(|_| Error::ShaderPack)?;
        let base = unsafe { Setup::new(device, generation) }?;
        let program = unsafe { PreparedPost::new(device) }?;
        let texture = texture(
            device,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D11_BIND_RENDER_TARGET.0 as u32,
        )?;
        let mut rtv = None;
        native(unsafe { device.CreateRenderTargetView(&texture, None, Some(&mut rtv)) })?;
        let neutral = NeutralTarget {
            program,
            rtv: object(rtv)?,
            texture,
        };
        neutral.qualified(&base)?;
        Ok(Self { neutral, base })
    }
    /// Exclusive lease; no separate Auto owner or alias is exposed.
    /// # Safety
    /// Same exclusive canonical immediate owner/context contract as `Setup::attach`.
    pub unsafe fn attach<'a>(
        &'a mut self,
        context: &'a ID3D11DeviceContext,
    ) -> Result<PostLab<'a>, Failure> {
        self.neutral.qualified(&self.base)?;
        Ok(PostLab {
            base: unsafe { self.base.attach(context) }?,
            neutral: &self.neutral,
            last: None,
            runtime_session: None,
            neutral_draws: 0,
            poisoned: false,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PostKind {
    Original,
    Neutral,
    AutoCold,
    AutoWarm,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PostSubmission {
    pub frame: u64,
    pub revision: u64,
    pub kind: PostKind,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PostCounts {
    pub auto_dispatches: u64,
    pub auto_draws: u64,
    pub neutral_draws: u64,
}
pub struct PostCapture {
    pub receipt: PostSubmission,
    pub bytes: Vec<u8>,
}
pub struct PostLab<'a> {
    base: Lab<'a>,
    neutral: &'a NeutralTarget,
    last: Option<PostSubmission>,
    runtime_session: Option<gge_ipc::protocol::SessionId>,
    neutral_draws: u64,
    poisoned: bool,
}
impl PostLab<'_> {
    pub fn counts(&self) -> PostCounts {
        let (auto_dispatches, auto_draws) = self.base.counts();
        PostCounts {
            auto_dispatches,
            auto_draws,
            neutral_draws: self.neutral_draws,
        }
    }
    pub fn latest(&self) -> Option<PostSubmission> {
        self.last
    }
    /// Separate actual owner callback and receipt. No old Auto-profile/live-GPU
    /// route is published for this peer, including during Auto frames.
    pub fn submit_frame(&mut self, runtime: &mut RuntimeOwner) -> Result<PostSubmission, Failure> {
        if self.poisoned {
            return Err(Error::Poisoned.into());
        }
        if self
            .runtime_session
            .is_some_and(|id| id != runtime.session())
            || runtime.submitted_frames() != self.last.map_or(0, |r| r.frame)
        {
            return Err(Error::Foreign.into());
        }
        let frame = runtime
            .submitted_frames()
            .checked_add(1)
            .ok_or(Error::Capacity)?;
        let mut submitted = None;
        let result = runtime.submit_frame(|preset| -> Result<(), Failure> {
            let route = owned_intent::post(preset).map_err(|_| Error::InvalidConfig)?;
            self.poisoned = true;
            let kind = match route {
                PostRoute::Neutral => {
                    self.render_neutral(frame)?;
                    PostKind::Neutral
                }
                PostRoute::Original | PostRoute::Auto => {
                    match (route, self.base.render(frame, preset)?) {
                        (PostRoute::Original, Kind::Original) => PostKind::Original,
                        (PostRoute::Auto, Kind::Cold) => PostKind::AutoCold,
                        (PostRoute::Auto, Kind::Warm) => PostKind::AutoWarm,
                        _ => return Err(Error::Receipt.into()),
                    }
                }
            };
            submitted = Some(kind);
            Ok(())
        });
        if let Err(why) = result {
            let error = match why {
                FrameError::Submit(error) => error,
                FrameError::Capacity => Error::Capacity.into(),
                FrameError::Protocol(error) => Error::Protocol(error).into(),
            };
            // Only a refusal before any native work may retain prior authority.
            if !error.is_request_refusal() {
                self.poisoned = true;
            }
            return Err(error);
        }
        if runtime.submitted_frames() != frame || submitted.is_none() {
            return Err(Error::Receipt.into());
        }
        let actual = PostSubmission {
            frame,
            revision: runtime.revision(),
            kind: submitted.expect("actual native callback"),
        };
        self.runtime_session = Some(runtime.session());
        self.last = Some(actual);
        self.poisoned = false;
        Ok(actual)
    }

    fn render_neutral(&mut self, frame: u64) -> Result<(), Failure> {
        let base = &mut self.base;
        let setup = base.setup;
        self.neutral.qualified(setup)?;
        let before = base.counts();
        let next = self.neutral_draws.checked_add(1).ok_or(Error::Capacity)?;
        // The native shader discards invalid samples. This exact private chart
        // is independently finite/nonnegative with qualified alpha, so every
        // pixel is actually overwritten without stale/discarded output.
        let image = source_pixels(frame);
        if image.iter().any(|pixel| {
            !pixel.iter().all(|v| v.is_finite())
                || pixel[..3].iter().any(|v| *v < 0.)
                || !(0. ..=1.).contains(&pixel[3])
        }) {
            return Err(Error::Receipt.into());
        }
        if base.last_meter.is_some() {
            // Retire actual graph history; never reinterpret an accepted Auto
            // meter as the Neutral input or a later resumed Auto prior.
            base.graph.invalidate_history().map_err(Error::Graph)?;
        }
        unsafe {
            base.context.UpdateSubresource(
                &setup.source,
                0,
                None,
                image.as_ptr().cast(),
                W * 16,
                0,
            );
            {
                let mut scope = PostScope::attach_prepared(base.context, &self.neutral.program)?;
                scope.with_private_output(
                    PostSource::VerifiedOwnedLinear,
                    &setup.srv,
                    &self.neutral.rtv,
                    |triangle| triangle.draw(),
                )?;
            }
            self.neutral_draws = next;
            // Both are distinct, exact RGBA8_UNORM allocations qualified above.
            // No second transfer: publish the already encoded bytes by copy.
            base.context.CopyResource(&setup.sdr, &self.neutral.texture);
            base.context.Flush();
        }
        native(unsafe { setup.device.GetDeviceRemovedReason() })?;
        if base.counts() != before {
            return Err(Error::Receipt.into());
        }
        base.last_meter = None;
        Ok(())
    }

    /// Explicit potentially blocking diagnostic, never part of live submission.
    pub fn readback(&self) -> Result<PostCapture, Failure> {
        if self.poisoned {
            return Err(Error::Poisoned.into());
        }
        let receipt = self.last.ok_or(Error::Receipt)?;
        let (source, bytes_per_pixel) = if receipt.kind == PostKind::Original {
            (&self.base.setup.hdr, 16)
        } else {
            (&self.base.setup.sdr, 4)
        };
        Ok(PostCapture {
            receipt,
            bytes: self.base.readback_bytes(source, bytes_per_pixel)?,
        })
    }
}
