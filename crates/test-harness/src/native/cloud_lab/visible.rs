//! Bounded optional own-window G08 tour. Actual current native cloud receipt
//! -> private F4 copy -> fixed neutral SDR post -> own RGBA8 chain -> Present.
//! No external window, file export, CPU readback or GPU timing queries here.
use super::super::{preview as display_preview, swapchain::CloudPreviewSurface};
use super::*;
use gge_gfx_d3d11::post_state::{PostScope, PreparedPost, Source};
use gge_shader_pack::preview::{self, Action, Evidence, FrameKey, ProducerStage};
use std::time::{Duration, Instant};

fn identity<T: Interface>(v: &T) -> Result<IUnknown, String> {
    checked("cloud display identity", v.cast())
}
fn texture_view(
    texture: &ID3D11Texture2D,
    format: DXGI_FORMAT,
    e: [u32; 2],
    device: &IUnknown,
) -> Result<View, String> {
    let mut d = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        texture.GetDesc(&mut d);
    }
    let actual = checked("cloud display texture device", unsafe {
        texture.GetDevice()
    })?;
    if identity(&actual)? != *device
        || [d.Width, d.Height] != e
        || d.Format != format
        || d.MipLevels != 1
        || d.ArraySize != 1
        || d.SampleDesc.Count != 1
        || d.SampleDesc.Quality != 0
    {
        return Err("cloud display texture/device/extent mismatch".into());
    }
    let id = identity(texture)?;
    Ok(View {
        resource: NonZeroU64::new(id.as_raw() as usize as u64)
            .ok_or("null cloud display texture")?,
        format: match format {
            DXGI_FORMAT_R32G32B32A32_FLOAT => ViewFormat::Rgba32Float,
            DXGI_FORMAT_R8G8B8A8_UNORM => ViewFormat::Rgba8Unorm,
            _ => return Err("unsupported cloud display format".into()),
        },
        extent: e,
        samples: 1,
        mip_level: 0,
        array_slice: 0,
    })
}
#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Stats {
    pub(super) copies: u64,
    pub(super) draws: u64,
    pub(super) accepted: u64,
    pub(super) occluded: u64,
}
pub(super) struct Display {
    device: IUnknown,
    context: IUnknown,
    owner: Rc<()>,
    extent: [u32; 2],
    generation: u64,
    copy: Tex,
    program: PreparedPost,
    last_consumed: u64,
    stats: Stats,
}
impl Display {
    pub(super) fn new(lab: &Lab<'_>, extent: [u32; 2], generation: u64) -> Result<Self, String> {
        if generation == 0
            || extent.contains(&0)
            || extent.iter().any(|&v| v > 4096)
            || extent[0]
                .checked_mul(extent[1])
                .is_none_or(|n| n > temporal::MAX_LAB_PIXELS)
        {
            return Err("invalid owned cloud display generation/extent".into());
        }
        let device = identity(lab.device)?;
        let context = identity(lab.ctx)?;
        let actual = checked("cloud display context device", unsafe {
            lab.ctx.GetDevice()
        })?;
        let immediate = checked("cloud display immediate", unsafe {
            lab.device.GetImmediateContext()
        })?;
        if identity(&actual)? != device
            || identity(&immediate)? != context
            || unsafe { lab.ctx.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE
        {
            return Err("cloud display requires actual same owned immediate context".into());
        }
        // Preallocated private base-mip SRV only, separate from the optional
        // cloud UAV result and never lent or reused as a history texture.
        let copy = Tex::new(lab.device, extent, true, false)?;
        let program = display_preview::verified_program(lab.device)?;
        Ok(Self {
            device,
            context,
            owner: lab.owner.clone(),
            extent,
            generation,
            copy,
            program,
            last_consumed: 0,
            stats: Stats::default(),
        })
    }
    pub(super) const fn stats(&self) -> Stats {
        self.stats
    }
    fn current(&self, lab: &Lab<'_>, receipt: &Receipt) -> Result<View, String> {
        let stamp = receipt.stamp;
        if !Rc::ptr_eq(&self.owner, &lab.owner)
            || !Rc::ptr_eq(&lab.owner, &receipt.owner)
            || identity(lab.device)? != self.device
            || identity(lab.ctx)? != self.context
            || !receipt.display_ready
            || receipt.displayed.get()
            || stamp.generation != self.generation
            || stamp.extent != self.extent
            || stamp.sequence == 0
            || stamp.sequence != lab.last_attempted
            || stamp.sequence <= self.last_consumed
        {
            return Err("stale, consumed or foreign owned cloud display receipt".into());
        }
        let inputs = lab
            .inputs
            .as_ref()
            .ok_or("missing current cloud producer")?;
        if inputs.generation != stamp.generation || inputs.extent != stamp.extent {
            return Err("cloud display current producer mismatch".into());
        }
        let selected = if let Some(plan) = receipt.plan {
            let frame = plan.current().frame;
            let res = lab
                .resources
                .as_ref()
                .ok_or("missing current cloud composite")?;
            if frame.generation != stamp.generation
                || frame.sequence != stamp.sequence
                || frame.extent != stamp.extent
                || res.generation != stamp.generation
                || res.extent != stamp.extent
                || receipt.slot != lab.last_slot
                || lab.previous != Some(plan.current())
            {
                return Err("cloud display current active receipt mismatch".into());
            }
            &res.composite.tex
        } else {
            if lab.previous.is_some() {
                return Err("cloud display original has active history".into());
            }
            &inputs.background.tex
        };
        if identity(selected)? != identity(&receipt.texture)? {
            return Err("cloud display selected actual texture mismatch".into());
        }
        texture_view(&receipt.texture, FORMAT, self.extent, &self.device)
    }
    /// The callback is only for the existing hidden native evidence fixture.
    /// Visible owner supplies a no-op; actual Present happens after the
    /// neutral post scope and frame-local backbuffer witness have ended.
    /// The surface's fixed cached native view/backing stays until teardown.
    pub(super) fn submit(
        &mut self,
        lab: &Lab<'_>,
        receipt: &Receipt,
        surface: &CloudPreviewSurface,
        inspect: impl FnOnce(&ID3D11Texture2D) -> Result<(), String>,
    ) -> Result<&'static str, String> {
        let selected = self.current(lab, receipt)?;
        let src = self.copy.evidence()?;
        if texture_view(&self.copy.tex, FORMAT, self.extent, &self.device)? != src
            || selected.resource == src.resource
        {
            return Err("cloud display private copy aliases or differs from selected input".into());
        }
        let stamp = receipt.stamp;
        let key = FrameKey {
            device_generation: NonZeroU64::new(stamp.generation)
                .ok_or("zero display generation")?,
            frame_id: NonZeroU64::new(stamp.sequence).ok_or("zero display sequence")?,
        };
        let status = surface.submit(lab.device, |back, rtv| {
            let dst = texture_view(back, DXGI_FORMAT_R8G8B8A8_UNORM, self.extent, &self.device)?;
            let mut td = D3D11_RENDER_TARGET_VIEW_DESC::default();
            let backing = unsafe {
                rtv.GetDesc(&mut td);
                checked("cloud display RTV backing", rtv.GetResource())?
            };
            if td.Format != DXGI_FORMAT_R8G8B8A8_UNORM
                || td.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE2D
                || identity(&backing)? != identity(back)?
                || dst.resource == src.resource
                || dst.resource == selected.resource
                || unsafe { td.Anonymous.Texture2D }.MipSlice != 0
            {
                return Err("unqualified actual distinct cloud display RTV".into());
            }
            let action = preview::select(
                true,
                key,
                Some(Evidence {
                    frame: key,
                    proven_view: src,
                    stage: ProducerStage::OwnedPreUiSceneLinearRec709,
                }),
                src,
                dst,
            )
            .map_err(|why| format!("owner cloud neutral SDR refused: {why:?}"))?;
            if action != Action::DrawNeutralSdr {
                return Err("owned cloud preview requires actual neutral SDR draw".into());
            }
            // A real display attempt is single-use, even on a later native
            // failure. The original/composite was fully submitted on this
            // same private context and every cloud binding has been cleared.
            self.last_consumed = stamp.sequence;
            receipt.displayed.set(true);
            unsafe {
                lab.ctx.CopyResource(&self.copy.tex, &receipt.texture);
            }
            self.stats.copies += 1;
            checked("cloud display copy device health", unsafe {
                lab.device.GetDeviceRemovedReason()
            })?;
            {
                let srv = self
                    .copy
                    .srv
                    .as_ref()
                    .ok_or("missing private cloud display SRV")?;
                let mut scope = unsafe { PostScope::attach_prepared(lab.ctx, &self.program) }
                    .map_err(|e| format!("owned cloud post scope: {e:?}"))?;
                unsafe {
                    scope.with_private_output(Source::VerifiedOwnedLinear, srv, rtv, |triangle| {
                        triangle.draw()
                    })
                }
                .map_err(|e| format!("owned cloud neutral draw: {e:?}"))?;
            }
            self.stats.draws += 1;
            checked("cloud display draw device health", unsafe {
                lab.device.GetDeviceRemovedReason()
            })?;
            inspect(back)
        })?;
        match status {
            "accepted" => self.stats.accepted += 1,
            "occluded" => self.stats.occluded += 1,
            _ => return Err("unknown owned cloud Present result".into()),
        }
        Ok(status)
    }
}
/// No timer/query objects, polling or hidden evidence work in the visible
/// loop. Execute exactly the actual owner's submitted march/resolve closures.
pub(super) struct Untimed;
impl WorkTiming for Untimed {
    fn admit_frame(&self, _frame: u64) -> Result<(), String> {
        Ok(())
    }
    fn poll_frame(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn original(&mut self, _frame: u64, _source: &ID3D11Texture2D) -> Result<(), String> {
        Ok(())
    }
    fn passes(
        &mut self,
        _frame: u64,
        _output: &ID3D11Texture2D,
        march: impl FnOnce() -> Result<(), String>,
        resolve: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        march()?;
        resolve()
    }
}
pub(super) fn run(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    pack: &CloudTemporalPack,
    quality: Quality,
) -> Result<String, String> {
    let extent = cloud_scene::CAPTURE_EXTENT;
    let mut lab = Lab::without_readback(device, ctx, pack);
    let mut display = Display::new(&lab, extent, 1)?;
    let surface = CloudPreviewSurface::new(device, extent, true)?;
    surface.show()?;
    let mut enabled = true;
    let mut last_title = None;
    let mut timing = Untimed;
    let (mut original, mut active) = (0u64, 0u64);
    let mut stopped = "finished";
    let period = Duration::from_nanos(1_000_000_000 / u64::from(cloud_scene::TIMEBASE));
    'tour: for tick in 0..cloud_scene::CAPTURE_FRAMES {
        if !surface.poll(&mut enabled)? {
            stopped = "cancelled";
            break;
        }
        let start = Instant::now();
        let cycle = cloud_scene::light_cycle_frame(tick + 1, 1, tick, extent, quality)?;
        let scene = cycle.scene()?;
        let before = lab.dispatches;
        let receipt = lab.render_for_display(
            enabled,
            CoveredFrame::full(cycle.frame),
            &scene,
            &mut timing,
        )?;
        let clouds = receipt.plan.is_some();
        if lab.dispatches - before != if clouds { 2 } else { 0 } {
            return Err("owned cloud preview optional work count mismatch".into());
        }
        if clouds {
            active += 1;
        } else {
            original += 1;
        }
        if last_title != Some((enabled, clouds)) {
            surface.title(enabled, clouds)?;
            last_title = Some((enabled, clouds));
        }
        if display.submit(&lab, &receipt, &surface, |_| Ok(()))? == "occluded" {
            stopped = "occluded";
            break;
        }
        // Authored 30-Hz tick spacing, not a measured presentation rate. Do
        // not burst to catch up if actual computation is slower; the tour
        // may take longer in wall time. Service only our own posted messages.
        let deadline = start + period;
        loop {
            if !surface.poll(&mut enabled)? {
                stopped = "cancelled";
                break 'tour;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            std::thread::sleep(remaining.min(Duration::from_millis(10)));
        }
    }
    let stats = display.stats();
    let frames = active + original;
    if lab.dispatches != active * 2
        || stats.copies != frames
        || stats.draws != frames
        || stats.accepted + stats.occluded != frames
    {
        return Err("owned cloud preview separate dispatch/display counters disagree".into());
    }
    Ok(format!(
        "OWNED_CLOUD_PREVIEW scope=owned_synthetic_not_game stopped={stopped} completed_ticks={frames} authored_ticks={} cloud_original={original} cloud_active={active} cloud_dispatches={} display_copies={} display_draws={} present_accepted={} present_occluded={} no_readback_no_gpu_timing",
        cloud_scene::CAPTURE_FRAMES,
        lab.dispatches,
        stats.copies,
        stats.draws,
        stats.accepted,
        stats.occluded
    ))
}
