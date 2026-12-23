#![cfg(all(windows, target_arch = "x86_64"))]

use gge_gfx_d3d11::color_target::*;
use std::num::NonZeroU64;
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{Direct3D::*, Direct3D11::*, Dxgi::IDXGIAdapter},
    },
    core::Interface,
};

fn device(kind: D3D_DRIVER_TYPE, level: D3D_FEATURE_LEVEL) -> (ID3D11Device, ID3D11DeviceContext) {
    let (mut d, mut c) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            kind,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[level]),
            D3D11_SDK_VERSION,
            Some(&mut d),
            None,
            Some(&mut c),
        )
    }
    .unwrap();
    (d.unwrap(), c.unwrap())
}

fn cfg(w: u32, h: u32, format: ColorFormat) -> SurfaceDesc {
    SurfaceDesc {
        width: w,
        height: h,
        format,
    }
}
fn allocation(c: Configured) -> SurfaceTicket {
    let Configured::Allocated(t) = c else {
        panic!("expected a new native allocation")
    };
    t
}
fn invalid(o: &ColorSurfaceOwner, t: SurfaceTicket, why: SurfaceError) {
    assert!(matches!(o.views(t),Err(e) if e==why));
}

fn read_native(dev: &ID3D11Device, ctx: &ID3D11DeviceContext, views: SurfaceViews<'_>) {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    let mut rtv = D3D11_RENDER_TARGET_VIEW_DESC::default();
    let mut srv = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
    unsafe {
        views.texture.GetDesc(&mut desc);
        views.target.GetDesc(&mut rtv);
        views.source.GetDesc(&mut srv);
        assert_eq!(views.texture.GetDevice().unwrap(), *dev);
        let resource = views.texture.cast::<ID3D11Resource>().unwrap();
        assert_eq!(views.target.GetResource().unwrap(), resource);
        assert_eq!(views.source.GetResource().unwrap(), resource);
    }
    assert_eq!(
        (desc.Width, desc.Height, desc.Format),
        (
            views.desc.width,
            views.desc.height,
            views.desc.format.dxgi()
        )
    );
    assert_eq!(
        (desc.MipLevels, desc.ArraySize, desc.SampleDesc.Count),
        (1, 1, 1)
    );
    assert_eq!((rtv.Format, srv.Format), (desc.Format, desc.Format));
    assert_eq!(rtv.ViewDimension, D3D11_RTV_DIMENSION_TEXTURE2D);
    assert_eq!(srv.ViewDimension, D3D11_SRV_DIMENSION_TEXTURE2D);

    let expected = match views.desc.format {
        ColorFormat::Rgba8Unorm => vec![255, 128, 0, 255],
        ColorFormat::Rgba16Float => [0x3c00_u16, 0x3800, 0x0000, 0x3c00]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect(),
        ColorFormat::Rgba32Float => [1.0_f32, 0.5, 0.0, 1.0]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect(),
    };
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..desc
    };
    let mut staging = None;
    // Private test readback, not in the owner implementation or ordinary render path.
    unsafe {
        dev.CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .unwrap();
        let staging = staging.unwrap();
        // Feed an actual RGBA8 code value, not the halfway 127.5 code. Real WARP
        // and hardware can round that midpoint differently. FP formats keep 0.5.
        let green = if views.desc.format == ColorFormat::Rgba8Unorm {
            128.0 / 255.0
        } else {
            0.5
        };
        ctx.ClearRenderTargetView(views.target, &[1.0, green, 0.0, 1.0]);
        ctx.CopyResource(&staging, views.texture);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .unwrap();
        assert!(!mapped.pData.is_null() && mapped.RowPitch as usize >= expected.len());
        let first =
            std::slice::from_raw_parts(mapped.pData.cast::<u8>(), expected.len()).to_owned();
        ctx.Unmap(&staging, 0);
        assert_eq!(
            first, expected,
            "actual texture value through the created RTV"
        );
    }
}

fn matrix(kind: D3D_DRIVER_TYPE) {
    let (dev, ctx) = device(kind, D3D_FEATURE_LEVEL_11_0);
    let mut owner =
        unsafe { ColorSurfaceOwner::new(&dev, NonZeroU64::new(32768).unwrap()) }.unwrap();
    let first = cfg(17, 9, ColorFormat::Rgba8Unorm);
    let t1 = allocation(owner.configure(first).unwrap());
    assert_eq!(owner.configure(first), Ok(Configured::Unchanged(t1)));
    read_native(&dev, &ctx, owner.views(t1).unwrap());
    let other = unsafe { ColorSurfaceOwner::new(&dev, NonZeroU64::new(4096).unwrap()) }.unwrap();
    invalid(&other, t1, SurfaceError::ForeignTicket);

    assert_eq!(
        owner.configure(cfg(17, 0, ColorFormat::Rgba8Unorm)),
        Ok(Configured::Suspended)
    );
    assert_eq!(
        owner.configure(cfg(0, 9, ColorFormat::Rgba8Unorm)),
        Ok(Configured::Suspended)
    );
    invalid(&owner, t1, SurfaceError::StaleTicket);
    let t2 = allocation(owner.configure(first).unwrap());
    assert!(t2.generation() > t1.generation());
    invalid(&owner, t1, SurfaceError::StaleTicket);
    let mut prev = t2;
    for i in 0..20 {
        let fmt = if i % 2 == 0 {
            ColorFormat::Rgba16Float
        } else {
            ColorFormat::Rgba32Float
        };
        let now = allocation(owner.configure(cfg(11 + i, 7 + i % 3, fmt)).unwrap());
        invalid(&owner, prev, SurfaceError::StaleTicket);
        assert!(now.generation() > prev.generation());
        read_native(&dev, &ctx, owner.views(now).unwrap());
        prev = now;
    }
    assert_eq!(
        owner.configure(cfg(512, 512, ColorFormat::Rgba32Float)),
        Err(SurfaceError::OverBudget)
    );
    invalid(&owner, prev, SurfaceError::StaleTicket);
    assert_eq!(
        owner.configure(cfg(16385, 1, ColorFormat::Rgba8Unorm)),
        Err(SurfaceError::ExtentTooLarge)
    );
    let after = allocation(owner.configure(first).unwrap());
    assert!(after.generation() > prev.generation());
    owner.invalidate_device();
    invalid(&owner, after, SurfaceError::StaleTicket);
    assert_eq!(owner.configure(first), Err(SurfaceError::NoDevice));
    let (low, _) = device(D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_0);
    assert_eq!(
        unsafe { owner.rebind_device(&low) },
        Err(SurfaceError::FeatureLevelTooLow)
    );
    assert_eq!(owner.configure(first), Err(SurfaceError::NoDevice));
    let (fresh, ctx2) = device(kind, D3D_FEATURE_LEVEL_11_0);
    unsafe { owner.rebind_device(&fresh) }.unwrap();
    let latest = allocation(owner.configure(first).unwrap());
    assert!(latest.generation() > after.generation());
    invalid(&owner, after, SurfaceError::StaleTicket);
    read_native(&fresh, &ctx2, owner.views(latest).unwrap());
}

#[test]
fn warp_resource_generation_and_typed_contents() {
    matrix(D3D_DRIVER_TYPE_WARP);
}

#[test]
#[ignore = "requires a physical D3D11 feature-level 11 device"]
fn hardware_resource_generation_and_typed_contents() {
    matrix(D3D_DRIVER_TYPE_HARDWARE);
}

#[test]
#[ignore = "requires ID3DDestructionNotifier on owned D3D11 resources; run explicitly"]
fn actual_com_destructors_wait_for_external_view() {
    use std::{
        ffi::c_void,
        sync::atomic::{AtomicUsize, Ordering},
        time::{Duration, Instant},
    };
    static TEX: AtomicUsize = AtomicUsize::new(0);
    static RTV: AtomicUsize = AtomicUsize::new(0);
    static SRV: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "system" fn notice(p: *mut c_void) {
        // SAFETY: all registrations pass references to static AtomicUsize counters.
        unsafe { &*p.cast::<AtomicUsize>() }.fetch_add(1, Ordering::SeqCst);
    }
    fn observe<T: Interface>(object: &T, count: &'static AtomicUsize) {
        let n = object
            .cast::<ID3DDestructionNotifier>()
            .expect("notifier not supported by this runtime");
        unsafe { n.RegisterDestructionCallback(Some(notice), std::ptr::from_ref(count).cast()) }
            .unwrap();
        // Do not keep n: its own COM reference would prolong this object's life.
    }
    let (dev, ctx) = device(D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0);
    let mut owner =
        unsafe { ColorSurfaceOwner::new(&dev, NonZeroU64::new(4096).unwrap()) }.unwrap();
    let t = allocation(owner.configure(cfg(8, 8, ColorFormat::Rgba8Unorm)).unwrap());
    let external = {
        let v = owner.views(t).unwrap();
        observe(v.texture, &TEX);
        observe(v.source, &SRV);
        observe(v.target, &RTV);
        // Emulate a cooperating host that bound its own retained SRV. The owner
        // must never clear unrelated context state to force a resource destructor.
        unsafe { ctx.PSSetShaderResources(5, Some(&[Some(v.source.clone())])) };
        v.source.clone()
    };
    owner.invalidate_device();
    assert!(matches!(owner.views(t), Err(SurfaceError::StaleTicket)));
    unsafe { ctx.Flush() };
    assert_eq!(
        TEX.load(Ordering::SeqCst),
        0,
        "the external view must retain its underlying texture"
    );
    assert_eq!(SRV.load(Ordering::SeqCst), 0);
    let mut bound = [None];
    unsafe { ctx.PSGetShaderResources(5, Some(&mut bound)) };
    assert_eq!(
        bound[0].as_ref(),
        Some(&external),
        "owner must leave host binding intact"
    );
    drop(bound);
    drop(external);
    unsafe { ctx.Flush() };
    assert_eq!(TEX.load(Ordering::SeqCst), 0);
    assert_eq!(
        SRV.load(Ordering::SeqCst),
        0,
        "PS slot 5 still retains the view"
    );
    // Only the test host unbinds its own slot. No ClearState or global context reset.
    unsafe { ctx.PSSetShaderResources(5, Some(&[None])) };
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        unsafe { ctx.Flush() };
        let counts = [
            TEX.load(Ordering::SeqCst),
            RTV.load(Ordering::SeqCst),
            SRV.load(Ordering::SeqCst),
        ];
        if counts == [1, 1, 1] {
            break;
        }
        assert!(
            Instant::now() < until,
            "missing native destruction callbacks: {counts:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}
