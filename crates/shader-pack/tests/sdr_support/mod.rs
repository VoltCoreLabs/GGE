//! Small owned validation context. No HWND, game API, runtime compiler or shared context.
pub mod light;
use gge_shader_pack::preview::{View, ViewFormat};
use std::num::NonZeroU64;
use windows::Win32::{
    Foundation::HMODULE,
    Graphics::{
        Direct3D::*,
        Direct3D11::*,
        Dxgi::{Common::*, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice},
    },
};
use windows::core::Interface;

pub type R<T> = Result<T, Box<dyn std::error::Error>>;
pub const W: u32 = 8;
pub const H: u32 = 3;
pub const PIXELS: usize = (W * H) as usize;
pub const HDR: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
pub const SDR: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
pub fn take<T>(out: Option<T>, name: &'static str) -> R<T> {
    out.ok_or_else(|| format!("no {name}").into())
}
pub fn bytes(fs: &[f32]) -> Vec<u8> {
    fs.iter().flat_map(|x| x.to_le_bytes()).collect()
}
pub struct Gpu {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub name: String,
    pub fl: u32,
}
fn pixel_size(fmt: DXGI_FORMAT) -> R<usize> {
    match fmt {
        DXGI_FORMAT_R32G32B32A32_FLOAT => Ok(16),
        DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R32_UINT | DXGI_FORMAT_D32_FLOAT => Ok(4),
        _ => Err("unsupported fixture texture format".into()),
    }
}
struct Map<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
impl Drop for Map<'_> {
    fn drop(&mut self) {
        /* SAFETY: constructed once after a successful Map of subresource zero. */
        unsafe { self.0.Unmap(self.1, 0) }
    }
}

impl Gpu {
    pub fn new(driver: D3D_DRIVER_TYPE) -> R<Self> {
        let (mut d, mut c, mut fl) = (None, None, D3D_FEATURE_LEVEL_11_0);
        // SAFETY: private device with owned COM out slots and a live feature-level slice.
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut d),
                Some(&mut fl),
                Some(&mut c),
            )?
        };
        let device = take(d, "device")?;
        let ctx = take(c, "context")?;
        let dx: IDXGIDevice = device.cast()?;
        // SAFETY: live device and adapter queried through supported interfaces.
        let a: IDXGIAdapter1 = unsafe { dx.GetAdapter()? }.cast()?;
        let info = unsafe { a.GetDesc1()? };
        let sw = info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
        if driver == D3D_DRIVER_TYPE_HARDWARE && sw {
            return Err("hardware required, software adapter refused".into());
        }
        let name =
            String::from_utf16_lossy(info.Description.split(|x| *x == 0).next().unwrap_or(&[]));
        Ok(Self {
            device,
            ctx,
            name,
            fl: fl.0 as u32,
        })
    }
    pub fn tex(&self, fmt: DXGI_FORMAT, bind: u32, upload: Option<&[u8]>) -> R<ID3D11Texture2D> {
        let bpp = pixel_size(fmt)?;
        if upload.is_some_and(|b| b.len() != PIXELS * bpp) {
            return Err("wrong upload size".into());
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: W,
            Height: H,
            MipLevels: 1,
            ArraySize: 1,
            Format: fmt,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: if upload.is_some() {
                D3D11_USAGE_IMMUTABLE
            } else {
                D3D11_USAGE_DEFAULT
            },
            BindFlags: bind,
            ..Default::default()
        };
        let init = upload.map(|b| D3D11_SUBRESOURCE_DATA {
            pSysMem: b.as_ptr().cast(),
            SysMemPitch: W * bpp as u32,
            ..Default::default()
        });
        let mut t = None;
        // SAFETY: single subresource; when supplied upload covers every addressed byte through the call.
        unsafe {
            self.device.CreateTexture2D(
                &desc,
                init.as_ref().map(std::ptr::from_ref),
                Some(&mut t),
            )?
        };
        take(t, "texture")
    }
    pub fn desc(t: &ID3D11Texture2D) -> D3D11_TEXTURE2D_DESC {
        let mut d = Default::default(); /* SAFETY: live owned texture. */
        unsafe { t.GetDesc(&mut d) };
        d
    }
    pub fn view(t: &ID3D11Texture2D) -> View {
        let d = Self::desc(t);
        View {
            resource: NonZeroU64::new(t.as_raw() as usize as u64).expect("live x64 COM pointer"),
            format: match d.Format {
                DXGI_FORMAT_R32G32B32A32_FLOAT => ViewFormat::Rgba32Float,
                DXGI_FORMAT_R8G8B8A8_UNORM => ViewFormat::Rgba8Unorm,
                DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => ViewFormat::Rgba8Srgb,
                _ => ViewFormat::Other,
            },
            extent: [d.Width, d.Height],
            samples: d.SampleDesc.Count,
            // Every test SRV/RTV is the default view of a typed, single-mip, non-array allocation.
            mip_level: 0,
            array_slice: 0,
        }
    }
    pub fn read(&self, t: &ID3D11Texture2D) -> R<Vec<u8>> {
        let d = Self::desc(t);
        let bpp = pixel_size(d.Format)?;
        if (
            d.Width,
            d.Height,
            d.MipLevels,
            d.ArraySize,
            d.SampleDesc.Count,
        ) != (W, H, 1, 1, 1)
        {
            return Err("unexpected staging dimensions".into());
        }
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            ..d
        };
        let mut s = None;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: distinct typed staging copy, same format/extent, no API access beyond mapped bounds.
        unsafe {
            self.device
                .CreateTexture2D(&staging_desc, None, Some(&mut s))?
        };
        let s = take(s, "staging")?;
        unsafe {
            self.ctx.CopyResource(&s, t);
            self.ctx.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?
        };
        let _map = Map(&self.ctx, &s);
        let row = W as usize * bpp;
        let pitch = mapped.RowPitch as usize;
        if mapped.pData.is_null() || pitch < row {
            return Err("invalid successful read map".into());
        }
        let mut bytes = Vec::with_capacity(row * H as usize);
        for y in 0..H as usize {
            /* SAFETY: W×H one-mip x64 staging texture, row≤RowPitch; Map guard live. */
            bytes.extend_from_slice(unsafe {
                std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(y * pitch), row)
            });
        }
        Ok(bytes)
    }
    pub fn rtv(&self, t: &ID3D11Texture2D) -> R<ID3D11RenderTargetView> {
        let mut o = None; /* SAFETY: typed fixture texture/lifetime. */
        unsafe { self.device.CreateRenderTargetView(t, None, Some(&mut o))? };
        take(o, "RTV")
    }
    pub fn srv(&self, t: &ID3D11Texture2D) -> R<ID3D11ShaderResourceView> {
        let mut o = None; /* SAFETY: typed fixture texture/lifetime. */
        unsafe {
            self.device
                .CreateShaderResourceView(t, None, Some(&mut o))?
        };
        take(o, "SRV")
    }
    pub fn buf(&self, bind: D3D11_BIND_FLAG, data: &[u8]) -> R<ID3D11Buffer> {
        let n = u32::try_from(data.len())?;
        if n == 0 || (bind == D3D11_BIND_CONSTANT_BUFFER && !n.is_multiple_of(16)) {
            return Err("invalid bound byte size".into());
        }
        let d = D3D11_BUFFER_DESC {
            ByteWidth: n,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: bind.0 as u32,
            ..Default::default()
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: data.as_ptr().cast(),
            ..Default::default()
        };
        let mut o = None;
        // SAFETY: n matches exact contiguous initialized data, live through synchronous CreateBuffer.
        unsafe { self.device.CreateBuffer(&d, Some(&init), Some(&mut o))? };
        take(o, "buffer")
    }
    pub fn stage(&self, vs: &[u8], ps: &[u8]) -> R<(ID3D11VertexShader, ID3D11PixelShader)> {
        let (mut v, mut p) = (None, None); /* SAFETY: verified, stage-typed, in-memory DXBC slices. */
        unsafe {
            self.device.CreateVertexShader(vs, None, Some(&mut v))?;
            self.device.CreatePixelShader(ps, None, Some(&mut p))?
        };
        Ok((take(v, "VS")?, take(p, "PS")?))
    }
    pub fn fullscreen_raster(&self) -> R<ID3D11RasterizerState> {
        let rd = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: true.into(),
            ..Default::default()
        };
        let mut rs = None;
        // SAFETY: valid D3D11 state on a new private context with real target dimensions.
        unsafe { self.device.CreateRasterizerState(&rd, Some(&mut rs))? };
        take(rs, "raster")
    }
    pub fn bind_viewport(&self, raster: &ID3D11RasterizerState) {
        unsafe {
            self.ctx.RSSetState(raster);
            self.ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: W as f32,
                Height: H as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            self.ctx
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST)
        };
    }
    pub fn viewport(&self) -> R<()> {
        self.bind_viewport(&self.fullscreen_raster()?);
        Ok(())
    }
}
