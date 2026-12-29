//! Provisional actual D3D11 overlay renderer for the explicitly owned host only.
//! No GTA loader, external HWND discovery, global input capture, shader-pack additions,
//! GPU timing claims, or game effect/application authority. The host owns the original
//! frame and presentation; this adapter submits only a transparent local UI panel.
mod focus;
mod panel;
pub use focus::{FocusError, FocusResult, OwnedFocus};

use crate::{
    hazards,
    pass_state::{Bindings, Graphics, PassError, PassOutcome, PassScope, Range, Shader},
    resources::{
        ArenaError, CheckedRetireError, Configured, NativeView, OwnedResources, ResourceDesc,
        TextureFormat, TextureRole, Ticket,
    },
};
use gge_core::overlay::{FrameTicket, HostEpoch, Layout, Overlay, PointerHit, RenderPlan};
use panel::{MAX_BYTES, PanelSpec, Visual, paint};
use std::{marker::PhantomData, num::NonZeroU64, rc::Rc, time::Instant};
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::{Direct3D11::*, Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM},
    UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetClientRect, GetForegroundWindow},
};

const VS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const PS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/copy_ps.dxbc");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OverlayRenderError {
    LayoutUnsupported,
    NoLayout,
    WrongHost,
    StaleLayout,
    StaleFrame,
    StalePlan,
    NotFocused,
    Device,
    ForeignDevice,
    WrongTarget,
    Memory,
    Native(i32),
    Missing,
    Arena(ArenaError),
    CheckedRetire(CheckedRetireError),
    Pass(PassError),
}
impl From<ArenaError> for OverlayRenderError {
    fn from(value: ArenaError) -> Self {
        Self::Arena(value)
    }
}
impl From<PassError> for OverlayRenderError {
    fn from(value: PassError) -> Self {
        Self::Pass(value)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Submission {
    pub ticket: FrameTicket,
    /// Real elapsed overlay CPU preparation/submission duration only. Not GPU
    /// execution, swapchain present latency, FPS or proof of effect application.
    pub cpu_duration_ns: Option<NonZeroU64>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RenderOutcome {
    Bypassed,
    Submitted(Submission),
}

struct Panel {
    layout: Layout,
    spec: PanelSpec,
    ticket: Ticket,
    pixels: Vec<u8>,
    last: Option<Visual>,
}
/// Setup-only native programs, blend state and private owned panel allocation.
/// Exact host/layout/frame/capture checks prevent stale plans from drawing; the host
/// separately confirms actual DXGI presentation before `Overlay::finish_frame`.
pub struct OverlayRenderer {
    host: HostEpoch,
    panel: Option<Panel>,
    arena: OwnedResources,
    device: ID3D11Device,
    device_id: usize,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    rs: ID3D11RasterizerState,
    blend: ID3D11BlendState,
    last_frame: Option<NonZeroU64>,
    // Successful native submission, distinct from attempted last_frame
    // and the pre-draw panel pixel cache. Not itself actual presentation.
    last_submitted: Option<FrameTicket>,
    _thread: PhantomData<Rc<()>>,
}
impl OverlayRenderer {
    /// # Safety
    /// Explicit local native D3D11 device, current owned host epoch, single render
    /// thread. Serialize renderer operations and all native alias use, including
    /// the device's canonical immediate context during layout qualification.
    /// Never use an imported/wrapped, game or external-device acquisition.
    pub unsafe fn new(
        device: &ID3D11Device,
        host: HostEpoch,
        layout: Layout,
    ) -> Result<Self, OverlayRenderError> {
        let arena = unsafe {
            OwnedResources::new(
                device,
                NonZeroU64::new(MAX_BYTES).ok_or(OverlayRenderError::Memory)?,
            )?
        };
        let device_id = hazards::identity(device).map_err(|_| OverlayRenderError::Device)?;
        let (mut vs, mut ps, mut rs, mut blend) = (None, None, None, None);
        let blend_target = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_SRC_ALPHA,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ZERO,
            DestBlendAlpha: D3D11_BLEND_ONE,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        // SAFETY: existing original checked-in SM5 fullscreen/copy DXBC (Load at
        // SV_Position.xy); native blend preserves destination alpha. No SDK runtime compiler.
        unsafe {
            device
                .CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
                .map_err(|e| OverlayRenderError::Native(e.code().0))?;
            device
                .CreatePixelShader(PS, None::<&ID3D11ClassLinkage>, Some(&mut ps))
                .map_err(|e| OverlayRenderError::Native(e.code().0))?;
            device
                .CreateRasterizerState(
                    &D3D11_RASTERIZER_DESC {
                        FillMode: D3D11_FILL_SOLID,
                        CullMode: D3D11_CULL_NONE,
                        DepthClipEnable: true.into(),
                        ..Default::default()
                    },
                    Some(&mut rs),
                )
                .map_err(|e| OverlayRenderError::Native(e.code().0))?;
            device
                .CreateBlendState(
                    &D3D11_BLEND_DESC {
                        RenderTarget: [blend_target; 8],
                        ..Default::default()
                    },
                    Some(&mut blend),
                )
                .map_err(|e| OverlayRenderError::Native(e.code().0))?;
        }
        let mut this = Self {
            host,
            panel: None,
            arena,
            device: device.clone(),
            device_id,
            vs: vs.ok_or(OverlayRenderError::Missing)?,
            ps: ps.ok_or(OverlayRenderError::Missing)?,
            rs: rs.ok_or(OverlayRenderError::Missing)?,
            blend: blend.ok_or(OverlayRenderError::Missing)?,
            last_frame: None,
            last_submitted: None,
            _thread: PhantomData,
        };
        this.configure_layout(layout)?;
        Ok(this)
    }
    fn layout_health(&mut self) -> Result<(), OverlayRenderError> {
        match self.arena.check_health() {
            Ok(()) => Ok(()),
            Err(error) => {
                if matches!(error, ArenaError::DeviceRemoved(_) | ArenaError::NoDevice) {
                    self.panel = None;
                    self.last_submitted = None;
                }
                Err(error.into())
            }
        }
    }

    /// Called only at an explicit owned layout/resize change, coordinated with the
    /// overlay policy. A still-bound/unqualified old layout is preserved exactly;
    /// after a successful checked retirement the previous allocation is gone.
    /// An undersized/unqualified DPI layout then refuses rather than drawing clipped
    /// controls, as before. No normal frame calls this allocation path.
    pub fn configure_layout(&mut self, layout: Layout) -> Result<(), OverlayRenderError> {
        self.layout_health()?;
        if self.panel.as_ref().is_some_and(|p| p.layout == layout) {
            return Ok(());
        }
        if let Some(set) = self.arena.current() {
            // SAFETY: lifetime-wide serialized actual native device/context
            // contract of new; do not clear bindings to force retirement.
            let context = match unsafe { self.device.GetImmediateContext() } {
                Ok(context) => context,
                Err(_) => {
                    self.layout_health()?;
                    return Err(OverlayRenderError::CheckedRetire(
                        CheckedRetireError::UnqualifiedState,
                    ));
                }
            };
            // SAFETY: current owned set and actual canonical immediate context,
            // no interleaved owner calls until checked retirement returns.
            match unsafe { self.arena.retire_layout_unbound(set, &context) } {
                Ok(()) => {}
                Err(CheckedRetireError::Arena(error)) => {
                    if matches!(error, ArenaError::DeviceRemoved(_) | ArenaError::NoDevice) {
                        self.panel = None;
                        self.last_submitted = None;
                    }
                    return Err(error.into());
                }
                Err(error) => return Err(OverlayRenderError::CheckedRetire(error)),
            }
        }
        // Only now discard panel metadata/cache; last_frame remains the
        // existing per-host serial, including through a successful resize.
        self.panel = None;
        self.last_submitted = None;
        let spec = PanelSpec::for_layout(layout).ok_or(OverlayRenderError::LayoutUnsupported)?;
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(spec.bytes())
            .map_err(|_| OverlayRenderError::Memory)?;
        pixels.resize(spec.bytes(), 0);
        let desc = ResourceDesc::Texture {
            width: spec.width,
            height: spec.height,
            format: TextureFormat::Rgba8Unorm,
            role: TextureRole::Color,
        };
        let set = match self.arena.configure(&[desc])? {
            Configured::Allocated(set) | Configured::Unchanged(set) => set,
            Configured::Suspended => return Err(OverlayRenderError::NoLayout),
        };
        let ticket = self.arena.ticket(set, 0)?;
        self.panel = Some(Panel {
            layout,
            spec,
            ticket,
            pixels,
            last: None,
        });
        Ok(())
    }
    pub fn suspend(&mut self) {
        self.panel = None;
        self.last_submitted = None;
        self.arena.suspend();
    }

    /// Getter-only hit test for an explicitly delivered own top-level HOST
    /// client event. The cooperating owner freshly observes actual client
    /// extent and native DPI for every event (never infer DPI from texture
    /// format or the child focus sink). This adapter independently checks
    /// actual foreground/focus, client extent and native device health.
    /// No hit from an attempted, skipped, unpresented, stale or failed draw.
    pub fn hit_test_owned(
        &self,
        focus: &OwnedFocus,
        policy: &Overlay,
        plan: &RenderPlan,
        event_host: HWND,
        actual_layout: Layout,
        point: [i32; 2],
    ) -> Option<PointerHit> {
        let capture = plan.ticket.capture();
        let panel = self.panel.as_ref()?;
        if capture.host() != self.host
            || focus.epoch() != self.host
            || self.last_submitted != Some(plan.ticket)
            || panel.layout != plan.layout
            || actual_layout != plan.layout
            || !policy.is_current_presented_pointer_plan(plan)
            || !focus.authorizes(capture)
        {
            return None;
        }
        // OwnedFocus authorizes only its exact owning foreground host.
        // Match that native top-level HWND, never the dedicated child sink.
        let mut client = RECT::default();
        unsafe {
            if event_host.0.is_null()
                || GetForegroundWindow() != event_host
                || GetAncestor(event_host, GA_ROOT) != event_host
                || GetClientRect(event_host, &mut client).is_err()
                || client.left != 0
                || client.top != 0
                || u32::try_from(client.right).ok()? != actual_layout.width.get()
                || u32::try_from(client.bottom).ok()? != actual_layout.height.get()
                || self.device.GetDeviceRemovedReason().is_err()
            {
                return None;
            }
        }
        if !focus.authorizes(capture) || unsafe { GetForegroundWindow() } != event_host {
            return None;
        }
        let target = panel
            .spec
            .hit(point)
            .filter(|target| plan.controls.allows_focus(*target))?;
        Some(PointerHit::owned_presented(plan.ticket, target))
    }
    fn context(
        &self,
        ctx: &ID3D11DeviceContext,
        output: &ID3D11RenderTargetView,
        layout: Layout,
    ) -> Result<(), OverlayRenderError> {
        // SAFETY: only actual typed native device/context/view descriptor observations.
        unsafe {
            if ctx.GetType() != D3D11_DEVICE_CONTEXT_IMMEDIATE {
                return Err(OverlayRenderError::Device);
            }
            let device = ctx.GetDevice().map_err(|_| OverlayRenderError::Device)?;
            if hazards::identity(&device).map_err(|_| OverlayRenderError::Device)? != self.device_id
            {
                return Err(OverlayRenderError::ForeignDevice);
            }
            hazards::check_device(output, self.device_id)
                .map_err(|_| OverlayRenderError::ForeignDevice)?;
            let resource = output
                .GetResource()
                .map_err(|_| OverlayRenderError::WrongTarget)?;
            hazards::ordinary_resource(&resource).map_err(|_| OverlayRenderError::WrongTarget)?;
            use windows::core::Interface;
            let texture = resource
                .cast::<ID3D11Texture2D>()
                .map_err(|_| OverlayRenderError::WrongTarget)?;
            let (mut t, mut v) = (
                D3D11_TEXTURE2D_DESC::default(),
                D3D11_RENDER_TARGET_VIEW_DESC::default(),
            );
            texture.GetDesc(&mut t);
            output.GetDesc(&mut v);
            if t.Width != layout.width.get()
                || t.Height != layout.height.get()
                || t.Format != DXGI_FORMAT_R8G8B8A8_UNORM
                || t.MipLevels != 1
                || t.ArraySize != 1
                || t.SampleDesc.Count != 1
                || t.SampleDesc.Quality != 0
                || v.Format != t.Format
                || v.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE2D
                || v.Anonymous.Texture2D.MipSlice != 0
            {
                return Err(OverlayRenderError::WrongTarget);
            }
        }
        Ok(())
    }
    /// No plan means actual OFF/bypass: no native getter, upload, draw, allocation
    /// or CPU timing sample. A supplied plan must match the immutable current policy
    /// view and actual owned foreground focus capture. This returns submission only;
    /// the host must verify its real Present before reporting Presented to policy.
    ///
    /// # Safety
    /// Same explicit owned immediate-context/render-thread and the associated owned
    /// policy. No interleaved policy/native calls between render, Present and finish;
    /// current native resources with ordinary nonshared backing. Output is a
    /// distinct *already initialized* owned SDR RGBA8 composition target, not the
    /// original host scene/backbuffer; the host must unbind it before this pass
    /// and never expose the private panel allocation to other bindings. This can
    /// update private cache bytes; no host texture data except this ROI output.
    pub unsafe fn render(
        &mut self,
        ctx: &ID3D11DeviceContext,
        focus: &OwnedFocus,
        policy: &Overlay,
        plan: Option<&RenderPlan>,
        output: &ID3D11RenderTargetView,
    ) -> Result<RenderOutcome, OverlayRenderError> {
        let Some(plan) = plan else {
            self.last_submitted = None;
            return Ok(RenderOutcome::Bypassed);
        };
        let capture = plan.ticket.capture();
        if capture.host() != self.host || focus.epoch() != self.host {
            return Err(OverlayRenderError::WrongHost);
        }
        let frame = plan.ticket.frame();
        if self.last_frame.is_some_and(|last| frame <= last) {
            return Err(OverlayRenderError::StaleFrame);
        }
        let panel = self.panel.as_ref().ok_or(OverlayRenderError::NoLayout)?;
        if panel.layout != plan.layout {
            return Err(OverlayRenderError::StaleLayout);
        }
        // Authoritative pure policy check before any native focus/getter/upload,
        // frame consumption or CPU timing. A newer unsubmitted plan (or changed
        // view metadata) must not draw an older/altered visible state.
        if !policy.is_current_render_plan(plan) {
            return Err(OverlayRenderError::StalePlan);
        }
        // The newly admitted view may fail native focus/context/health or
        // subsequent draw. No old successful pointer receipt survives it.
        self.last_submitted = None;
        if !focus.authorizes(capture) {
            return Err(OverlayRenderError::NotFocused);
        }
        self.context(ctx, output, plan.layout)?;
        self.arena.check_health()?;
        // Consume an actually admitted frame once even if subsequent GPU submission
        // refuses. Policy can mark Skipped, never retry a stale render plan as current.
        self.last_frame = Some(frame);
        let started = Instant::now();
        let panel = self.panel.as_mut().ok_or(OverlayRenderError::NoLayout)?;
        let visual = Visual::from(plan);
        let NativeView::Texture { texture, srv, .. } = self.arena.view(panel.ticket)?.native else {
            return Err(OverlayRenderError::Missing);
        };
        if panel.last != Some(visual) {
            paint(panel.spec, visual, &mut panel.pixels);
            // SAFETY: the owned private ordinary default texture is generation-checked,
            // not exposed to any other stage/owner. Exact preallocated RGBA rows; D3D11
            // copies CPU bytes to owned cache before PassScope's state lease begins.
            unsafe {
                ctx.UpdateSubresource(
                    texture,
                    0,
                    None,
                    panel.pixels.as_ptr().cast(),
                    panel.spec.width * 4,
                    0,
                );
            }
            panel.last = Some(visual);
        }
        let targets = [Some(output.clone())];
        let reads = [Some(srv.clone())];
        let viewport = [D3D11_VIEWPORT {
            Width: panel.spec.width as f32,
            Height: panel.spec.height as f32,
            MinDepth: 0.,
            MaxDepth: 1.,
            ..Default::default()
        }];
        let pass = Graphics {
            vertex: Shader {
                shader: &self.vs,
                classes: &[],
            },
            pixel: Shader {
                shader: &self.ps,
                classes: &[],
            },
            vertex_bindings: Bindings::default(),
            pixel_bindings: Bindings {
                reads: Range {
                    start: 0,
                    values: &reads,
                },
                ..Default::default()
            },
            targets: &targets,
            depth: None,
            blend: Some(&self.blend),
            blend_factor: [1.; 4],
            sample_mask: u32::MAX,
            depth_stencil: None,
            stencil_ref: 0,
            rasterizer: Some(&self.rs),
            viewports: &viewport,
            scissors: &[],
        };
        // SAFETY: original FS vertex shader only SV_VertexID and copy PS only t0;
        // viewport origin0 and exact source panel extent, alpha blending on native
        // separately initialized SDR output; all actual affected-state guards apply.
        let mut scope = unsafe { PassScope::attach(ctx)? };
        match unsafe { scope.with_graphics(true, &pass, |op| op.draw()) }? {
            PassOutcome::Executed(()) => {}
            PassOutcome::Bypassed => return Err(OverlayRenderError::Missing),
        }
        drop(scope);
        // Query actual own device status; removal cannot become a successful receipt.
        unsafe { self.device.GetDeviceRemovedReason() }
            .map_err(|e| OverlayRenderError::Native(e.code().0))?;
        let cpu_duration_ns = u64::try_from(started.elapsed().as_nanos())
            .ok()
            .and_then(NonZeroU64::new);
        self.last_submitted = Some(plan.ticket);
        Ok(RenderOutcome::Submitted(Submission {
            ticket: plan.ticket,
            cpu_duration_ns,
        }))
    }
}
