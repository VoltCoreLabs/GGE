//! Private owned GPU fixture. No game hooks or arbitrary shared context state.
use super::{
    pipeline::{self, Auto, Bind, Output},
    policy::{self, Action, Attempt, HudProof, HudStage, SceneParams, SourceProof, Stamp, Targets},
    sdr_support::*,
};
use gge_shader_pack::{
    ExposurePack,
    exposure::{Mode, Settings},
    preview::{ProducerStage, View, ViewFormat},
};
use std::num::NonZeroU64;
use windows::{
    Win32::Graphics::{Direct3D::D3D_SRV_DIMENSION_TEXTURE2D, Direct3D11::*, Dxgi::Common::*},
    core::{IUnknown, Interface},
};

fn owner<T: Interface>(v: &T) -> R<IUnknown> {
    Ok(v.cast()?)
}
fn shape(g: &Gpu, t: &ID3D11Texture2D, format: DXGI_FORMAT, extent: [u32; 2]) -> R<View> {
    let d = Gpu::desc(t);
    // SAFETY: this live native texture's immutable device/descriptor identity is queried only.
    let dev = unsafe { t.GetDevice()? };
    if owner(&dev)? != owner(&g.device)?
        || (
            d.Width,
            d.Height,
            d.MipLevels,
            d.ArraySize,
            d.SampleDesc.Count,
            d.SampleDesc.Quality,
            d.Format,
        ) != (extent[0], extent[1], 1, 1, 1, 0, format)
    {
        return Err("invalid owned texture format/extent/device".into());
    }
    let identity = owner(t)?;
    let v = View {
        resource: NonZeroU64::new(identity.as_raw() as usize as u64)
            .ok_or("null native identity")?,
        format: match format {
            HDR => ViewFormat::Rgba32Float,
            SDR => ViewFormat::Rgba8Unorm,
            DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => ViewFormat::Rgba8Srgb,
            _ => return Err("unsupported native G01 view format".into()),
        },
        extent,
        samples: 1,
        mip_level: 0,
        array_slice: 0,
    };
    Ok(v)
}
fn srv(
    g: &Gpu,
    t: &ID3D11Texture2D,
    view: &ID3D11ShaderResourceView,
    format: DXGI_FORMAT,
    extent: [u32; 2],
) -> R<View> {
    let v = shape(g, t, format, extent)?;
    let mut desc = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
    // SAFETY: live owned SRV. GetResource returns an owned COM reference; union read after tag check.
    let backing = unsafe { view.GetResource()? };
    unsafe {
        view.GetDesc(&mut desc);
    }
    if owner(t)? != owner(&backing)?
        || desc.Format != format
        || desc.ViewDimension != D3D_SRV_DIMENSION_TEXTURE2D
    {
        return Err("native G01 SRV backing/type mismatch".into());
    }
    let mip = unsafe { desc.Anonymous.Texture2D };
    if mip.MostDetailedMip != 0 || mip.MipLevels != 1 {
        return Err("native G01 SRV mip mismatch".into());
    }
    Ok(v)
}
fn rtv(
    g: &Gpu,
    t: &ID3D11Texture2D,
    view: &ID3D11RenderTargetView,
    format: DXGI_FORMAT,
) -> R<View> {
    let v = shape(g, t, format, policy::EXTENT)?;
    let mut desc = D3D11_RENDER_TARGET_VIEW_DESC::default();
    // SAFETY: real owned RTV with initialized descriptor output and returned backing reference.
    let backing = unsafe { view.GetResource()? };
    unsafe {
        view.GetDesc(&mut desc);
    }
    if owner(t)? != owner(&backing)?
        || desc.Format != format
        || desc.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE2D
    {
        return Err("native G01 RTV backing/type mismatch".into());
    }
    if unsafe { desc.Anonymous.Texture2D }.MipSlice != 0 {
        return Err("native G01 RTV mip mismatch".into());
    }
    Ok(v)
}
fn make_srv(g: &Gpu, t: &ID3D11Texture2D, format: DXGI_FORMAT) -> R<ID3D11ShaderResourceView> {
    let mut out = None;
    let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
            },
        },
    };
    // SAFETY: exact explicit typed mip-zero view of the owned texture.
    unsafe {
        g.device
            .CreateShaderResourceView(t, Some(&desc), Some(&mut out))?;
    }
    take(out, "G01 SRV")
}
fn make_rtv(g: &Gpu, t: &ID3D11Texture2D, format: DXGI_FORMAT) -> R<ID3D11RenderTargetView> {
    let mut out = None;
    let desc = D3D11_RENDER_TARGET_VIEW_DESC {
        Format: format,
        ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 },
        },
    };
    // SAFETY: exact explicit typed mip-zero view, no sRGB hardware transfer.
    unsafe {
        g.device
            .CreateRenderTargetView(t, Some(&desc), Some(&mut out))?;
    }
    take(out, "G01 RTV")
}
pub(super) fn input(g: &Gpu, format: DXGI_FORMAT, upload: Option<&[u8]>) -> R<Bind> {
    let texture = g.tex(format, D3D11_BIND_SHADER_RESOURCE.0 as u32, upload)?;
    let srv = make_srv(g, &texture, format)?;
    Ok(Bind { texture, srv })
}
fn target(
    g: &Gpu,
    format: DXGI_FORMAT,
    readable: bool,
) -> R<(Output, Option<ID3D11ShaderResourceView>)> {
    let flags = D3D11_BIND_RENDER_TARGET.0 as u32
        | if readable {
            D3D11_BIND_SHADER_RESOURCE.0 as u32
        } else {
            0
        };
    let texture = g.tex(format, flags, None)?;
    let rtv = make_rtv(g, &texture, format)?;
    let srv = if readable {
        Some(make_srv(g, &texture, format)?)
    } else {
        None
    };
    Ok((Output { texture, rtv }, srv))
}
fn source_proof(g: &Gpu, stamp: Stamp, layer: &Bind, stage: ProducerStage) -> R<SourceProof> {
    let format = match stage {
        ProducerStage::OwnedAlreadyEncodedSrgb => SDR,
        _ => HDR,
    };
    Ok(SourceProof {
        stamp,
        view: srv(g, &layer.texture, &layer.srv, format, policy::EXTENT)?,
        stage,
    })
}
fn hud_proof(g: &Gpu, stamp: Stamp, layer: &Bind) -> R<HudProof> {
    Ok(HudProof {
        stamp,
        view: srv(g, &layer.texture, &layer.srv, SDR, policy::EXTENT)?,
        stage: HudStage::OwnedEncodedDisplay,
    })
}
/// A loan cannot survive an overwrite by the mutable producer (Rust borrowing), and its
/// authority/stamp is minted only after the actual source draw. Display/mixed fixtures are
/// immutable producer-owned textures. No caller-supplied stage can upgrade either kind.
#[derive(Clone, Copy)]
pub(super) struct SourceLoan<'a> {
    bind: &'a Bind,
    proof: SourceProof,
    clock_ns: u64,
    cut: bool,
}
impl SourceLoan<'_> {
    pub fn proof(self) -> SourceProof {
        self.proof
    }
}
pub(super) struct ImmutableSource {
    bind: Bind,
    proof: SourceProof,
    clock_ns: u64,
}
impl ImmutableSource {
    pub fn encoded(g: &Gpu, stamp: Stamp, clock_ns: u64, pixels: &[u8]) -> R<Self> {
        let bind = input(g, SDR, Some(pixels))?;
        let proof = source_proof(g, stamp, &bind, ProducerStage::OwnedAlreadyEncodedSrgb)?;
        Ok(Self {
            bind,
            proof,
            clock_ns,
        })
    }
    pub fn mixed_hdr(g: &Gpu, stamp: Stamp, clock_ns: u64, pixels: &[[f32; 4]]) -> R<Self> {
        let bind = input(g, HDR, Some(&bytes(pixels.as_flattened())))?;
        let proof = source_proof(g, stamp, &bind, ProducerStage::PostUiOrUnknown)?;
        Ok(Self {
            bind,
            proof,
            clock_ns,
        })
    }
    pub fn loan(&self) -> SourceLoan<'_> {
        SourceLoan {
            bind: &self.bind,
            proof: self.proof,
            clock_ns: self.clock_ns,
            cut: false,
        }
    }
    pub fn texture(&self) -> &ID3D11Texture2D {
        &self.bind.texture
    }
}
#[derive(Clone, Copy)]
pub(super) struct HudLoan<'a> {
    bind: &'a Bind,
    proof: HudProof,
}
impl HudLoan<'_> {
    pub fn proof(self) -> HudProof {
        self.proof
    }
}
pub(super) struct HudProducer {
    layers: [Bind; 2],
}
impl HudProducer {
    pub fn new(g: &Gpu, a: &[[u8; 4]], b: &[[u8; 4]]) -> R<Self> {
        Ok(Self {
            layers: [
                input(g, SDR, Some(a.as_flattened()))?,
                input(g, SDR, Some(b.as_flattened()))?,
            ],
        })
    }
    pub fn loan(&self, g: &Gpu, stamp: Stamp, variant: bool) -> R<HudLoan<'_>> {
        let bind = &self.layers[usize::from(variant)];
        Ok(HudLoan {
            bind,
            proof: hud_proof(g, stamp, bind)?,
        })
    }
    pub fn layer(&self, variant: bool) -> &Bind {
        &self.layers[usize::from(variant)]
    }
}
pub(super) struct Producer {
    pub source: Bind,
    rtv: ID3D11RenderTargetView,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    raster: ID3D11RasterizerState,
    cb: ID3D11Buffer,
    attempt: Attempt,
    current: Option<(SourceProof, u64, bool)>,
    last_clock: Option<(gge_shader_pack::preview::FrameKey, u64)>,
}
impl Producer {
    pub fn new(g: &Gpu, vs: &[u8], ps: &[u8]) -> R<Self> {
        let (output, s) = target(g, HDR, true)?;
        let source = Bind {
            texture: output.texture,
            srv: take(s, "scene SRV")?,
        };
        let (vs, ps) = g.stage(vs, ps)?;
        let mut cb = None;
        let d = D3D11_BUFFER_DESC {
            ByteWidth: 32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        // SAFETY: exact 32 byte typed owned cbuffer, filled before draw.
        unsafe {
            g.device.CreateBuffer(&d, None, Some(&mut cb))?;
        }
        Ok(Self {
            source,
            rtv: output.rtv,
            vs,
            ps,
            raster: g.fullscreen_raster()?,
            cb: take(cb, "synthetic scene cbuffer")?,
            attempt: Attempt::default(),
            current: None,
            last_clock: None,
        })
    }
    pub fn loan(&self) -> R<SourceLoan<'_>> {
        let (proof, clock_ns, cut) = self.current.ok_or("no current submitted HDR source")?;
        Ok(SourceLoan {
            bind: &self.source,
            proof,
            clock_ns,
            cut,
        })
    }
    pub fn draw(
        &mut self,
        g: &Gpu,
        stamp: Stamp,
        params: SceneParams,
        clock_ns: u64,
        cut: bool,
    ) -> R<SourceProof> {
        if stamp.frame.device_generation != NonZeroU64::MIN {
            return Err("foreign owned producer generation".into());
        }
        if self.last_clock.is_some_and(|(frame, time)| {
            clock_ns < time || stamp.frame == frame && clock_ns != time
        }) {
            return Err("producer clock cannot rewind or retime same camera frame".into());
        }
        self.attempt
            .admit(stamp)
            .map_err(|e| format!("scene stale: {e:?}"))?;
        self.current = None;
        self.last_clock = Some((stamp.frame, clock_ns));
        let wire = params
            .wire()
            .map_err(|e| format!("bad synthetic scene settings: {e:?}"))?;
        let source_proof = source_proof(
            g,
            stamp,
            &self.source,
            ProducerStage::OwnedPreUiSceneLinearRec709,
        )?;
        if rtv(g, &self.source.texture, &self.rtv, HDR)? != source_proof.view {
            return Err("native producer output and source identities differ".into());
        }
        // SAFETY: all private device/context and verified typed programs. No HUD resource is
        // available to this producer, no source texture or display-referred color in its draw.
        unsafe {
            g.ctx
                .UpdateSubresource(&self.cb, 0, None, wire.as_ptr().cast(), 0, 0);
        }
        g.bind_viewport(&self.raster);
        unsafe {
            g.ctx.IASetInputLayout(None::<&ID3D11InputLayout>);
            g.ctx.VSSetShader(&self.vs, None);
            g.ctx.PSSetShader(&self.ps, None);
            g.ctx
                .PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            g.ctx.OMSetRenderTargets(
                Some(&[Some(self.rtv.clone())]),
                None::<&ID3D11DepthStencilView>,
            );
            g.ctx.Draw(3, 0);
            g.ctx
                .OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            g.ctx.PSSetConstantBuffers(0, Some(&[None]));
            g.ctx.PSSetShader(None::<&ID3D11PixelShader>, None);
            g.ctx.VSSetShader(None::<&ID3D11VertexShader>, None);
        }
        unsafe {
            g.device.GetDeviceRemovedReason()?;
        }
        self.current = Some((source_proof, clock_ns, cut));
        Ok(source_proof)
    }
}
struct Composite {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    raster: ID3D11RasterizerState,
}
impl Composite {
    fn new(g: &Gpu, vs: &[u8], ps: &[u8]) -> R<Self> {
        let (vs, ps) = g.stage(vs, ps)?;
        Ok(Self {
            vs,
            ps,
            raster: g.fullscreen_raster()?,
        })
    }
    fn dispatch(
        &self,
        g: &Gpu,
        views: [&ID3D11ShaderResourceView; 4],
        out: &ID3D11RenderTargetView,
    ) {
        let inputs = views.map(|v| Some(v.clone()));
        g.bind_viewport(&self.raster);
        // SAFETY: this fixture owns the immediate context; exact reflected t0..3 and distinct
        // typed output, no blending/depth/external renderer. Unbind all touched reads and RTV.
        unsafe {
            g.ctx.IASetInputLayout(None::<&ID3D11InputLayout>);
            g.ctx.VSSetShader(&self.vs, None);
            g.ctx.PSSetShader(&self.ps, None);
            g.ctx.PSSetShaderResources(0, Some(&inputs));
            g.ctx
                .OMSetRenderTargets(Some(&[Some(out.clone())]), None::<&ID3D11DepthStencilView>);
            g.ctx.Draw(3, 0);
            g.ctx
                .OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            g.ctx
                .PSSetShaderResources(0, Some(&[None, None, None, None]));
            g.ctx.PSSetShader(None::<&ID3D11PixelShader>, None);
            g.ctx.VSSetShader(None::<&ID3D11VertexShader>, None);
        }
    }
}
struct Active {
    auto: Auto,
    scene: Output,
    scene_srv: ID3D11ShaderResourceView,
    display: Output,
    composite: Composite,
    hud_draws: usize,
}
impl Active {
    fn new(g: &Gpu, pack: ExposurePack, vs: &[u8], hud_ps: &[u8]) -> R<Self> {
        let (scene, s) = target(g, SDR, true)?;
        let (display, _) = target(g, SDR, false)?;
        Ok(Self {
            auto: Auto::new(g, pack, vs)?,
            scene,
            scene_srv: take(s, "SDR source SRV")?,
            display,
            composite: Composite::new(g, vs, hud_ps)?,
            hud_draws: 0,
        })
    }
    fn targets(&self, g: &Gpu) -> R<Targets> {
        let scene_sdr = srv(g, &self.scene.texture, &self.scene_srv, SDR, policy::EXTENT)?;
        if scene_sdr != rtv(g, &self.scene.texture, &self.scene.rtv, SDR)? {
            return Err("scene-display SRV/RTV mismatch".into());
        }
        Ok(Targets {
            scene_sdr,
            display: rtv(g, &self.display.texture, &self.display.rtv, SDR)?,
        })
    }
}
pub(super) struct Frame<'a> {
    pub stamp: Stamp,
    pub clock_ns: u64,
    pub cut: bool,
    pub enabled: bool,
    pub source: SourceLoan<'a>,
    pub source_proof: Option<SourceProof>,
    pub hud: Option<(HudLoan<'a>, HudProof)>,
}
pub(super) struct Submitted {
    pub texture: ID3D11Texture2D,
    pub mode: Option<Mode>,
}
struct QualifiedInputs {
    source: View,
    hud: Option<(View, HudProof)>,
    action: Action,
}
pub(super) struct Lab<'a> {
    g: &'a Gpu,
    pack: Option<ExposurePack>,
    vs: &'a [u8],
    hud_ps: &'a [u8],
    active: Option<Active>,
    attempt: Attempt,
}
impl<'a> Lab<'a> {
    pub fn new(g: &'a Gpu, pack: ExposurePack, vs: &'a [u8], hud_ps: &'a [u8]) -> Self {
        Self {
            g,
            pack: Some(pack),
            vs,
            hud_ps,
            active: None,
            attempt: Attempt::default(),
        }
    }
    pub fn counts(&self) -> (usize, usize) {
        self.active
            .as_ref()
            .map_or((0, 0), |a| (a.auto.submitted, a.hud_draws))
    }
    pub fn allocated(&self) -> bool {
        self.active.is_some()
    }
    fn disable(&mut self, frame: &Frame<'_>) -> R<()> {
        // Existing Auto disabled path clears only history stamp; no meter, draw, copy or query.
        if let Some(a) = self.active.as_mut() {
            let mut req = pipeline::request(
                frame.stamp.submission.get(),
                frame.stamp.frame.frame_id.get(),
                frame.clock_ns,
                Gpu::view(&frame.source.bind.texture),
            );
            req.enabled = false;
            req.evidence = None;
            if a.auto
                .submit(self.g, frame.source.bind, &a.scene, req)?
                .is_some()
            {
                return Err("disabled Auto submitted".into());
            }
        }
        Ok(())
    }
    pub fn submit(&mut self, frame: Frame<'_>) -> R<Submitted> {
        if frame.stamp.frame.device_generation != NonZeroU64::MIN {
            return Err("foreign G01 generation".into());
        }
        if frame.source.proof.stamp != frame.stamp
            || frame.source.clock_ns != frame.clock_ns
            || frame.source.cut != frame.cut
        {
            return Err(
                "requested source/stamp/clock/cut is not the current producer submission".into(),
            );
        }
        self.attempt
            .admit(frame.stamp)
            .map_err(|e| format!("G01 attempt refused: {e:?}"))?;
        if !frame.enabled {
            self.disable(&frame)?;
            return Ok(Submitted {
                texture: frame.source.bind.texture.clone(),
                mode: None,
            });
        }
        let input_result = (|| -> R<QualifiedInputs> {
            // Actual native shape+canonical identity, never authoritative stage inferred from format.
            let format = Gpu::desc(&frame.source.bind.texture).Format;
            let source = srv(
                self.g,
                &frame.source.bind.texture,
                &frame.source.bind.srv,
                format,
                policy::EXTENT,
            )?;
            if frame.source_proof != Some(frame.source.proof) {
                return Err("request source proof is not the current producer authority".into());
            }
            let first = policy::admit_source(true, frame.stamp, source, frame.source_proof)
                .map_err(|e| format!("G01 source refused: {e:?}"))?;
            if first == Action::Original {
                return Ok(QualifiedInputs {
                    source,
                    hud: None,
                    action: first,
                });
            }
            let hud = frame
                .hud
                .map(|(layer, p)| {
                    if p != layer.proof || p.stamp != frame.stamp {
                        return Err("HUD proof is not the current immutable producer loan".into());
                    }
                    srv(
                        self.g,
                        &layer.bind.texture,
                        &layer.bind.srv,
                        SDR,
                        policy::EXTENT,
                    )
                    .map(|v| (v, p))
                })
                .transpose()?;
            let action = policy::admit_inputs(true, frame.stamp, source, frame.source_proof, hud)
                .map_err(|e| format!("G01 inputs refused: {e:?}"))?;
            Ok(QualifiedInputs {
                source,
                hud,
                action,
            })
        })();
        let QualifiedInputs {
            source,
            hud,
            action,
        } = match input_result {
            Ok(a) => a,
            Err(e) => {
                self.disable(&frame)?;
                return Err(e);
            }
        };
        if action == Action::Original {
            self.disable(&frame)?;
            return Ok(Submitted {
                texture: frame.source.bind.texture.clone(),
                mode: None,
            });
        }
        if self.active.is_none() {
            self.active = Some(Active::new(
                self.g,
                self.pack
                    .take()
                    .ok_or("verified exposure pack unavailable")?,
                self.vs,
                self.hud_ps,
            )?);
        }
        // Exact actual target and native input roles qualified before the first exposure submission.
        let a = self.active.as_mut().ok_or("no active owned G01")?;
        let targets = a.targets(self.g)?;
        if policy::select(
            true,
            frame.stamp,
            source,
            frame.source_proof,
            hud,
            Some(targets),
        )
        .map_err(|e| format!("G01 final plan refused: {e:?}"))?
            != Action::ExposureThenHud
        {
            return Err("unexpected G01 bypass".into());
        }
        let hud_layer = frame.hud.ok_or("missing verified HUD")?.0;
        let mut request = pipeline::request(
            frame.stamp.submission.get(),
            frame.stamp.frame.frame_id.get(),
            frame.clock_ns,
            Gpu::view(&frame.source.bind.texture),
        );
        request.tick.camera_cut = frame.cut;
        request.settings = Settings::default();
        // Existing checked Auto path reads only actual pre-HUD source. Its private input view
        // descriptor uses the exact texture pointer; canonical actual backing already verified.
        let mode = a
            .auto
            .submit(self.g, frame.source.bind, &a.scene, request)?
            .ok_or("active G01 exposure bypassed")?;
        let result = (|| -> R<Submitted> {
            let state = a.auto.state();
            let state_srv = make_srv(self.g, state, HDR)?;
            let state_view = srv(self.g, state, &state_srv, HDR, [1, 1])?;
            if [
                source.resource,
                hud.ok_or("absent HUD proof")?.0.resource,
                targets.scene_sdr.resource,
                targets.display.resource,
            ]
            .contains(&state_view.resource)
            {
                return Err("aliased resolved exposure state".into());
            }
            // State/current HDR are validity guards only. HUD is never sampled by Auto and its RGB
            // is not multiplied by EV nor tone mapped in the final display composition.
            a.composite.dispatch(
                self.g,
                [
                    &a.scene_srv,
                    &hud_layer.bind.srv,
                    &state_srv,
                    &frame.source.bind.srv,
                ],
                &a.display.rtv,
            );
            a.hud_draws += 1;
            // SAFETY: private device status after native submissions; no claim of GPU-completion timing.
            unsafe {
                self.g.device.GetDeviceRemovedReason()?;
            }
            Ok(Submitted {
                texture: a.display.texture.clone(),
                mode: Some(mode),
            })
        })();
        if result.is_err() {
            self.disable(&frame)?;
        }
        result
    }
    pub fn observed(&self) -> R<Observed> {
        let a = self.active.as_ref().ok_or("not allocated")?;
        Ok(Observed {
            state: super::diagnostic::state_values(self.g, a.auto.state())?,
            hist: super::diagnostic::hist_values(self.g, &a.auto.histogram)?,
            scene: self.g.read(&a.scene.texture)?,
            display: self.g.read(&a.display.texture)?,
        })
    }
    pub fn defense(&self, source: &Bind, hud: &Bind) -> R<()> {
        let a = self.active.as_ref().ok_or("no active defence source")?;
        let g = self.g;
        let sentinel = [255, 0, 255, 255].repeat(PIXELS);
        let clear = || unsafe {
            g.ctx
                .ClearRenderTargetView(&a.display.rtv, &[1., 0., 1., 1.]);
        };
        let scalar = |values: [f32; 4]| -> R<Bind> {
            let d = D3D11_TEXTURE2D_DESC {
                Width: 1,
                Height: 1,
                MipLevels: 1,
                ArraySize: 1,
                Format: HDR,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            };
            let init = D3D11_SUBRESOURCE_DATA {
                pSysMem: values.as_ptr().cast(),
                SysMemPitch: 16,
                ..Default::default()
            };
            let mut out = None;
            unsafe {
                g.device.CreateTexture2D(&d, Some(&init), Some(&mut out))?;
            }
            let texture = take(out, "negative meter")?;
            let srv = make_srv(g, &texture, HDR)?;
            Ok(Bind { texture, srv })
        };
        // Direct defensive shader fixtures intentionally bypass host admission. Real owned
        // DXBC and typed resources. No invalid meter or malformed HDR can publish stale SDR.
        for v in [
            [0.; 4],
            [f32::NAN, 0., 0., 1.],
            [13., 0., 0., 1.],
            [0., 0., 0., 25.],
            [0., 0., 0., 0.5],
            [0., 13., 0., 1.],
            [0., 0., 13., 1.],
        ] {
            let state = scalar(v)?;
            clear();
            a.composite.dispatch(
                g,
                [&a.scene_srv, &hud.srv, &state.srv, &source.srv],
                &a.display.rtv,
            );
            if g.read(&a.display.texture)? != sentinel {
                return Err("invalid resolved exposure changed final display".into());
            }
        }
        let valid = scalar([0., 0., 0., 1.])?;
        let mut pixels = vec![[0.25, 0.5, 1., 1.]; PIXELS];
        pixels[0][0] = f32::NAN;
        pixels[1][0] = -1.;
        pixels[2][3] = 2.;
        let bad = input(g, HDR, Some(&bytes(pixels.as_flattened())))?;
        clear();
        a.composite.dispatch(
            g,
            [&a.scene_srv, &hud.srv, &valid.srv, &bad.srv],
            &a.display.rtv,
        );
        let observed = g.read(&a.display.texture)?;
        if observed[..12] != sentinel[..12] || observed[12..] == sentinel[12..] {
            return Err(
                "invalid HDR pixels contaminated final display or valid pixels did not render"
                    .into(),
            );
        }
        clear();
        a.composite.dispatch(
            g,
            [&a.scene_srv, &hud.srv, &source.srv, &source.srv],
            &a.display.rtv,
        );
        if g.read(&a.display.texture)? != sentinel {
            return Err("wrong exposure-state dimensions wrote final display".into());
        }
        // Actual same-format wrong-view backing must fail canonical identity preflight.
        let foreign = input(g, SDR, Some(&[0; PIXELS * 4]))?;
        if srv(g, &hud.texture, &foreign.srv, SDR, policy::EXTENT).is_ok() {
            return Err("foreign native HUD view accepted".into());
        }
        Ok(())
    }
}
#[derive(Debug, PartialEq)]
pub(super) struct Observed {
    pub state: [f32; 4],
    pub hist: [u32; 256],
    pub scene: Vec<u8>,
    pub display: Vec<u8>,
}
pub(super) fn float_pixels(g: &Gpu, t: &ID3D11Texture2D) -> R<Vec<[f32; 4]>> {
    let bytes = g.read(t)?;
    let (chunks, tail) = bytes.as_chunks::<16>();
    if !tail.is_empty() {
        return Err("bad owned HDR readback bytes".into());
    }
    Ok(chunks
        .iter()
        .map(|b| {
            std::array::from_fn(|i| f32::from_le_bytes(b[i * 4..(i + 1) * 4].try_into().unwrap()))
        })
        .collect())
}
