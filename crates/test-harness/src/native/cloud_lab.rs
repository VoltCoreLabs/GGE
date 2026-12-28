//! Explicit standalone, process-owned D3D11 cloud harness. No game access, hooks, external contexts,
//! SDK invocation at runtime, or production trust claim. This module owns every bound object.
mod adaptive;
mod capture;
mod coverage;
mod defence;
mod profile_matrix;
mod timing;
mod visible;
mod visible_peer;

use super::{ReadMap, checked, create_device, debug, output, texture};
use crate::{
    Options,
    cloud_scene::{self, Scene},
};
use gge_shader_pack::{
    CloudTemporalPack,
    cloud::{
        self, MAX_DISTANCE, Refusal,
        temporal::{
            self, CoveredAction, CoveredFrame, CoveredResolve, Frame, History, Layers, Pass,
            Quality,
        },
        weather::CoverageScale,
    },
    preview::{View, ViewFormat},
    verify_cloud_temporal_bundle,
};
use std::{cell::Cell, num::NonZeroU64, rc::Rc};
use timing::Timings;
use windows::{
    Win32::Graphics::{
        Direct3D11::*,
        Dxgi::{Common::*, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice},
    },
    core::{IUnknown, Interface},
};

type Image = Vec<[f32; 4]>;
const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
fn refused(e: Refusal) -> String {
    format!("owned cloud admission: {e:?}")
}
fn desc(extent: [u32; 2], bind: u32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: extent[0],
        Height: extent[1],
        MipLevels: 1,
        ArraySize: 1,
        Format: FORMAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind,
        ..Default::default()
    }
}
struct Tex {
    tex: ID3D11Texture2D,
    srv: Option<ID3D11ShaderResourceView>,
    uav: Option<ID3D11UnorderedAccessView>,
}
impl Tex {
    fn new(
        device: &ID3D11Device,
        extent: [u32; 2],
        read: bool,
        write: bool,
    ) -> Result<Self, String> {
        let bind = (if read {
            D3D11_BIND_SHADER_RESOURCE.0 as u32
        } else {
            0
        }) | (if write {
            D3D11_BIND_UNORDERED_ACCESS.0 as u32
        } else {
            0
        });
        let tex = texture(device, &desc(extent, bind))?;
        let mut srv = None;
        let mut uav = None;
        // SAFETY: all private, typed, single mip/slice allocations. Exact explicit base views.
        unsafe {
            if read {
                checked(
                    "cloud CreateSRV",
                    device.CreateShaderResourceView(
                        &tex,
                        Some(&D3D11_SHADER_RESOURCE_VIEW_DESC {
                            Format: FORMAT,
                            ViewDimension:
                                windows::Win32::Graphics::Direct3D::D3D_SRV_DIMENSION_TEXTURE2D,
                            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                                Texture2D: D3D11_TEX2D_SRV {
                                    MostDetailedMip: 0,
                                    MipLevels: 1,
                                },
                            },
                        }),
                        Some(&mut srv),
                    ),
                )?;
                if srv.is_none() {
                    return Err("missing cloud SRV".into());
                }
            }
            if write {
                checked(
                    "cloud CreateUAV",
                    device.CreateUnorderedAccessView(
                        &tex,
                        Some(&D3D11_UNORDERED_ACCESS_VIEW_DESC {
                            Format: FORMAT,
                            ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
                            Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                                Texture2D: D3D11_TEX2D_UAV { MipSlice: 0 },
                            },
                        }),
                        Some(&mut uav),
                    ),
                )?;
                if uav.is_none() {
                    return Err("missing cloud UAV".into());
                }
            }
        }
        Ok(Self { tex, srv, uav })
    }
    fn evidence(&self) -> Result<View, String> {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: live owned Tex and initialized exact descriptor output.
        unsafe {
            self.tex.GetDesc(&mut d);
        }
        if d.MipLevels != 1
            || d.ArraySize != 1
            || d.SampleDesc.Count != 1
            || d.SampleDesc.Quality != 0
            || d.Format != FORMAT
        {
            return Err("invalid native cloud view backing".into());
        }
        let owner: IUnknown = checked("cloud texture identity", self.tex.cast())?;
        if let Some(srv) = &self.srv {
            let mut view = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
            // SAFETY: this live view owns its actual resource; union read follows verified dimension.
            let backing = checked("cloud SRV backing", unsafe { srv.GetResource() })?;
            let identity: IUnknown = checked("cloud SRV identity", backing.cast())?;
            unsafe {
                srv.GetDesc(&mut view);
            }
            if identity.as_raw() != owner.as_raw()
                || view.Format != FORMAT
                || view.ViewDimension
                    != windows::Win32::Graphics::Direct3D::D3D_SRV_DIMENSION_TEXTURE2D
            {
                return Err("cloud native SRV does not match backing".into());
            }
            let mip = unsafe { view.Anonymous.Texture2D };
            if mip.MostDetailedMip != 0 || mip.MipLevels != 1 {
                return Err("cloud SRV mip mismatch".into());
            }
        }
        if let Some(uav) = &self.uav {
            let mut view = D3D11_UNORDERED_ACCESS_VIEW_DESC::default();
            let backing = checked("cloud UAV backing", unsafe { uav.GetResource() })?;
            let identity: IUnknown = checked("cloud UAV identity", backing.cast())?;
            unsafe {
                uav.GetDesc(&mut view);
            }
            if identity.as_raw() != owner.as_raw()
                || view.Format != FORMAT
                || view.ViewDimension != D3D11_UAV_DIMENSION_TEXTURE2D
            {
                return Err("cloud native UAV does not match backing".into());
            }
            if unsafe { view.Anonymous.Texture2D }.MipSlice != 0 {
                return Err("cloud UAV mip mismatch".into());
            }
        }
        Ok(View {
            resource: NonZeroU64::new(owner.as_raw() as usize as u64)
                .ok_or("null cloud texture")?,
            format: ViewFormat::Rgba32Float,
            extent: [d.Width, d.Height],
            samples: d.SampleDesc.Count,
            mip_level: 0,
            array_slice: 0,
        })
    }
    fn read_view(&self) -> Result<Option<ID3D11ShaderResourceView>, String> {
        self.srv
            .clone()
            .map(Some)
            .ok_or("required cloud SRV absent".into())
    }
    fn write_view(&self) -> Result<Option<ID3D11UnorderedAccessView>, String> {
        self.uav
            .clone()
            .map(Some)
            .ok_or("required cloud UAV absent".into())
    }
    fn upload(
        &self,
        ctx: &ID3D11DeviceContext,
        extent: [u32; 2],
        pixels: &[[f32; 4]],
    ) -> Result<(), String> {
        if pixels.len() != (extent[0] * extent[1]) as usize || self.evidence()?.extent != extent {
            return Err("wrong cloud input extent".into());
        }
        // SAFETY: exact initialized contiguous RGBA32F rows, matching native descriptor;
        // dedicated context with no outstanding SRV/UAV bindings from a cloud pass.
        unsafe {
            ctx.UpdateSubresource(
                &self.tex,
                0,
                None,
                pixels.as_ptr().cast(),
                extent[0] * 16,
                0,
            );
        }
        Ok(())
    }
}
fn constant(device: &ID3D11Device, n: usize) -> Result<ID3D11Buffer, String> {
    if n == 0 || !n.is_multiple_of(16) {
        return Err("bad cloud constant size".into());
    }
    let mut cb = None;
    let d = D3D11_BUFFER_DESC {
        ByteWidth: n as u32,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        ..Default::default()
    };
    // SAFETY: preallocated fixed cbuffer, initialized via UpdateSubresource before each use.
    checked("cloud CreateBuffer", unsafe {
        device.CreateBuffer(&d, None, Some(&mut cb))
    })?;
    output(cb, "cloud constant buffer")
}
fn shader(device: &ID3D11Device, bytes: &[u8]) -> Result<ID3D11ComputeShader, String> {
    let mut out = None;
    // SAFETY: actual bytes of explicitly selected verified development bundle. Digest verification
    // is not publisher authentication; caller must select a trusted bundle from our own sources.
    checked("cloud CreateComputeShader", unsafe {
        device.CreateComputeShader(bytes, None, Some(&mut out))
    })?;
    output(out, "cloud compute shader")
}
struct Inputs {
    extent: [u32; 2],
    generation: u64,
    background: Tex,
    rays: Option<Tex>,
    staging: Option<ID3D11Texture2D>,
}
impl Inputs {
    fn new(device: &ID3D11Device, frame: Frame) -> Result<Self, String> {
        Self::with_readback(device, frame, true)
    }
    fn with_readback(device: &ID3D11Device, frame: Frame, readback: bool) -> Result<Self, String> {
        let extent = frame.extent;
        // The producer's upstream scene exists whether or not cloud work is scheduled.
        if extent.contains(&0)
            || extent[0]
                .checked_mul(extent[1])
                .is_none_or(|p| p > temporal::MAX_LAB_PIXELS)
            || extent.iter().any(|&v| v > 4096)
        {
            return Err("cloud producer extent invalid".into());
        }
        let staging = readback
            .then(|| {
                texture(
                    device,
                    &D3D11_TEXTURE2D_DESC {
                        Usage: D3D11_USAGE_STAGING,
                        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                        ..desc(extent, 0)
                    },
                )
            })
            .transpose()?;
        Ok(Self {
            extent,
            generation: frame.generation,
            background: Tex::new(device, extent, true, false)?,
            rays: None,
            staging,
        })
    }
    fn rays(&self) -> Result<&Tex, String> {
        self.rays
            .as_ref()
            .ok_or("optional cloud ray texture missing".into())
    }
    fn read(&self, ctx: &ID3D11DeviceContext, tex: &ID3D11Texture2D) -> Result<Image, String> {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: this is our own same-shape typed native texture and private staging image;
        // blocking readback is evidence collection *after* compute query intervals have closed.
        unsafe {
            tex.GetDesc(&mut d);
        }
        if (
            d.Width,
            d.Height,
            d.Format,
            d.MipLevels,
            d.ArraySize,
            d.SampleDesc.Count,
        ) != (self.extent[0], self.extent[1], FORMAT, 1, 1, 1)
        {
            return Err("cloud readback texture mismatch".into());
        }
        let staging = self
            .staging
            .as_ref()
            .ok_or("cloud readback not configured for this owner")?;
        unsafe {
            ctx.CopyResource(staging, tex);
        }
        let mut pixels = Vec::with_capacity((self.extent[0] * self.extent[1]) as usize);
        ReadMap::new(ctx, staging)?.rows_for_format(
            (self.extent[0], self.extent[1]),
            FORMAT,
            |_, row| {
                let (pixels4, tail) = row.as_chunks::<16>();
                if !tail.is_empty() {
                    return Err("invalid cloud row stride".into());
                }
                for b in pixels4 {
                    pixels.push(std::array::from_fn(|i| {
                        f32::from_le_bytes(b[i * 4..(i + 1) * 4].try_into().expect("16 byte pixel"))
                    }));
                }
                Ok(())
            },
        )?;
        Ok(pixels)
    }
}
struct Resources {
    extent: [u32; 2],
    generation: u64,
    fresh_composite: Tex,
    fresh_scatter: Tex,
    geometry: [Tex; 2],
    resolved: [Tex; 2],
    composite: Tex,
    diagnostic: Tex,
    march_cb: ID3D11Buffer,
    resolve_cb: ID3D11Buffer,
    march: ID3D11ComputeShader,
    resolve: ID3D11ComputeShader,
}
impl Resources {
    fn new(device: &ID3D11Device, f: Frame, pack: &CloudTemporalPack) -> Result<Self, String> {
        let make = |read, write| Tex::new(device, f.extent, read, write);
        Ok(Self {
            extent: f.extent,
            generation: f.generation,
            fresh_composite: make(false, true)?,
            fresh_scatter: make(true, true)?,
            geometry: [make(true, true)?, make(true, true)?],
            resolved: [make(true, true)?, make(true, true)?],
            composite: make(false, true)?,
            diagnostic: make(false, true)?,
            march_cb: constant(device, cloud::weather::CONSTANT_BYTES)?,
            resolve_cb: constant(device, temporal::RESOLVE_BYTES)?,
            march: shader(device, &pack.march)?,
            resolve: shader(device, &pack.resolve)?,
        })
    }
    fn view_roles(&self, input: &Inputs, slot: usize, history: bool) -> Result<(), String> {
        let e = |t: &Tex| t.evidence();
        let march = [
            e(&input.background)?,
            e(input.rays()?)?,
            e(&self.fresh_composite)?,
            e(&self.fresh_scatter)?,
            e(&self.geometry[slot])?,
        ];
        temporal::validate_views(input.extent, Pass::March, &march).map_err(refused)?;
        let resolve = [
            e(&input.background)?,
            e(input.rays()?)?,
            e(&self.fresh_scatter)?,
            e(&self.geometry[slot])?,
            e(&self.composite)?,
            e(&self.resolved[slot])?,
            e(&self.diagnostic)?,
        ];
        if history {
            let extended = [
                resolve[0],
                resolve[1],
                resolve[2],
                resolve[3],
                resolve[4],
                resolve[5],
                resolve[6],
                e(&self.resolved[1 - slot])?,
                e(&self.geometry[1 - slot])?,
            ];
            temporal::validate_views(input.extent, Pass::ResolveHistory, &extended)
        } else {
            temporal::validate_views(input.extent, Pass::ResolveFresh, &resolve)
        }
        .map_err(refused)
    }
}
/// Every used binding is explicitly cleared after each pass on our dedicated immediate context.
/// No state preservation is claimed for a shared/host context. All actual resource roles have
/// already been checked before any bindings. Constants are initialized before the query starts.
fn dispatch<const N: usize>(
    ctx: &ID3D11DeviceContext,
    cs: &ID3D11ComputeShader,
    cb: &ID3D11Buffer,
    srvs: [Option<ID3D11ShaderResourceView>; N],
    uavs: [Option<ID3D11UnorderedAccessView>; 3],
    extent: [u32; 2],
) {
    // SAFETY: owned serialized context and exact verified ABI, single-mip typed resources are
    // pairwise nonaliased on each pass. D3D11 ordering and unbinding protect ping-pong reads.
    unsafe {
        ctx.CSSetShader(cs, None);
        ctx.CSSetConstantBuffers(0, Some(&[Some(cb.clone())]));
        ctx.CSSetShaderResources(0, Some(&srvs));
        ctx.CSSetUnorderedAccessViews(0, 3, Some(uavs.as_ptr()), None);
        ctx.Dispatch(extent[0].div_ceil(8), extent[1].div_ceil(8), 1);
        ctx.CSSetUnorderedAccessViews(0, 3, Some([None, None, None].as_ptr()), None);
        ctx.CSSetShaderResources(0, Some(&[None, None, None, None, None, None][..N]));
        ctx.CSSetConstantBuffers(0, Some(&[None]));
        ctx.CSSetShader(None::<&ID3D11ComputeShader>, None);
    }
}
// Only the explicitly owned Lab can submit these two real private passes. The
// previous per-pass receipt stream and the optional aggregate owner are mutually
// exclusive; a caller cannot nest the two timer implementations.
trait WorkTiming {
    fn admit_frame(&self, frame: u64) -> Result<(), String>;
    fn poll_frame(&mut self) -> Result<(), String>;
    fn original(&mut self, frame: u64, source: &ID3D11Texture2D) -> Result<(), String>;
    fn passes(
        &mut self,
        frame: u64,
        output: &ID3D11Texture2D,
        march: impl FnOnce() -> Result<(), String>,
        resolve: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String>;
}
impl WorkTiming for Timings<'_> {
    fn admit_frame(&self, frame: u64) -> Result<(), String> {
        Timings::admit_frame(self, frame)
    }
    fn poll_frame(&mut self) -> Result<(), String> {
        Timings::poll_frame(self)
    }
    fn original(&mut self, frame: u64, _source: &ID3D11Texture2D) -> Result<(), String> {
        self.off(frame)
    }
    fn passes(
        &mut self,
        frame: u64,
        _output: &ID3D11Texture2D,
        march: impl FnOnce() -> Result<(), String>,
        resolve: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        self.march(frame, march)?;
        self.resolve(frame, resolve)
    }
}

struct Lab<'a> {
    device: &'a ID3D11Device,
    ctx: &'a ID3D11DeviceContext,
    pack: &'a CloudTemporalPack,
    inputs: Option<Inputs>,
    resources: Option<Resources>,
    previous: Option<CoveredFrame>,
    last_slot: usize,
    dispatches: u64,
    last_attempted: u64,
    readback: bool,
    owner: Rc<()>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ReceiptStamp {
    generation: u64,
    sequence: u64,
    extent: [u32; 2],
}
struct Receipt {
    texture: ID3D11Texture2D,
    plan: Option<CoveredResolve>,
    slot: usize,
    stamp: ReceiptStamp,
    owner: Rc<()>,
    display_ready: bool,
    displayed: Cell<bool>,
}
impl<'a> Lab<'a> {
    fn new(
        device: &'a ID3D11Device,
        ctx: &'a ID3D11DeviceContext,
        pack: &'a CloudTemporalPack,
    ) -> Self {
        Self {
            device,
            ctx,
            pack,
            inputs: None,
            resources: None,
            previous: None,
            last_slot: 0,
            dispatches: 0,
            last_attempted: 0,
            readback: true,
            owner: Rc::new(()),
        }
    }
    fn without_readback(
        device: &'a ID3D11Device,
        ctx: &'a ID3D11DeviceContext,
        pack: &'a CloudTemporalPack,
    ) -> Self {
        Self {
            readback: false,
            ..Self::new(device, ctx, pack)
        }
    }
    fn render(
        &mut self,
        enabled: bool,
        frame: Frame,
        scene: &Scene,
        timing: &mut Timings<'_>,
    ) -> Result<Receipt, String> {
        self.render_covered(enabled, CoveredFrame::full(frame), scene, timing)
    }

    fn render_covered(
        &mut self,
        enabled: bool,
        current: CoveredFrame,
        scene: &Scene,
        timing: &mut Timings<'_>,
    ) -> Result<Receipt, String> {
        self.render_with(enabled, current, scene, timing)
    }

    /// Display admission explicitly verifies the actual authored source before
    /// either the Original or trusted cloud route. This is separate from all
    /// existing capture paths and never reads back a visible frame.
    fn render_for_display(
        &mut self,
        enabled: bool,
        current: CoveredFrame,
        scene: &Scene,
        timing: &mut impl WorkTiming,
    ) -> Result<Receipt, String> {
        let e = current.frame.extent;
        if e[0]
            .checked_mul(e[1])
            .is_none_or(|n| n as usize != scene.source.len())
            || scene.source.iter().any(|c| {
                c.iter().any(|v| !v.is_finite() || *v < 0.)
                    || c[3] > 1.
                    || c[..3].iter().any(|&v| v > 10000.)
            })
        {
            return Err("invalid actual owned display source".into());
        }
        let mut receipt = self.render_with(enabled, current, scene, timing)?;
        receipt.display_ready = true;
        Ok(receipt)
    }

    fn render_with(
        &mut self,
        enabled: bool,
        current: CoveredFrame,
        scene: &Scene,
        timing: &mut impl WorkTiming,
    ) -> Result<Receipt, String> {
        let frame = current.frame;
        // Reject stale attempts before any state/upload/query/callback. Gaps are allowed but
        // old sequence numbers can never retarget the lab or mutate submitted scratch.
        if frame.sequence == 0 || frame.sequence <= self.last_attempted {
            return Err("duplicate or older owned cloud frame".into());
        }
        timing.admit_frame(frame.sequence)?;
        self.last_attempted = frame.sequence;
        // Reserve newer attempts; a malformed attempt clears old history even on failure.
        let previous = self.previous.take();
        timing.poll_frame()?;
        if self
            .inputs
            .as_ref()
            .is_none_or(|i| i.extent != frame.extent || i.generation != frame.generation)
        {
            self.inputs = Some(if self.readback {
                Inputs::new(self.device, frame)?
            } else {
                Inputs::with_readback(self.device, frame, false)?
            });
            self.resources = None;
        }
        let inputs = self.inputs.as_mut().ok_or("missing owned producer")?;
        inputs
            .background
            .upload(self.ctx, frame.extent, &scene.source)?;
        let action = temporal::select_covered(enabled, current, previous).map_err(refused)?;
        let CoveredAction::Active(plan) = action else {
            timing.original(frame.sequence, &inputs.background.tex)?;
            return Ok(Receipt {
                texture: inputs.background.tex.clone(),
                plan: None,
                slot: self.last_slot,
                stamp: ReceiptStamp {
                    generation: frame.generation,
                    sequence: frame.sequence,
                    extent: frame.extent,
                },
                owner: self.owner.clone(),
                display_ready: false,
                displayed: Cell::new(false),
            });
        };
        // Only active work needs optional rays and cloud scratch resources. Producer identity is
        // private and checked by recomputing actual camera ray per pixel (not arbitrary metadata).
        if scene.rays.len() != scene.source.len() || scene.ray_pixels.len() != scene.source.len() {
            return Err("incomplete owned rays".into());
        }
        if scene.source.iter().any(|c| {
            c.iter().any(|v| !v.is_finite() || *v < 0.)
                || c[3] > 1.
                || c[..3].iter().any(|&v| v > 10000.)
        }) {
            return Err("invalid actual source radiance".into());
        }
        for (i, (r, p)) in scene.rays.iter().zip(&scene.ray_pixels).enumerate() {
            let x = i as u32 % frame.extent[0];
            let y = i as u32 / frame.extent[0];
            if r.validate().is_err()
                || r.direction != frame.camera.ray(frame.extent, [x, y]).map_err(refused)?
                || *p
                    != [
                        r.direction[0],
                        r.direction[1],
                        r.direction[2],
                        r.opaque_distance,
                    ]
            {
                return Err("unqualified actual ray producer".into());
            }
        }
        if inputs.rays.is_none() {
            inputs.rays = Some(Tex::new(self.device, frame.extent, true, false)?);
        }
        inputs
            .rays()?
            .upload(self.ctx, frame.extent, &scene.ray_pixels)?;
        if self
            .resources
            .as_ref()
            .is_none_or(|r| r.extent != frame.extent || r.generation != frame.generation)
        {
            self.resources = Some(Resources::new(self.device, frame, self.pack)?);
        }
        let res = self
            .resources
            .as_ref()
            .ok_or("missing owned cloud resources")?;
        let slot = 1 - self.last_slot;
        res.view_roles(inputs, slot, plan.previous().is_some())?;
        let march_wire = plan.march_constants().map_err(refused)?;
        let resolve_wire = plan.constants().map_err(refused)?;
        let march_in = [inputs.background.read_view()?, inputs.rays()?.read_view()?];
        let march_out = [
            res.fresh_composite.write_view()?,
            res.fresh_scatter.write_view()?,
            res.geometry[slot].write_view()?,
        ];
        let resolve_in = [
            inputs.background.read_view()?,
            inputs.rays()?.read_view()?,
            res.fresh_scatter.read_view()?,
            res.geometry[slot].read_view()?,
            if plan.previous().is_some() {
                res.resolved[1 - slot].read_view()?
            } else {
                None
            },
            if plan.previous().is_some() {
                res.geometry[1 - slot].read_view()?
            } else {
                None
            },
        ];
        let resolve_out = [
            res.composite.write_view()?,
            res.resolved[slot].write_view()?,
            res.diagnostic.write_view()?,
        ];
        // SAFETY: exact initialized 144/112-byte data; preallocated cbuffers owned here.
        unsafe {
            self.ctx
                .UpdateSubresource(&res.march_cb, 0, None, march_wire.as_ptr().cast(), 0, 0);
            self.ctx.UpdateSubresource(
                &res.resolve_cb,
                0,
                None,
                resolve_wire.as_ptr().cast(),
                0,
                0,
            );
        }
        timing.passes(
            frame.sequence,
            &res.composite.tex,
            || {
                dispatch(
                    self.ctx,
                    &res.march,
                    &res.march_cb,
                    march_in,
                    march_out,
                    frame.extent,
                );
                Ok(())
            },
            || {
                dispatch(
                    self.ctx,
                    &res.resolve,
                    &res.resolve_cb,
                    resolve_in,
                    resolve_out,
                    frame.extent,
                );
                Ok(())
            },
        )?;
        // SAFETY: query the actual owned device after both accepted submissions, never adopt
        // history if the driver reports device removal.
        checked("cloud GetDeviceRemovedReason", unsafe {
            self.device.GetDeviceRemovedReason()
        })?;
        self.dispatches = self
            .dispatches
            .checked_add(2)
            .ok_or("dispatch count overflow")?;
        self.last_slot = slot;
        self.previous = Some(plan.current());
        Ok(Receipt {
            texture: res.composite.tex.clone(),
            plan: Some(plan),
            slot,
            stamp: ReceiptStamp {
                generation: frame.generation,
                sequence: frame.sequence,
                extent: frame.extent,
            },
            owner: self.owner.clone(),
            display_ready: false,
            displayed: Cell::new(false),
        })
    }
    fn read(&self, t: &ID3D11Texture2D) -> Result<Image, String> {
        self.inputs.as_ref().ok_or("no producer")?.read(self.ctx, t)
    }
    fn read_active(&self, receipt: &Receipt) -> Result<Observed, String> {
        let res = self.resources.as_ref().ok_or("no cloud scratch")?;
        if receipt.plan.is_none() {
            return Err("cannot infer cloud layers on bypass".into());
        }
        Ok(Observed {
            composite: self.read(&receipt.texture)?,
            fresh_composite: self.read(&res.fresh_composite.tex)?,
            fresh: self.read(&res.fresh_scatter.tex)?,
            geometry: self.read(&res.geometry[receipt.slot].tex)?,
            resolved: self.read(&res.resolved[receipt.slot].tex)?,
            diagnostic: self.read(&res.diagnostic.tex)?,
        })
    }
}
struct Observed {
    composite: Image,
    fresh_composite: Image,
    fresh: Image,
    geometry: Image,
    resolved: Image,
    diagnostic: Image,
}
fn near(actual: f32, wanted: f64, abs: f64, rel: f64) -> bool {
    actual.is_finite()
        && wanted.is_finite()
        && (f64::from(actual) - wanted).abs() <= abs + rel * wanted.abs()
}
fn checked_channels(
    actual: [f32; 4],
    expected: [f64; 4],
    label: &str,
    index: usize,
) -> Result<(), String> {
    for i in 0..4 {
        if !near(actual[i], expected[i], 0.0004, 0.0003) {
            return Err(format!(
                "{label} pixel {index} channel {i}: {} vs {}",
                actual[i], expected[i]
            ));
        }
    }
    Ok(())
}
#[derive(Default)]
struct Counts {
    pixels: usize,
    reused: usize,
    shifted: usize,
    changed: usize,
    opaque: usize,
    previous_rejected: usize,
}
/// Validate every small WARP fixture pixel against independently evaluated f64 integration,
/// then independently project and clamp using the actual fresh/prior GPU layers.
fn validate(
    plan: CoveredResolve,
    scene: &Scene,
    obs: &Observed,
    prior: Option<&Observed>,
) -> Result<Counts, String> {
    let current = plan.current();
    let mut counts = Counts::default();
    for (i, (&ray, &source)) in scene.rays.iter().zip(&scene.source).enumerate() {
        let (wanted, g) = temporal::march_reference_with_coverage(
            current.frame.params,
            current.coverage,
            ray,
            source,
        )
        .map_err(refused)?;
        checked_channels(obs.fresh_composite[i], wanted.color, "fresh composite", i)?;
        let st = [
            wanted.scatter[0],
            wanted.scatter[1],
            wanted.scatter[2],
            wanted.transmittance,
        ];
        checked_channels(obs.fresh[i], st, "fresh scatter/T", i)?;
        if obs.fresh_composite[i][3].to_bits() != source[3].to_bits()
            || obs.composite[i][3].to_bits() != source[3].to_bits()
        {
            return Err(format!("alpha not exact pixel {i}"));
        }
        for (k, &expected) in g.iter().enumerate() {
            if k == 0 && wanted.transmittance >= 0.9998 {
                if !obs.geometry[i][0].is_finite() {
                    return Err("nonfinite empty centroid".into());
                }
                continue;
            }
            if !near(obs.geometry[i][k], expected, 0.15, 0.001) {
                return Err(format!(
                    "geometry pixel {i} field {k}: {} vs {}",
                    obs.geometry[i][k], expected
                ));
            }
        }
        let px = [
            i as u32 % current.frame.extent[0],
            i as u32 / current.frame.extent[0],
        ];
        let resolved = temporal::resolve_reference_covered(
            plan,
            px,
            source,
            &scene.rays,
            Layers {
                scatter: &obs.fresh,
                geometry: &obs.geometry,
            },
            prior.map(|p| Layers {
                scatter: &p.resolved,
                geometry: &p.geometry,
            }),
        )
        .map_err(refused)?;
        checked_channels(obs.resolved[i], resolved.scatter_t, "resolved scatter/T", i)?;
        checked_channels(obs.composite[i], resolved.color, "resolved color", i)?;
        let expected = resolved
            .previous_pixel
            .map_or([0., -1., -1., f32::from(resolved.reason)], |p| {
                [temporal::HISTORY_WEIGHT, p[0] as f32, p[1] as f32, 4.]
            });
        if obs.diagnostic[i] != expected {
            return Err(format!(
                "history decision pixel {i}: {:?} vs {expected:?}",
                obs.diagnostic[i]
            ));
        }
        if let Some(p) = resolved.previous_pixel {
            counts.reused += 1;
            counts.shifted += usize::from(p != px);
            counts.changed += usize::from(obs.resolved[i] != obs.fresh[i]);
        }
        if ray.opaque_distance != MAX_DISTANCE {
            counts.opaque += 1;
            if resolved.previous_pixel.is_some() {
                return Err("foreground used history".into());
            }
        }
        counts.previous_rejected += usize::from(resolved.reason == 3);
        counts.pixels += 1;
    }
    Ok(counts)
}
fn fixture(lab: &mut Lab<'_>, timing: &mut Timings<'_>, quality: Quality) -> Result<(), String> {
    let extent = cloud_scene::FIXTURE_EXTENT;
    let base = cloud_scene::frame(1, 1, 0, extent, quality, Some(0.));
    let scene = cloud_scene::scene(base)?;
    let off = lab.render(false, base, &scene, timing)?;
    if lab.resources.is_some()
        || lab.inputs.as_ref().unwrap().rays.is_some()
        || lab.dispatches != 0
        || off.texture.as_raw() != lab.inputs.as_ref().unwrap().background.tex.as_raw()
        || lab.read(&off.texture)? != scene.source
    {
        return Err("master off allocated or altered owned cloud output".into());
    }
    let mut prior = None;
    let mut prior_scene: Option<Scene> = None;
    let mut revealed = 0;
    let mut shifted = 0;
    let mut changed = 0;
    let mut rewritten = 0;
    let mut total = 0;
    let mut opaque = 0;
    let mut rejected = 0;
    for (seq, tick, x, cut) in [
        (2, 0, 0., false),
        (3, 0, 0., false),
        (4, 1, 35., false),
        (5, 2, 35., true),
        (7, 3, 35., false),
    ] {
        let mut f = cloud_scene::frame(seq, 1, tick, extent, quality, Some(x));
        f.cut = cut;
        let input = cloud_scene::scene(f)?;
        let receipt = lab.render(true, f, &input, timing)?;
        let plan = receipt.plan.ok_or("fixture unexpectedly bypassed")?;
        let expected = match seq {
            2 => History::NoPrevious,
            3 | 4 => History::Reproject,
            5 => History::Cut,
            7 => History::Sequence,
            _ => unreachable!(),
        };
        if plan.history() != expected {
            return Err(format!("unexpected history admission {:?}", plan.history()));
        }
        let obs = lab.read_active(&receipt)?;
        let counts = validate(plan, &input, &obs, plan.previous().and(prior.as_ref()))?;
        if seq == 3 {
            let p: &Observed = prior.as_ref().ok_or("missing stationary prior")?;
            if obs.fresh != p.fresh || obs.geometry != p.geometry || obs.resolved != p.resolved {
                return Err("same-camera/same-clock replay differs".into());
            }
            // Stale admission cannot touch *any* already rendered scratch or authoritative history.
            let count = lab.dispatches;
            let previous = lab.previous;
            let attempted = lab.last_attempted;
            for stale in [seq, seq - 1, 0] {
                let mut f = f;
                f.sequence = stale;
                if lab.render(true, f, &input, timing).is_ok()
                    || lab.dispatches != count
                    || lab.previous != previous
                    || lab.last_attempted != attempted
                {
                    return Err("stale attempt changed committed state".into());
                }
            }
            let unchanged = lab.read_active(&receipt)?;
            if unchanged.composite != obs.composite
                || unchanged.fresh_composite != obs.fresh_composite
                || unchanged.fresh != obs.fresh
                || unchanged.geometry != obs.geometry
                || unchanged.resolved != obs.resolved
                || unchanged.diagnostic != obs.diagnostic
            {
                return Err("stale attempt changed scratch bytes".into());
            }
        }
        if seq == 4 {
            shifted = counts.shifted;
            changed = counts.changed;
            rejected = counts.previous_rejected;
            let previous = prior_scene.as_ref().ok_or("missing previous ray scene")?;
            revealed = previous
                .rays
                .iter()
                .zip(&input.rays)
                .filter(|(a, b)| {
                    a.opaque_distance != MAX_DISTANCE && b.opaque_distance == MAX_DISTANCE
                })
                .count();
            if shifted == 0
                || changed == 0
                || counts.reused == 0
                || counts.previous_rejected == 0
                || counts.opaque == 0
                || revealed == 0
            {
                return Err(format!(
                    "movement did not actually reuse translated/clamped history: shifted={shifted} changed={changed}"
                ));
            }
        }
        if plan.previous().is_none() {
            rewritten += 1;
            if obs.resolved != obs.fresh {
                return Err("history-free frame changed fresh scatter".into());
            }
        }
        total += counts.pixels;
        opaque += counts.opaque;
        prior = Some(obs);
        prior_scene = Some(input);
    }
    // Inspect existing scratch sentinels. Both explicit off and active precision-empty weather
    // return upstream exact identity, do not overwrite any previously allocated cloud output.
    let before = lab.dispatches;
    let res = lab.resources.as_ref().ok_or("no fixture resources")?;
    let sentinel = [17., 18., 19., 0.25];
    // SAFETY: test-only clear of our own resolved composite; no pass bindings remain.
    unsafe {
        lab.ctx
            .ClearUnorderedAccessViewFloat(res.composite.uav.as_ref().unwrap(), &sentinel);
    }
    let mut clear = cloud_scene::frame(8, 1, 4, extent, quality, Some(35.));
    clear.params.weather = cloud::weather::Blend::endpoint(cloud::weather::Profile::Clear);
    let input = cloud_scene::scene(clear)?;
    let pass = lab.render(true, clear, &input, timing)?;
    if pass.plan.is_some()
        || pass.texture.as_raw() != lab.inputs.as_ref().unwrap().background.tex.as_raw()
        || lab.previous.is_some()
        || lab.dispatches != before
        || lab.read(&pass.texture)? != input.source
        || lab
            .read(&lab.resources.as_ref().unwrap().composite.tex)?
            .iter()
            .any(|&p| p != sentinel)
    {
        return Err("clear bypass changed owned scratch/source/history".into());
    }
    let mut tiny = cloud_scene::frame(9, 1, 5, extent, quality, Some(35.));
    tiny.params.weather = cloud::weather::Blend {
        from: cloud::weather::Profile::Clear,
        to: cloud::weather::Profile::Storm,
        fraction: 2. * f32::MIN_POSITIVE,
    };
    let input = cloud_scene::scene(tiny)?;
    let pass = lab.render(true, tiny, &input, timing)?;
    if pass.plan.is_some()
        || lab.dispatches != before
        || lab.previous.is_some()
        || pass.texture.as_raw() != lab.inputs.as_ref().unwrap().background.tex.as_raw()
        || lab
            .read(&lab.resources.as_ref().unwrap().composite.tex)?
            .iter()
            .any(|&p| p != sentinel)
    {
        return Err("precision-empty bypass submitted work".into());
    }
    let resume = cloud_scene::frame(10, 1, 6, extent, quality, Some(35.));
    let input = cloud_scene::scene(resume)?;
    let active = lab.render(true, resume, &input, timing)?;
    if active.plan.is_none_or(|p| p.previous().is_some()) {
        return Err("bypass left history".into());
    }
    let active_count = lab.dispatches;
    let mut malformed = cloud_scene::frame(11, 1, 7, extent, quality, Some(35.));
    malformed.params.cloud.extinction_per_meter = f32::NAN;
    if lab.render(true, malformed, &input, timing).is_ok()
        || lab.dispatches != active_count
        || lab.previous.is_some()
    {
        return Err("malformed cloud retained or submitted history".into());
    }
    let recover = cloud_scene::frame(12, 1, 8, extent, quality, Some(35.));
    let input = cloud_scene::scene(recover)?;
    let active = lab.render(true, recover, &input, timing)?;
    if active.plan.is_none_or(|p| p.previous().is_some()) {
        return Err("refusal left history".into());
    }
    let resized = cloud_scene::frame(13, 2, 9, [25, 17], quality, Some(35.));
    let input = cloud_scene::scene(resized)?;
    let r = lab.render(true, resized, &input, timing)?;
    let plan = r.plan.ok_or("resize bypass")?;
    if plan.previous().is_some()
        || plan.history() != History::Generation
        || r.texture.as_raw() == active.texture.as_raw()
    {
        return Err("resize retained invalid history/resource".into());
    }
    let obs = lab.read_active(&r)?;
    let c = validate(plan, &input, &obs, None)?;
    total += c.pixels;
    println!(
        "PASS cloud-lab pixels={total} actual_shifted_history_pixels={shifted} changed_history_pixels={changed} opaque_pixels={opaque} prior_rejected_pixels={rejected} revealed_sky_pixels={revealed} stale=refused history_fresh_frames={rewritten} dispatches={} resize=25x17 master_off=original clear=original precision_empty=original malformed=refused; no GTA, FPS or hardware comparison",
        lab.dispatches
    );
    Ok(())
}

pub(super) fn run(options: Options) -> Result<(), String> {
    let coverage = options
        .cloud_coverage
        .map(CoverageScale::new)
        .transpose()
        .map_err(refused)?;
    if coverage.is_some() && options.export_cloud.is_some() {
        return Err("--cloud-coverage cannot be combined with --export-cloud".into());
    }
    let path = options
        .cloud_bundle
        .as_deref()
        .ok_or("missing explicit trusted development bundle")?;
    let pack =
        verify_cloud_temporal_bundle(path).map_err(|e| format!("cloud bundle refused: {e}"))?;
    let quality = match options.cloud_quality.as_deref() {
        Some("low") => Quality::Low,
        Some("high") => Quality::High,
        None | Some("balanced") => Quality::Balanced,
        _ => return Err("unknown cloud quality".into()),
    };
    let (capture_path, capture_kind) = match (
        options.export_cloud.as_deref(),
        options.export_cloud_light_cycle.as_deref(),
    ) {
        (a, None) => (a, cloud_scene::CaptureKind::Original),
        (None, Some(b)) if coverage.is_none() && options.cloud_adaptive.is_none() => {
            (Some(b), cloud_scene::CaptureKind::LightCycle)
        }
        _ => return Err("conflicting light-cycle export modes".into()),
    };
    let destination = capture_path
        .map(crate::export_scene::Destination::new)
        .transpose()?;
    let (device, ctx, level) = create_device(&options)?;
    let audit = options
        .debug
        .then(|| debug::Audit::new(&device))
        .transpose()?;
    let dxgi: IDXGIDevice = checked("cloud QueryInterface", device.cast())?;
    let adapter: IDXGIAdapter1 = checked("cloud GetAdapter", unsafe { dxgi.GetAdapter() })?
        .cast()
        .map_err(|e| format!("cloud adapter: {e}"))?;
    let info = checked("cloud GetDesc1", unsafe { adapter.GetDesc1() })?;
    let software = info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
    if software != options.warp {
        return Err("observed adapter class differs from explicit driver request".into());
    }
    let driver = if software { "warp" } else { "hardware" };
    let name = String::from_utf16_lossy(info.Description.split(|&v| v == 0).next().unwrap_or(&[]));
    if options.preview_cloud_manager {
        let receipt = visible_peer::run(&device, &ctx, &pack, quality)?;
        if let Some(audit) = audit {
            audit.verify()?;
        }
        checked("cloud Manager preview final device status", unsafe {
            device.GetDeviceRemovedReason()
        })?;
        println!("{receipt}");
        return Ok(());
    }
    if options.preview_cloud_light_cycle {
        let receipt = visible::run(&device, &ctx, &pack, quality)?;
        if let Some(audit) = audit {
            audit.verify()?;
        }
        checked("cloud preview final device status", unsafe {
            device.GetDeviceRemovedReason()
        })?;
        println!("{receipt}");
        return Ok(());
    }
    let mut lab = Lab::new(&device, &ctx, &pack);
    if let Some(budget) = options.cloud_adaptive {
        let receipt = adaptive::run(&mut lab, budget, quality, software)?;
        if let Some(audit) = audit {
            audit.verify()?;
        }
        checked("cloud adaptive final device status", unsafe {
            device.GetDeviceRemovedReason()
        })?;
        print!("{receipt}");
        println!(
            "PASS owned cloud adaptive driver={driver} adapter={name:?} software_adapter={software} feature_level={:#x} requested_quality_steps={} manifest_sha256={}",
            level.0,
            quality.steps(),
            gge_shader_pack::sha256_hex(&pack.manifest)
        );
        return Ok(());
    }
    let mut timing = if coverage.is_some() || capture_kind == cloud_scene::CaptureKind::LightCycle {
        Timings::deferred(&ctx)
    } else {
        Timings::new(&ctx)
    };
    let mut profile_receipt = None;
    let mut coverage_receipt = None;
    let completed = if let Some(coverage) = coverage {
        coverage_receipt = Some(coverage::run(&mut lab, &mut timing, quality, coverage)?);
        let raw = timing.finish(driver, 1..=3)?;
        println!("{raw}");
        None
    } else if let Some(destination) = destination {
        Some(capture::run(
            &mut lab,
            timing,
            destination,
            &pack,
            quality,
            capture::Adapter {
                driver,
                name: &name,
                info: &info,
                feature_level: level.0,
            },
            capture_kind,
        )?)
    } else {
        fixture(&mut lab, &mut timing, quality)?;
        defence::exercise(&lab, quality)?;
        let raw = timing.finish(driver, [1, 2, 3, 4, 5, 7, 8, 9, 10, 12, 13].into_iter())?;
        println!("{raw}");
        if software && quality == Quality::Balanced {
            capture::exercise_light_cycle(&device, &ctx, &pack, quality, driver)?;
            if options.check_cloud_manager {
                visible_peer::exercise(&device, &ctx, &pack, quality)?;
            }
            profile_receipt = Some(profile_matrix::run(&device, &ctx, &pack, &info, level.0)?);
        }
        None
    };
    if let Some(audit) = audit {
        audit.verify()?;
    }
    checked("cloud final device status", unsafe {
        device.GetDeviceRemovedReason()
    })?;
    if let Some(completed) = completed {
        completed.finish()?;
    }
    if let Some(receipt) = coverage_receipt {
        print!("{receipt}");
    }
    if let Some(receipt) = profile_receipt {
        print!("{receipt}");
    }
    println!(
        "PASS owned cloud driver={driver} adapter={name:?} software_adapter={software} feature_level={:#x} quality_steps={} manifest_sha256={}",
        level.0,
        quality.steps(),
        gge_shader_pack::sha256_hex(&pack.manifest)
    );
    Ok(())
}
