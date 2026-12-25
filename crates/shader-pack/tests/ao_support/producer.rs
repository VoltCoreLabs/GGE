//! Actual owned depth/normal/motion rasterization using the existing verified surface-motion ABI.
//! Synthetic static geometry only; no game buffers or source inference.
use super::{
    gpu::{Gpu, Image, Kind, R, Tex, take},
    scene,
};
use gge_shader_pack::{SurfaceMotionPack, ao::Frame};
use std::num::NonZeroU64;
use windows::{
    Win32::Graphics::{
        Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Direct3D11::*, Dxgi::Common::*,
    },
    core::s,
};

pub(super) struct Slot {
    pub depth: Tex,
    pub normal: Tex,
    pub motion: Tex,
    pub original: Tex,
    pub ambient: Tex,
}
impl Slot {
    fn new(g: &Gpu, e: [u32; 2]) -> R<Self> {
        Ok(Self {
            depth: Tex::new(g, e, Kind::Depth, None)?,
            normal: Tex::new(g, e, Kind::Render, None)?,
            motion: Tex::new(g, e, Kind::Render, None)?,
            original: Tex::new(g, e, Kind::Input, None)?,
            ambient: Tex::new(g, e, Kind::Input, None)?,
        })
    }
}
struct Resources {
    extent: [u32; 2],
    generation: NonZeroU64,
    slots: [Slot; 2],
}
struct Submitted {
    frame: Frame,
    slot: usize,
    prior: Option<Frame>,
}
pub(super) struct Loan<'a> {
    frame: Frame,
    current: &'a Slot,
    previous: Option<(Frame, &'a Slot)>,
}
impl<'a> Loan<'a> {
    pub fn frame(&self) -> Frame {
        self.frame
    }
    pub fn current(&self) -> &'a Slot {
        self.current
    }
    pub fn previous(&self) -> Option<(Frame, &'a Slot)> {
        self.previous
    }
}
pub(super) struct Observed {
    pub depth: Vec<f32>,
    pub normal: Image,
    pub motion: Image,
    pub original: Image,
    pub ambient: Image,
    pub truth: Vec<scene::Pixel>,
}
pub(super) struct Producer<'a> {
    g: &'a Gpu,
    vs: ID3D11VertexShader,
    first: ID3D11PixelShader,
    history: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    vb: ID3D11Buffer,
    cb: ID3D11Buffer,
    raster: ID3D11RasterizerState,
    depth: ID3D11DepthStencilState,
    vertex_count: u32,
    resources: Option<Resources>,
    current: Option<Submitted>,
    last_attempt: Option<Frame>,
    last_slot: usize,
}
impl<'a> Producer<'a> {
    pub fn new(g: &'a Gpu, pack: &SurfaceMotionPack) -> R<Self> {
        let (mut vs, mut first, mut history, mut layout, mut depth) =
            (None, None, None, None, None);
        let attrs = [
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("POSITION"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("NORMAL"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 12,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
        ];
        let dd = D3D11_DEPTH_STENCIL_DESC {
            DepthEnable: true.into(),
            DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
            DepthFunc: D3D11_COMPARISON_LESS,
            ..Default::default()
        };
        // SAFETY: exact verified shipped surface-motion bytes and declared 40-B input signature.
        unsafe {
            g.device
                .CreateVertexShader(&pack.surface_vs, None, Some(&mut vs))?;
            g.device
                .CreatePixelShader(&pack.surface_no_history_ps, None, Some(&mut first))?;
            g.device
                .CreatePixelShader(&pack.surface_history_ps, None, Some(&mut history))?;
            g.device
                .CreateInputLayout(&attrs, &pack.surface_vs, Some(&mut layout))?;
            g.device.CreateDepthStencilState(&dd, Some(&mut depth))?;
        }
        let vertices = scene::vertices();
        let vb_bytes: Vec<_> = vertices
            .as_flattened()
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        Ok(Self {
            g,
            vs: take(vs, "surface VS")?,
            first: take(first, "surface first PS")?,
            history: take(history, "surface motion PS")?,
            layout: take(layout, "surface input layout")?,
            vb: g.buffer(
                vb_bytes.len() as u32,
                D3D11_BIND_VERTEX_BUFFER,
                Some(&vb_bytes),
            )?,
            cb: g.buffer(144, D3D11_BIND_CONSTANT_BUFFER, None)?,
            raster: g.raster()?,
            depth: take(depth, "surface depth state")?,
            vertex_count: vertices.len() as u32,
            resources: None,
            current: None,
            last_attempt: None,
            last_slot: 0,
        })
    }
    pub fn draw(&mut self, frame: Frame) -> R<()> {
        if self.last_attempt.is_some_and(|p| {
            frame.stamp.submission <= p.stamp.submission
                || frame.stamp.generation < p.stamp.generation
                || frame.stamp.generation == p.stamp.generation
                    && (frame.stamp.frame < p.stamp.frame
                        || frame.clock_ns < p.clock_ns
                        || frame.stamp.frame == p.stamp.frame && frame.clock_ns != p.clock_ns)
        }) {
            return Err("stale/retimed actual surface producer attempt".into());
        }
        self.last_attempt = Some(frame);
        let prev = self.current.take();
        // The upstream producer's validation does not depend on optional AO settings.
        let geometry_frame = Frame {
            settings: scene::frame(
                1,
                1,
                frame.extent,
                [0.; 3],
                0,
                gge_shader_pack::ao::Quality::Low,
                false,
            )
            .settings,
            ..frame
        };
        geometry_frame
            .validate()
            .map_err(|e| format!("owned geometry frame: {e:?}"))?;
        let reallocate = self
            .resources
            .as_ref()
            .is_none_or(|r| r.extent != frame.extent || r.generation != frame.stamp.generation);
        if reallocate {
            self.resources = Some(Resources {
                extent: frame.extent,
                generation: frame.stamp.generation,
                slots: [
                    Slot::new(self.g, frame.extent)?,
                    Slot::new(self.g, frame.extent)?,
                ],
            });
        }
        let r = self
            .resources
            .as_ref()
            .ok_or("missing owned geometry slots")?;
        let slot = 1 - self.last_slot;
        let current = &r.slots[slot];
        let prior = prev
            .filter(|p| {
                !reallocate
                    && !frame.camera_cut
                    && p.frame.projection == frame.projection
                    && p.frame.stamp.submission.get().checked_add(1)
                        == Some(frame.stamp.submission.get())
                    && frame.clock_ns.saturating_sub(p.frame.clock_ns) <= 250_000_000
                    && p.slot == self.last_slot
            })
            .map(|p| p.frame);
        let wire = scene::uniform(frame, prior);
        let g = self.g;
        // SAFETY: actual serialized owned context. DSV and normal/motion RTV are distinct;
        // previous depth SRV from different slot, only in verified history permutation.
        unsafe {
            g.ctx
                .UpdateSubresource(&self.cb, 0, None, wire.as_ptr().cast(), 0, 0);
            let normal = current.normal.rtv.as_ref().ok_or("no normal RTV")?;
            let motion = current.motion.rtv.as_ref().ok_or("no motion RTV")?;
            let dsv = current.depth.dsv.as_ref().ok_or("no D32 DSV")?;
            g.ctx.ClearRenderTargetView(normal, &[0.; 4]);
            g.ctx.ClearRenderTargetView(motion, &[0.; 4]);
            g.ctx.ClearDepthStencilView(dsv, D3D11_CLEAR_DEPTH.0, 1., 0);
            g.ctx.RSSetState(&self.raster);
            g.ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: frame.extent[0] as f32,
                Height: frame.extent[1] as f32,
                MinDepth: 0.,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            g.ctx
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            g.ctx.IASetInputLayout(&self.layout);
            g.ctx.IASetVertexBuffers(
                0,
                1,
                Some([Some(self.vb.clone())].as_ptr()),
                Some(&40),
                Some(&0),
            );
            g.ctx.VSSetShader(&self.vs, None);
            g.ctx
                .VSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            g.ctx
                .PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            g.ctx.PSSetShader(
                if prior.is_some() {
                    &self.history
                } else {
                    &self.first
                },
                None,
            );
            let old = if prior.is_some() {
                r.slots[1 - slot].depth.read_view()?
            } else {
                None
            };
            g.ctx.PSSetShaderResources(0, Some(&[old]));
            g.ctx.OMSetDepthStencilState(&self.depth, 0);
            g.ctx
                .OMSetRenderTargets(Some(&[Some(normal.clone()), Some(motion.clone())]), dsv);
            g.ctx.Draw(self.vertex_count, 0);
            g.ctx
                .OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            g.ctx.PSSetShaderResources(0, Some(&[None]));
            g.ctx.VSSetConstantBuffers(0, Some(&[None]));
            g.ctx.PSSetConstantBuffers(0, Some(&[None]));
            g.ctx.VSSetShader(None::<&ID3D11VertexShader>, None);
            g.ctx.PSSetShader(None::<&ID3D11PixelShader>, None);
        }
        // Explicit owned diffuse ambient and original scene color chart, independent of actual
        // geometry readback. The fixture later independently verifies all native raster pixels
        // align with the same analytic world planes; this is not game lighting integration.
        let expected = scene::pixels(frame);
        let original: Vec<_> = expected.iter().map(|p| p.original).collect();
        let ambient: Vec<_> = expected.iter().map(|p| p.ambient).collect();
        current.original.upload(g, &original)?;
        current.ambient.upload(g, &ambient)?;
        g.device_ok()?;
        self.current = Some(Submitted { frame, slot, prior });
        self.last_slot = slot;
        Ok(())
    }
    pub fn loan(&self) -> R<Loan<'_>> {
        let s = self
            .current
            .as_ref()
            .ok_or("no current successful native producer submission")?;
        let r = self.resources.as_ref().ok_or("no owned native slots")?;
        Ok(Loan {
            frame: s.frame,
            current: &r.slots[s.slot],
            previous: s.prior.map(|p| (p, &r.slots[1 - s.slot])),
        })
    }
    pub fn observe(&self) -> R<Observed> {
        let frame = self.loan()?;
        let g = self.g;
        let depth = g.depth(&frame.current.depth)?;
        let normal = g.floats(&frame.current.normal)?;
        let motion = g.floats(&frame.current.motion)?;
        let original = g.floats(&frame.current.original)?;
        let ambient = g.floats(&frame.current.ambient)?;
        let truth = scene::pixels(frame.frame);
        let prior_depth = frame.previous.map(|(_, v)| g.depth(&v.depth)).transpose()?;
        for (i, p) in truth.iter().enumerate() {
            if !depth[i].is_finite()
                || (depth[i] - p.depth).abs() > 1e-6
                || p.kind == scene::Kind::Sky && depth[i] != 1.
                || normal[i]
                    .into_iter()
                    .zip(p.normal)
                    .any(|(a, b)| !a.is_finite() || (a - b).abs() > 1e-6)
            {
                return Err(format!(
                    "actual native D32/normal pixel {i}: {} {:?} vs {} {:?}",
                    depth[i], normal[i], p.depth, p.normal
                )
                .into());
            }
            let px = [
                i as u32 % frame.frame.extent[0],
                i as u32 / frame.frame.extent[0],
            ];
            let mv = scene::motion(
                frame.frame,
                frame
                    .previous
                    .zip(prior_depth.as_deref())
                    .map(|((f, _), d)| (f, d)),
                px[0],
                px[1],
                *p,
            );
            if motion[i][2..] != mv[2..]
                || motion[i][..2]
                    .iter()
                    .zip(mv)
                    .any(|(&a, b)| !a.is_finite() || (a - b).abs() > 2e-5)
            {
                return Err(format!("actual motion pixel {i}: {:?} vs {mv:?}", motion[i]).into());
            }
            if original[i] != p.original || ambient[i] != p.ambient {
                return Err("owned ambient/original chart differs".into());
            }
        }
        Ok(Observed {
            depth,
            normal,
            motion,
            original,
            ambient,
            truth,
        })
    }
}
