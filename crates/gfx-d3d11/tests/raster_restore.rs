#![cfg(all(windows, target_arch = "x86_64"))]

use gge_gfx_d3d11::raster::{RasterScope, RegionError, Regions};
use std::panic::{AssertUnwindSafe, catch_unwind};
use windows::Win32::{
    Foundation::{HMODULE, RECT},
    Graphics::{Direct3D::*, Direct3D11::*, Dxgi::IDXGIAdapter},
};

fn create(
    kind: D3D_DRIVER_TYPE,
    levels: &[D3D_FEATURE_LEVEL],
) -> (ID3D11Device, ID3D11DeviceContext) {
    let (mut device, mut context) = (None, None);
    // SAFETY: this test creates and owns its own native device with no window or other process.
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            kind,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    }
    .expect("create a real D3D11 test device");
    (device.unwrap(), context.unwrap())
}

fn vp(x: f32, y: f32, w: f32, h: f32, near: f32, far: f32) -> D3D11_VIEWPORT {
    D3D11_VIEWPORT {
        TopLeftX: x,
        TopLeftY: y,
        Width: w,
        Height: h,
        MinDepth: near,
        MaxDepth: far,
    }
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn assert_native(ctx: &ID3D11DeviceContext, viewports: &[D3D11_VIEWPORT], rects: &[RECT]) {
    // Independent API path from the implementation: query true counts first, then allocate
    // exactly those counts and compare all components (f32 bit patterns, not tolerances).
    let (mut nv, mut nr) = (0, 0);
    // SAFETY: count-only D3D11 getters, single live context owned by this test thread.
    unsafe {
        ctx.RSGetViewports(&mut nv, None);
        ctx.RSGetScissorRects(&mut nr, None);
    }
    assert_eq!(nv as usize, viewports.len(), "native viewport count");
    assert_eq!(nr as usize, rects.len(), "native scissor count");
    let mut actual_v = vec![D3D11_VIEWPORT::default(); nv as usize];
    let mut actual_r = vec![RECT::default(); nr as usize];
    // SAFETY: both arrays have the exact reported number of elements; no other writer.
    unsafe {
        if nv > 0 {
            ctx.RSGetViewports(&mut nv, Some(actual_v.as_mut_ptr()));
        }
        if nr > 0 {
            ctx.RSGetScissorRects(&mut nr, Some(actual_r.as_mut_ptr()));
        }
    }
    let bits = |v: &D3D11_VIEWPORT| {
        [
            v.TopLeftX, v.TopLeftY, v.Width, v.Height, v.MinDepth, v.MaxDepth,
        ]
        .map(f32::to_bits)
    };
    assert!(
        actual_v.iter().map(bits).eq(viewports.iter().map(bits)),
        "native viewport values"
    );
    assert_eq!(actual_r, rects, "native scissor values");
}

fn set(ctx: &ID3D11DeviceContext, viewports: &[D3D11_VIEWPORT], rects: &[RECT]) {
    // SAFETY: validated synthetic rectangles, live slices, test owns and serializes context.
    unsafe {
        ctx.RSSetViewports(Some(viewports));
        ctx.RSSetScissorRects(Some(rects));
    }
}

fn native_matrix(kind: D3D_DRIVER_TYPE) {
    let (dev, ctx) = create(kind, &[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]);
    // SAFETY: no other thread or component uses this immediate context, including callbacks.
    let mut scope = unsafe { RasterScope::attach(&ctx) }.unwrap();
    let host_v = [
        vp(0.0, 1.5, 64.0, 31.0, 0.125, 0.875),
        vp(72.5, 3.0, 16.0, 45.0, 0.0, 1.0),
    ];
    let host_r = [rect(0, 2, 60, 30), rect(73, 4, 87, 47)];
    let pass_v = [
        vp(2.0, 4.5, 12.0, 18.0, 0.25, 0.75),
        vp(23.0, 0.0, 7.0, 15.0, 0.0, 1.0),
        vp(33.0, 2.0, 10.0, 19.0, 0.125, 1.0),
    ];
    let pass_r = [rect(4, 5, 11, 12)];
    let both = Regions {
        viewports: Some(&pass_v),
        scissors: Some(&pass_r),
    };
    set(&ctx, &host_v, &host_r);
    let returned = scope
        .with_regions(both, |c| {
            assert_native(c, &pass_v, &pass_r);
            91
        })
        .unwrap();
    assert_eq!(returned, 91);
    assert_native(&ctx, &host_v, &host_r);

    // Empty originals and early callback error: no accidental extra default region survives.
    set(&ctx, &[], &[]);
    let error = scope
        .with_regions(both, |c| {
            assert_native(c, &pass_v, &pass_r);
            Err::<(), &str>("intentional pass error")
        })
        .unwrap();
    assert_eq!(error, Err("intentional pass error"));
    assert_native(&ctx, &[], &[]);

    set(&ctx, &host_v, &host_r);
    scope
        .with_regions(
            Regions {
                viewports: Some(&[]),
                scissors: Some(&[]),
            },
            |c| assert_native(c, &[], &[]),
        )
        .unwrap();
    assert_native(&ctx, &host_v, &host_r);

    // Only the requested group is restored. The callback's unrelated state change survives.
    scope
        .with_regions(
            Regions {
                viewports: Some(&pass_v),
                scissors: None,
            },
            |c| {
                assert_native(c, &pass_v, &host_r);
                unsafe { c.RSSetScissorRects(Some(&pass_r)) };
            },
        )
        .unwrap();
    assert_native(&ctx, &host_v, &pass_r);
    scope
        .with_regions(
            Regions {
                viewports: None,
                scissors: Some(&host_r),
            },
            |c| {
                assert_native(c, &host_v, &host_r);
                unsafe { c.RSSetViewports(Some(&pass_v)) };
            },
        )
        .unwrap();
    assert_native(&ctx, &pass_v, &pass_r);
    scope
        .with_regions(Regions::default(), |c| set(c, &host_v, &host_r))
        .unwrap();
    assert_native(&ctx, &host_v, &host_r);

    let unwind = catch_unwind(AssertUnwindSafe(|| {
        scope
            .with_regions(both, |c| {
                assert_native(c, &pass_v, &pass_r);
                panic!("intentional pass unwind");
            })
            .unwrap();
    }));
    assert!(unwind.is_err());
    assert_native(&ctx, &host_v, &host_r);

    // All sixteen slots are legal at FL11. Verify slot order and components even
    // when the original capture was already at capacity, not just 1-3 viewports.
    let max_v: [D3D11_VIEWPORT; 16] =
        std::array::from_fn(|i| vp(i as f32 * 8.0, -0.5, 5.0, 7.0, i as f32 / 32.0, 1.0));
    let max_r: [RECT; 16] = std::array::from_fn(|i| rect(i as i32, 1, i as i32 + 5, 7));
    set(&ctx, &max_v, &max_r);
    scope
        .with_regions(both, |c| assert_native(c, &pass_v, &pass_r))
        .unwrap();
    assert_native(&ctx, &max_v, &max_r);
    set(&ctx, &host_v, &host_r);

    let invalid_v = [vp(32766.0, 1.0, 2.0, 3.0, 0.0, 1.0)];
    let invalid_depth = [vp(0.0, 0.0, 2.0, 3.0, f32::NAN, 1.0)];
    let invalid_r = [rect(10, 0, 1, 2)];
    let over_v = [host_v[0]; 17];
    let over_r = [host_r[0]; 17];
    for (v, r, want) in [
        (&over_v[..], &pass_r[..], RegionError::TooManyRegions),
        (&pass_v[..], &over_r[..], RegionError::TooManyRegions),
        (&invalid_v[..], &pass_r[..], RegionError::InvalidViewport),
        (
            &invalid_depth[..],
            &pass_r[..],
            RegionError::InvalidViewport,
        ),
        (&pass_v[..], &invalid_r[..], RegionError::InvalidScissor),
    ] {
        let got: Result<(), _> = scope.with_regions(
            Regions {
                viewports: Some(v),
                scissors: Some(r),
            },
            |_| panic!("invalid input executed pass"),
        );
        assert_eq!(got, Err(want));
        assert_native(&ctx, &host_v, &host_r);
    }

    // Some legal backends may not implement deferred contexts; WARP FL11 on Windows does.
    let mut deferred = None;
    unsafe { dev.CreateDeferredContext(0, Some(&mut deferred)) }.unwrap();
    let deferred = deferred.unwrap();
    let result = unsafe { RasterScope::attach(&deferred) };
    assert!(matches!(result, Err(RegionError::NotImmediate)));
}

#[test]
fn warp_restores_exact_native_lists_and_rejects_bad_inputs() {
    native_matrix(D3D_DRIVER_TYPE_WARP);
}

#[test]
fn feature_level_10_is_refused_before_any_mutation() {
    let (_, ctx) = create(D3D_DRIVER_TYPE_WARP, &[D3D_FEATURE_LEVEL_10_0]);
    let result = unsafe { RasterScope::attach(&ctx) };
    assert!(matches!(result, Err(RegionError::FeatureLevelTooLow)));
    assert_native(&ctx, &[], &[]);
}

#[test]
#[ignore = "requires an available physical D3D11 FL11 device; run separately"]
fn hardware_restores_exact_native_lists_and_rejects_bad_inputs() {
    native_matrix(D3D_DRIVER_TYPE_HARDWARE);
}
