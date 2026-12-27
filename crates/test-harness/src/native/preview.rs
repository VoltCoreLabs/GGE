//! Opt-in display pass for the owned wet scene. No desktop or game surface is available here.
use super::surface::lit::inputs::{FrameInputs, QualifiedHdr};
use super::{ReadMap, checked, descriptor, texture, view};
use crate::{
    export_scene::Captured,
    frame_model::{FrameSpace, Request},
    owned_preview_plan::{Execution, Plan},
    scene_model::SIZE,
};
use gge_gfx_d3d11::post_state::{PostScope, PreparedPost, Source};
use gge_shader_pack::preview::{self, Action, Evidence, FrameKey, ProducerStage, View, ViewFormat};
use std::num::NonZeroU64;
use windows::{
    Win32::Graphics::{Direct3D::D3D_SRV_DIMENSION_TEXTURE2D, Direct3D11::*, Dxgi::Common::*},
    core::{IUnknown, Interface},
};

const COPY_META: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/manifest.json");
const FULL_VS: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const COPY_PS: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/copy_ps.dxbc");
const SDR_META: &[u8] = include_bytes!("../../../../shaders/post/preview-sdr-sm5/manifest.json");
const SDR_PS: &[u8] =
    include_bytes!("../../../../shaders/post/preview-sdr-sm5/preview_sdr_ps.dxbc");

/// The output is private to this owner: there is no SRV exposure or other binding path.
struct Output {
    program: PreparedPost,
    target: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    readback: ID3D11Texture2D,
    hdr_reference: ID3D11Texture2D,
}

pub(super) struct Pass<'ctx> {
    context: &'ctx ID3D11DeviceContext,
    source: ID3D11Texture2D,
    generation: NonZeroU64,
    off: Plan,
    on: Plan,
    output: Option<Output>,
}

pub(super) enum Export<'a> {
    Original(&'a ID3D11ShaderResourceView),
    Display(Captured),
}

fn identity<T: Interface>(value: &T) -> Result<IUnknown, String> {
    checked("preview COM identity", value.cast())
}

fn describe(texture: &ID3D11Texture2D, format: DXGI_FORMAT, level: u32) -> Result<View, String> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: this live resource owns its immutable descriptor and QueryInterface identity.
    unsafe { texture.GetDesc(&mut desc) };
    if desc.ArraySize != 1
        || desc.MipLevels != 1
        || desc.Format != format
        || desc.SampleDesc.Count != 1
        || desc.SampleDesc.Quality != 0
        || level != 0
        || (desc.Width, desc.Height) != SIZE
    {
        return Err("unsupported export texture/view pairing or extent".into());
    }
    let id = identity(texture)?;
    // Ephemeral identity while both COM objects are held, not a persistent ID or log value.
    let resource = NonZeroU64::new(id.as_raw() as usize as u64).ok_or("null export resource")?;
    Ok(View {
        resource,
        format: match format {
            DXGI_FORMAT_R32G32B32A32_FLOAT => ViewFormat::Rgba32Float,
            DXGI_FORMAT_R8G8B8A8_UNORM => ViewFormat::Rgba8Unorm,
            _ => return Err("unsupported graph color format".into()),
        },
        extent: [desc.Width, desc.Height],
        samples: desc.SampleDesc.Count,
        mip_level: level,
        array_slice: 0,
    })
}

impl<'ctx> Pass<'ctx> {
    /// Plan both variants once for the producer's fixed generation and source backing.
    /// Disabled construction creates no preview shader/target/staging objects.
    pub(super) fn new(
        device: &ID3D11Device,
        context: &'ctx ID3D11DeviceContext,
        generation: NonZeroU64,
        source: &ID3D11Texture2D,
        allocate_output: bool,
    ) -> Result<Self, String> {
        // SAFETY: owned, live D3D11 objects; read-only ownership checks.
        let (ctx_device, src_device, immediate) = unsafe {
            (
                checked("preview context device", context.GetDevice())?,
                checked("preview source device", source.GetDevice())?,
                checked("preview immediate context", device.GetImmediateContext())?,
            )
        };
        if identity(device)? != identity(&ctx_device)?
            || identity(device)? != identity(&src_device)?
            || identity(context)? != identity(&immediate)?
            || unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE
        {
            return Err("preview requires the producer's owned immediate device".into());
        }
        describe(source, DXGI_FORMAT_R32G32B32A32_FLOAT, 0)?;
        let on = Plan::new(SIZE, true).map_err(|e| format!("preview on plan: {e:?}"))?;
        let off = Plan::new(SIZE, false).map_err(|e| format!("preview off plan: {e:?}"))?;
        let output = allocate_output.then(|| Output::new(device)).transpose()?;
        Ok(Self {
            context,
            source: source.clone(),
            generation,
            off,
            on,
            output,
        })
    }

    /// The consumer runs inside the qualified producer loan. The original view is borrowed
    /// and must not be cloned and retained as evidence for another frame. An owned `Captured`
    /// can leave the loan, but its bytes and metadata attest only to this validated capture;
    /// they grant no access to the private target or evidence for future content.
    pub(super) fn with_export<R>(
        &mut self,
        ctx: &ID3D11DeviceContext,
        frame: &FrameInputs<'_>,
        req: Request,
        enabled: bool,
        consume: impl for<'loan> FnOnce(Export<'loan>) -> Result<R, String>,
    ) -> Result<R, String> {
        // Reject a same-number frame from a different producer/context before any binding.
        if identity(self.context)? != identity(ctx)? {
            return Err("export target belongs to another device or context".into());
        }
        frame.with_current_hdr(ctx, req, |hdr| {
            let execution = if enabled { &self.on } else { &self.off }.execution()?;
            let meta = hdr.meta;
            if meta.key.generation != self.generation || meta.extent != SIZE {
                return Err("preview plan generation or extent mismatch".into());
            }
            let mut sd = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
            // SAFETY: live source borrowed through the current producer packet. Query only.
            let src_obj = unsafe {
                hdr.srv.GetDesc(&mut sd);
                checked("export SRV resource", hdr.srv.GetResource())?
            };
            if sd.ViewDimension != D3D_SRV_DIMENSION_TEXTURE2D
                || sd.Format != DXGI_FORMAT_R32G32B32A32_FLOAT
            {
                return Err("export requires the exact HDR 2D view".into());
            }
            // SAFETY: view dimension just checked.
            let sub = unsafe { sd.Anonymous.Texture2D };
            if sub.MostDetailedMip != 0
                || sub.MipLevels != 1
                || identity(&src_obj)? != identity(&self.source)?
            {
                return Err("export requires the plan's exact HDR backing/base mip".into());
            }
            let src = describe(&self.source, sd.Format, sub.MostDetailedMip)?;
            match execution {
                Execution::Original => consume(Export::Original(hdr.srv)),
                Execution::NeutralSdr => {
                    let output = self
                        .output
                        .as_mut()
                        .ok_or("preview output not configured")?;
                    consume(Export::Display(output.draw_verified(
                        ctx,
                        &self.source,
                        src,
                        hdr,
                    )?))
                }
            }
        })
    }
}

#[cfg(test)]
impl Pass<'_> {
    /// Independent test setup/readback, never reached on a production off or refusal path.
    pub(super) fn poison_output(&self) {
        let target = &self.output.as_ref().expect("test configured target").rtv;
        // SAFETY: private fixture target, no concurrent context calls.
        unsafe {
            self.context
                .ClearRenderTargetView(target, &[1., 0., 1., 1.]);
        }
    }
    pub(super) fn output_bytes(&self) -> Vec<u8> {
        let out = self.output.as_ref().expect("test configured target");
        unsafe {
            self.context.CopyResource(&out.readback, &out.target);
        }
        let mut bytes = Vec::new();
        ReadMap::new(self.context, &out.readback)
            .unwrap()
            .rows(SIZE, |_, row| {
                bytes.extend_from_slice(row);
                Ok(())
            })
            .unwrap();
        bytes
    }
}

/// The same fixed verified neutral display program for both explicitly owned
/// producers. Device-only setup; no intermediate capture or context loan.
pub(super) fn verified_program(device: &ID3D11Device) -> Result<PreparedPost, String> {
    gge_shader_pack::verify_fullscreen_slices(COPY_META, FULL_VS, COPY_PS)
        .map_err(|e| format!("embedded fullscreen: {e}"))?;
    gge_shader_pack::verify_preview_sdr_slices(SDR_META, SDR_PS)
        .map_err(|e| format!("embedded SDR: {e}"))?;
    // SAFETY: explicit fixture-owned device on its owner thread; immutable setup only.
    unsafe { PreparedPost::new(device) }.map_err(|e| format!("preview program: {e:?}"))
}

impl Output {
    fn new(device: &ID3D11Device) -> Result<Self, String> {
        let program = verified_program(device)?;
        let d = descriptor(SIZE.0, SIZE.1);
        let target = texture(device, &d)?;
        let rtv = view(device, &target)?;
        let readback = texture(
            device,
            &D3D11_TEXTURE2D_DESC {
                BindFlags: 0,
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..d
            },
        )?;
        let hdr_reference = texture(
            device,
            &D3D11_TEXTURE2D_DESC {
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                BindFlags: 0,
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..d
            },
        )?;
        Ok(Self {
            program,
            target,
            rtv,
            readback,
            hdr_reference,
        })
    }

    fn draw_verified(
        &mut self,
        ctx: &ID3D11DeviceContext,
        src_tex: &ID3D11Texture2D,
        src: View,
        hdr: QualifiedHdr<'_>,
    ) -> Result<Captured, String> {
        let meta = hdr.meta;
        let mut td = D3D11_RENDER_TARGET_VIEW_DESC::default();
        // SAFETY: private output is alive; query before any GPU mutation.
        let dst_obj = unsafe {
            self.rtv.GetDesc(&mut td);
            checked("export RTV resource", self.rtv.GetResource())?
        };
        if td.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE2D
            || td.Format != DXGI_FORMAT_R8G8B8A8_UNORM
            || identity(&dst_obj)? != identity(&self.target)?
        {
            return Err("export RTV does not match plan output backing/format".into());
        }
        // SAFETY: checked union discriminant.
        let dst = describe(&self.target, td.Format, unsafe {
            td.Anonymous.Texture2D.MipSlice
        })?;
        let key = FrameKey {
            device_generation: meta.key.generation,
            frame_id: NonZeroU64::new(meta.key.frame).ok_or("zero source frame")?,
        };
        let stage = match meta.space {
            FrameSpace::OwnedSyntheticPreOverlayLinearRec709 => {
                ProducerStage::OwnedPreUiSceneLinearRec709
            }
        };
        let action = preview::select(
            true,
            key,
            Some(Evidence {
                frame: key,
                proven_view: src,
                stage,
            }),
            src,
            dst,
        )
        .map_err(|e| format!("display preview refused: {e:?}"))?;
        if action != Action::DrawNeutralSdr {
            return Err("preview did not authorize a new SDR render".into());
        }

        // SAFETY: output has no SRV exposure and all uses here are serialized. The only write is
        // this scope's sole RTV0 and the only other use a later readback copy. The scope validates
        // input/output device, whole-resource aliasing, views and empty OM before any bindings.
        {
            // SAFETY: short exclusive loan of the qualified owner context.
            // The producer and these later readback calls may use aliases only
            // after this scope drops. No per-frame shader/state creation.
            let mut scope = unsafe { PostScope::attach_prepared(ctx, &self.program) }
                .map_err(|e| format!("preview scope: {e:?}"))?;
            unsafe {
                scope.with_private_output(
                    Source::VerifiedOwnedLinear,
                    hdr.srv,
                    &self.rtv,
                    |triangle| triangle.draw(),
                )
            }
            .map_err(|e| format!("preview graph pass refused: {e:?}"))?;
        }
        // The triangle covers this one-sample viewport, but the PS can discard invalid samples.
        // Do not assume initialization or clear over missing writes: the readback oracle below
        // rejects invalid HDR or mismatched pixels before returning Captured. It is not timing evidence.
        // SAFETY: scope restored the empty OM and the original PS t0; distinct private staging.
        unsafe {
            ctx.CopyResource(&self.readback, &self.target);
            ctx.CopyResource(&self.hdr_reference, src_tex);
        }
        let mut rgba = Vec::with_capacity(SIZE.0 as usize * SIZE.1 as usize * 4);
        ReadMap::new(ctx, &self.readback)?.rows(meta.extent, |_, row| {
            rgba.extend_from_slice(row);
            Ok(())
        })?;
        // Compare against a copy of the exact bound HDR resource, including
        // transparent sky, all borders and row orientation. This oracle never writes an image.
        let mut pixels = rgba.as_chunks::<4>().0.iter();
        let compare_row = |y: u32, row: &[u8]| -> Result<(), String> {
            for (x, p) in row.as_chunks::<16>().0.iter().enumerate() {
                let actual = pixels.next().ok_or("short preview image")?;
                let expected = reference_code(super::surface::texel(p))?;
                let bad_rgb = (0..3).any(|c| actual[c].abs_diff(expected[c]) > 1);
                if actual[3] != expected[3] || bad_rgb {
                    return Err(format!(
                        "display/HDR mismatch ({x},{y}): {actual:?}, expected {expected:?}"
                    ));
                }
            }
            Ok(())
        };
        ReadMap::new(ctx, &self.hdr_reference)?.rows_for_format(
            meta.extent,
            DXGI_FORMAT_R32G32B32A32_FLOAT,
            compare_row,
        )?;
        if pixels.next().is_some() {
            return Err("long preview image".into());
        }
        Ok(Captured {
            generation: key.device_generation.get(),
            frame: key.frame_id.get(),
            submission: hdr.submission.get(),
            tick: meta.clock.tick,
            camera: meta.current.position,
            lamp: hdr.lamp,
            size: meta.extent,
            rgba,
        })
    }
}

/// Independent double-precision check of the shipped fixed knee and one display transfer.
/// Only compares a measured readback. The fixture never synthesizes output PNGs from this.
pub(super) fn reference_code(p: [f32; 4]) -> Result<[u8; 4], String> {
    if !p.iter().all(|v| v.is_finite())
        || p[..3].iter().any(|v| *v < 0.)
        || !(0.0..=1.0).contains(&p[3])
    {
        return Err("outside preview input contract".into());
    }
    let v = p.map(f64::from);
    let peak = v[0].max(v[1]).max(v[2]);
    let mapped = if peak <= 0.25 {
        peak
    } else if peak >= 4. {
        1.
    } else {
        1. - 0.75 * ((4. - peak) / 3.75).powi(5)
    };
    let scale = if peak == 0. { 1. } else { mapped / peak };
    let encode = |c: f64| {
        let c = c * scale;
        let s = if c <= 0.0031308 {
            12.92 * c
        } else {
            1.055 * c.powf(1. / 2.4) - 0.055
        };
        (255. * s).round_ties_even() as u8
    };
    Ok([
        encode(v[0]),
        encode(v[1]),
        encode(v[2]),
        (p[3] * 255.).round_ties_even() as u8,
    ])
}
