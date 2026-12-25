//! Test-only independent actual offscreen F4 consumer and exact raw readback.
use gge_gfx_d3d11::graph_executor::NativeFrameReceipt;
use windows::{
    Win32::Graphics::{Direct3D11::*, Dxgi::Common::DXGI_FORMAT_R32G32B32A32_FLOAT},
    core::Interface,
};
fn read_raw(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    source: &ID3D11Texture2D,
    desc: D3D11_TEXTURE2D_DESC,
) -> Vec<u8> {
    let mut staging = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                ..desc
            },
            None,
            Some(&mut staging),
        )
        .unwrap();
    }
    let staging = staging.unwrap();
    unsafe {
        c.CopyResource(&staging, source);
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        c.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .unwrap();
    }
    let row = desc.Width as usize * 16;
    assert!(mapped.RowPitch as usize >= row && !mapped.pData.is_null());
    let mut bytes = Vec::with_capacity(row * desc.Height as usize);
    for y in 0..desc.Height as usize {
        let src = unsafe {
            std::slice::from_raw_parts(
                mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize),
                row,
            )
        };
        bytes.extend_from_slice(src);
    }
    unsafe {
        c.Unmap(&staging, 0);
    }
    bytes
}
pub(super) fn consumer(d: &ID3D11Device, c: &ID3D11DeviceContext, r: &NativeFrameReceipt<'_>) {
    // All these owned fixtures export ordinary single-sample RGBA32F. For
    // each actual output allocate a distinct test-only consumer, then copy and
    // verify its exact raw pixels. This is outside the graph timestamp scope.
    assert!(r.exports().len() > 0);
    for out in r.exports() {
        let source = out.texture();
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            source.GetDesc(&mut desc);
        }
        assert_eq!(desc.Format, DXGI_FORMAT_R32G32B32A32_FLOAT);
        assert_eq!(
            (desc.MipLevels, desc.ArraySize, desc.SampleDesc.Count),
            (1, 1, 1)
        );
        assert!(desc.Width <= 128 && desc.Height <= 128);
        let mut target = None;
        unsafe {
            d.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: 0,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                    ..desc
                },
                None,
                Some(&mut target),
            )
            .unwrap();
        }
        let target = target.unwrap();
        assert_ne!(source.as_raw(), target.as_raw());
        unsafe {
            c.CopyResource(&target, source);
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
        assert_eq!(read_raw(d, c, &target, desc), read_raw(d, c, source, desc));
    }
}
