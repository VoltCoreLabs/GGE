#![cfg(all(windows, target_arch = "x86_64"))]
//! Real heterogeneous owned WARP resources. Descriptor, identity, release and pass
//! evidence is independent from the arena's own counters. No external process/driver reset.
use gge_gfx_d3d11::{
    pass_state::{Bindings, Graphics, PassOutcome, PassScope, Range, Shader},
    resources::{
        ArenaError, CheckedRetireError, Configured, DepthFormat, MAX_LOGICAL_BYTES, MAX_RESOURCES,
        NativeView, OwnedResources, ResourceDesc, ResourceSet, StructuredRole, TextureFormat,
        TextureRole,
    },
};
use std::num::NonZeroU64;
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIAdapter},
        },
    },
    core::{IUnknown, Interface},
};
fn device() -> (ID3D11Device, ID3D11DeviceContext) {
    let (mut d, mut c) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut d),
            None,
            Some(&mut c),
        )
        .unwrap();
    }
    (d.unwrap(), c.unwrap())
}
fn budget(n: u64) -> NonZeroU64 {
    NonZeroU64::new(n).unwrap()
}
fn identity<T: Interface>(x: &T) -> usize {
    x.cast::<IUnknown>().unwrap().as_raw() as usize
}
fn view_identity<T: Interface>(x: &T) -> usize {
    let v = x.cast::<ID3D11View>().unwrap();
    identity(&unsafe { v.GetResource() }.unwrap())
}
fn allocated(c: Configured) -> ResourceSet {
    match c {
        Configured::Allocated(s) => s,
        _ => panic!("actual new owned allocation expected"),
    }
}
fn tex(width: u32, height: u32, format: TextureFormat, role: TextureRole) -> ResourceDesc {
    ResourceDesc::Texture {
        width,
        height,
        format,
        role,
    }
}
fn all() -> [ResourceDesc; 12] {
    [
        tex(16, 8, TextureFormat::Rgba8Unorm, TextureRole::Color),
        tex(16, 8, TextureFormat::Rgba16Float, TextureRole::Color),
        tex(16, 8, TextureFormat::Rgba32Float, TextureRole::Color),
        tex(16, 8, TextureFormat::Rg16Float, TextureRole::Color),
        tex(16, 8, TextureFormat::R32Float, TextureRole::Storage),
        tex(16, 8, TextureFormat::R32Uint, TextureRole::ColorStorage),
        ResourceDesc::Depth {
            width: 16,
            height: 8,
            format: DepthFormat::D32Float,
        },
        ResourceDesc::Depth {
            width: 16,
            height: 8,
            format: DepthFormat::D24UnormS8Uint,
        },
        ResourceDesc::Constants { bytes: 256 },
        ResourceDesc::Structured {
            elements: 16,
            stride: 4,
            role: StructuredRole::ReadOnly,
        },
        ResourceDesc::Structured {
            elements: 16,
            stride: 16,
            role: StructuredRole::Append,
        },
        ResourceDesc::Structured {
            elements: 16,
            stride: 4,
            role: StructuredRole::Counter,
        },
    ]
}
#[test]
fn actual_heterogeneous_views_and_immutable_generation_budget_retirement() {
    let (d, c) = device();
    let mut arena = unsafe { OwnedResources::new(&d, budget(64 * 1024)).unwrap() };
    let descriptors = all();
    let set = allocated(arena.configure(&descriptors).unwrap());
    let stats = arena.stats();
    assert!(stats.active);
    assert_eq!(stats.allocations, descriptors.len());
    assert_eq!(
        stats.native_refs,
        3 + 3 + 4 + 3 + 3 + 1 + 2 + 3 + 3 + 3 + 3 + 3
    );
    assert_eq!(
        stats.logical_bytes,
        descriptors
            .iter()
            .map(|d| d.logical_bytes().unwrap())
            .sum::<u64>()
    );
    let mut identities = std::collections::BTreeSet::new();
    for (index, expected) in descriptors.iter().enumerate() {
        let ticket = arena.ticket(set, index).unwrap();
        assert_eq!(ticket.index(), index);
        assert_eq!(ticket.generation(), set.generation());
        let actual = arena.view(ticket).unwrap();
        assert_eq!(actual.desc, *expected);
        match (actual.native, *expected) {
            (
                NativeView::Texture {
                    texture,
                    srv,
                    rtv,
                    uav,
                },
                ResourceDesc::Texture {
                    width,
                    height,
                    format,
                    role,
                },
            ) => {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                unsafe { texture.GetDesc(&mut desc) };
                assert_eq!(
                    (
                        desc.Width,
                        desc.Height,
                        desc.MipLevels,
                        desc.ArraySize,
                        desc.SampleDesc.Count,
                        desc.Format,
                        desc.MiscFlags
                    ),
                    (width, height, 1, 1, 1, format.dxgi(), 0)
                );
                assert_eq!(view_identity(srv), identity(texture));
                assert_eq!(rtv.is_some(), role != TextureRole::Storage);
                assert_eq!(uav.is_some(), role != TextureRole::Color);
                if let Some(v) = rtv {
                    assert_eq!(view_identity(v), identity(texture));
                    let mut x = D3D11_RENDER_TARGET_VIEW_DESC::default();
                    unsafe { v.GetDesc(&mut x) };
                    assert_eq!(x.Format, format.dxgi());
                }
                if let Some(v) = uav {
                    assert_eq!(view_identity(v), identity(texture));
                    let mut x = D3D11_UNORDERED_ACCESS_VIEW_DESC::default();
                    unsafe { v.GetDesc(&mut x) };
                    assert_eq!(x.Format, format.dxgi());
                }
                assert!(identities.insert(identity(texture)));
            }
            (
                NativeView::Depth { texture, srv, dsv },
                ResourceDesc::Depth {
                    width,
                    height,
                    format,
                },
            ) => {
                let (backing, depth, read) = match format {
                    DepthFormat::D32Float => (
                        DXGI_FORMAT_R32_TYPELESS,
                        DXGI_FORMAT_D32_FLOAT,
                        DXGI_FORMAT_R32_FLOAT,
                    ),
                    DepthFormat::D24UnormS8Uint => (
                        DXGI_FORMAT_R24G8_TYPELESS,
                        DXGI_FORMAT_D24_UNORM_S8_UINT,
                        DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
                    ),
                };
                let (mut t, mut s, mut v) = (
                    D3D11_TEXTURE2D_DESC::default(),
                    D3D11_SHADER_RESOURCE_VIEW_DESC::default(),
                    D3D11_DEPTH_STENCIL_VIEW_DESC::default(),
                );
                unsafe {
                    texture.GetDesc(&mut t);
                    srv.GetDesc(&mut s);
                    dsv.GetDesc(&mut v);
                }
                assert_eq!(
                    (
                        t.Width,
                        t.Height,
                        t.Format,
                        s.Format,
                        v.Format,
                        v.Flags,
                        t.MiscFlags
                    ),
                    (width, height, backing, read, depth, 0, 0)
                );
                assert_eq!(view_identity(srv), identity(texture));
                assert_eq!(view_identity(dsv), identity(texture));
                assert!(identities.insert(identity(texture)));
            }
            (NativeView::Constants { buffer }, ResourceDesc::Constants { bytes }) => {
                let mut d = D3D11_BUFFER_DESC::default();
                unsafe { buffer.GetDesc(&mut d) };
                assert_eq!(
                    (d.ByteWidth, d.BindFlags, d.MiscFlags),
                    (bytes, D3D11_BIND_CONSTANT_BUFFER.0 as u32, 0)
                );
                assert!(identities.insert(identity(buffer)));
            }
            (
                NativeView::Structured { buffer, srv, uav },
                ResourceDesc::Structured {
                    elements,
                    stride,
                    role,
                },
            ) => {
                let mut d = D3D11_BUFFER_DESC::default();
                unsafe { buffer.GetDesc(&mut d) };
                assert_eq!(
                    (d.ByteWidth, d.StructureByteStride, d.MiscFlags),
                    (
                        elements * stride,
                        stride,
                        D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32
                    )
                );
                assert_eq!(view_identity(srv), identity(buffer));
                assert_eq!(uav.is_some(), role != StructuredRole::ReadOnly);
                if let Some(v) = uav {
                    assert_eq!(view_identity(v), identity(buffer));
                    let mut x = D3D11_UNORDERED_ACCESS_VIEW_DESC::default();
                    unsafe { v.GetDesc(&mut x) };
                    assert_eq!(x.ViewDimension, D3D11_UAV_DIMENSION_BUFFER);
                    let b = unsafe { x.Anonymous.Buffer };
                    assert_eq!((b.NumElements, b.FirstElement), (elements, 0));
                    assert_eq!(
                        b.Flags,
                        match role {
                            StructuredRole::Append => D3D11_BUFFER_UAV_FLAG_APPEND.0 as u32,
                            StructuredRole::Counter => D3D11_BUFFER_UAV_FLAG_COUNTER.0 as u32,
                            _ => 0,
                        }
                    );
                }
                assert!(identities.insert(identity(buffer)));
            }
            _ => panic!("typed actual resource mismatch"),
        }
    }
    assert_eq!(identities.len(), descriptors.len());
    let first = arena.ticket(set, 0).unwrap();
    let held = match arena.view(first).unwrap().native {
        NativeView::Texture { texture, .. } => texture.clone(),
        _ => unreachable!(),
    };
    let id = identity(&held);
    assert_eq!(
        arena.configure(&descriptors),
        Ok(Configured::Unchanged(set))
    );
    assert_eq!(arena.stats(), stats);
    let NativeView::Texture { texture, .. } = arena.view(first).unwrap().native else {
        panic!()
    };
    assert_eq!(identity(texture), id);
    let mut other = unsafe { OwnedResources::new(&d, budget(4096)).unwrap() };
    let second = allocated(
        other
            .configure(&[tex(2, 2, TextureFormat::Rgba8Unorm, TextureRole::Color)])
            .unwrap(),
    );
    assert!(matches!(
        arena.view(other.ticket(second, 0).unwrap()),
        Err(ArenaError::ForeignTicket)
    ));
    assert!(matches!(other.view(first), Err(ArenaError::ForeignTicket)));
    assert_eq!(arena.ticket(set, descriptors.len()), Err(ArenaError::Slot));
    let (new_device, foreign_context) = device();
    let mut deferred = None;
    unsafe { d.CreateDeferredContext(0, Some(&mut deferred)) }.unwrap();
    assert_eq!(
        unsafe { arena.retire_layout_unbound(second, &c) },
        Err(CheckedRetireError::Arena(ArenaError::ForeignTicket))
    );
    assert_eq!(
        unsafe { arena.retire_layout_unbound(set, &foreign_context) },
        Err(CheckedRetireError::ForeignDevice)
    );
    assert_eq!(
        unsafe { arena.retire_layout_unbound(set, &deferred.unwrap()) },
        Err(CheckedRetireError::NotImmediate)
    );
    assert_eq!(arena.current(), Some(set));
    assert_eq!(arena.stats(), stats);
    // Actual live getter-only refusals for each meaningful view class.
    // Arena resources do not carry IA/SO bind roles. The owning fixture,
    // never the arena, explicitly unbinds its controlled test slots.
    {
        let NativeView::Texture {
            srv,
            rtv: Some(rtv),
            ..
        } = arena.view(first).unwrap().native
        else {
            panic!()
        };
        let (srv, rtv) = (srv.clone(), rtv.clone());
        let NativeView::Depth { dsv, .. } =
            arena.view(arena.ticket(set, 6).unwrap()).unwrap().native
        else {
            panic!()
        };
        let dsv = dsv.clone();
        let NativeView::Constants { buffer } =
            arena.view(arena.ticket(set, 8).unwrap()).unwrap().native
        else {
            panic!()
        };
        let cb = buffer.clone();
        let NativeView::Texture { uav: Some(uav), .. } =
            arena.view(arena.ticket(set, 4).unwrap()).unwrap().native
        else {
            panic!()
        };
        let uav = uav.clone();

        let refuse = |arena: &mut OwnedResources| {
            assert_eq!(
                unsafe { arena.retire_layout_unbound(set, &c) },
                Err(CheckedRetireError::StillBound)
            );
            assert_eq!(arena.stats(), stats);
            assert_eq!(arena.current(), Some(set));
            let NativeView::Texture { texture, .. } = arena.view(first).unwrap().native else {
                panic!()
            };
            assert_eq!(identity(texture), id);
        };
        unsafe {
            c.HSSetShaderResources(127, Some(&[Some(srv.clone())]));
            refuse(&mut arena);
            // The unrelated arena can retire without unbinding the live SRV.
            let other_ticket = other.ticket(second, 0).unwrap();
            other.retire_layout_unbound(second, &c).unwrap();
            assert!(other.current().is_none());
            assert!(matches!(
                other.view(other_ticket),
                Err(ArenaError::StaleTicket)
            ));
            let mut slot = [None];
            c.HSGetShaderResources(127, Some(&mut slot));
            assert_eq!(identity(slot[0].as_ref().unwrap()), identity(&srv));
            c.HSSetShaderResources(127, Some(&[None]));

            c.DSSetConstantBuffers(13, Some(&[Some(cb.clone())]));
            refuse(&mut arena);
            let mut slot = [None];
            c.DSGetConstantBuffers(13, Some(&mut slot));
            assert_eq!(identity(slot[0].as_ref().unwrap()), identity(&cb));
            c.DSSetConstantBuffers(13, Some(&[None]));

            c.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None::<&ID3D11DepthStencilView>);
            refuse(&mut arena);
            let mut slot = [None];
            c.OMGetRenderTargets(Some(&mut slot), None);
            assert_eq!(identity(slot[0].as_ref().unwrap()), identity(&rtv));
            c.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);

            c.OMSetRenderTargets(None, &dsv);
            refuse(&mut arena);
            let mut depth = None;
            c.OMGetRenderTargets(None, Some(&mut depth));
            assert_eq!(identity(depth.as_ref().unwrap()), identity(&dsv));
            c.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);

            c.CSSetUnorderedAccessViews(
                7,
                1,
                Some([Some(uav.clone())].as_ptr()),
                Some([u32::MAX].as_ptr()),
            );
            refuse(&mut arena);
            let mut slot = [None];
            c.CSGetUnorderedAccessViews(7, Some(&mut slot));
            assert_eq!(identity(slot[0].as_ref().unwrap()), identity(&uav));
            c.CSSetUnorderedAccessViews(7, 1, Some([None].as_ptr()), Some([u32::MAX].as_ptr()));

            c.OMSetRenderTargetsAndUnorderedAccessViews(
                None,
                None::<&ID3D11DepthStencilView>,
                7,
                1,
                Some([Some(uav.clone())].as_ptr()),
                Some([u32::MAX].as_ptr()),
            );
            refuse(&mut arena);
            let mut slot = [None];
            c.OMGetRenderTargetsAndUnorderedAccessViews(None, None, 7, Some(&mut slot));
            assert_eq!(identity(slot[0].as_ref().unwrap()), identity(&uav));
            c.OMSetRenderTargetsAndUnorderedAccessViews(
                None,
                None::<&ID3D11DepthStencilView>,
                7,
                1,
                Some([None].as_ptr()),
                Some([u32::MAX].as_ptr()),
            );
        }
    }
    // Changed invalid config revokes old tickets and releases the arena's own table; an
    // expressly held external COM clone remains valid and is not mistaken for a new ID.
    assert_eq!(
        arena.configure(&[ResourceDesc::Constants { bytes: 15 }]),
        Err(ArenaError::InvalidDesc)
    );
    assert!(arena.current().is_none());
    assert_eq!(arena.stats().allocations, 0);
    assert_eq!(arena.stats().logical_bytes, 0);
    assert!(matches!(arena.view(first), Err(ArenaError::StaleTicket)));
    let mut held_desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { held.GetDesc(&mut held_desc) };
    assert_eq!(held_desc.Width, 16);
    let resized = allocated(
        arena
            .configure(&[
                tex(32, 16, TextureFormat::Rgba8Unorm, TextureRole::Color),
                tex(32, 16, TextureFormat::Rgba8Unorm, TextureRole::Color),
            ])
            .unwrap(),
    );
    assert_eq!(resized.generation(), set.generation() + 1);
    assert_eq!(
        unsafe { arena.retire_layout_unbound(set, &c) },
        Err(CheckedRetireError::Arena(ArenaError::StaleTicket))
    );
    assert_eq!(arena.current(), Some(resized));
    let a = arena.ticket(resized, 0).unwrap();
    let b = arena.ticket(resized, 1).unwrap();
    let NativeView::Texture { texture: x, .. } = arena.view(a).unwrap().native else {
        panic!()
    };
    let NativeView::Texture { texture: y, .. } = arena.view(b).unwrap().native else {
        panic!()
    };
    assert_ne!(identity(x), id);
    assert_ne!(identity(x), identity(y));
    assert_eq!(
        arena.configure(&[tex(
            1024,
            1024,
            TextureFormat::Rgba32Float,
            TextureRole::Color
        )]),
        Err(ArenaError::OverBudget)
    );
    assert!(matches!(arena.view(a), Err(ArenaError::StaleTicket)));
    assert_eq!(
        arena.configure(&vec![
            ResourceDesc::Constants { bytes: 16 };
            MAX_RESOURCES + 1
        ]),
        Err(ArenaError::Capacity)
    );
    assert!(arena.current().is_none());
    let third = allocated(
        arena
            .configure(&[ResourceDesc::Constants { bytes: 32 }])
            .unwrap(),
    );
    assert_eq!(third.generation(), resized.generation() + 1);
    let old = arena.ticket(third, 0).unwrap();
    assert_eq!(arena.configure(&[]), Ok(Configured::Suspended));
    assert!(matches!(arena.view(old), Err(ArenaError::StaleTicket)));
    arena.retire_device();
    assert_eq!(arena.check_health(), Err(ArenaError::NoDevice));
    assert_eq!(
        arena.configure(&[ResourceDesc::Constants { bytes: 32 }]),
        Err(ArenaError::NoDevice)
    );
    assert_ne!(identity(&d), identity(&new_device));
    unsafe {
        arena.rebind_device(&new_device).unwrap();
    }
    let new = allocated(
        arena
            .configure(&[ResourceDesc::Constants { bytes: 32 }])
            .unwrap(),
    );
    assert_eq!(new.generation(), third.generation() + 1);
    assert!(matches!(arena.view(old), Err(ArenaError::StaleTicket)));
    let NativeView::Constants { buffer } =
        arena.view(arena.ticket(new, 0).unwrap()).unwrap().native
    else {
        panic!()
    };
    assert_eq!(
        identity(&unsafe { buffer.GetDevice() }.unwrap()),
        identity(&new_device)
    );
    assert!(matches!(
        unsafe { OwnedResources::new(&d, budget(MAX_LOGICAL_BYTES + 1)) },
        Err(ArenaError::OverBudget)
    ));
}

#[test]
fn actual_arena_initialized_graphics_pass_writes_real_owned_pixels_and_preserves_generation() {
    let (d, c) = device();
    let mut arena = unsafe { OwnedResources::new(&d, budget(4096)).unwrap() };
    let set = allocated(
        arena
            .configure(&[
                tex(2, 2, TextureFormat::Rgba32Float, TextureRole::Color),
                tex(2, 2, TextureFormat::Rgba8Unorm, TextureRole::Color),
            ])
            .unwrap(),
    );
    let source = arena.ticket(set, 0).unwrap();
    let target = arena.ticket(set, 1).unwrap();
    let NativeView::Texture {
        srv,
        rtv: Some(source_rtv),
        ..
    } = arena.view(source).unwrap().native
    else {
        panic!()
    };
    let NativeView::Texture {
        texture,
        rtv: Some(rtv),
        ..
    } = arena.view(target).unwrap().native
    else {
        panic!()
    };
    let old_id = identity(texture);
    let (mut vs, mut ps, mut rs) = (None, None, None);
    unsafe {
        d.CreateVertexShader(
            include_bytes!("../../../shaders/post/reference-sm5/fullscreen_vs.dxbc"),
            None::<&ID3D11ClassLinkage>,
            Some(&mut vs),
        )
        .unwrap();
        d.CreatePixelShader(
            include_bytes!("../../../shaders/post/preview-sdr-sm5/preview_sdr_ps.dxbc"),
            None::<&ID3D11ClassLinkage>,
            Some(&mut ps),
        )
        .unwrap();
        d.CreateRasterizerState(
            &D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                DepthClipEnable: true.into(),
                ..Default::default()
            },
            Some(&mut rs),
        )
        .unwrap();
        c.ClearRenderTargetView(source_rtv, &[0., 4., 0., 1.]);
        c.ClearRenderTargetView(rtv, &[1., 0., 1., 1.]);
    }
    let targets = [Some(rtv.clone())];
    let reads = [Some(srv.clone())];
    let vp = [D3D11_VIEWPORT {
        Width: 2.,
        Height: 2.,
        MinDepth: 0.,
        MaxDepth: 1.,
        ..Default::default()
    }];
    let pass = Graphics {
        vertex: Shader {
            shader: vs.as_ref().unwrap(),
            classes: &[],
        },
        pixel: Shader {
            shader: ps.as_ref().unwrap(),
            classes: &[],
        },
        vertex_bindings: Bindings::default(),
        pixel_bindings: Bindings {
            reads: Range {
                start: 0,
                values: &reads,
            },
            ..Default::default()
        },
        targets: &targets,
        depth: None,
        blend: None,
        blend_factor: [1.; 4],
        sample_mask: u32::MAX,
        depth_stencil: None,
        stencil_ref: 0,
        rasterizer: rs.as_ref(),
        viewports: &vp,
        scissors: &[],
    };
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |op| op.draw()) },
        Ok(PassOutcome::Executed(()))
    );
    drop(scope);
    // Independent actual staging readback is a test-only verification, not arena/pass code.
    unsafe {
        let mut output = [None];
        c.OMGetRenderTargets(Some(&mut output), None);
        assert!(output[0].is_none());
        let mut t = [None];
        c.PSGetShaderResources(0, Some(&mut t));
        assert!(t[0].is_none());
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        desc.BindFlags = 0;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        d.CreateTexture2D(&desc, None, Some(&mut staging)).unwrap();
        let staging = staging.unwrap();
        c.CopyResource(&staging, texture);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        assert!(!m.pData.is_null() && m.RowPitch >= 8);
        for y in 0..2 {
            let row =
                std::slice::from_raw_parts(m.pData.cast::<u8>().add(y * m.RowPitch as usize), 8);
            assert_eq!(row, [0, 255, 0, 255, 0, 255, 0, 255]);
        }
        c.Unmap(&staging, 0);
    }
    assert_eq!(arena.current(), Some(set));
    assert_eq!(identity(texture), old_id);
    drop(targets);
    drop(reads);
    let resized = allocated(
        arena
            .configure(&[
                tex(4, 4, TextureFormat::Rgba32Float, TextureRole::Color),
                tex(4, 4, TextureFormat::Rgba8Unorm, TextureRole::Color),
            ])
            .unwrap(),
    );
    assert_ne!(resized, set);
    assert!(matches!(arena.view(source), Err(ArenaError::StaleTicket)));
    assert!(matches!(arena.view(target), Err(ArenaError::StaleTicket)));
}

#[test]
#[ignore = "optional actual D3D11 destruction notifier support; not part of ordinary WARP qualification"]
fn actual_arena_resource_destruction_does_not_clear_binding_or_external_reference() {
    use std::{
        ffi::c_void,
        sync::atomic::{AtomicUsize, Ordering},
        time::{Duration, Instant},
    };
    static RELEASED: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "system" fn notice(p: *mut c_void) {
        unsafe { &*p.cast::<AtomicUsize>() }.fetch_add(1, Ordering::SeqCst);
    }
    fn register<T: Interface>(x: &T) {
        let notifier = x
            .cast::<ID3DDestructionNotifier>()
            .expect("actual optional native notifier unavailable");
        unsafe {
            notifier
                .RegisterDestructionCallback(Some(notice), std::ptr::from_ref(&RELEASED).cast())
                .unwrap();
        }
    }
    let (d, c) = device();
    let mut arena = unsafe { OwnedResources::new(&d, budget(4096)).unwrap() };
    let set = allocated(
        arena
            .configure(&[
                tex(2, 2, TextureFormat::Rgba8Unorm, TextureRole::Color),
                ResourceDesc::Constants { bytes: 16 },
            ])
            .unwrap(),
    );
    let ticket = arena.ticket(set, 0).unwrap();
    let held = match arena.view(ticket).unwrap().native {
        NativeView::Texture {
            texture,
            srv,
            rtv: Some(rtv),
            ..
        } => {
            register(texture);
            register(srv);
            register(rtv);
            unsafe {
                c.PSSetShaderResources(5, Some(&[Some(srv.clone())]));
            }
            srv.clone()
        }
        _ => panic!(),
    };
    if let NativeView::Constants { buffer } =
        arena.view(arena.ticket(set, 1).unwrap()).unwrap().native
    {
        register(buffer);
    } else {
        panic!()
    }
    arena.retire_device();
    assert_eq!(arena.stats().native_refs, 0);
    assert!(matches!(arena.view(ticket), Err(ArenaError::StaleTicket)));
    unsafe { c.Flush() };
    let mut bound = [None];
    unsafe {
        c.PSGetShaderResources(5, Some(&mut bound));
    }
    assert_eq!(identity(bound[0].as_ref().unwrap()), identity(&held));
    assert!(RELEASED.load(Ordering::SeqCst) < 4);
    drop(bound);
    drop(held);
    unsafe {
        c.PSSetShaderResources(5, Some(&[None]));
    }
    // Fixture-only Flush/poll of actual native destruction callbacks, never production.
    let stop = Instant::now() + Duration::from_secs(3);
    while RELEASED.load(Ordering::SeqCst) != 4 {
        unsafe { c.Flush() };
        assert!(
            Instant::now() < stop,
            "missing actual native destruction callbacks"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn actual_typed_histogram_buffer_exact_capacity_views_and_generation() {
    let (d, c) = device();
    let mut arena = unsafe { OwnedResources::new(&d, budget(4096)).unwrap() };
    let desc = ResourceDesc::LuminanceHistogram;
    assert_eq!(desc.logical_bytes().unwrap(), 1024);
    let set = allocated(
        arena
            .configure(&[
                desc,
                ResourceDesc::Structured {
                    elements: 256,
                    stride: 4,
                    role: StructuredRole::ReadWrite,
                },
            ])
            .unwrap(),
    );
    let ticket = arena.ticket(set, 0).unwrap();
    let view = arena.view(ticket).unwrap();
    let NativeView::LuminanceHistogram { buffer, srv, uav } = view.native else {
        panic!("actual typed histogram")
    };
    let mut b = D3D11_BUFFER_DESC::default();
    let mut r = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
    let mut u = D3D11_UNORDERED_ACCESS_VIEW_DESC::default();
    unsafe {
        buffer.GetDesc(&mut b);
        srv.GetDesc(&mut r);
        uav.GetDesc(&mut u);
    }
    assert_eq!(
        (
            b.ByteWidth,
            b.Usage,
            b.CPUAccessFlags,
            b.MiscFlags,
            b.StructureByteStride,
            b.BindFlags
        ),
        (
            1024,
            D3D11_USAGE_DEFAULT,
            0,
            0,
            0,
            (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32
        )
    );
    assert_eq!(
        (r.Format, r.ViewDimension),
        (DXGI_FORMAT_R32_UINT, D3D_SRV_DIMENSION_BUFFER)
    );
    assert_eq!(
        (u.Format, u.ViewDimension),
        (DXGI_FORMAT_R32_UINT, D3D11_UAV_DIMENSION_BUFFER)
    );
    unsafe {
        assert_eq!(
            (
                r.Anonymous.Buffer.Anonymous1.FirstElement,
                r.Anonymous.Buffer.Anonymous2.NumElements
            ),
            (0, 256)
        );
        assert_eq!(
            (
                u.Anonymous.Buffer.FirstElement,
                u.Anonymous.Buffer.NumElements,
                u.Anonymous.Buffer.Flags
            ),
            (0, 256, 0)
        );
    }
    assert_eq!(view_identity(srv), identity(buffer));
    assert_eq!(view_identity(uav), identity(buffer));
    let NativeView::Structured { buffer: other, .. } =
        arena.view(arena.ticket(set, 1).unwrap()).unwrap().native
    else {
        panic!("actual independent structured buffer")
    };
    assert_ne!(identity(other), identity(buffer));
    // Actual typed clear and test-only readback, not a graph submission receipt.
    let mut staging = None;
    unsafe {
        d.CreateBuffer(
            &D3D11_BUFFER_DESC {
                ByteWidth: 1024,
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut staging),
        )
        .unwrap();
    }
    let staging = staging.unwrap();
    for expected in [97u32, 0] {
        unsafe {
            c.ClearUnorderedAccessViewUint(uav, &[expected; 4]);
            c.CopyResource(&staging, buffer);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            c.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .unwrap();
            assert!(!mapped.pData.is_null());
            assert!(
                std::slice::from_raw_parts(mapped.pData.cast::<u32>(), 256)
                    .iter()
                    .all(|v| *v == expected)
            );
            c.Unmap(&staging, 0);
        }
    }
    arena.suspend();
    assert!(matches!(arena.view(ticket), Err(ArenaError::StaleTicket)));
}
