//! One owned, single-sample color surface. No game/backbuffer handles, binding, or swap chain.
use std::{
    marker::PhantomData,
    num::NonZeroU64,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use windows::Win32::Graphics::{Direct3D::D3D_FEATURE_LEVEL_11_0, Direct3D11::*, Dxgi::Common::*};

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorFormat {
    Rgba8Unorm,
    Rgba16Float,
    Rgba32Float,
}

impl ColorFormat {
    pub fn dxgi(self) -> DXGI_FORMAT {
        match self {
            Self::Rgba8Unorm => DXGI_FORMAT_R8G8B8A8_UNORM,
            Self::Rgba16Float => DXGI_FORMAT_R16G16B16A16_FLOAT,
            Self::Rgba32Float => DXGI_FORMAT_R32G32B32A32_FLOAT,
        }
    }
    const fn bytes_per_pixel(self) -> u64 {
        match self {
            Self::Rgba8Unorm => 4,
            Self::Rgba16Float => 8,
            Self::Rgba32Float => 16,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SurfaceDesc {
    pub width: u32,
    pub height: u32,
    pub format: ColorFormat,
}

impl SurfaceDesc {
    fn logical_bytes(self) -> Option<u64> {
        u64::from(self.width)
            .checked_mul(u64::from(self.height))?
            .checked_mul(self.format.bytes_per_pixel())
    }
}

/// Process-local, opaque owner identity plus monotonic resource generation, not a COM handle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SurfaceTicket {
    owner: u64,
    generation: u64,
}

impl SurfaceTicket {
    pub fn generation(self) -> u64 {
        self.generation
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Configured {
    Suspended,
    Unchanged(SurfaceTicket),
    Allocated(SurfaceTicket),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SurfaceError {
    OwnerIdsExhausted,
    GenerationExhausted,
    FeatureLevelTooLow,
    NoDevice,
    ExtentTooLarge,
    OverBudget,
    UnsupportedFormat,
    ForeignTicket,
    StaleTicket,
    Native(i32),
    MissingComObject,
}

struct Active {
    // Drop views before our last explicit texture reference.
    rtv: ID3D11RenderTargetView,
    srv: ID3D11ShaderResourceView,
    tex: ID3D11Texture2D,
    desc: SurfaceDesc,
}

/// Borrowed views. If a caller clones or binds a COM view the caller is responsible
/// for unbinding/releasing that extra reference. The owner never clears a host context.
pub struct SurfaceViews<'a> {
    pub target: &'a ID3D11RenderTargetView,
    pub source: &'a ID3D11ShaderResourceView,
    pub texture: &'a ID3D11Texture2D,
    pub desc: SurfaceDesc,
}

/// Explicit render-thread-local owner. A zero extent suspends; no placeholder or
/// resampling is synthesized for unavailable data. A failed *changed* configuration
/// invalidates the previously published surface; a stale ticket cannot expose it.
pub struct ColorSurfaceOwner {
    active: Option<Active>,
    device: Option<ID3D11Device>,
    owner: u64,
    generation: u64,
    logical_budget: NonZeroU64,
    _thread: PhantomData<Rc<()>>,
}

impl ColorSurfaceOwner {
    /// Configure only from the device owner's render thread. The budget limits
    /// logical texture bytes, not total driver allocation or physical VRAM.
    ///
    /// # Safety
    /// The caller controls this device and serializes its use as required by its
    /// creation flags (especially SINGLETHREADED). No external device or context
    /// may be assumed valid by obtaining a ticket from this owner.
    pub unsafe fn new(
        device: &ID3D11Device,
        logical_budget: NonZeroU64,
    ) -> Result<Self, SurfaceError> {
        if unsafe { device.GetFeatureLevel() }.0 < D3D_FEATURE_LEVEL_11_0.0 {
            return Err(SurfaceError::FeatureLevelTooLow);
        }
        // Never wrap: a new owner must not accept a ticket of any earlier owner.
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| SurfaceError::OwnerIdsExhausted)?;
        Ok(Self {
            active: None,
            device: Some(device.clone()),
            owner,
            generation: 0,
            logical_budget,
            _thread: PhantomData,
        })
    }

    /// Release all references held by this owner. An external retained view, binding
    /// or in-flight GPU command can legitimately keep its underlying resource alive.
    pub fn invalidate_device(&mut self) {
        self.active = None;
        self.device = None;
    }

    /// Invalidate the old binding even if the new device is rejected. Creating a
    /// new surface still requires a successful explicit configure afterwards.
    ///
    /// # Safety
    /// The new device has the same ownership/thread obligations as in `new`.
    pub unsafe fn rebind_device(&mut self, device: &ID3D11Device) -> Result<(), SurfaceError> {
        self.invalidate_device();
        if unsafe { device.GetFeatureLevel() }.0 < D3D_FEATURE_LEVEL_11_0.0 {
            return Err(SurfaceError::FeatureLevelTooLow);
        }
        self.device = Some(device.clone());
        Ok(())
    }

    /// A newly allocated generation has undefined pixel contents. Fully initialize
    /// every region you will sample/copy before reading it. An unchanged configuration
    /// does not clear or validate its existing contents; a ticket is not a frame receipt.
    pub fn configure(&mut self, desc: SurfaceDesc) -> Result<Configured, SurfaceError> {
        if desc.width == 0 || desc.height == 0 {
            self.active = None;
            return Ok(Configured::Suspended);
        }
        let ticket = SurfaceTicket {
            owner: self.owner,
            generation: self.generation,
        };
        if self.active.as_ref().is_some_and(|a| a.desc == desc) {
            return Ok(Configured::Unchanged(ticket));
        }
        // No simultaneous old/new allocation owned by us. Failed reconfiguration
        // does not silently hand an earlier frame the wrong extent or format.
        self.active = None;
        let dev = self.device.as_ref().ok_or(SurfaceError::NoDevice)?;
        if desc.width > D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION
            || desc.height > D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION
        {
            return Err(SurfaceError::ExtentTooLarge);
        }
        if desc
            .logical_bytes()
            .is_none_or(|n| n > self.logical_budget.get())
        {
            return Err(SurfaceError::OverBudget);
        }
        let generation = self
            .generation
            .checked_add(1)
            .ok_or(SurfaceError::GenerationExhausted)?;
        let fmt = desc.format.dxgi();
        let support =
            unsafe { dev.CheckFormatSupport(fmt) }.map_err(|e| SurfaceError::Native(e.code().0))?;
        let need = (D3D11_FORMAT_SUPPORT_TEXTURE2D.0
            | D3D11_FORMAT_SUPPORT_RENDER_TARGET.0
            | D3D11_FORMAT_SUPPORT_SHADER_LOAD.0) as u32;
        if support & need != need {
            return Err(SurfaceError::UnsupportedFormat);
        }
        let d = D3D11_TEXTURE2D_DESC {
            Width: desc.width,
            Height: desc.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: fmt,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let (mut tex, mut rtv, mut srv) = (None, None, None);
        // SAFETY: typed one-mip, one-sample local texture; no user-controlled raw pointers.
        unsafe { dev.CreateTexture2D(&d, None, Some(&mut tex)) }
            .map_err(|e| SurfaceError::Native(e.code().0))?;
        let tex = tex.ok_or(SurfaceError::MissingComObject)?;
        unsafe { dev.CreateRenderTargetView(&tex, None, Some(&mut rtv)) }
            .map_err(|e| SurfaceError::Native(e.code().0))?;
        unsafe { dev.CreateShaderResourceView(&tex, None, Some(&mut srv)) }
            .map_err(|e| SurfaceError::Native(e.code().0))?;
        let (rtv, srv) = (
            rtv.ok_or(SurfaceError::MissingComObject)?,
            srv.ok_or(SurfaceError::MissingComObject)?,
        );
        self.active = Some(Active {
            rtv,
            srv,
            tex,
            desc,
        });
        self.generation = generation;
        Ok(Configured::Allocated(SurfaceTicket {
            owner: self.owner,
            generation,
        }))
    }

    /// Reject foreign, invalidated, or stale tickets before giving access to views.
    pub fn views(&self, ticket: SurfaceTicket) -> Result<SurfaceViews<'_>, SurfaceError> {
        if ticket.owner != self.owner {
            return Err(SurfaceError::ForeignTicket);
        }
        let a = self
            .active
            .as_ref()
            .filter(|_| ticket.generation == self.generation)
            .ok_or(SurfaceError::StaleTicket)?;
        Ok(SurfaceViews {
            target: &a.rtv,
            source: &a.srv,
            texture: &a.tex,
            desc: a.desc,
        })
    }
}
