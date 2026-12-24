//! Owned-device test dispatcher. All exposure feedback stays on GPU; diagnostic copies/live Maps
//! are deliberately outside submit(). No mutation or snapshot policy for game contexts is implied.
use super::sdr_support::*;
use gge_shader_pack::{
    ExposurePack,
    exposure::{self, HistoryStamp, Mode, Settings, Tick},
    preview::{self, Action, Evidence, FrameKey, ProducerStage, View},
};
use windows::Win32::Graphics::{
    Direct3D::D3D_SRV_DIMENSION_BUFFER, Direct3D11::*, Dxgi::Common::*,
};
pub(super) struct Bind {
    pub texture: ID3D11Texture2D,
    pub srv: ID3D11ShaderResourceView,
}
impl Bind {
    pub fn from(g: &Gpu, t: ID3D11Texture2D) -> R<Self> {
        let srv = g.srv(&t)?;
        Ok(Self { texture: t, srv })
    }
}
pub(super) struct Output {
    pub texture: ID3D11Texture2D,
    pub rtv: ID3D11RenderTargetView,
}
impl Output {
    pub fn new(g: &Gpu) -> R<Self> {
        let texture = g.tex(SDR, D3D11_BIND_RENDER_TARGET.0 as u32, None)?;
        let rtv = g.rtv(&texture)?;
        Ok(Self { texture, rtv })
    }
}
struct Scalar {
    texture: ID3D11Texture2D,
    uav: ID3D11UnorderedAccessView,
    srv: ID3D11ShaderResourceView,
}
impl Scalar {
    fn new(g: &Gpu) -> R<Self> {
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
            BindFlags: (D3D11_BIND_UNORDERED_ACCESS.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let (mut t, mut u) = (None, None);
        // SAFETY: single typed 1×1 texture, zero is not read as previous history before a real reset.
        unsafe { g.device.CreateTexture2D(&d, None, Some(&mut t))? };
        let texture = take(t, "exposure state")?;
        unsafe {
            g.device
                .CreateUnorderedAccessView(&texture, None, Some(&mut u))?
        };
        let uav = take(u, "exposure UAV")?;
        let srv = g.srv(&texture)?;
        Ok(Self { texture, uav, srv })
    }
}
pub(super) struct Auto {
    pub histogram: ID3D11Buffer,
    hist_uav: ID3D11UnorderedAccessView,
    hist_srv: ID3D11ShaderResourceView,
    scalar: [Scalar; 2],
    idx: usize,
    prev: Option<HistoryStamp>,
    constants: ID3D11Buffer,
    cs: [ID3D11ComputeShader; 3],
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    raster: ID3D11RasterizerState,
    pub submitted: usize,
}
impl Auto {
    pub fn new(g: &Gpu, p: ExposurePack, vs: &[u8]) -> R<Self> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: 256 * 4,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
            ..Default::default()
        };
        let sd = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32_UINT,
            ViewDimension: D3D_SRV_DIMENSION_BUFFER,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Buffer: D3D11_BUFFER_SRV {
                    Anonymous1: D3D11_BUFFER_SRV_0 { FirstElement: 0 },
                    Anonymous2: D3D11_BUFFER_SRV_1 { NumElements: 256 },
                },
            },
        };
        let ud = D3D11_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R32_UINT,
            ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
            Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                Buffer: D3D11_BUFFER_UAV {
                    FirstElement: 0,
                    NumElements: 256,
                    Flags: 0,
                },
            },
        };
        let (mut b, mut u, mut s, mut cb) = (None, None, None, None);
        // SAFETY: views cover exactly 256 typed u32s, not raw/append buffers; CB exactly 32 B.
        unsafe { g.device.CreateBuffer(&desc, None, Some(&mut b))? };
        let histogram = take(b, "histogram")?;
        let cd = D3D11_BUFFER_DESC {
            ByteWidth: 32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        unsafe {
            g.device
                .CreateShaderResourceView(&histogram, Some(&sd), Some(&mut s))?;
            g.device
                .CreateUnorderedAccessView(&histogram, Some(&ud), Some(&mut u))?;
            g.device.CreateBuffer(&cd, None, Some(&mut cb))?
        };
        let cs = |bytes: &[u8]| -> R<ID3D11ComputeShader> {
            let mut o = None; /* SAFETY: exact verified CS bytes. */
            unsafe { g.device.CreateComputeShader(bytes, None, Some(&mut o))? };
            take(o, "CS")
        };
        let (vs, ps) = g.stage(vs, &p.preview_ps)?;
        Ok(Self {
            histogram,
            hist_uav: take(u, "histogram UAV")?,
            hist_srv: take(s, "histogram SRV")?,
            scalar: [Scalar::new(g)?, Scalar::new(g)?],
            idx: 0,
            prev: None,
            constants: take(cb, "frame constants")?,
            cs: [cs(&p.histogram_cs)?, cs(&p.reset_cs)?, cs(&p.adapt_cs)?],
            vs,
            ps,
            raster: g.fullscreen_raster()?,
            submitted: 0,
        })
    }
    /// Called only with an owned single-sample, mip-zero HDR SRV and validated dispatch extent.
    pub fn dispatch_meter(&self, g: &Gpu, srv: &ID3D11ShaderResourceView, groups: [u32; 2]) {
        // SAFETY: private context, fixed nonaliasing resources, UAV unbound before any resolve.
        unsafe {
            g.ctx.ClearUnorderedAccessViewUint(&self.hist_uav, &[0; 4]);
            g.ctx.CSSetShader(&self.cs[0], None);
            g.ctx.CSSetShaderResources(0, Some(&[Some(srv.clone())]));
            g.ctx.CSSetUnorderedAccessViews(
                0,
                1,
                Some([Some(self.hist_uav.clone())].as_ptr()),
                None,
            );
            g.ctx.Dispatch(groups[0], groups[1], 1);
            g.ctx
                .CSSetUnorderedAccessViews(0, 1, Some([None].as_ptr()), None);
            g.ctx.CSSetShaderResources(0, Some(&[None]));
        }
    }
    pub fn state(&self) -> &ID3D11Texture2D {
        &self.scalar[self.idx].texture
    }
    pub fn submit(
        &mut self,
        g: &Gpu,
        input: &Bind,
        out: &Output,
        request: Request,
    ) -> R<Option<Mode>> {
        let Request {
            enabled,
            tick,
            evidence,
            settings,
        } = request;
        let s = Gpu::view(&input.texture);
        let t = Gpu::view(&out.texture);
        if !enabled {
            self.prev = None;
            return Ok(None);
        }
        let plan = exposure::plan(true, tick, s, evidence, settings, self.prev);
        let work = match plan {
            Ok(Some(w)) => w,
            Err(e) => {
                // A stale callback must not disturb a newer accepted history. Loss of trustworthy inputs does.
                if !matches!(
                    e,
                    exposure::Refusal::StaleSubmission
                        | exposure::Refusal::StaleTime
                        | exposure::Refusal::InconsistentFrameClock
                ) {
                    self.prev = None;
                }
                return Err(format!("exposure refused: {e:?}").into());
            }
            Ok(None) => return Err("unexpected enabled skip".into()),
        };
        if preview::select(true, tick.frame, evidence, s, t) != Ok(Action::DrawNeutralSdr) {
            return Err("invalid/aliased SDR destination".into());
        }
        self.dispatch_meter(g, &input.srv, work.groups);
        let params = work.constants();
        let nxt = self.idx ^ 1;
        let new = &self.scalar[nxt];
        // SAFETY: checked view roles, known immutable non-aliasing object set, dedicated context.
        // No Map, GetData, CPU image transfer, or Flush occurs in the render/feedback path.
        unsafe {
            g.ctx
                .UpdateSubresource(&self.constants, 0, None, params.as_ptr().cast(), 0, 0);
            let adapt = matches!(work.mode, Mode::Adapt { .. });
            g.ctx.CSSetShader(&self.cs[if adapt { 2 } else { 1 }], None);
            g.ctx
                .CSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            g.ctx.CSSetShaderResources(
                0,
                Some(&[
                    Some(self.hist_srv.clone()),
                    adapt.then(|| self.scalar[self.idx].srv.clone()),
                ]),
            );
            g.ctx
                .CSSetUnorderedAccessViews(0, 1, Some([Some(new.uav.clone())].as_ptr()), None);
            g.ctx.Dispatch(1, 1, 1);
            g.ctx
                .CSSetUnorderedAccessViews(0, 1, Some([None].as_ptr()), None);
            g.ctx.CSSetShaderResources(0, Some(&[None, None]));
            g.ctx.CSSetConstantBuffers(0, Some(&[None]));
            g.ctx.CSSetShader(None::<&ID3D11ComputeShader>, None);
        }
        g.bind_viewport(&self.raster);
        // SAFETY: the previous UAVs and producing MRT are unbound before read; all views typed,
        // known on this same device; private callers establish no unrelated GS/HS/DS/predication.
        unsafe {
            g.ctx.IASetInputLayout(None::<&ID3D11InputLayout>);
            g.ctx.VSSetShader(&self.vs, None);
            g.ctx.PSSetShader(&self.ps, None);
            g.ctx
                .PSSetShaderResources(0, Some(&[Some(input.srv.clone()), Some(new.srv.clone())]));
            g.ctx.OMSetRenderTargets(
                Some(&[Some(out.rtv.clone())]),
                None::<&ID3D11DepthStencilView>,
            );
            g.ctx.Draw(3, 0);
            g.ctx
                .OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            g.ctx.PSSetShaderResources(0, Some(&[None, None]));
        }
        self.prev = Some(work.submitted());
        self.idx = nxt;
        self.submitted += 1;
        Ok(Some(work.mode))
    }
}
#[derive(Clone, Copy)]
pub(super) struct Request {
    pub enabled: bool,
    pub tick: Tick,
    pub evidence: Option<Evidence>,
    pub settings: Settings,
}
pub(super) fn request(serial: u64, frame: u64, ns: u64, source: View) -> Request {
    let id = |v| std::num::NonZeroU64::new(v).unwrap();
    let f = FrameKey {
        device_generation: id(1),
        frame_id: id(frame),
    };
    Request {
        enabled: true,
        tick: Tick {
            frame: f,
            camera_epoch: id(1),
            submission: id(serial),
            clock_ns: ns,
            camera_cut: false,
        },
        evidence: Some(Evidence {
            frame: f,
            proven_view: source,
            stage: ProducerStage::OwnedPreUiSceneLinearRec709,
        }),
        settings: Settings::default(),
    }
}
