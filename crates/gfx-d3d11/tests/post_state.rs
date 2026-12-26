#![cfg(all(windows, target_arch = "x86_64"))]
use gge_gfx_d3d11::post_state::{PostError, PostScope, PreparedPost, Source};
use std::panic::{AssertUnwindSafe, catch_unwind};
use windows::{
    Win32::{
        Foundation::{HMODULE, RECT},
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIAdapter},
        },
    },
    core::{IUnknown, Interface, s},
};

const VS: &[u8] = include_bytes!("fixtures/post-state/vs.dxbc");
const PS: &[u8] = include_bytes!("fixtures/post-state/ps.dxbc");
fn dev(hw: bool, level: D3D_FEATURE_LEVEL, debug: bool) -> (ID3D11Device, ID3D11DeviceContext) {
    let (mut d, mut c) = (None, None);
    // SAFETY: explicitly owned device; no HWND, other process or change to GPU settings.
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            if hw {
                D3D_DRIVER_TYPE_HARDWARE
            } else {
                D3D_DRIVER_TYPE_WARP
            },
            HMODULE::default(),
            if debug {
                D3D11_CREATE_DEVICE_DEBUG
            } else {
                D3D11_CREATE_DEVICE_FLAG(0)
            },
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
fn tex(d: &ID3D11Device, format: DXGI_FORMAT, bind: u32) -> ID3D11Texture2D {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 2,
        Height: 2,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BindFlags: bind,
        ..Default::default()
    };
    let mut t = None;
    unsafe { d.CreateTexture2D(&desc, None, Some(&mut t)) }.unwrap();
    t.unwrap()
}
fn srv(d: &ID3D11Device, t: &ID3D11Texture2D) -> ID3D11ShaderResourceView {
    let mut r = None;
    unsafe { d.CreateShaderResourceView(t, None, Some(&mut r)) }.unwrap();
    r.unwrap()
}
fn rtv(d: &ID3D11Device, t: &ID3D11Texture2D) -> ID3D11RenderTargetView {
    let mut r = None;
    unsafe { d.CreateRenderTargetView(t, None, Some(&mut r)) }.unwrap();
    r.unwrap()
}
fn ident<T: Interface>(item: Option<&T>) -> usize {
    item.map(|v| v.cast::<IUnknown>().unwrap().as_raw() as usize)
        .unwrap_or(0)
}
#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    layout: usize,
    topology: i32,
    vs: usize,
    vclasses: Vec<usize>,
    ps: usize,
    pclasses: Vec<usize>,
    t01: [usize; 2],
    rs: usize,
    viewports: Vec<[u32; 6]>,
    scissors: Vec<[i32; 4]>,
    output: usize,
    blend: usize,
    mask: u32,
}
fn snapshot(c: &ID3D11DeviceContext) -> Snapshot {
    // Independent count-first native getters. Keep source shader/class objects alive for
    // the whole test so equality of canonical COM identities cannot be pointer reuse.
    unsafe {
        let (mut vn, mut pn, mut vs, mut ps) = (0u32, 0u32, None, None);
        c.VSGetShader(&mut vs, None, Some(&mut vn));
        c.PSGetShader(&mut ps, None, Some(&mut pn));
        assert!(vn <= 256 && pn <= 256);
        let mut va = vec![None; vn as usize];
        let mut pa = vec![None; pn as usize];
        if vn > 0 {
            drop(vs.take());
            c.VSGetShader(&mut vs, Some(va.as_mut_ptr()), Some(&mut vn));
        }
        if pn > 0 {
            drop(ps.take());
            c.PSGetShader(&mut ps, Some(pa.as_mut_ptr()), Some(&mut pn));
        }
        let mut n = 0;
        c.RSGetViewports(&mut n, None);
        assert!(n <= 16);
        let mut view = vec![D3D11_VIEWPORT::default(); n as usize];
        if n > 0 {
            c.RSGetViewports(&mut n, Some(view.as_mut_ptr()));
        }
        let mut nr = 0;
        c.RSGetScissorRects(&mut nr, None);
        assert!(nr <= 16);
        let mut sc = vec![RECT::default(); nr as usize];
        if nr > 0 {
            c.RSGetScissorRects(&mut nr, Some(sc.as_mut_ptr()));
        }
        let (mut read, mut target) = ([None, None], [None]);
        c.PSGetShaderResources(0, Some(&mut read));
        c.OMGetRenderTargets(Some(&mut target), None);
        let (mut blend, mut mask) = (None, 0);
        c.OMGetBlendState(Some(&mut blend), None, Some(&mut mask));
        Snapshot {
            layout: ident(c.IAGetInputLayout().ok().as_ref()),
            topology: c.IAGetPrimitiveTopology().0,
            vs: ident(vs.as_ref()),
            ps: ident(ps.as_ref()),
            vclasses: va.iter().map(|x| ident(x.as_ref())).collect(),
            pclasses: pa.iter().map(|x| ident(x.as_ref())).collect(),
            t01: read.each_ref().map(|x| ident(x.as_ref())),
            rs: ident(c.RSGetState().ok().as_ref()),
            viewports: view
                .iter()
                .map(|v| {
                    [
                        v.TopLeftX, v.TopLeftY, v.Width, v.Height, v.MinDepth, v.MaxDepth,
                    ]
                    .map(f32::to_bits)
                })
                .collect(),
            scissors: sc
                .iter()
                .map(|s| [s.left, s.top, s.right, s.bottom])
                .collect(),
            output: ident(target[0].as_ref()),
            blend: ident(blend.as_ref()),
            mask,
        }
    }
}
fn pixels(d: &ID3D11Device, c: &ID3D11DeviceContext, t: &ID3D11Texture2D) -> [u8; 16] {
    unsafe {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        t.GetDesc(&mut desc);
        assert_eq!(
            (desc.Width, desc.Height, desc.Format),
            (2, 2, DXGI_FORMAT_R8G8B8A8_UNORM)
        );
        desc.BindFlags = 0;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut st = None;
        d.CreateTexture2D(&desc, None, Some(&mut st)).unwrap();
        let st = st.unwrap();
        c.CopyResource(&st, t);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        assert!(!m.pData.is_null() && m.RowPitch >= 8);
        let mut out = [0; 16];
        // The two native rows are live only while mapped; copy useful bytes, not padding.
        for y in 0..2 {
            std::ptr::copy_nonoverlapping(
                m.pData.cast::<u8>().add(y * m.RowPitch as usize),
                out[y * 8..].as_mut_ptr(),
                8,
            );
        }
        c.Unmap(&st, 0);
        out
    }
}
fn debug_watch(device: &ID3D11Device) -> (ID3D11InfoQueue, u64) {
    let q: ID3D11InfoQueue = device.cast().unwrap();
    let mut severity = [
        D3D11_MESSAGE_SEVERITY_WARNING,
        D3D11_MESSAGE_SEVERITY_ERROR,
        D3D11_MESSAGE_SEVERITY_CORRUPTION,
    ];
    let filter = D3D11_INFO_QUEUE_FILTER {
        AllowList: D3D11_INFO_QUEUE_FILTER_DESC {
            NumSeverities: 3,
            pSeverityList: severity.as_mut_ptr(),
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        q.ClearStorageFilter();
        q.ClearRetrievalFilter();
        q.ClearStoredMessages();
        q.AddRetrievalFilterEntries(&filter).unwrap();
        let denied = q.GetNumMessagesDeniedByStorageFilter();
        (q, denied)
    }
}
fn check_debug(q: &ID3D11InfoQueue, denied: u64) {
    unsafe {
        let n = q.GetNumStoredMessagesAllowedByRetrievalFilter();
        if n > 0 {
            let mut messages = vec![];
            for i in 0..n.min(8) {
                let mut size = 0;
                q.GetMessage(i, None, &mut size).unwrap();
                assert!(size > 0 && size < 64 * 1024);
                let mut buf = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
                let m = buf.as_mut_ptr().cast::<D3D11_MESSAGE>();
                q.GetMessage(i, Some(m), &mut size).unwrap();
                // Native GetMessage writes its description into the same owned buffer.
                let bytes = std::slice::from_raw_parts(
                    (*m).pDescription.cast::<u8>(),
                    (*m).DescriptionByteLength,
                );
                messages.push(
                    String::from_utf8_lossy(bytes)
                        .trim_end_matches('\0')
                        .to_string(),
                );
            }
            panic!("native debug-layer diagnostics ({n}): {messages:?}");
        }
        assert_eq!(q.GetNumMessagesDiscardedByMessageCountLimit(), 0);
        assert_eq!(q.GetNumMessagesDeniedByStorageFilter(), denied);
    }
}

fn qualify(hw: bool, level: D3D_FEATURE_LEVEL, debug: bool) {
    let (d, c) = dev(hw, level, debug);
    let audit = debug.then(|| debug_watch(&d));
    let bind = D3D11_BIND_SHADER_RESOURCE.0 as u32;
    let src = tex(&d, DXGI_FORMAT_R32G32B32A32_FLOAT, bind);
    let out = tex(
        &d,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        bind | D3D11_BIND_RENDER_TARGET.0 as u32,
    );
    let inview = srv(&d, &src);
    let output = rtv(&d, &out);
    let sentinel = tex(&d, DXGI_FORMAT_R32G32B32A32_FLOAT, bind);
    let other = srv(&d, &sentinel);
    let chart: [[f32; 4]; 4] = [
        [4., 0., 0., 1.],
        [0., 4., 0., 0.5],
        [0., 0., 4., 0.],
        [0., 0., 0., 0.25],
    ];
    // SAFETY: this test is the serialized owner of every handle/context. Intervening
    // snapshots occur *outside* the scoped call; callbacks can only use the typed draw.
    unsafe {
        c.UpdateSubresource(&src, 0, None, chart.as_ptr().cast(), 32, 0);
        c.OMSetRenderTargets(
            Some(&[Some(output.clone())]),
            None::<&ID3D11DepthStencilView>,
        );
        c.ClearRenderTargetView(&output, &[1., 0., 1., 1.]);
        let link = d.CreateClassLinkage().unwrap();
        let (mut vs, mut ps) = (None, None);
        d.CreateVertexShader(VS, &link, Some(&mut vs)).unwrap();
        d.CreatePixelShader(PS, &link, Some(&mut ps)).unwrap();
        let vs = vs.unwrap();
        let ps = ps.unwrap();
        let first = link
            .CreateClassInstance(s!("IdentityStep"), 0, 0, 0, 0)
            .unwrap();
        let second = link
            .CreateClassInstance(s!("OffsetStep"), 0, 0, 0, 0)
            .unwrap();
        let mut il = None;
        d.CreateInputLayout(
            &[D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("POSITION"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            }],
            VS,
            Some(&mut il),
        )
        .unwrap();
        c.IASetInputLayout(il.as_ref());
        c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_POINTLIST);
        c.VSSetShader(&vs, Some(&[Some(first.clone()), Some(second.clone())]));
        c.PSSetShader(&ps, Some(&[Some(second.clone()), Some(first.clone())]));
        c.PSSetShaderResources(0, Some(&[Some(other.clone()), Some(other.clone())]));
        let mut rs = None;
        d.CreateRasterizerState(
            &D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_WIREFRAME,
                CullMode: D3D11_CULL_FRONT,
                ScissorEnable: true.into(),
                ..Default::default()
            },
            Some(&mut rs),
        )
        .unwrap();
        c.RSSetState(rs.as_ref());
        c.RSSetViewports(Some(&[
            D3D11_VIEWPORT {
                TopLeftX: 1.5,
                TopLeftY: 0.25,
                Width: 5.,
                Height: 2.,
                MinDepth: 0.2,
                MaxDepth: 0.8,
            },
            D3D11_VIEWPORT {
                TopLeftX: 2.,
                TopLeftY: 1.,
                Width: 3.,
                Height: 4.,
                MinDepth: 0.125,
                MaxDepth: 0.75,
            },
        ]));
        c.RSSetScissorRects(Some(&[
            RECT {
                left: 1,
                top: 2,
                right: 3,
                bottom: 9,
            },
            RECT {
                left: 2,
                top: 4,
                right: 7,
                bottom: 10,
            },
        ]));
        let original = snapshot(&c);
        assert_ne!(original.layout, 0);
        assert_eq!(
            original.vclasses,
            [ident(Some(&first)), ident(Some(&second))]
        );
        assert_eq!(
            original.pclasses,
            [ident(Some(&second)), ident(Some(&first))]
        );
        assert_eq!(original.viewports.len(), 2);
        let program = PreparedPost::new(&d).unwrap();
        let scope = || PostScope::attach_prepared(&c, &program).unwrap();
        PostScope::attach(&c)
            .unwrap()
            .with_post(Source::VerifiedOwnedLinear, &inview, &output, |op| {
                op.draw()
            })
            .unwrap();
        assert_eq!(snapshot(&c), original);
        assert_eq!(
            pixels(&d, &c, &out),
            [255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, 0, 0, 0, 64]
        );
        let early = scope()
            .with_post(Source::VerifiedOwnedLinear, &inview, &output, |_| {
                Err::<(), _>("intentional early error")
            })
            .unwrap();
        assert_eq!(early, Err("intentional early error"));
        assert_eq!(snapshot(&c), original);
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                let _ = scope().with_post(Source::VerifiedOwnedLinear, &inview, &output, |_| {
                    panic!("intentional callback unwind")
                });
            }))
            .is_err()
        );
        assert_eq!(snapshot(&c), original);
        let refused =
            |src: Source, a: &ID3D11ShaderResourceView, b: &ID3D11RenderTargetView, expected| {
                let before = snapshot(&c);
                assert_eq!(
                    scope().with_post(src, a, b, |_| panic!("callback on refusal")),
                    Err::<(), _>(expected)
                );
                assert_eq!(snapshot(&c), before);
            };
        refused(Source::Unknown, &inview, &output, PostError::UnknownSource);
        refused(
            Source::VerifiedOwnedLinear,
            &srv(&d, &out),
            &output,
            PostError::Aliased,
        );
        let aux = tex(
            &d,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D11_BIND_RENDER_TARGET.0 as u32,
        );
        refused(
            Source::VerifiedOwnedLinear,
            &inview,
            &rtv(&d, &aux),
            PostError::OutputBinding,
        );
        let (foreign, foreign_context) = dev(false, D3D_FEATURE_LEVEL_11_0, false);
        assert!(matches!(
            PostScope::attach_prepared(&foreign_context, &program),
            Err(PostError::ForeignDevice)
        ));
        refused(
            Source::VerifiedOwnedLinear,
            &srv(
                &foreign,
                &tex(&foreign, DXGI_FORMAT_R32G32B32A32_FLOAT, bind),
            ),
            &output,
            PostError::ForeignDevice,
        );
        c.OMSetBlendState(None, None, 0x5555_5555);
        refused(
            Source::VerifiedOwnedLinear,
            &inview,
            &output,
            PostError::UnqualifiedOutputState,
        );
        c.OMSetBlendState(None, None, u32::MAX);
        let ut = tex(
            &d,
            DXGI_FORMAT_R32_UINT,
            D3D11_BIND_UNORDERED_ACCESS.0 as u32,
        );
        let mut uv = None;
        d.CreateUnorderedAccessView(&ut, None, Some(&mut uv))
            .unwrap();
        let slot = if level == D3D_FEATURE_LEVEL_11_1 {
            63
        } else {
            7
        };
        let uvs = [uv.clone()];
        c.CSSetUnorderedAccessViews(slot, 1, Some(uvs.as_ptr()), None);
        let mut seen = [None];
        c.CSGetUnorderedAccessViews(slot, Some(&mut seen));
        assert_eq!(ident(seen[0].as_ref()), ident(uv.as_ref()));
        refused(
            Source::VerifiedOwnedLinear,
            &inview,
            &output,
            PostError::UnqualifiedStages,
        );
        c.CSSetUnorderedAccessViews(slot, 1, Some([None].as_ptr()), None);
        assert_eq!(snapshot(&c), original);
        // Pixel UAV uses the first writable slot after the sole RTV. A high FL11.1
        // UAV was separately exercised above for CS.
        c.OMSetRenderTargetsAndUnorderedAccessViews(
            Some(&[Some(output.clone())]),
            None::<&ID3D11DepthStencilView>,
            1,
            1,
            Some(uvs.as_ptr()),
            None,
        );
        let mut seen = [None];
        c.OMGetRenderTargetsAndUnorderedAccessViews(None, None, 1, Some(&mut seen));
        assert_eq!(ident(seen[0].as_ref()), ident(uv.as_ref()));
        refused(
            Source::VerifiedOwnedLinear,
            &inview,
            &output,
            PostError::UnqualifiedStages,
        );
        c.OMSetRenderTargetsAndUnorderedAccessViews(
            Some(&[Some(output.clone())]),
            None::<&ID3D11DepthStencilView>,
            1,
            1,
            Some([None].as_ptr()),
            None,
        );
        assert_eq!(snapshot(&c), original);
        // Native defaults (null layout, shaders, states, empty viewport); only bind the
        // pre-qualified output. Default-state restoration must not secretly leave our VS.
        c.ClearState();
        c.OMSetRenderTargets(
            Some(&[Some(output.clone())]),
            None::<&ID3D11DepthStencilView>,
        );
        let bare = snapshot(&c);
        assert_eq!(bare.vs, 0);
        assert!(bare.viewports.is_empty());
        scope()
            .with_post(Source::VerifiedOwnedLinear, &inview, &output, |op| {
                op.draw()
            })
            .unwrap();
        assert_eq!(snapshot(&c), bare);
        let mut deferred = None;
        d.CreateDeferredContext(0, Some(&mut deferred)).unwrap();
        let deferred = deferred.unwrap();
        assert!(matches!(
            PostScope::attach(&deferred),
            Err(PostError::NotImmediate)
        ));
        if let Some((q, denied)) = audit {
            check_debug(&q, denied);
        }
    }
}
#[test]
fn warp_dynamic_linkage_state_restores_and_hazards_refuse() {
    qualify(false, D3D_FEATURE_LEVEL_11_0, false);
}
#[test]
#[ignore = "requires physical D3D11 feature level 11.1"]
fn hardware_fl11_1_state_and_high_uav_slot() {
    qualify(true, D3D_FEATURE_LEVEL_11_1, false);
}

#[test]
#[ignore = "requires optional Windows D3D11 debug layer"]
fn debug_layer_warp_post_state() {
    qualify(false, D3D_FEATURE_LEVEL_11_0, true);
}

#[test]
fn private_output_requires_empty_om_and_restores_on_draw_and_unwind() {
    let (d, c) = dev(false, D3D_FEATURE_LEVEL_11_0, false);
    let src = tex(
        &d,
        DXGI_FORMAT_R32G32B32A32_FLOAT,
        D3D11_BIND_SHADER_RESOURCE.0 as u32,
    );
    let input = srv(&d, &src);
    // No SRV is possible for this private target.
    let out = tex(
        &d,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        D3D11_BIND_RENDER_TARGET.0 as u32,
    );
    let output = rtv(&d, &out);
    let aux = tex(
        &d,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        D3D11_BIND_RENDER_TARGET.0 as u32,
    );
    let other = rtv(&d, &aux);
    // SAFETY: all resources and pipeline state belong to this test; no output alias.
    unsafe {
        let chart = [[4.0f32, 0., 0., 1.]; 4];
        c.UpdateSubresource(&src, 0, None, chart.as_ptr().cast(), 32, 0);
        c.ClearRenderTargetView(&output, &[1., 0., 1., 1.]);
        c.PSSetShaderResources(0, Some(&[Some(input.clone())]));
        c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_POINTLIST);
        c.RSSetViewports(Some(&[D3D11_VIEWPORT {
            Width: 3.,
            Height: 5.,
            MaxDepth: 1.,
            ..Default::default()
        }]));
        c.OMSetRenderTargets(Some(&[Some(other)]), None::<&ID3D11DepthStencilView>);
        let occupied = snapshot(&c);
        let program = PreparedPost::new(&d).unwrap();
        let scope = || PostScope::attach_prepared(&c, &program).unwrap();
        let rejected =
            scope().with_private_output(Source::VerifiedOwnedLinear, &input, &output, |_| {
                panic!("draw on refusal")
            });
        assert_eq!(rejected, Err::<(), _>(PostError::OutputBinding));
        assert_eq!(snapshot(&c), occupied);
        assert_eq!(
            pixels(&d, &c, &out),
            [255, 0, 255, 255].repeat(4).as_slice()
        );
        c.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
        let empty = snapshot(&c);
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                let _ = scope().with_private_output(
                    Source::VerifiedOwnedLinear,
                    &input,
                    &output,
                    |_| panic!("unwind"),
                );
            }))
            .is_err()
        );
        assert_eq!(snapshot(&c), empty);
        assert_eq!(
            pixels(&d, &c, &out),
            [255, 0, 255, 255].repeat(4).as_slice()
        );
        scope()
            .with_private_output(Source::VerifiedOwnedLinear, &input, &output, |op| op.draw())
            .unwrap();
        assert_eq!(snapshot(&c), empty);
        assert_eq!(pixels(&d, &c, &out), [255, 0, 0, 255].repeat(4).as_slice());
    }
}

#[test]
fn private_output_refuses_om_uav_slot_zero_without_touching_binding() {
    let (d, c) = dev(false, D3D_FEATURE_LEVEL_11_0, false);
    let src = tex(
        &d,
        DXGI_FORMAT_R32G32B32A32_FLOAT,
        D3D11_BIND_SHADER_RESOURCE.0 as u32,
    );
    let input = srv(&d, &src);
    let out = tex(
        &d,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        D3D11_BIND_RENDER_TARGET.0 as u32,
    );
    let output = rtv(&d, &out);
    let uav_tex = tex(
        &d,
        DXGI_FORMAT_R32_UINT,
        D3D11_BIND_UNORDERED_ACCESS.0 as u32,
    );

    // SAFETY: this test owns and serializes the context; the UAV does not alias
    // either preview resource and the private output has no input bindings.
    unsafe {
        let chart = [[4.0f32, 0., 0., 1.]; 4];
        c.UpdateSubresource(&src, 0, None, chart.as_ptr().cast(), 32, 0);
        c.ClearRenderTargetView(&output, &[1., 0., 1., 1.]);
        let mut uav = None;
        d.CreateUnorderedAccessView(&uav_tex, None, Some(&mut uav))
            .unwrap();
        let uav = uav.expect("fixture UAV");
        let uavs = [Some(uav.clone())];
        let program = PreparedPost::new(&d).unwrap();
        let scope = || PostScope::attach_prepared(&c, &program).unwrap();
        // Unlike the prebound fixture, there is no RTV or DSV, so OM UAV 0 is legal.
        c.OMSetRenderTargetsAndUnorderedAccessViews(
            None,
            None::<&ID3D11DepthStencilView>,
            0,
            1,
            Some(uavs.as_ptr()),
            None,
        );
        let bound_uav0 = || {
            let mut seen = [None];
            c.OMGetRenderTargetsAndUnorderedAccessViews(None, None, 0, Some(&mut seen));
            ident(seen[0].as_ref())
        };
        let expected = ident(Some(&uav));
        let before = snapshot(&c);
        assert_eq!(before.output, 0);
        assert_eq!(bound_uav0(), expected, "fixture did not bind OM UAV 0");
        let rejected =
            scope().with_private_output(Source::VerifiedOwnedLinear, &input, &output, |_| {
                panic!("private draw attempted with occupied OM UAV 0")
            });
        assert_eq!(rejected, Err::<(), _>(PostError::UnqualifiedStages));
        assert_eq!(bound_uav0(), expected, "refusal changed OM UAV 0");
        assert_eq!(snapshot(&c), before);
        assert_eq!(
            pixels(&d, &c, &out),
            [255, 0, 255, 255].repeat(4).as_slice()
        );
    }
}

#[test]
fn private_output_refuses_the_actual_high_srv_alias_in_every_shader_stage() {
    let (d, c) = dev(false, D3D_FEATURE_LEVEL_11_0, false);
    let bind = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
    let input_tex = tex(&d, DXGI_FORMAT_R32G32B32A32_FLOAT, bind);
    let input = srv(&d, &input_tex);
    let destination = tex(&d, DXGI_FORMAT_R8G8B8A8_UNORM, bind);
    let output = rtv(&d, &destination);
    let alias = srv(&d, &destination);
    let program = unsafe { PreparedPost::new(&d) }.unwrap();
    let scope = || unsafe { PostScope::attach_prepared(&c, &program) }.unwrap();
    // SAFETY: single owned WARP context, exact actual texture views. The guard must
    // refuse this deliberate current-binding hazard before changing any binding.
    unsafe {
        c.ClearRenderTargetView(&output, &[0.25, 0.5, 0.75, 1.0]);
        c.ClearRenderTargetView(&rtv(&d, &input_tex), &[1.0, 0.5, 0.25, 1.0]);
        let baseline = pixels(&d, &c, &destination);
        macro_rules! stage {
            ($set:ident, $get:ident) => {{
                c.$set(127, Some(&[Some(alias.clone())]));
                let mut before = [None];
                c.$get(127, Some(&mut before));
                assert_eq!(ident(before[0].as_ref()), ident(Some(&alias)));
                assert_eq!(
                    scope().with_private_output(
                        Source::VerifiedOwnedLinear,
                        &input,
                        &output,
                        |_| panic!("alias admitted")
                    ),
                    Err::<(), _>(PostError::Aliased)
                );
                let mut after = [None];
                c.$get(127, Some(&mut after));
                assert_eq!(ident(after[0].as_ref()), ident(Some(&alias)));
                let mut bound = [None];
                c.OMGetRenderTargets(Some(&mut bound), None);
                assert!(bound[0].is_none());
                c.$set(127, Some(&[None]));
                assert_eq!(pixels(&d, &c, &destination), baseline);
            }};
        }
        stage!(VSSetShaderResources, VSGetShaderResources);
        stage!(PSSetShaderResources, PSGetShaderResources);
        stage!(GSSetShaderResources, GSGetShaderResources);
        stage!(HSSetShaderResources, HSGetShaderResources);
        stage!(DSSetShaderResources, DSGetShaderResources);
        stage!(CSSetShaderResources, CSGetShaderResources);
    }
}
