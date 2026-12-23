//! Opt-in display pass for the owned wet scene. No desktop or game surface is available here.
use super::surface::lit::inputs::{FrameInputs, QualifiedHdr};
use super::{ReadMap, checked, descriptor, output, scene::Reset, texture, view};
use crate::{
    export_scene::Captured,
    frame_model::{FrameSpace, Request},
    scene_model::SIZE,
};
use gge_shader_pack::preview::{self, Action, Evidence, FrameKey, ProducerStage, View, ViewFormat};
use std::num::NonZeroU64;
use windows::{
    Win32::Graphics::{
        Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_SRV_DIMENSION_TEXTURE2D},
        Direct3D11::*,
        Dxgi::Common::*,
    },
    core::{IUnknown, Interface},
};

const COPY_META: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/manifest.json");
const FULL_VS: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const COPY_PS: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/copy_ps.dxbc");
const SDR_META: &[u8] = include_bytes!("../../../../shaders/post/preview-sdr-sm5/manifest.json");
const SDR_PS: &[u8] =
    include_bytes!("../../../../shaders/post/preview-sdr-sm5/preview_sdr_ps.dxbc");

pub(super) struct Pass {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    raster: ID3D11RasterizerState,
    target: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    readback: ID3D11Texture2D,
    hdr_reference: ID3D11Texture2D,
}

fn describe(texture: &ID3D11Texture2D, format: DXGI_FORMAT, level: u32) -> Result<View, String> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: this live resource owns its immutable descriptor and QueryInterface identity.
    unsafe { texture.GetDesc(&mut desc) };
    if desc.ArraySize != 1 || desc.MipLevels != 1 || desc.Format != format {
        return Err("unsupported export texture/view pairing".into());
    }
    let identity: IUnknown = checked("preview resource identity", texture.cast())?;
    // Only ephemeral identity for the call while both COM objects are held. Never serialize or log pointers.
    let resource =
        NonZeroU64::new(identity.as_raw() as usize as u64).ok_or("null export resource")?;
    Ok(View {
        resource,
        format: match format {
            DXGI_FORMAT_R32G32B32A32_FLOAT => ViewFormat::Rgba32Float,
            DXGI_FORMAT_R8G8B8A8_UNORM => ViewFormat::Rgba8Unorm,
            DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => ViewFormat::Rgba8Srgb,
            _ => ViewFormat::Other,
        },
        extent: [desc.Width, desc.Height],
        samples: desc.SampleDesc.Count,
        mip_level: level,
        array_slice: 0,
    })
}
impl Pass {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self, String> {
        let vs_blob = gge_shader_pack::verify_fullscreen_slices(COPY_META, FULL_VS, COPY_PS)
            .map_err(|e| format!("embedded fullscreen: {e}"))?;
        let ps_blob = gge_shader_pack::verify_preview_sdr_slices(SDR_META, SDR_PS)
            .map_err(|e| format!("embedded SDR: {e}"))?;
        let (mut vs, mut ps, mut rs) = (None, None, None);
        let rd = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: true.into(),
            ..Default::default()
        };
        // SAFETY: synchronous creation on our own device, verified immutable SM5 programs.
        unsafe {
            checked(
                "export VS",
                device.CreateVertexShader(vs_blob, None::<&ID3D11ClassLinkage>, Some(&mut vs)),
            )?;
            checked(
                "export PS",
                device.CreatePixelShader(ps_blob, None::<&ID3D11ClassLinkage>, Some(&mut ps)),
            )?;
            checked(
                "export rasterizer",
                device.CreateRasterizerState(&rd, Some(&mut rs)),
            )?;
        }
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
            vs: output(vs, "export VS")?,
            ps: output(ps, "export PS")?,
            raster: output(rs, "export raster")?,
            target,
            rtv,
            readback,
            hdr_reference,
        })
    }
    pub(super) fn capture(
        &self,
        ctx: &ID3D11DeviceContext,
        frame: &FrameInputs<'_>,
        req: Request,
    ) -> Result<Captured, String> {
        frame.with_current_hdr(ctx, req, |hdr| self.draw_verified(ctx, hdr))
    }
    fn draw_verified(
        &self,
        ctx: &ID3D11DeviceContext,
        hdr: QualifiedHdr<'_>,
    ) -> Result<Captured, String> {
        let meta = hdr.meta;
        // A packet attests its own device/context, not the device that created this particular output pass.
        // SAFETY: both immutable D3D11 views are live; compare their canonical COM owner identities.
        let (source_owner, target_owner) = unsafe {
            (
                checked("source export device", hdr.srv.GetDevice())?,
                checked("target export device", self.rtv.GetDevice())?,
            )
        };
        let source_owner: IUnknown = checked("source export device identity", source_owner.cast())?;
        let target_owner: IUnknown = checked("target export device identity", target_owner.cast())?;
        if source_owner != target_owner {
            return Err("export target belongs to another device".into());
        }
        let mut sd = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
        let mut td = D3D11_RENDER_TARGET_VIEW_DESC::default();
        // SAFETY: views belong to the still-borrowed source packet and this pass's fixed output.
        let (src_obj, dst_obj) = unsafe {
            hdr.srv.GetDesc(&mut sd);
            self.rtv.GetDesc(&mut td);
            (
                checked("export SRV resource", hdr.srv.GetResource())?,
                checked("export RTV resource", self.rtv.GetResource())?,
            )
        };
        if sd.ViewDimension != D3D_SRV_DIMENSION_TEXTURE2D
            || td.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE2D
        {
            return Err("export requires plain 2D views".into());
        }
        let src_tex: ID3D11Texture2D = checked("export SRV texture", src_obj.cast())?;
        let dst_tex: ID3D11Texture2D = checked("export RTV texture", dst_obj.cast())?;
        // SAFETY: dimensions verified above before reading the matching union arm.
        let (s_mip, t_mip) = unsafe {
            (
                sd.Anonymous.Texture2D.MostDetailedMip,
                td.Anonymous.Texture2D.MipSlice,
            )
        };
        let src = describe(&src_tex, sd.Format, s_mip)?;
        let dst = describe(&dst_tex, td.Format, t_mip)?;
        if self.target != dst_tex
            || src.extent != [meta.extent.0, meta.extent.1]
            || meta.extent != SIZE
        {
            return Err("export output or extent mismatch".into());
        }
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
        let _clean = Reset(ctx);
        // SAFETY: standalone immediate context only. Source and target are distinct validated
        // resources. ClearState is not intended for a foreign game pipeline.
        unsafe {
            ctx.ClearState();
            ctx.RSSetState(&self.raster);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: meta.extent.0 as f32,
                Height: meta.extent.1 as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.PSSetShaderResources(0, Some(&[Some(hdr.srv.clone())]));
            ctx.OMSetRenderTargets(
                Some(&[Some(self.rtv.clone())]),
                None::<&ID3D11DepthStencilView>,
            );
            ctx.ClearRenderTargetView(&self.rtv, &[1., 0., 1., 1.]);
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            ctx.PSSetShaderResources(0, Some(&[None]));
            ctx.CopyResource(&self.readback, &self.target);
            ctx.CopyResource(&self.hdr_reference, &src_tex);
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
fn reference_code(p: [f32; 4]) -> Result<[u8; 4], String> {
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
