//! Actual existing G01 reset-mode exposure pipeline on a dedicated local device.
//! Fixed synthetic scene-linear input, verified checked-in SM5 bytecode.
//! One declared timing lane brackets histogram clear/dispatch, meter resolve,
//! and SDR fullscreen composite; no invented effect, history or game stage.
use crate::recorder::Error;
use windows::{
    Win32::Graphics::{
        Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_SRV_DIMENSION_BUFFER},
        Direct3D11::*,
        Dxgi::Common::*,
    },
    core::Result,
};

const WIDTH: u32 = 16;
const HEIGHT: u32 = 16;
const HDR: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
const SDR: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
const HIST_META: &[u8] = include_bytes!("../../../../shaders/post/exposure-sm5/manifest.json");
const HIST: &[u8] =
    include_bytes!("../../../../shaders/post/exposure-sm5/exposure_histogram_cs.dxbc");
const RESET: &[u8] = include_bytes!("../../../../shaders/post/exposure-sm5/exposure_reset_cs.dxbc");
const ADAPT: &[u8] = include_bytes!("../../../../shaders/post/exposure-sm5/exposure_adapt_cs.dxbc");
const PREVIEW: &[u8] =
    include_bytes!("../../../../shaders/post/exposure-sm5/exposure_preview_ps.dxbc");
const FULL_META: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const COPY: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/copy_ps.dxbc");

pub(super) struct G01 {
    input: ID3D11ShaderResourceView,
    histogram: ID3D11UnorderedAccessView,
    bins: ID3D11ShaderResourceView,
    meter: ID3D11UnorderedAccessView,
    exposure: ID3D11ShaderResourceView,
    output: ID3D11RenderTargetView,
    constants: ID3D11Buffer,
    histogram_cs: ID3D11ComputeShader,
    reset_cs: ID3D11ComputeShader,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    raster: ID3D11RasterizerState,
}

fn take<T>(value: Option<T>) -> Result<T> {
    value.ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))
}

fn texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    bind: u32,
    initial: Option<&D3D11_SUBRESOURCE_DATA>,
) -> Result<ID3D11Texture2D> {
    let mut created = None;
    unsafe {
        device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: bind,
                ..Default::default()
            },
            initial.map(std::ptr::from_ref),
            Some(&mut created),
        )?;
    }
    take(created)
}
fn srv(device: &ID3D11Device, t: &ID3D11Texture2D) -> Result<ID3D11ShaderResourceView> {
    let mut view = None;
    unsafe { device.CreateShaderResourceView(t, None, Some(&mut view))? };
    take(view)
}

impl G01 {
    pub fn new(device: &ID3D11Device) -> std::result::Result<Self, Error> {
        let pack = gge_shader_pack::verify_exposure_slices(HIST_META, HIST, RESET, ADAPT, PREVIEW)
            .map_err(|_| Error::ShaderPack)?;
        gge_shader_pack::verify_fullscreen_slices(FULL_META, VS, COPY)
            .map_err(|_| Error::ShaderPack)?;
        let source = [0.18_f32, 0.18, 0.18, 1.0].repeat((WIDTH * HEIGHT) as usize);
        let source = texture(
            device,
            WIDTH,
            HEIGHT,
            HDR,
            D3D11_BIND_SHADER_RESOURCE.0 as u32,
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: source.as_ptr().cast(),
                SysMemPitch: WIDTH * 16,
                SysMemSlicePitch: 0,
            }),
        )?;
        let input = srv(device, &source)?;
        let state = texture(
            device,
            1,
            1,
            HDR,
            (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS).0 as u32,
            None,
        )?;
        let exposure = srv(device, &state)?;
        let output = texture(
            device,
            WIDTH,
            HEIGHT,
            SDR,
            D3D11_BIND_RENDER_TARGET.0 as u32,
            None,
        )?;
        let (mut meter, mut out) = (None, None);
        unsafe {
            device.CreateUnorderedAccessView(&state, None, Some(&mut meter))?;
            device.CreateRenderTargetView(&output, None, Some(&mut out))?;
        }
        let (mut hist, mut hist_uav, mut hist_srv) = (None, None, None);
        unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: 256 * 4,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS).0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut hist),
            )?;
        }
        let hist = take(hist)?;
        unsafe {
            device.CreateUnorderedAccessView(
                &hist,
                Some(&D3D11_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_UINT,
                    ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D11_BUFFER_UAV {
                            FirstElement: 0,
                            NumElements: 256,
                            Flags: 0,
                        },
                    },
                }),
                Some(&mut hist_uav),
            )?;
            device.CreateShaderResourceView(
                &hist,
                Some(&D3D11_SHADER_RESOURCE_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_UINT,
                    ViewDimension: D3D_SRV_DIMENSION_BUFFER,
                    Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                        Buffer: D3D11_BUFFER_SRV {
                            Anonymous1: D3D11_BUFFER_SRV_0 { FirstElement: 0 },
                            Anonymous2: D3D11_BUFFER_SRV_1 { NumElements: 256 },
                        },
                    },
                }),
                Some(&mut hist_srv),
            )?;
        }
        let params = [0.18_f32, -6.0, 6.0, 0.0, 0.0, 1.0, 0.25, 0.0];
        let mut constants = None;
        unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: 32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                Some(&D3D11_SUBRESOURCE_DATA {
                    pSysMem: params.as_ptr().cast(),
                    SysMemPitch: 0,
                    SysMemSlicePitch: 0,
                }),
                Some(&mut constants),
            )?;
        }
        let (mut hist_cs, mut reset_cs, mut vs, mut ps, mut raster) =
            (None, None, None, None, None);
        unsafe {
            device.CreateComputeShader(pack.histogram_cs, None, Some(&mut hist_cs))?;
            device.CreateComputeShader(pack.reset_cs, None, Some(&mut reset_cs))?;
            device.CreateVertexShader(VS, None, Some(&mut vs))?;
            device.CreatePixelShader(pack.preview_ps, None, Some(&mut ps))?;
            device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut raster),
            )?;
        }
        Ok(Self {
            input,
            histogram: take(hist_uav)?,
            bins: take(hist_srv)?,
            meter: take(meter)?,
            exposure,
            output: take(out)?,
            constants: take(constants)?,
            histogram_cs: take(hist_cs)?,
            reset_cs: take(reset_cs)?,
            vs: take(vs)?,
            ps: take(ps)?,
            raster: take(raster)?,
        })
    }

    /// Original one-lane standalone recorder keeps the exact native sequence.
    /// The common-clock bridge additionally brackets these same three real G01
    /// phases independently; no substitute shader, re-render or clear label.
    pub fn render(&self, context: &ID3D11DeviceContext) -> Result<()> {
        self.histogram_pass(context)?;
        self.resolve_pass(context)?;
        self.composite_pass(context)
    }
    pub(super) fn histogram_pass(&self, context: &ID3D11DeviceContext) -> Result<()> {
        // SAFETY: genuine private same-device verified G01 resources.
        unsafe {
            context.ClearUnorderedAccessViewUint(&self.histogram, &[0; 4]);
            context.CSSetShader(&self.histogram_cs, None);
            context.CSSetShaderResources(0, Some(&[Some(self.input.clone())]));
            context.CSSetUnorderedAccessViews(
                0,
                1,
                Some([Some(self.histogram.clone())].as_ptr()),
                None,
            );
            context.Dispatch(WIDTH.div_ceil(16), HEIGHT.div_ceil(16), 1);
            context.CSSetUnorderedAccessViews(0, 1, Some([None].as_ptr()), None);
            context.CSSetShaderResources(0, Some(&[None]));
        }
        Ok(())
    }
    pub(super) fn resolve_pass(&self, context: &ID3D11DeviceContext) -> Result<()> {
        // SAFETY: actual histogram from the preceding same-frame stage.
        unsafe {
            context.CSSetShader(&self.reset_cs, None);
            context.CSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            context.CSSetShaderResources(0, Some(&[Some(self.bins.clone()), None]));
            context.CSSetUnorderedAccessViews(
                0,
                1,
                Some([Some(self.meter.clone())].as_ptr()),
                None,
            );
            context.Dispatch(1, 1, 1);
            context.CSSetUnorderedAccessViews(0, 1, Some([None].as_ptr()), None);
            context.CSSetShaderResources(0, Some(&[None, None]));
            context.CSSetConstantBuffers(0, Some(&[None]));
            context.CSSetShader(None::<&ID3D11ComputeShader>, None);
        }
        Ok(())
    }
    pub(super) fn composite_pass(&self, context: &ID3D11DeviceContext) -> Result<()> {
        // SAFETY: actual meter from the preceding same-frame stage.
        unsafe {
            context.RSSetState(&self.raster);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: WIDTH as f32,
                Height: HEIGHT as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            context.IASetInputLayout(None::<&ID3D11InputLayout>);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vs, None);
            context.PSSetShader(&self.ps, None);
            context.PSSetShaderResources(
                0,
                Some(&[Some(self.input.clone()), Some(self.exposure.clone())]),
            );
            context.OMSetRenderTargets(
                Some(&[Some(self.output.clone())]),
                None::<&ID3D11DepthStencilView>,
            );
            context.Draw(3, 0);
            context.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            context.PSSetShaderResources(0, Some(&[None, None]));
            context.VSSetShader(None::<&ID3D11VertexShader>, None);
            context.PSSetShader(None::<&ID3D11PixelShader>, None);
        }
        Ok(())
    }

    /// Actual standalone baseline clear only, outside all G01 timing.
    pub fn baseline(&self, context: &ID3D11DeviceContext) {
        unsafe { context.ClearRenderTargetView(&self.output, &[0.1, 0.2, 0.3, 1.0]) };
    }

    /// Independent test-only actual output readback. This is outside the timing
    /// interval/normal frame path; verifies that the named effect did real work.
    #[cfg(test)]
    pub fn verify_pixels(&self, device: &ID3D11Device, context: &ID3D11DeviceContext) {
        use windows::core::Interface;
        let output = unsafe { self.output.GetResource() }
            .unwrap()
            .cast::<ID3D11Texture2D>()
            .unwrap();
        let state = unsafe { self.meter.GetResource() }
            .unwrap()
            .cast::<ID3D11Texture2D>()
            .unwrap();
        let meter = Self::read_test_texture(device, context, &state, 16);
        let values = meter
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_ne_bytes(*b))
            .collect::<Vec<_>>();
        assert_eq!(values.len(), 4);
        assert!(values.iter().all(|v| v.is_finite()));
        assert_eq!(
            values[3],
            (WIDTH * HEIGHT) as f32,
            "actual histogram population"
        );
        let pixels = Self::read_test_texture(device, context, &output, (WIDTH * 4) as usize);
        for p in pixels.as_chunks::<4>().0 {
            assert_eq!(p[0], p[1]);
            assert_eq!(p[1], p[2]);
            assert!((105..=130).contains(&p[0]), "actual SDR G01 midgray output");
            assert_eq!(p[3], 255);
        }
    }
    #[cfg(test)]
    fn read_test_texture(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        source: &ID3D11Texture2D,
        row_bytes: usize,
    ) -> Vec<u8> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { source.GetDesc(&mut desc) };
        desc.BindFlags = 0;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut staging)) }.unwrap();
        let staging = staging.unwrap();
        unsafe { context.CopyResource(&staging, source) };
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe { context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map)) }.unwrap();
        assert!(!map.pData.is_null() && map.RowPitch as usize >= row_bytes);
        let mut bytes = vec![0; row_bytes * desc.Height as usize];
        for y in 0..desc.Height as usize {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    map.pData.cast::<u8>().add(y * map.RowPitch as usize),
                    bytes.as_mut_ptr().add(y * row_bytes),
                    row_bytes,
                );
            }
        }
        unsafe { context.Unmap(&staging, 0) };
        bytes
    }
    /// Actual standalone baseline output only; no G01 shader is dispatched.
    #[cfg(test)]
    pub(super) fn verify_baseline(&self, device: &ID3D11Device, context: &ID3D11DeviceContext) {
        use windows::core::Interface;
        let output = unsafe { self.output.GetResource() }
            .unwrap()
            .cast::<ID3D11Texture2D>()
            .unwrap();
        let pixels = Self::read_test_texture(device, context, &output, (WIDTH * 4) as usize);
        assert_eq!(pixels.len(), (WIDTH * HEIGHT * 4) as usize);
        for p in pixels.as_chunks::<4>().0 {
            assert!((25..=26).contains(&p[0]));
            assert_eq!(p[1], 51);
            assert!((76..=77).contains(&p[2]));
            assert_eq!(p[3], 255);
        }
    }
}
