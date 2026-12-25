#![cfg(all(windows, target_arch = "x86_64"))]
//! Independent native WARP witnesses: real shader/device/resource objects and getters.
//! Test-only D3DCompile of checked-in original shader text, never renderer hot-path code.
use gge_gfx_d3d11::pass_state::{
    Bindings, Compute, Graphics, PassError, PassOutcome, PassScope, Range, Shader,
};
use std::panic::{AssertUnwindSafe, catch_unwind};
use windows::{
    Win32::{
        Foundation::{HMODULE, RECT},
        Graphics::{
            Direct3D::{Fxc::*, *},
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIAdapter},
        },
    },
    core::{BOOL, IUnknown, Interface, PCSTR, s},
};

const SENTINELS: &[u8] = include_bytes!("fixtures/pass-state/sentinels.hlsl");
const OLD_VS: &[u8] = include_bytes!("fixtures/post-state/vs.dxbc");
const OLD_PS: &[u8] = include_bytes!("fixtures/post-state/ps.dxbc");
const VS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const PS: &[u8] = include_bytes!("../../../shaders/post/preview-sdr-sm5/preview_sdr_ps.dxbc");

fn dev(hw: bool, debug: bool, level: D3D_FEATURE_LEVEL) -> (ID3D11Device, ID3D11DeviceContext) {
    let (mut d, mut c) = (None, None);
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
        .unwrap();
    }
    let d = d.unwrap();
    assert_eq!(unsafe { d.GetFeatureLevel() }, level);
    (d, c.unwrap())
}
fn shader_code(entry: PCSTR, target: PCSTR) -> Vec<u8> {
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            SENTINELS.as_ptr().cast(),
            SENTINELS.len(),
            s!("gge-pass-state-fixture.hlsl"),
            None,
            None::<&ID3DInclude>,
            entry,
            target,
            D3DCOMPILE_ENABLE_STRICTNESS | D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut diagnostic),
        )
    };
    if let Err(error) = result {
        let diagnostic = diagnostic.map(|b| unsafe {
            String::from_utf8_lossy(std::slice::from_raw_parts(
                b.GetBufferPointer().cast::<u8>(),
                b.GetBufferSize(),
            ))
            .into_owned()
        });
        panic!("actual native SM5 fixture compilation failed: {error:?} {diagnostic:?}");
    }
    let code = code.unwrap();
    unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    }
    .to_vec()
}
fn ident<T: Interface>(value: Option<&T>) -> usize {
    value.map_or(0, |v| v.cast::<IUnknown>().unwrap().as_raw() as usize)
}
fn ids<T: Interface>(values: &[Option<T>]) -> Vec<usize> {
    values.iter().map(|v| ident(v.as_ref())).collect()
}
fn texture(d: &ID3D11Device, format: DXGI_FORMAT, bind: u32) -> ID3D11Texture2D {
    let mut t = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: 2,
                Height: 2,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: bind,
                ..Default::default()
            },
            None,
            Some(&mut t),
        )
        .unwrap();
    }
    t.unwrap()
}
fn srv(d: &ID3D11Device, t: &ID3D11Texture2D) -> ID3D11ShaderResourceView {
    let mut r = None;
    unsafe {
        d.CreateShaderResourceView(t, None, Some(&mut r)).unwrap();
    }
    r.unwrap()
}
fn rtv(d: &ID3D11Device, t: &ID3D11Texture2D) -> ID3D11RenderTargetView {
    let mut r = None;
    unsafe {
        d.CreateRenderTargetView(t, None, Some(&mut r)).unwrap();
    }
    r.unwrap()
}
fn dsv(d: &ID3D11Device, t: &ID3D11Texture2D) -> ID3D11DepthStencilView {
    let mut r = None;
    unsafe {
        d.CreateDepthStencilView(t, None, Some(&mut r)).unwrap();
    }
    r.unwrap()
}
fn buffer(d: &ID3D11Device, bytes: u32, bind: u32, structured: bool) -> ID3D11Buffer {
    let mut b = None;
    unsafe {
        d.CreateBuffer(
            &D3D11_BUFFER_DESC {
                ByteWidth: bytes,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: bind,
                MiscFlags: if structured {
                    D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32
                } else {
                    0
                },
                StructureByteStride: if structured { 4 } else { 0 },
                ..Default::default()
            },
            None,
            Some(&mut b),
        )
        .unwrap();
    }
    b.unwrap()
}
fn uav(d: &ID3D11Device, b: &ID3D11Buffer, counter: bool) -> ID3D11UnorderedAccessView {
    let mut view = None;
    unsafe {
        d.CreateUnorderedAccessView(
            b,
            Some(&D3D11_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_UNKNOWN,
                ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
                Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D11_BUFFER_UAV {
                        FirstElement: 0,
                        NumElements: 16,
                        Flags: if counter {
                            D3D11_BUFFER_UAV_FLAG_COUNTER.0 as u32
                        } else {
                            0
                        },
                    },
                },
            }),
            Some(&mut view),
        )
        .unwrap();
    }
    view.unwrap()
}
fn sampler(d: &ID3D11Device, filter: D3D11_FILTER) -> ID3D11SamplerState {
    let mut s = None;
    unsafe {
        d.CreateSamplerState(
            &D3D11_SAMPLER_DESC {
                Filter: filter,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxAnisotropy: 1,
                MaxLOD: f32::MAX,
                ..Default::default()
            },
            Some(&mut s),
        )
        .unwrap();
    }
    s.unwrap()
}
fn normal_program(
    d: &ID3D11Device,
) -> (ID3D11VertexShader, ID3D11PixelShader, ID3D11RasterizerState) {
    let (mut vs, mut ps, mut rs) = (None, None, None);
    unsafe {
        d.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
            .unwrap();
        d.CreatePixelShader(PS, None::<&ID3D11ClassLinkage>, Some(&mut ps))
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
    }
    (vs.unwrap(), ps.unwrap(), rs.unwrap())
}
fn predicate(d: &ID3D11Device, c: &ID3D11DeviceContext) -> ID3D11Predicate {
    let mut p = None;
    unsafe {
        d.CreatePredicate(
            &D3D11_QUERY_DESC {
                Query: D3D11_QUERY_OCCLUSION_PREDICATE,
                MiscFlags: 0,
            },
            Some(&mut p),
        )
        .unwrap();
    }
    let p = p.unwrap();
    unsafe {
        c.Begin(&p);
        c.End(&p);
        c.SetPredication(&p, true);
    }
    p
}
fn pixels(d: &ID3D11Device, c: &ID3D11DeviceContext, t: &ID3D11Texture2D) -> [u8; 16] {
    // Readback only in the independent native test, never in PassScope.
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
        let mut output = [0; 16];
        for row in 0..2 {
            std::ptr::copy_nonoverlapping(
                m.pData.cast::<u8>().add(row * m.RowPitch as usize),
                output[row * 8..].as_mut_ptr(),
                8,
            );
        }
        c.Unmap(&st, 0);
        output
    }
}
fn read_word(d: &ID3D11Device, c: &ID3D11DeviceContext, b: &ID3D11Buffer, bytes: u32) -> u32 {
    unsafe {
        let mut read = None;
        d.CreateBuffer(
            &D3D11_BUFFER_DESC {
                ByteWidth: bytes,
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut read),
        )
        .unwrap();
        let read = read.unwrap();
        c.CopyResource(&read, b);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&read, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        assert!(!m.pData.is_null());
        let word = m.pData.cast::<u32>().read_unaligned();
        c.Unmap(&read, 0);
        word
    }
}
fn counter(d: &ID3D11Device, c: &ID3D11DeviceContext, v: &ID3D11UnorderedAccessView) -> u32 {
    let b = buffer(d, 4, 0, false);
    unsafe { c.CopyStructureCount(&b, 0, v) };
    read_word(d, c, &b, 4)
}

#[derive(Debug, Eq, PartialEq)]
struct StageSnapshot {
    cb: Vec<(usize, u32, u32)>,
    srvs: Vec<usize>,
    samplers: Vec<usize>,
}
#[derive(Debug, Eq, PartialEq)]
struct Snapshot {
    shader: Vec<(usize, Vec<usize>)>,
    stages: Vec<StageSnapshot>,
    rtvs: Vec<usize>,
    depth: usize,
    om_uavs: Vec<usize>,
    cs_uavs: Vec<usize>,
    so: Vec<usize>,
    blend: usize,
    factor: [u32; 4],
    mask: u32,
    ds_state: usize,
    reference: u32,
    rs: usize,
    viewports: Vec<[u32; 6]>,
    scissors: Vec<[i32; 4]>,
    layout: usize,
    topology: i32,
    vertices: Vec<(usize, u32, u32)>,
    index: (usize, i32, u32),
    predicate: (usize, bool),
}
fn snapshot(c: &ID3D11DeviceContext, uavs: usize) -> Snapshot {
    // Test reads the complete observable slots independently, not the guard's capture helpers.
    unsafe {
        let mut shader = Vec::new();
        macro_rules! sh {
            ($get:ident) => {{
                let (mut p, mut count) = (None, 0);
                c.$get(&mut p, None, Some(&mut count));
                assert!(count <= 256);
                let mut classes = vec![None; count as usize];
                if count > 0 {
                    drop(p.take());
                    c.$get(&mut p, Some(classes.as_mut_ptr()), Some(&mut count));
                }
                shader.push((ident(p.as_ref()), ids(&classes)));
            }};
        }
        sh!(VSGetShader);
        sh!(PSGetShader);
        sh!(GSGetShader);
        sh!(HSGetShader);
        sh!(DSGetShader);
        sh!(CSGetShader);
        let c1 = c.cast::<ID3D11DeviceContext1>().ok();
        let mut stages = Vec::new();
        macro_rules! stage {
            ($cb:ident,$cb1:ident,$srv:ident,$sampler:ident) => {{
                let (mut cb, mut first, mut count) = (vec![None; 14], vec![0; 14], vec![0; 14]);
                if let Some(c1) = &c1 {
                    c1.$cb1(
                        0,
                        14,
                        Some(cb.as_mut_ptr()),
                        Some(first.as_mut_ptr()),
                        Some(count.as_mut_ptr()),
                    );
                } else {
                    c.$cb(0, Some(&mut cb));
                }
                let mut srvs = vec![None; 128];
                let mut samplers = vec![None; 16];
                c.$srv(0, Some(&mut srvs));
                c.$sampler(0, Some(&mut samplers));
                stages.push(StageSnapshot {
                    cb: cb
                        .iter()
                        .enumerate()
                        .map(|(i, b)| {
                            if b.is_some() {
                                (ident(b.as_ref()), first[i], count[i])
                            } else {
                                (0, 0, 0)
                            }
                        })
                        .collect(),
                    srvs: ids(&srvs),
                    samplers: ids(&samplers),
                });
            }};
        }
        stage!(
            VSGetConstantBuffers,
            VSGetConstantBuffers1,
            VSGetShaderResources,
            VSGetSamplers
        );
        stage!(
            PSGetConstantBuffers,
            PSGetConstantBuffers1,
            PSGetShaderResources,
            PSGetSamplers
        );
        stage!(
            GSGetConstantBuffers,
            GSGetConstantBuffers1,
            GSGetShaderResources,
            GSGetSamplers
        );
        stage!(
            HSGetConstantBuffers,
            HSGetConstantBuffers1,
            HSGetShaderResources,
            HSGetSamplers
        );
        stage!(
            DSGetConstantBuffers,
            DSGetConstantBuffers1,
            DSGetShaderResources,
            DSGetSamplers
        );
        stage!(
            CSGetConstantBuffers,
            CSGetConstantBuffers1,
            CSGetShaderResources,
            CSGetSamplers
        );
        let (mut rtvs, mut depth) = (vec![None; 8], None);
        c.OMGetRenderTargets(Some(&mut rtvs), Some(&mut depth));
        let (mut om, mut cs) = (vec![None; uavs], vec![None; uavs]);
        let start = rtvs.iter().rposition(Option::is_some).map_or(0, |i| i + 1);
        if start < uavs {
            c.OMGetRenderTargetsAndUnorderedAccessViews(
                None,
                None,
                start as u32,
                Some(&mut om[start..]),
            );
        }
        c.CSGetUnorderedAccessViews(0, Some(&mut cs));
        let mut so = vec![None; 4];
        c.SOGetTargets(Some(&mut so));
        let (mut blend, mut factor, mut mask) = (None, [0.0; 4], 0);
        c.OMGetBlendState(Some(&mut blend), Some(&mut factor), Some(&mut mask));
        let (mut ds, mut reference) = (None, 0);
        c.OMGetDepthStencilState(Some(&mut ds), Some(&mut reference));
        let (mut n, mut m) = (0, 0);
        c.RSGetViewports(&mut n, None);
        c.RSGetScissorRects(&mut m, None);
        assert!(n <= 16 && m <= 16);
        let mut vp = vec![D3D11_VIEWPORT::default(); n as usize];
        let mut sc = vec![RECT::default(); m as usize];
        if n > 0 {
            c.RSGetViewports(&mut n, Some(vp.as_mut_ptr()));
        }
        if m > 0 {
            c.RSGetScissorRects(&mut m, Some(sc.as_mut_ptr()));
        }
        let (mut vb, mut strides, mut offsets) = (vec![None; 32], vec![0; 32], vec![0; 32]);
        c.IAGetVertexBuffers(
            0,
            32,
            Some(vb.as_mut_ptr()),
            Some(strides.as_mut_ptr()),
            Some(offsets.as_mut_ptr()),
        );
        let (mut ib, mut format, mut offset) = (None, DXGI_FORMAT_UNKNOWN, 0);
        c.IAGetIndexBuffer(Some(&mut ib), Some(&mut format), Some(&mut offset));
        let (mut pred, mut value) = (None, BOOL(0));
        c.GetPredication(Some(&mut pred), Some(&mut value));
        Snapshot {
            shader,
            stages,
            rtvs: ids(&rtvs),
            depth: ident(depth.as_ref()),
            om_uavs: ids(&om),
            cs_uavs: ids(&cs),
            so: ids(&so),
            blend: ident(blend.as_ref()),
            factor: factor.map(f32::to_bits),
            mask,
            ds_state: ident(ds.as_ref()),
            reference,
            rs: ident(c.RSGetState().ok().as_ref()),
            viewports: vp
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
                .map(|v| [v.left, v.top, v.right, v.bottom])
                .collect(),
            layout: ident(c.IAGetInputLayout().ok().as_ref()),
            topology: c.IAGetPrimitiveTopology().0,
            vertices: vb
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    if b.is_some() {
                        (ident(b.as_ref()), strides[i], offsets[i])
                    } else {
                        (0, 0, 0)
                    }
                })
                .collect(),
            index: (ident(ib.as_ref()), format.0, offset),
            predicate: (ident(pred.as_ref()), value.as_bool()),
        }
    }
}

fn graphics_fixture(hw: bool, debug: bool) {
    let (d, c) = dev(hw, debug, D3D_FEATURE_LEVEL_11_1);
    let bind = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
    let old0 = texture(&d, DXGI_FORMAT_R8G8B8A8_UNORM, bind);
    let old2 = texture(&d, DXGI_FORMAT_R8G8B8A8_UNORM, bind);
    let old_depth = texture(
        &d,
        DXGI_FORMAT_D24_UNORM_S8_UINT,
        D3D11_BIND_DEPTH_STENCIL.0 as u32,
    );
    let (old_r0, old_r2, old_d) = (rtv(&d, &old0), rtv(&d, &old2), dsv(&d, &old_depth));
    let source = texture(&d, DXGI_FORMAT_R32G32B32A32_FLOAT, bind);
    let input = srv(&d, &source);
    let destination = texture(&d, DXGI_FORMAT_R8G8B8A8_UNORM, bind);
    let output = rtv(&d, &destination);
    let old_read = srv(&d, &texture(&d, DXGI_FORMAT_R32G32B32A32_FLOAT, bind));
    let old_cb = buffer(&d, 1024, D3D11_BIND_CONSTANT_BUFFER.0 as u32, false);
    let new_cb = buffer(&d, 256, D3D11_BIND_CONSTANT_BUFFER.0 as u32, false);
    let old_sampler = sampler(&d, D3D11_FILTER_MIN_MAG_MIP_POINT);
    let new_sampler = sampler(&d, D3D11_FILTER_MIN_MAG_MIP_LINEAR);
    let (vs, ps, rs) = normal_program(&d);
    let (
        mut old_vs,
        mut old_ps,
        mut old_gs,
        mut old_hs,
        mut old_ds,
        mut old_layout,
        mut old_rs,
        mut old_blend,
        mut old_ds_state,
    ) = (None, None, None, None, None, None, None, None, None);
    let linkage = unsafe { d.CreateClassLinkage().unwrap() };
    unsafe {
        d.CreateVertexShader(OLD_VS, &linkage, Some(&mut old_vs))
            .unwrap();
        d.CreatePixelShader(OLD_PS, &linkage, Some(&mut old_ps))
            .unwrap();
        d.CreateGeometryShader(
            &shader_code(s!("GSMain"), s!("gs_5_0")),
            None::<&ID3D11ClassLinkage>,
            Some(&mut old_gs),
        )
        .unwrap();
        d.CreateHullShader(
            &shader_code(s!("HSMain"), s!("hs_5_0")),
            None::<&ID3D11ClassLinkage>,
            Some(&mut old_hs),
        )
        .unwrap();
        d.CreateDomainShader(
            &shader_code(s!("DSMain"), s!("ds_5_0")),
            None::<&ID3D11ClassLinkage>,
            Some(&mut old_ds),
        )
        .unwrap();
        d.CreateInputLayout(
            &[D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("POSITION"),
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                ..Default::default()
            }],
            OLD_VS,
            Some(&mut old_layout),
        )
        .unwrap();
        d.CreateRasterizerState(
            &D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_WIREFRAME,
                CullMode: D3D11_CULL_FRONT,
                ScissorEnable: true.into(),
                ..Default::default()
            },
            Some(&mut old_rs),
        )
        .unwrap();
        let rt = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_SRC_ALPHA,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_ZERO,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        d.CreateBlendState(
            &D3D11_BLEND_DESC {
                RenderTarget: [rt; 8],
                ..Default::default()
            },
            Some(&mut old_blend),
        )
        .unwrap();
        let face = D3D11_DEPTH_STENCILOP_DESC {
            StencilFailOp: D3D11_STENCIL_OP_KEEP,
            StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
            StencilPassOp: D3D11_STENCIL_OP_REPLACE,
            StencilFunc: D3D11_COMPARISON_ALWAYS,
        };
        d.CreateDepthStencilState(
            &D3D11_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL,
                DepthFunc: D3D11_COMPARISON_LESS_EQUAL,
                StencilEnable: true.into(),
                StencilReadMask: 0x7f,
                StencilWriteMask: 0x3f,
                FrontFace: face,
                BackFace: face,
            },
            Some(&mut old_ds_state),
        )
        .unwrap();
        let first = linkage
            .CreateClassInstance(s!("IdentityStep"), 0, 0, 0, 0)
            .unwrap();
        let second = linkage
            .CreateClassInstance(s!("OffsetStep"), 0, 0, 0, 0)
            .unwrap();
        c.VSSetShader(
            old_vs.as_ref(),
            Some(&[Some(first.clone()), Some(second.clone())]),
        );
        c.PSSetShader(old_ps.as_ref(), Some(&[Some(second), Some(first)]));
        c.GSSetShader(old_gs.as_ref(), None);
        c.HSSetShader(old_hs.as_ref(), None);
        c.DSSetShader(old_ds.as_ref(), None);
        c.IASetInputLayout(old_layout.as_ref());
        c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_3_CONTROL_POINT_PATCHLIST);
        let vb = buffer(&d, 64, D3D11_BIND_VERTEX_BUFFER.0 as u32, false);
        let ib = buffer(&d, 32, D3D11_BIND_INDEX_BUFFER.0 as u32, false);
        c.IASetVertexBuffers(
            4,
            1,
            Some([Some(vb)].as_ptr()),
            Some([16u32].as_ptr()),
            Some([0u32].as_ptr()),
        );
        c.IASetIndexBuffer(&ib, DXGI_FORMAT_R16_UINT, 2);
        c.OMSetRenderTargets(
            Some(&[Some(old_r0.clone()), None, Some(old_r2.clone())]),
            &old_d,
        );
        c.OMSetBlendState(
            old_blend.as_ref(),
            Some(&[0.125, 0.25, 0.5, 0.75]),
            0x55aa_77cc,
        );
        c.OMSetDepthStencilState(old_ds_state.as_ref(), 37);
        c.RSSetState(old_rs.as_ref());
        c.RSSetViewports(Some(&[
            D3D11_VIEWPORT {
                TopLeftX: 0.25,
                TopLeftY: 0.5,
                Width: 1.,
                Height: 1.,
                MinDepth: 0.125,
                MaxDepth: 0.75,
            },
            D3D11_VIEWPORT {
                TopLeftX: 0.5,
                TopLeftY: 0.25,
                Width: 1.,
                Height: 1.,
                MinDepth: 0.25,
                MaxDepth: 0.875,
            },
        ]));
        c.RSSetScissorRects(Some(&[
            RECT {
                left: 0,
                top: 0,
                right: 1,
                bottom: 2,
            },
            RECT {
                left: 1,
                top: 0,
                right: 2,
                bottom: 1,
            },
        ]));
        c.VSSetShaderResources(127, Some(&[Some(old_read.clone())]));
        c.PSSetShaderResources(0, Some(&[Some(old_read.clone()), Some(old_read.clone())]));
        c.VSSetSamplers(15, Some(&[Some(old_sampler.clone())]));
        c.PSSetSamplers(15, Some(&[Some(old_sampler.clone())]));
        let c1 = c.cast::<ID3D11DeviceContext1>().unwrap();
        let mut opt = D3D11_FEATURE_DATA_D3D11_OPTIONS::default();
        d.CheckFeatureSupport(
            D3D11_FEATURE_D3D11_OPTIONS,
            (&mut opt as *mut D3D11_FEATURE_DATA_D3D11_OPTIONS).cast(),
            size_of_val(&opt) as u32,
        )
        .unwrap();
        assert!(
            opt.ConstantBufferOffsetting.as_bool(),
            "FL11.1 WARP range support required"
        );
        c1.VSSetConstantBuffers1(
            13,
            1,
            Some([Some(old_cb.clone())].as_ptr()),
            Some([16u32].as_ptr()),
            Some([16u32].as_ptr()),
        );
        c1.PSSetConstantBuffers1(
            13,
            1,
            Some([Some(old_cb.clone())].as_ptr()),
            Some([32u32].as_ptr()),
            Some([16u32].as_ptr()),
        );
        c.ClearRenderTargetView(&rtv(&d, &source), &[4., 0., 0., 1.]);
        c.ClearRenderTargetView(&output, &[0., 1., 0., 1.]);
    }
    let pred = predicate(&d, &c);
    let before = snapshot(&c, 64);
    assert_eq!(before.stages[0].cb[13].1, 16);
    assert_eq!(before.stages[1].cb[13].1, 32);
    assert!(before.shader[..5].iter().all(|(p, _)| *p != 0));
    assert_eq!(before.shader[0].1.len(), 2);
    assert_eq!(before.shader[1].1.len(), 2);
    assert!(before.predicate.1);
    let targets = [Some(output.clone())];
    let reads = [Some(input.clone())];
    let constants = [Some(new_cb)];
    let samplers = [Some(new_sampler)];
    let vp = [D3D11_VIEWPORT {
        Width: 2.,
        Height: 2.,
        MinDepth: 0.,
        MaxDepth: 1.,
        ..Default::default()
    }];
    let mut pass = Graphics {
        vertex: Shader {
            shader: &vs,
            classes: &[],
        },
        pixel: Shader {
            shader: &ps,
            classes: &[],
        },
        vertex_bindings: Bindings {
            constants: Range {
                start: 13,
                values: &constants,
            },
            reads: Range {
                start: 127,
                values: &reads,
            },
            samplers: Range {
                start: 15,
                values: &samplers,
            },
        },
        pixel_bindings: Bindings {
            constants: Range {
                start: 13,
                values: &constants,
            },
            reads: Range {
                start: 0,
                values: &reads,
            },
            samplers: Range {
                start: 15,
                values: &samplers,
            },
        },
        targets: &targets,
        depth: None,
        blend: None,
        blend_factor: [1.; 4],
        sample_mask: u32::MAX,
        depth_stencil: None,
        stencil_ref: 0,
        rasterizer: Some(&rs),
        viewports: &vp,
        scissors: &[],
    };
    let audit = debug.then(|| {
        let queue = d.cast::<ID3D11InfoQueue>().unwrap();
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
            queue.ClearStorageFilter();
            queue.ClearRetrievalFilter();
            queue.ClearStoredMessages();
            queue.AddRetrievalFilterEntries(&filter).unwrap();
        }
        queue
    });
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    // OFF actually performs no callback or binding; the active predicate remains unchanged.
    let off = unsafe { scope.with_graphics(false, &pass, |_| panic!("OFF callback")) }.unwrap();
    assert_eq!(off, PassOutcome::<()>::Bypassed);
    assert_eq!(snapshot(&c, 64), before);
    let early = unsafe { scope.with_graphics(true, &pass, |_| Err::<(), _>("early")) }.unwrap();
    assert_eq!(early, PassOutcome::Executed(Err("early")));
    assert_eq!(snapshot(&c, 64), before);
    assert!(
        catch_unwind(AssertUnwindSafe(|| unsafe {
            let _ = scope.with_graphics::<()>(true, &pass, |_| panic!("owned fixture"));
        }))
        .is_err()
    );
    assert_eq!(snapshot(&c, 64), before);
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |op| op.draw()) },
        Ok(PassOutcome::Executed(()))
    );
    assert_eq!(snapshot(&c, 64), before);
    if let Some(queue) = audit {
        // Optional debug-layer gate checks this actual admitted interval, not the
        // subsequent deliberately unsupported native fixture setup.
        unsafe {
            let count = queue.GetNumStoredMessagesAllowedByRetrievalFilter();
            if count != 0 {
                let mut size = 0;
                queue.GetMessage(0, None, &mut size).unwrap();
                assert!(size > 0 && size < 64 * 1024);
                let mut bytes = vec![0usize; size.div_ceil(size_of::<usize>())];
                let message = bytes.as_mut_ptr().cast::<D3D11_MESSAGE>();
                queue.GetMessage(0, Some(message), &mut size).unwrap();
                let description = std::slice::from_raw_parts(
                    (*message).pDescription.cast::<u8>(),
                    (*message).DescriptionByteLength,
                );
                panic!(
                    "actual debug-layer warnings/errors ({count}): {}",
                    String::from_utf8_lossy(description)
                );
            }
            assert_eq!(queue.GetNumMessagesDiscardedByMessageCountLimit(), 0);
            assert_eq!(queue.GetNumMessagesDeniedByStorageFilter(), 0);
        }
    }
    // Native CopyResource/Map is deliberately outside the lease. Disable the old
    // predicate solely for independent test readback, then restore it explicitly.
    drop(scope);
    unsafe {
        c.SetPredication(None::<&ID3D11Predicate>, false);
    }
    assert_eq!(
        pixels(&d, &c, &destination),
        [
            255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255
        ]
    );
    unsafe {
        c.SetPredication(&pred, true);
    }
    assert_eq!(snapshot(&c, 64), before);
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    // Active old OM output read alias, plus actual high-stage write alias and high OM UAV.
    let old_input = [Some(srv(&d, &old0))];
    pass.pixel_bindings.reads = Range {
        start: 0,
        values: &old_input,
    };
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |_| panic!("old OM read alias")) },
        Err::<PassOutcome<()>, _>(PassError::Aliased)
    );
    assert_eq!(snapshot(&c, 64), before);
    pass.pixel_bindings.reads = Range {
        start: 0,
        values: &reads,
    };
    // Actual compatible explicit color blend + stencil state on a new distinct
    // writable D24/S8 output: a genuine draw must still succeed and restore the old state.
    drop(scope);
    let compatible_depth = texture(
        &d,
        DXGI_FORMAT_D24_UNORM_S8_UINT,
        D3D11_BIND_DEPTH_STENCIL.0 as u32,
    );
    let compatible_view = dsv(&d, &compatible_depth);
    unsafe {
        c.ClearDepthStencilView(
            &compatible_view,
            D3D11_CLEAR_DEPTH.0 | D3D11_CLEAR_STENCIL.0,
            1.,
            0,
        );
        c.ClearRenderTargetView(&output, &[0., 1., 0., 1.]);
    }
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    pass.depth = Some(&compatible_view);
    pass.blend = old_blend.as_ref();
    pass.depth_stencil = old_ds_state.as_ref();
    pass.stencil_ref = 42;
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |op| op.draw()) },
        Ok(PassOutcome::Executed(()))
    );
    assert_eq!(snapshot(&c, 64), before);
    drop(scope);
    unsafe {
        c.SetPredication(None::<&ID3D11Predicate>, false);
    }
    assert_eq!(
        pixels(&d, &c, &destination),
        [
            255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255
        ]
    );
    unsafe {
        c.SetPredication(&pred, true);
    }
    assert_eq!(snapshot(&c, 64), before);
    let mut read_only = None;
    unsafe {
        d.CreateDepthStencilView(
            &compatible_depth,
            Some(&D3D11_DEPTH_STENCIL_VIEW_DESC {
                Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
                ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
                Flags: D3D11_DSV_READ_ONLY_DEPTH.0 as u32,
                Anonymous: D3D11_DEPTH_STENCIL_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_DSV { MipSlice: 0 },
                },
            }),
            Some(&mut read_only),
        )
        .unwrap();
    }
    let read_only = read_only.unwrap();
    let mut desc = D3D11_DEPTH_STENCIL_VIEW_DESC::default();
    unsafe {
        read_only.GetDesc(&mut desc);
    }
    assert_eq!(desc.Flags, D3D11_DSV_READ_ONLY_DEPTH.0 as u32);
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    pass.depth = Some(&read_only);
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |_| panic!("read-only DSV")) },
        Err::<PassOutcome<()>, _>(PassError::InvalidTarget)
    );
    assert_eq!(snapshot(&c, 64), before);
    pass.depth = None;
    pass.blend = None;
    pass.depth_stencil = None;
    pass.stencil_ref = 0;
    // Actual output-state cross combinations: valid native state/view objects are
    // not necessarily a compatible combination. Refusal precedes any setter.
    drop(scope);
    let integer = texture(&d, DXGI_FORMAT_R32_UINT, bind);
    let integer_targets = [Some(rtv(&d, &integer))];
    assert_eq!(
        unsafe { d.CheckFormatSupport(DXGI_FORMAT_R32_UINT) }.unwrap()
            & D3D11_FORMAT_SUPPORT_BLENDABLE.0 as u32,
        0
    );
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    pass.targets = &integer_targets;
    pass.blend = old_blend.as_ref();
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |_| panic!("integer blend")) },
        Err::<PassOutcome<()>, _>(PassError::InvalidOutputState)
    );
    assert_eq!(snapshot(&c, 64), before);
    pass.targets = &targets;
    pass.blend = None;
    drop(scope);
    let depth_only = texture(&d, DXGI_FORMAT_D32_FLOAT, D3D11_BIND_DEPTH_STENCIL.0 as u32);
    let depth_only_view = dsv(&d, &depth_only);
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    pass.depth_stencil = old_ds_state.as_ref();
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |_| panic!("stencil without DSV")) },
        Err::<PassOutcome<()>, _>(PassError::InvalidOutputState)
    );
    assert_eq!(snapshot(&c, 64), before);
    pass.depth = Some(&depth_only_view);
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |_| panic!("stencil with depth-only DSV")) },
        Err::<PassOutcome<()>, _>(PassError::InvalidOutputState)
    );
    assert_eq!(snapshot(&c, 64), before);
    pass.depth = None;
    pass.depth_stencil = None;
    drop(scope);
    let mut dual_desc = D3D11_BLEND_DESC::default();
    unsafe {
        old_blend.as_ref().unwrap().GetDesc(&mut dual_desc);
    }
    dual_desc.RenderTarget[0].SrcBlend = D3D11_BLEND_SRC1_COLOR;
    let mut dual = None;
    unsafe {
        d.CreateBlendState(&dual_desc, Some(&mut dual)).unwrap();
    }
    let dual = dual.unwrap();
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    pass.blend = Some(&dual);
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |_| panic!("dual-source blend")) },
        Err::<PassOutcome<()>, _>(PassError::InvalidOutputState)
    );
    assert_eq!(snapshot(&c, 64), before);
    pass.blend = None;
    drop(scope);
    let dev1 = d.cast::<ID3D11Device1>().unwrap();
    let mut logic = None;
    let mut ordinary = D3D11_RENDER_TARGET_BLEND_DESC1 {
        BlendEnable: false.into(),
        LogicOpEnable: false.into(),
        SrcBlend: D3D11_BLEND_ONE,
        DestBlend: D3D11_BLEND_ZERO,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: D3D11_BLEND_ONE,
        DestBlendAlpha: D3D11_BLEND_ZERO,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        LogicOp: D3D11_LOGIC_OP_NOOP,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    let mut logic_desc = D3D11_BLEND_DESC1 {
        RenderTarget: [ordinary; 8],
        ..Default::default()
    };
    ordinary.LogicOpEnable = true.into();
    ordinary.LogicOp = D3D11_LOGIC_OP_XOR;
    logic_desc.RenderTarget[0] = ordinary;
    unsafe {
        dev1.CreateBlendState1(&logic_desc, Some(&mut logic))
            .unwrap();
    }
    let logic = logic.unwrap().cast::<ID3D11BlendState>().unwrap();
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    pass.blend = Some(&logic);
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |_| panic!("logic op")) },
        Err::<PassOutcome<()>, _>(PassError::InvalidOutputState)
    );
    assert_eq!(snapshot(&c, 64), before);
    pass.blend = None;
    // The following native sentinel writes are at explicit fixture boundaries only;
    // PassScope's raw-ownership obligation forbids interleaving INSIDE its callbacks.
    drop(scope);
    let alias = srv(&d, &destination);
    unsafe {
        c.DSSetShaderResources(127, Some(&[Some(alias.clone())]));
    }
    let aliased = snapshot(&c, 64);
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |_| panic!("high write alias")) },
        Err::<PassOutcome<()>, _>(PassError::Aliased)
    );
    assert_eq!(snapshot(&c, 64), aliased);
    drop(scope);
    unsafe {
        c.DSSetShaderResources(127, Some(&[None]));
    }
    // Actual WARP/FL11.1 shared-flag texture is outside the identity domain even
    // when it is a newly created fixture allocation rather than an imported handle.
    let mut shared = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: 2,
                Height: 2,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: bind,
                MiscFlags: D3D11_RESOURCE_MISC_SHARED.0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut shared),
        )
        .unwrap();
    }
    let shared = shared.unwrap();
    let shared_target = [Some(rtv(&d, &shared))];
    let shared_read = srv(&d, &shared);
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    pass.targets = &shared_target;
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |_| panic!("shared target")) },
        Err::<PassOutcome<()>, _>(PassError::UnsupportedBacking)
    );
    assert_eq!(snapshot(&c, 64), before);
    pass.targets = &targets;
    drop(scope);
    unsafe {
        c.HSSetShaderResources(126, Some(&[Some(shared_read.clone())]));
    }
    let shared_bound = snapshot(&c, 64);
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |_| panic!("unknown shared backing")) },
        Err::<PassOutcome<()>, _>(PassError::UnsupportedBacking)
    );
    assert_eq!(snapshot(&c, 64), shared_bound);
    drop(scope);
    unsafe {
        c.HSSetShaderResources(126, Some(&[None]));
    }
    let dev1 = d.cast::<ID3D11Device1>().unwrap();
    let mut forced = None;
    unsafe {
        dev1.CreateRasterizerState1(
            &D3D11_RASTERIZER_DESC1 {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                DepthClipEnable: true.into(),
                ForcedSampleCount: 1,
                ..Default::default()
            },
            Some(&mut forced),
        )
        .unwrap();
    }
    let forced = forced.unwrap().cast::<ID3D11RasterizerState>().unwrap();
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    pass.rasterizer = Some(&forced);
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |_| panic!("forced sampling")) },
        Err::<PassOutcome<()>, _>(PassError::InvalidRaster)
    );
    assert_eq!(snapshot(&c, 64), before);
    pass.rasterizer = Some(&rs);
    drop(scope);
    let so = buffer(&d, 64, D3D11_BIND_STREAM_OUTPUT.0 as u32, false);
    unsafe {
        c.SOSetTargets(1, Some([Some(so.clone())].as_ptr()), Some([0u32].as_ptr()));
    }
    let so_bound = snapshot(&c, 64);
    assert_eq!(so_bound.so[0], ident(Some(&so)));
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |_| panic!("SO target")) },
        Err::<PassOutcome<()>, _>(PassError::StreamOutput)
    );
    assert_eq!(snapshot(&c, 64), so_bound);
    drop(scope);
    unsafe {
        c.SOSetTargets(0, None, None);
    }
    let high_buffer = buffer(&d, 64, D3D11_BIND_UNORDERED_ACCESS.0 as u32, true);
    let high = uav(&d, &high_buffer, false);
    unsafe {
        c.OMSetRenderTargetsAndUnorderedAccessViews(
            Some(&[Some(old_r0), None, Some(old_r2)]),
            &old_d,
            63,
            1,
            Some([Some(high.clone())].as_ptr()),
            Some([u32::MAX].as_ptr()),
        );
    }
    let high_snapshot = snapshot(&c, 64);
    assert_eq!(high_snapshot.om_uavs[63], ident(Some(&high)));
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    assert_eq!(
        unsafe { scope.with_graphics(true, &pass, |_| panic!("high OM UAV")) },
        Err::<PassOutcome<()>, _>(PassError::UnsupportedOutput)
    );
    assert_eq!(snapshot(&c, 64), high_snapshot);
}

#[test]
fn warp_graphics_actual_affected_state_restoration_off_error_unwind_and_high_om_aliases() {
    graphics_fixture(false, false)
}
#[test]
#[ignore = "requires a physical FL11.1 GPU and native hardware driver"]
fn hardware_graphics_state_restoration() {
    graphics_fixture(true, false)
}
#[test]
#[ignore = "requires optional Windows D3D11 debug layer"]
fn debug_warp_graphics_state_restoration() {
    graphics_fixture(false, true)
}

#[test]
fn warp_compute_exact_uav_counter_and_high_slot_binding_restoration() {
    let (d, c) = dev(false, false, D3D_FEATURE_LEVEL_11_1);
    let (mut old_cs, mut cs) = (None, None);
    unsafe {
        d.CreateComputeShader(
            &shader_code(s!("CSOld"), s!("cs_5_0")),
            None::<&ID3D11ClassLinkage>,
            Some(&mut old_cs),
        )
        .unwrap();
        d.CreateComputeShader(
            &shader_code(s!("CSMain"), s!("cs_5_0")),
            None::<&ID3D11ClassLinkage>,
            Some(&mut cs),
        )
        .unwrap();
        c.CSSetShader(old_cs.as_ref(), None);
    }
    let old_buffer = buffer(&d, 64, D3D11_BIND_UNORDERED_ACCESS.0 as u32, true);
    let old = uav(&d, &old_buffer, true);
    let new_buffer = buffer(&d, 64, D3D11_BIND_UNORDERED_ACCESS.0 as u32, true);
    let new = uav(&d, &new_buffer, false);
    let high_buffer = buffer(&d, 64, D3D11_BIND_UNORDERED_ACCESS.0 as u32, true);
    let high = uav(&d, &high_buffer, false);
    let old_srv = srv(
        &d,
        &texture(
            &d,
            DXGI_FORMAT_R32G32B32A32_FLOAT,
            D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ),
    );
    let new_srv = srv(
        &d,
        &texture(
            &d,
            DXGI_FORMAT_R32G32B32A32_FLOAT,
            D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ),
    );
    let old_cb = buffer(&d, 64, D3D11_BIND_CONSTANT_BUFFER.0 as u32, false);
    let new_cb = buffer(&d, 256, D3D11_BIND_CONSTANT_BUFFER.0 as u32, false);
    let old_samp = sampler(&d, D3D11_FILTER_MIN_MAG_MIP_POINT);
    let new_samp = sampler(&d, D3D11_FILTER_MIN_MAG_MIP_LINEAR);
    unsafe {
        c.CSSetUnorderedAccessViews(
            5,
            1,
            Some([Some(old.clone())].as_ptr()),
            Some([7u32].as_ptr()),
        );
        c.CSSetUnorderedAccessViews(
            63,
            1,
            Some([Some(high.clone())].as_ptr()),
            Some([u32::MAX].as_ptr()),
        );
        c.CSSetShaderResources(127, Some(&[Some(old_srv)]));
        c.CSSetConstantBuffers(4, Some(&[Some(old_cb)]));
        c.CSSetSamplers(15, Some(&[Some(old_samp)]));
    }
    assert_eq!(counter(&d, &c, &old), 7);
    let _pred = predicate(&d, &c);
    let before = snapshot(&c, 64);
    assert_eq!(before.cs_uavs[5], ident(Some(&old)));
    assert_eq!(before.cs_uavs[63], ident(Some(&high)));
    let constants = [Some(new_cb)];
    let reads = [Some(new_srv)];
    let samplers = [Some(new_samp)];
    let outputs = [Some(new.clone())];
    let mut pass = Compute {
        shader: Shader {
            shader: cs.as_ref().unwrap(),
            classes: &[],
        },
        bindings: Bindings {
            constants: Range {
                start: 4,
                values: &constants,
            },
            reads: Range {
                start: 127,
                values: &reads,
            },
            samplers: Range {
                start: 15,
                values: &samplers,
            },
        },
        outputs: Range {
            start: 5,
            values: &outputs,
        },
        groups: [1, 1, 1],
    };
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    assert_eq!(
        unsafe { scope.with_compute(false, &pass, |_| panic!("off")) },
        Ok(PassOutcome::<()>::Bypassed)
    );
    assert_eq!(snapshot(&c, 64), before);
    assert_eq!(
        unsafe { scope.with_compute(true, &pass, |_| Err::<(), _>("early")) },
        Ok(PassOutcome::Executed(Err("early")))
    );
    assert_eq!(snapshot(&c, 64), before);
    assert!(
        catch_unwind(AssertUnwindSafe(|| unsafe {
            let _ = scope.with_compute::<()>(true, &pass, |_| panic!("unwind"));
        }))
        .is_err()
    );
    assert_eq!(snapshot(&c, 64), before);
    assert_eq!(
        unsafe { scope.with_compute(true, &pass, |op| op.dispatch()) },
        Ok(PassOutcome::Executed(()))
    );
    assert_eq!(snapshot(&c, 64), before);
    // Counter and actual shader write verified independently of observable view bindings.
    drop(scope);
    unsafe {
        c.SetPredication(None::<&ID3D11Predicate>, false);
    }
    assert_eq!(counter(&d, &c, &old), 7);
    assert_eq!(read_word(&d, &c, &new_buffer, 64), 0x13572468);
    let before = snapshot(&c, 64);
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    let alias = [Some(high.clone())];
    pass.outputs = Range {
        start: 5,
        values: &alias,
    };
    assert_eq!(
        unsafe { scope.with_compute(true, &pass, |_| panic!("old high UAV aliased")) },
        Err::<PassOutcome<()>, _>(PassError::Aliased)
    );
    assert_eq!(snapshot(&c, 64), before);
    let (foreign_d, _) = dev(false, false, D3D_FEATURE_LEVEL_11_1);
    let foreign = [Some(uav(
        &foreign_d,
        &buffer(&foreign_d, 64, D3D11_BIND_UNORDERED_ACCESS.0 as u32, true),
        false,
    ))];
    pass.outputs = Range {
        start: 5,
        values: &foreign,
    };
    assert_eq!(
        unsafe { scope.with_compute(true, &pass, |_| panic!("foreign")) },
        Err::<PassOutcome<()>, _>(PassError::ForeignDevice)
    );
    assert_eq!(snapshot(&c, 64), before);
}

#[test]
fn warp_fl11_0_last_uav_slot_actual_dispatch_counter_restore_and_range_refusal() {
    let (d, c) = dev(false, false, D3D_FEATURE_LEVEL_11_0);
    let mut shader = None;
    unsafe {
        d.CreateComputeShader(
            &shader_code(s!("CSHigh"), s!("cs_5_0")),
            None::<&ID3D11ClassLinkage>,
            Some(&mut shader),
        )
        .unwrap();
    }
    let old_buffer = buffer(&d, 64, D3D11_BIND_UNORDERED_ACCESS.0 as u32, true);
    let old = uav(&d, &old_buffer, true);
    let new_buffer = buffer(&d, 64, D3D11_BIND_UNORDERED_ACCESS.0 as u32, true);
    let output = uav(&d, &new_buffer, false);
    unsafe {
        c.CSSetUnorderedAccessViews(
            7,
            1,
            Some([Some(old.clone())].as_ptr()),
            Some([11u32].as_ptr()),
        );
    }
    assert_eq!(counter(&d, &c, &old), 11);
    let before = snapshot(&c, 8);
    assert_eq!(before.cs_uavs[7], ident(Some(&old)));
    let out = [Some(output)];
    let mut pass = Compute {
        shader: Shader {
            shader: shader.as_ref().unwrap(),
            classes: &[],
        },
        bindings: Bindings::default(),
        outputs: Range {
            start: 7,
            values: &out,
        },
        groups: [1, 1, 1],
    };
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    assert_eq!(
        unsafe { scope.with_compute(true, &pass, |op| op.dispatch()) },
        Ok(PassOutcome::Executed(()))
    );
    assert_eq!(snapshot(&c, 8), before);
    pass.outputs.start = 8;
    assert_eq!(
        unsafe { scope.with_compute(true, &pass, |_| panic!("FL11.0 illegal slot")) },
        Err::<PassOutcome<()>, _>(PassError::Range)
    );
    assert_eq!(snapshot(&c, 8), before);
    drop(scope);
    assert_eq!(counter(&d, &c, &old), 11);
    assert_eq!(read_word(&d, &c, &new_buffer, 64), 0x24681357);
    // Actual last OM UAV on FL11.0 refuses graphics before setter, even though CS u7
    // is a different resource and must remain intact.
    let om_buffer = buffer(&d, 64, D3D11_BIND_UNORDERED_ACCESS.0 as u32, true);
    let om = uav(&d, &om_buffer, false);
    unsafe {
        c.OMSetRenderTargetsAndUnorderedAccessViews(
            None,
            None::<&ID3D11DepthStencilView>,
            7,
            1,
            Some([Some(om.clone())].as_ptr()),
            Some([u32::MAX].as_ptr()),
        );
    }
    let before = snapshot(&c, 8);
    assert_eq!(before.om_uavs[7], ident(Some(&om)));
    assert_eq!(before.cs_uavs[7], ident(Some(&old)));
    let bind = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
    let source = texture(&d, DXGI_FORMAT_R32G32B32A32_FLOAT, bind);
    let target = texture(&d, DXGI_FORMAT_R8G8B8A8_UNORM, bind);
    let reads = [Some(srv(&d, &source))];
    let targets = [Some(rtv(&d, &target))];
    let (vs, ps, rs) = normal_program(&d);
    let vp = [D3D11_VIEWPORT {
        Width: 2.,
        Height: 2.,
        MinDepth: 0.,
        MaxDepth: 1.,
        ..Default::default()
    }];
    let graphics = Graphics {
        vertex: Shader {
            shader: &vs,
            classes: &[],
        },
        pixel: Shader {
            shader: &ps,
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
        rasterizer: Some(&rs),
        viewports: &vp,
        scissors: &[],
    };
    let mut scope = unsafe { PassScope::attach(&c).unwrap() };
    assert_eq!(
        unsafe { scope.with_graphics(true, &graphics, |_| panic!("FL11.0 OM u7")) },
        Err::<PassOutcome<()>, _>(PassError::UnsupportedOutput)
    );
    assert_eq!(snapshot(&c, 8), before);
}
