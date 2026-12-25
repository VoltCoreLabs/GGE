//! Private owned D3D11 test allocation/readback. Explicit native typed views and actual COM identity.
use gge_shader_pack::ao::{Format, View};
use std::num::NonZeroU64;
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{
                Common::*, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice,
            },
        },
    },
    core::{IUnknown, Interface},
};
pub(super) type R<T> = Result<T, Box<dyn std::error::Error>>;
pub(super) type Image = Vec<[f32; 4]>;
pub(super) const F: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
pub(super) fn take<T>(v: Option<T>, label: &str) -> R<T> {
    v.ok_or_else(|| format!("missing {label}").into())
}
pub(super) fn id<T: Interface>(v: &T) -> R<IUnknown> {
    Ok(v.cast()?)
}
pub(super) struct Gpu {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub adapter: String,
    pub level: u32,
}
impl Gpu {
    pub fn warp() -> R<Self> {
        let (mut d, mut c, mut level) = (None, None, D3D_FEATURE_LEVEL_11_0);
        // SAFETY: fresh explicit private WARP context, no game/foreign handle or software fallback.
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut d),
                Some(&mut level),
                Some(&mut c),
            )?;
        }
        let device = take(d, "AO device")?;
        let ctx = take(c, "AO context")?;
        let dx: IDXGIDevice = device.cast()?;
        let adapter: IDXGIAdapter1 = unsafe { dx.GetAdapter()? }.cast()?;
        let info = unsafe { adapter.GetDesc1()? };
        if info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
            || id(&unsafe { ctx.GetDevice()? })? != id(&device)?
            || unsafe { ctx.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE
        {
            return Err("not actual owned WARP immediate context".into());
        }
        let adapter =
            String::from_utf16_lossy(info.Description.split(|&v| v == 0).next().unwrap_or(&[]));
        Ok(Self {
            device,
            ctx,
            adapter,
            level: level.0 as u32,
        })
    }
    pub fn cs(&self, bytes: &[u8]) -> R<ID3D11ComputeShader> {
        let mut out = None;
        unsafe {
            self.device
                .CreateComputeShader(bytes, None, Some(&mut out))?;
        }
        take(out, "AO CS")
    }
    pub fn buffer(&self, n: u32, bind: D3D11_BIND_FLAG, upload: Option<&[u8]>) -> R<ID3D11Buffer> {
        if n == 0 || upload.is_some_and(|b| b.len() != n as usize) {
            return Err("AO buffer bytes mismatch".into());
        }
        let d = D3D11_BUFFER_DESC {
            ByteWidth: n,
            Usage: if upload.is_some() {
                D3D11_USAGE_IMMUTABLE
            } else {
                D3D11_USAGE_DEFAULT
            },
            BindFlags: bind.0 as u32,
            ..Default::default()
        };
        let init = upload.map(|b| D3D11_SUBRESOURCE_DATA {
            pSysMem: b.as_ptr().cast(),
            ..Default::default()
        });
        let mut out = None;
        unsafe {
            self.device
                .CreateBuffer(&d, init.as_ref().map(std::ptr::from_ref), Some(&mut out))?;
        }
        take(out, "AO buffer")
    }
    pub fn device_ok(&self) -> R<()> {
        unsafe {
            self.device.GetDeviceRemovedReason()?;
        }
        Ok(())
    }
    pub fn raster(&self) -> R<ID3D11RasterizerState> {
        let d = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: true.into(),
            ..Default::default()
        };
        let mut out = None;
        unsafe {
            self.device.CreateRasterizerState(&d, Some(&mut out))?;
        }
        take(out, "AO raster")
    }
    pub fn read(&self, t: &Tex) -> R<Vec<u8>> {
        let d = t.desc();
        let bytes = if d.Format == DXGI_FORMAT_R32_TYPELESS || d.Format == DXGI_FORMAT_R32_FLOAT {
            4
        } else if d.Format == F {
            16
        } else {
            return Err("bad AO staging type".into());
        };
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            ..d
        };
        let mut stage = None;
        // SAFETY: dedicated validation copy after all shader/DSV/RTV bindings are clear; MAP is
        // only evidence collection, never exposure/AO history feedback or a performance measurement.
        unsafe {
            self.device
                .CreateTexture2D(&staging_desc, None, Some(&mut stage))?;
        }
        let stage = take(stage, "AO staging")?;
        let mut data = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.ctx.CopyResource(&stage, &t.tex);
            self.ctx
                .Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut data))?;
        }
        struct M<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
        impl Drop for M<'_> {
            fn drop(&mut self) {
                unsafe {
                    self.0.Unmap(self.1, 0);
                }
            }
        }
        let _guard = M(&self.ctx, &stage);
        let row = (d.Width * bytes) as usize;
        let pitch = data.RowPitch as usize;
        if data.pData.is_null() || pitch < row {
            return Err("bad AO mapped row pitch".into());
        }
        let mut out = Vec::with_capacity(row * d.Height as usize);
        for y in 0..d.Height as usize {
            out.extend_from_slice(unsafe {
                std::slice::from_raw_parts(data.pData.cast::<u8>().add(y * pitch), row)
            });
        }
        Ok(out)
    }
    pub fn floats(&self, t: &Tex) -> R<Image> {
        let raw = self.read(t)?;
        let (pixels, tail) = raw.as_chunks::<16>();
        if !tail.is_empty() || t.desc().Format != F {
            return Err("bad AO float4 readback".into());
        }
        Ok(pixels
            .iter()
            .map(|b| {
                std::array::from_fn(|i| {
                    f32::from_le_bytes(b[i * 4..(i + 1) * 4].try_into().unwrap())
                })
            })
            .collect())
    }
    pub fn depth(&self, t: &Tex) -> R<Vec<f32>> {
        let raw = self.read(t)?;
        let (pixels, tail) = raw.as_chunks::<4>();
        if !tail.is_empty() || t.desc().Format != DXGI_FORMAT_R32_TYPELESS {
            return Err("bad native D32 readback".into());
        }
        Ok(pixels.iter().map(|b| f32::from_le_bytes(*b)).collect())
    }
}
#[derive(Clone, Copy)]
pub(super) enum Kind {
    Depth,
    Render,
    Input,
    Compute,
    Output,
}
pub(super) struct Tex {
    pub tex: ID3D11Texture2D,
    pub srv: Option<ID3D11ShaderResourceView>,
    pub uav: Option<ID3D11UnorderedAccessView>,
    pub rtv: Option<ID3D11RenderTargetView>,
    pub dsv: Option<ID3D11DepthStencilView>,
}
impl Tex {
    pub fn new(g: &Gpu, e: [u32; 2], kind: Kind, upload: Option<&[u8]>) -> R<Self> {
        let depth = matches!(kind, Kind::Depth);
        let (format, view_format, bpp) = if depth {
            (DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_R32_FLOAT, 4)
        } else {
            (F, F, 16)
        };
        let read = !matches!(kind, Kind::Output);
        let write = matches!(kind, Kind::Compute | Kind::Output);
        let render = matches!(kind, Kind::Render);
        if e.contains(&0)
            || e[0]
                .checked_mul(e[1])
                .is_none_or(|v| v > gge_shader_pack::ao::MAX_PIXELS)
            || upload.is_some_and(|b| b.len() != (e[0] * e[1] * bpp) as usize)
        {
            return Err("invalid AO private texture extent/upload".into());
        }
        let flags = (if depth { D3D11_BIND_DEPTH_STENCIL.0 } else { 0 })
            | (if read {
                D3D11_BIND_SHADER_RESOURCE.0
            } else {
                0
            })
            | (if write {
                D3D11_BIND_UNORDERED_ACCESS.0
            } else {
                0
            })
            | (if render {
                D3D11_BIND_RENDER_TARGET.0
            } else {
                0
            });
        let d = D3D11_TEXTURE2D_DESC {
            Width: e[0],
            Height: e[1],
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: flags as u32,
            ..Default::default()
        };
        let init = upload.map(|b| D3D11_SUBRESOURCE_DATA {
            pSysMem: b.as_ptr().cast(),
            SysMemPitch: e[0] * bpp,
            ..Default::default()
        });
        let mut tex = None;
        unsafe {
            g.device
                .CreateTexture2D(&d, init.as_ref().map(std::ptr::from_ref), Some(&mut tex))?;
        }
        let tex = take(tex, "AO texture")?;
        let (mut srv, mut uav, mut rtv, mut dsv) = (None, None, None, None);
        // SAFETY: explicit base-level typed views over private single-mip/slice native textures.
        unsafe {
            if read {
                let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                    Format: view_format,
                    ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_SRV {
                            MostDetailedMip: 0,
                            MipLevels: 1,
                        },
                    },
                };
                g.device
                    .CreateShaderResourceView(&tex, Some(&desc), Some(&mut srv))?;
            }
            if write {
                let desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
                    Format: F,
                    ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_UAV { MipSlice: 0 },
                    },
                };
                g.device
                    .CreateUnorderedAccessView(&tex, Some(&desc), Some(&mut uav))?;
            }
            if render {
                let desc = D3D11_RENDER_TARGET_VIEW_DESC {
                    Format: F,
                    ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 },
                    },
                };
                g.device
                    .CreateRenderTargetView(&tex, Some(&desc), Some(&mut rtv))?;
            }
            if depth {
                let desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
                    Format: DXGI_FORMAT_D32_FLOAT,
                    ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_DEPTH_STENCIL_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_DSV { MipSlice: 0 },
                    },
                    Flags: 0,
                };
                g.device
                    .CreateDepthStencilView(&tex, Some(&desc), Some(&mut dsv))?;
            }
        }
        if (srv.is_some(), uav.is_some(), rtv.is_some(), dsv.is_some())
            != (read, write, render, depth)
        {
            return Err("missing AO typed view".into());
        }
        let t = Self {
            tex,
            srv,
            uav,
            rtv,
            dsv,
        };
        t.evidence(g)?;
        Ok(t)
    }
    pub fn desc(&self) -> D3D11_TEXTURE2D_DESC {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            self.tex.GetDesc(&mut d);
        }
        d
    }
    pub fn evidence(&self, g: &Gpu) -> R<View> {
        let d = self.desc();
        let depth = d.Format == DXGI_FORMAT_R32_TYPELESS;
        let owner = id(&self.tex)?;
        if id(&unsafe { self.tex.GetDevice()? })? != id(&g.device)?
            || d.MipLevels != 1
            || d.ArraySize != 1
            || d.SampleDesc.Count != 1
            || d.SampleDesc.Quality != 0
            || (!depth && d.Format != F)
        {
            return Err("invalid native AO backing descriptor/device".into());
        }
        let view_format = if depth { DXGI_FORMAT_R32_FLOAT } else { F };
        if let Some(v) = &self.srv {
            let actual = id(&unsafe { v.GetResource()? })?;
            let mut desc = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
            unsafe {
                v.GetDesc(&mut desc);
            }
            if actual != owner
                || desc.Format != view_format
                || desc.ViewDimension != D3D_SRV_DIMENSION_TEXTURE2D
            {
                return Err("foreign native AO SRV/backing".into());
            }
            let mip = unsafe { desc.Anonymous.Texture2D };
            if mip.MostDetailedMip != 0 || mip.MipLevels != 1 {
                return Err("bad AO SRV mip".into());
            }
        }
        if let Some(v) = &self.uav {
            let actual = id(&unsafe { v.GetResource()? })?;
            let mut desc = D3D11_UNORDERED_ACCESS_VIEW_DESC::default();
            unsafe {
                v.GetDesc(&mut desc);
            }
            if depth
                || actual != owner
                || desc.Format != F
                || desc.ViewDimension != D3D11_UAV_DIMENSION_TEXTURE2D
                || unsafe { desc.Anonymous.Texture2D }.MipSlice != 0
            {
                return Err("foreign native AO UAV/backing".into());
            }
        }
        if let Some(v) = &self.rtv {
            let actual = id(&unsafe { v.GetResource()? })?;
            let mut desc = D3D11_RENDER_TARGET_VIEW_DESC::default();
            unsafe {
                v.GetDesc(&mut desc);
            }
            if depth
                || actual != owner
                || desc.Format != F
                || desc.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE2D
                || unsafe { desc.Anonymous.Texture2D }.MipSlice != 0
            {
                return Err("foreign native AO RTV/backing".into());
            }
        }
        if let Some(v) = &self.dsv {
            let actual = id(&unsafe { v.GetResource()? })?;
            let mut desc = D3D11_DEPTH_STENCIL_VIEW_DESC::default();
            unsafe {
                v.GetDesc(&mut desc);
            }
            if !depth
                || actual != owner
                || desc.Format != DXGI_FORMAT_D32_FLOAT
                || desc.ViewDimension != D3D11_DSV_DIMENSION_TEXTURE2D
                || desc.Flags != 0
                || unsafe { desc.Anonymous.Texture2D }.MipSlice != 0
            {
                return Err("foreign native AO D32 DSV/backing".into());
            }
        }
        Ok(View {
            resource: NonZeroU64::new(owner.as_raw() as usize as u64)
                .ok_or("null native AO identity")?,
            format: if depth {
                Format::DepthR32Float
            } else {
                Format::Float4
            },
            extent: [d.Width, d.Height],
            samples: 1,
            mip: 0,
            slice: 0,
        })
    }
    pub fn read_view(&self) -> R<Option<ID3D11ShaderResourceView>> {
        self.srv
            .clone()
            .map(Some)
            .ok_or_else(|| "absent native SRV".into())
    }
    pub fn write_view(&self) -> R<Option<ID3D11UnorderedAccessView>> {
        self.uav
            .clone()
            .map(Some)
            .ok_or_else(|| "absent native UAV".into())
    }
    pub fn upload(&self, g: &Gpu, pixels: &[[f32; 4]]) -> R<()> {
        let e = self.evidence(g)?.extent;
        if self.desc().Format != F || pixels.len() != (e[0] * e[1]) as usize {
            return Err("bad AO color upload".into());
        }
        unsafe {
            g.ctx
                .UpdateSubresource(&self.tex, 0, None, pixels.as_ptr().cast(), e[0] * 16, 0);
        }
        Ok(())
    }
}
