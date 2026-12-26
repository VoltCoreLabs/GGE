//! Explicit diagnostic readback outside the actual live submission loop.
use super::*;

pub struct Capture {
    receipt: Submission,
    pixels: Vec<[f32; 4]>,
    depth: Option<Vec<f32>>,
}
impl Capture {
    pub fn receipt(&self) -> Submission {
        self.receipt
    }
    pub fn pixels(&self) -> &[[f32; 4]] {
        &self.pixels
    }
    /// Actual current native D32 only for active checked frames, not a game
    /// depth inference or a previously retained optional texture on OFF.
    pub fn depth(&self) -> Option<&[f32]> {
        self.depth.as_deref()
    }
}
impl Lab<'_> {
    /// Diagnostic-only, may block and allocate staging. Never called by the
    /// live peer loop; absence/stale/uncertain owner cannot expose a capture.
    pub fn readback(&self) -> Result<Capture, Error> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        let receipt = self.last.ok_or(Error::Receipt)?;
        let pixels = read::<4>(
            &self.setup.device,
            self.context,
            &self.setup.consumer,
            DXGI_FORMAT_R32G32B32A32_FLOAT,
        )?;
        let depth = match receipt.route {
            AoRoute::Original => None,
            AoRoute::Active { .. } => {
                let NativeView::Depth { texture, .. } =
                    self.setup.arena.view(self.setup.tickets[0])?.native
                else {
                    return Err(Error::Plan);
                };
                Some(
                    read::<1>(
                        &self.setup.device,
                        self.context,
                        texture,
                        DXGI_FORMAT_R32_TYPELESS,
                    )?
                    .into_iter()
                    .map(|p| p[0])
                    .collect(),
                )
            }
        };
        Ok(Capture {
            receipt,
            pixels,
            depth,
        })
    }
}
pub(super) fn read<const N: usize>(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    source: &ID3D11Texture2D,
    format: DXGI_FORMAT,
) -> Result<Vec<[f32; N]>, Error> {
    if !((N == 1 && format == DXGI_FORMAT_R32_TYPELESS)
        || (N == 4 && format == DXGI_FORMAT_R32G32B32A32_FLOAT))
    {
        return Err(Error::Receipt);
    }
    let raw = read_bytes(device, context, source, format, [W, H])?;
    Ok(raw
        .chunks_exact(N * 4)
        .map(|p| {
            std::array::from_fn(|i| f32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap()))
        })
        .collect())
}
pub(super) fn read_bytes(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    source: &ID3D11Texture2D,
    format: DXGI_FORMAT,
    extent: [u32; 2],
) -> Result<Vec<u8>, Error> {
    let bpp = match format {
        DXGI_FORMAT_R32G32B32A32_FLOAT => 16,
        DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_R8G8B8A8_UNORM => 4,
        _ => return Err(Error::Receipt),
    };
    // Only the exact chart plus one tiny native exposure meter is admitted.
    if extent != [W, H] && !(extent == [1, 1] && format == DXGI_FORMAT_R32G32B32A32_FLOAT) {
        return Err(Error::Receipt);
    }
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        source.GetDesc(&mut desc);
    }
    if (
        desc.Width,
        desc.Height,
        desc.MipLevels,
        desc.ArraySize,
        desc.Format,
        desc.SampleDesc.Count,
        desc.SampleDesc.Quality,
        desc.MiscFlags,
    ) != (extent[0], extent[1], 1, 1, format, 1, 0, 0)
    {
        return Err(Error::Receipt);
    }
    let mut stage = None;
    native(unsafe {
        device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..desc
            },
            None,
            Some(&mut stage),
        )
    })?;
    let staging = object(stage)?;
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context.CopyResource(&staging, source);
    }
    native(unsafe { context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) })?;
    struct Unmap<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
    impl Drop for Unmap<'_> {
        fn drop(&mut self) {
            unsafe {
                self.0.Unmap(self.1, 0);
            }
        }
    }
    let _guard = Unmap(context, &staging);
    let row = extent[0] as usize * bpp;
    if mapped.pData.is_null() || (mapped.RowPitch as usize) < row {
        return Err(Error::Receipt);
    }
    let mut pixels = vec![0u8; row * extent[1] as usize];
    for y in 0..extent[1] as usize {
        let offset = y
            .checked_mul(mapped.RowPitch as usize)
            .ok_or(Error::Capacity)?;
        // Actual native map, verified single-mip layout, no driver padding.
        unsafe {
            std::ptr::copy_nonoverlapping(
                mapped.pData.cast::<u8>().add(offset),
                pixels.as_mut_ptr().add(y * row),
                row,
            );
        }
    }
    native(unsafe { device.GetDeviceRemovedReason() })?;
    Ok(pixels)
}
