//! Scope the D3D11 rasterizer's *lists* of viewports and scissor rectangles.
//! This does not save rasterizer state (including ScissorEnable) or IA/OM/shaders.

use std::{fmt, marker::PhantomData, rc::Rc};
use windows::Win32::{
    Foundation::RECT,
    Graphics::{Direct3D::D3D_FEATURE_LEVEL_11_0, Direct3D11::*},
};

const LIMIT: usize = D3D11_VIEWPORT_AND_SCISSORRECT_OBJECT_COUNT_PER_PIPELINE as usize;

/// Since RSSet* cannot report errors, require a valid FL11 input set before changing anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionError {
    NotImmediate,
    DeviceUnavailable,
    FeatureLevelTooLow,
    TooManyRegions,
    InvalidViewport,
    InvalidScissor,
    UnexpectedRegionCount,
}

impl fmt::Display for RegionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotImmediate => "expected an immediate D3D11 context",
            Self::DeviceUnavailable => "D3D11 device is unavailable",
            Self::FeatureLevelTooLow => "raster region scope requires D3D feature level 11.0+",
            Self::TooManyRegions => "raster region list exceeds the D3D11 maximum",
            Self::InvalidViewport => "viewport is outside the FL11 coordinate or depth range",
            Self::InvalidScissor => "scissor rectangle has inverted bounds",
            Self::UnexpectedRegionCount => "driver reported too many raster regions",
        })
    }
}

impl std::error::Error for RegionError {}

/// `None` leaves a group untouched. `Some(&[])` explicitly clears it during the pass.
#[derive(Clone, Copy, Default)]
pub struct Regions<'a> {
    pub viewports: Option<&'a [D3D11_VIEWPORT]>,
    pub scissors: Option<&'a [RECT]>,
}

pub(crate) fn validate(regions: Regions<'_>) -> Result<(), RegionError> {
    if regions.viewports.is_some_and(|p| p.len() > LIMIT)
        || regions.scissors.is_some_and(|r| r.len() > LIMIT)
    {
        return Err(RegionError::TooManyRegions);
    }
    // f64 avoids rounding the tested right/bottom endpoints back inside the permitted range.
    let lo = f64::from(D3D11_VIEWPORT_BOUNDS_MIN);
    let hi = f64::from(D3D11_VIEWPORT_BOUNDS_MAX);
    let valid_axis = |start: f32, size: f32| {
        let start = f64::from(start);
        let size = f64::from(size);
        (lo..=hi).contains(&start) && (0.0..=hi).contains(&size) && start + size <= hi
    };
    for v in regions.viewports.into_iter().flatten() {
        if !valid_axis(v.TopLeftX, v.Width)
            || !valid_axis(v.TopLeftY, v.Height)
            || !(0.0..=1.0).contains(&v.MinDepth)
            || !(0.0..=1.0).contains(&v.MaxDepth)
            || v.MinDepth > v.MaxDepth
        {
            return Err(RegionError::InvalidViewport);
        }
    }
    if regions
        .scissors
        .into_iter()
        .flatten()
        .any(|r| r.left > r.right || r.top > r.bottom)
    {
        return Err(RegionError::InvalidScissor);
    }
    Ok(())
}

#[derive(Default)]
struct List<T: Default + Copy> {
    items: [T; LIMIT],
    len: usize,
}

impl<T: Default + Copy> List<T> {
    fn read(get: impl FnOnce(*mut u32, *mut T)) -> Result<Self, RegionError> {
        let mut saved = Self::default();
        let mut count = LIMIT as u32;
        get(&mut count, saved.items.as_mut_ptr());
        saved.len = count as usize;
        if saved.len > LIMIT {
            return Err(RegionError::UnexpectedRegionCount);
        }
        Ok(saved)
    }

    fn slice(&self) -> &[T] {
        &self.items[..self.len]
    }
}

/// A render-thread lease; deliberately !Send and !Sync.
pub struct RasterScope<'a> {
    context: &'a ID3D11DeviceContext,
    _render_thread: PhantomData<Rc<()>>,
}

impl<'a> RasterScope<'a> {
    /// Observe the feature level and type once, outside the per-pass state path.
    ///
    /// # Safety
    /// The caller must own or otherwise legitimately control this immediate context
    /// and serialize every use of it on the owning render thread for the full lease.
    /// No alias may concurrently mutate it, including while the callback is executing.
    pub unsafe fn attach(context: &'a ID3D11DeviceContext) -> Result<Self, RegionError> {
        // SAFETY: the caller guarantees a live, exclusively controlled COM context.
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(RegionError::NotImmediate);
        }
        // SAFETY: GetDevice returns its own COM reference; this only queries its feature level.
        let dev = unsafe { context.GetDevice() }.map_err(|_| RegionError::DeviceUnavailable)?;
        if unsafe { dev.GetFeatureLevel() }.0 < D3D_FEATURE_LEVEL_11_0.0 {
            return Err(RegionError::FeatureLevelTooLow);
        }
        Ok(Self {
            context,
            _render_thread: PhantomData,
        })
    }

    /// Validate and capture every requested group before setting either group.
    /// Restores original counts and values on return, early callback error, or Rust
    /// unwinding. Shutdown/abort or a removed device cannot be recovered by this scope.
    /// Only changes to a requested group are undone; other pipeline state is the
    /// caller's responsibility. The closure's return value is forwarded unmodified.
    pub fn with_regions<T>(
        &mut self,
        regions: Regions<'_>,
        pass: impl FnOnce(&ID3D11DeviceContext) -> T,
    ) -> Result<T, RegionError> {
        validate(regions)?;
        let ctx = self.context;
        let old_viewports = regions
            .viewports
            .map(|_| {
                List::read(|n, p| {
                    // SAFETY: n requests at most LIMIT records; p points to LIMIT writable records.
                    unsafe { ctx.RSGetViewports(n, Some(p)) };
                })
            })
            .transpose()?;
        let old_scissors = regions
            .scissors
            .map(|_| {
                List::read(|n, p| {
                    // SAFETY: as for viewports; the API writes RECT records into this owned array.
                    unsafe { ctx.RSGetScissorRects(n, Some(p)) };
                })
            })
            .transpose()?;
        let _restore = Restore {
            ctx,
            old_viewports,
            old_scissors,
        };
        if let Some(v) = regions.viewports {
            // SAFETY: validated bounded slice, live and stable through this call.
            unsafe { ctx.RSSetViewports(Some(v)) };
        }
        if let Some(r) = regions.scissors {
            // SAFETY: validated bounded slice, live and stable through this call.
            unsafe { ctx.RSSetScissorRects(Some(r)) };
        }
        Ok(pass(ctx))
    }
}

struct Restore<'a> {
    ctx: &'a ID3D11DeviceContext,
    old_viewports: Option<List<D3D11_VIEWPORT>>,
    old_scissors: Option<List<RECT>>,
}

impl Drop for Restore<'_> {
    fn drop(&mut self) {
        // SAFETY: saved arrays contain exactly the counts returned by the same live
        // immediate context. Calling setters with length zero restores an empty list.
        unsafe {
            if let Some(v) = &self.old_viewports {
                self.ctx.RSSetViewports(Some(v.slice()));
            }
            if let Some(r) = &self.old_scissors {
                self.ctx.RSSetScissorRects(Some(r.slice()));
            }
        }
    }
}
