use gge_profiler::{
    Poll,
    d3d11::{TimestampRing, describe_adapter},
    report::{AdapterEvidence, Backend},
};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::HMODULE,
    Graphics::{
        Direct3D::*,
        Direct3D11::*,
        Dxgi::{Common::*, IDXGIAdapter},
    },
};

/// An isolated windowless host. No handles to other apps, display or game resources.
pub struct Fixture {
    pub adapter: AdapterEvidence,
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub target: ID3D11RenderTargetView,
}

impl Fixture {
    pub fn new(warp: bool) -> Result<Self, String> {
        let kind = if warp {
            D3D_DRIVER_TYPE_WARP
        } else {
            D3D_DRIVER_TYPE_HARDWARE
        };
        let (mut dev, mut ctx) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )
        }
        .map_err(|e| format!("CreateDevice: {e}"))?;
        let device = dev.ok_or("no device")?;
        let ctx = ctx.ok_or("no immediate context")?;
        let backend = if warp {
            Backend::Warp
        } else {
            Backend::Hardware
        };
        let adapter = describe_adapter(&device, backend)
            .map_err(|e| format!("actual adapter observation refused: {e:?}"))?;
        let mut texture = None;
        let description = D3D11_TEXTURE2D_DESC {
            Width: 512,
            Height: 512,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        unsafe { device.CreateTexture2D(&description, None, Some(&mut texture)) }
            .map_err(|e| format!("CreateTexture2D: {e}"))?;
        let texture = texture.ok_or("no target texture")?;
        let mut target = None;
        unsafe { device.CreateRenderTargetView(&texture, None, Some(&mut target)) }
            .map_err(|e| format!("CreateRTV: {e}"))?;
        Ok(Self {
            adapter,
            device,
            ctx,
            target: target.ok_or("no target view")?,
        })
    }
}

pub fn clears(ctx: &ID3D11DeviceContext, rtv: &ID3D11RenderTargetView, frame: u64) {
    for step in 0..16 {
        let a = ((frame % 16) as u32 + step) as f32 / 32.0;
        unsafe { ctx.ClearRenderTargetView(rtv, &[a, 1.0 - a, 0.5, 1.0]) };
    }
}

/// Test driver only. A windowless producer's command buffer would otherwise never
/// need to submit. Explicitly flush *outside* all intervals, then drain at a bounded
/// rate on this fixture's control path. The production profiler has neither operation.
pub fn drain(
    ctx: &ID3D11DeviceContext,
    ring: &mut TimestampRing<'_>,
) -> Result<(Vec<Poll>, usize), String> {
    let count = ring.pending_count();
    let mut terminal = Vec::with_capacity(count);
    let mut pending = 0;
    let first = ring.poll_oldest();
    match first {
        Poll::Empty if count == 0 => return Ok((terminal, pending)),
        Poll::Pending { .. } => pending += 1,
        p @ (Poll::Ready(_) | Poll::Discarded { .. }) => terminal.push(p),
        other => return Err(format!("initial poll: {other:?}")),
    }
    unsafe { ctx.Flush() };
    let deadline = Instant::now() + Duration::from_secs(5);
    while terminal.len() < count {
        match ring.poll_oldest() {
            Poll::Pending { .. } if Instant::now() < deadline => {
                pending += 1;
                std::thread::sleep(Duration::from_millis(1));
            }
            p @ (Poll::Ready(_) | Poll::Discarded { .. }) => terminal.push(p),
            other => return Err(format!("drain failed or timed out: {other:?}")),
        }
    }
    if ring.poll_oldest() != Poll::Empty {
        return Err("unexpected extra result".into());
    }
    Ok((terminal, pending))
}
