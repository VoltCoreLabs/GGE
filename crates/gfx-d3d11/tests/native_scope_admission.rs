#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual native unsupported context/format boundary witnesses for current
//! owned PassScope and GraphExecutor, not generic MSAA or hardware support.
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{
    graph_executor::{GraphError, GraphExecutor, NativeBinding, Source},
    pass_state::{Bindings, Compute, Graphics, PassError, PassOutcome, PassScope, Range, Shader},
    resources::{ArenaError, OwnedResources},
};
use std::num::NonZeroU64;
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{Fxc::*, *},
            Direct3D11::*,
            Dxgi::{
                Common::*, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice,
            },
        },
    },
    core::{IUnknown, Interface, PCSTR, s},
};
const SIZE: u32 = 2;
const PIXELS: usize = (SIZE * SIZE) as usize;
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const PLAN: PlanId = PlanId(0);
const EPOCH: GraphEpoch = GraphEpoch {
    device_owner: 1,
    device_generation: 1,
    resource_generation: 1,
};
fn device(level: D3D_FEATURE_LEVEL) -> (ID3D11Device, ID3D11DeviceContext) {
    let (mut d, mut c) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[level]),
            D3D11_SDK_VERSION,
            Some(&mut d),
            None,
            Some(&mut c),
        )
        .unwrap();
    }
    let d = d.unwrap();
    let dxgi: IDXGIDevice = d.cast().unwrap();
    let adapter: IDXGIAdapter1 = unsafe { dxgi.GetAdapter().unwrap().cast().unwrap() };
    assert_ne!(
        unsafe { adapter.GetDesc1().unwrap() }.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32,
        0
    );
    assert_eq!(unsafe { d.GetFeatureLevel() }, level);
    (d, c.unwrap())
}
fn identity<T: Interface>(v: &T) -> usize {
    v.cast::<IUnknown>().unwrap().as_raw() as usize
}
fn texture(d: &ID3D11Device, format: DXGI_FORMAT, samples: u32, bind: u32) -> ID3D11Texture2D {
    let mut t = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: SIZE,
                Height: SIZE,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: samples,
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
struct Color {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    rtv: ID3D11RenderTargetView,
}
fn color(d: &ID3D11Device, samples: u32) -> Color {
    let t = texture(
        d,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        samples,
        (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
    );
    let (mut srv, mut rtv) = (None, None);
    unsafe {
        d.CreateShaderResourceView(&t, None, Some(&mut srv))
            .unwrap();
        d.CreateRenderTargetView(&t, None, Some(&mut rtv)).unwrap();
    }
    let (srv, rtv) = (srv.unwrap(), rtv.unwrap());
    let mut vd = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
    let mut rd = D3D11_RENDER_TARGET_VIEW_DESC::default();
    let mut td = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        srv.GetDesc(&mut vd);
        rtv.GetDesc(&mut rd);
        t.GetDesc(&mut td);
        assert_eq!(identity(&srv.GetResource().unwrap()), identity(&t));
        assert_eq!(identity(&rtv.GetResource().unwrap()), identity(&t));
    }
    assert_eq!(td.SampleDesc.Count, samples);
    assert_eq!(td.SampleDesc.Quality, 0);
    assert_eq!(
        vd.ViewDimension,
        if samples == 1 {
            D3D_SRV_DIMENSION_TEXTURE2D
        } else {
            D3D_SRV_DIMENSION_TEXTURE2DMS
        }
    );
    assert_eq!(
        rd.ViewDimension,
        if samples == 1 {
            D3D11_RTV_DIMENSION_TEXTURE2D
        } else {
            D3D11_RTV_DIMENSION_TEXTURE2DMS
        }
    );
    Color {
        texture: t,
        srv,
        rtv,
    }
}
struct Depth {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    dsv: ID3D11DepthStencilView,
}
fn depth_msaa(d: &ID3D11Device) -> Depth {
    let t = texture(
        d,
        DXGI_FORMAT_R32_TYPELESS,
        4,
        (D3D11_BIND_DEPTH_STENCIL.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
    );
    let (mut srv, mut dsv) = (None, None);
    unsafe {
        d.CreateShaderResourceView(
            &t,
            Some(&D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32_FLOAT,
                ViewDimension: D3D_SRV_DIMENSION_TEXTURE2DMS,
                ..Default::default()
            }),
            Some(&mut srv),
        )
        .unwrap();
        d.CreateDepthStencilView(
            &t,
            Some(&D3D11_DEPTH_STENCIL_VIEW_DESC {
                Format: DXGI_FORMAT_D32_FLOAT,
                ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2DMS,
                Flags: 0,
                ..Default::default()
            }),
            Some(&mut dsv),
        )
        .unwrap();
    }
    let (srv, dsv) = (srv.unwrap(), dsv.unwrap());
    let (mut td, mut sd, mut dd) = (
        D3D11_TEXTURE2D_DESC::default(),
        D3D11_SHADER_RESOURCE_VIEW_DESC::default(),
        D3D11_DEPTH_STENCIL_VIEW_DESC::default(),
    );
    unsafe {
        t.GetDesc(&mut td);
        srv.GetDesc(&mut sd);
        dsv.GetDesc(&mut dd);
        assert_eq!(identity(&srv.GetResource().unwrap()), identity(&t));
        assert_eq!(identity(&dsv.GetResource().unwrap()), identity(&t));
    }
    assert_eq!(
        (td.Format, td.SampleDesc.Count, td.SampleDesc.Quality),
        (DXGI_FORMAT_R32_TYPELESS, 4, 0)
    );
    assert_eq!(
        (sd.Format, sd.ViewDimension),
        (DXGI_FORMAT_R32_FLOAT, D3D_SRV_DIMENSION_TEXTURE2DMS)
    );
    assert_eq!(
        (dd.Format, dd.ViewDimension),
        (DXGI_FORMAT_D32_FLOAT, D3D11_DSV_DIMENSION_TEXTURE2DMS)
    );
    Depth {
        texture: t,
        srv,
        dsv,
    }
}
fn read_bytes(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    t: &ID3D11Texture2D,
    bytes_per_pixel: usize,
) -> Vec<u8> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        t.GetDesc(&mut desc);
    }
    assert_eq!(
        (desc.Width, desc.Height, desc.SampleDesc.Count),
        (SIZE, SIZE, 1)
    );
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    desc.MiscFlags = 0;
    let mut staging = None;
    unsafe {
        d.CreateTexture2D(&desc, None, Some(&mut staging)).unwrap();
    }
    let staging = staging.unwrap();
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        c.CopyResource(&staging, t);
        c.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
            .unwrap();
    }
    struct Mapped<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
    impl Drop for Mapped<'_> {
        fn drop(&mut self) {
            unsafe {
                self.0.Unmap(self.1, 0);
            }
        }
    }
    let _mapped = Mapped(c, &staging);
    assert!(!map.pData.is_null() && map.RowPitch as usize >= SIZE as usize * bytes_per_pixel);
    let mut bytes = Vec::new();
    for row in 0..SIZE as usize {
        let data = unsafe {
            std::slice::from_raw_parts(
                map.pData.cast::<u8>().add(row * map.RowPitch as usize),
                SIZE as usize * bytes_per_pixel,
            )
        };
        bytes.extend_from_slice(data);
    }
    bytes
}
fn pixels(d: &ID3D11Device, c: &ID3D11DeviceContext, t: &Color, samples: u32) -> Vec<u8> {
    if samples == 1 {
        return read_bytes(d, c, &t.texture, 4);
    }
    // Actual native resolve only to observe test pixels. It is not a graph
    // auto-resolve or admitted effect work.
    let resolved = texture(d, DXGI_FORMAT_R8G8B8A8_UNORM, 1, 0);
    unsafe {
        c.ResolveSubresource(&resolved, 0, &t.texture, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
    }
    read_bytes(d, c, &resolved, 4)
}
#[derive(Debug, PartialEq, Eq)]
struct State {
    target: usize,
    ps_read: usize,
    topology: D3D_PRIMITIVE_TOPOLOGY,
    viewport: [u32; 6],
}
fn state(c: &ID3D11DeviceContext) -> State {
    let (mut rtv, mut srv) = ([None], [None]);
    let mut vp = [D3D11_VIEWPORT::default()];
    let mut count = 1;
    unsafe {
        c.OMGetRenderTargets(Some(&mut rtv), None);
        c.PSGetShaderResources(0, Some(&mut srv));
        c.RSGetViewports(&mut count, Some(vp.as_mut_ptr()));
    }
    assert_eq!(count, 1);
    let v = vp[0];
    State {
        target: rtv[0].as_ref().map_or(0, identity),
        ps_read: srv[0].as_ref().map_or(0, identity),
        topology: unsafe { c.IAGetPrimitiveTopology() },
        viewport: [
            v.TopLeftX, v.TopLeftY, v.Width, v.Height, v.MinDepth, v.MaxDepth,
        ]
        .map(f32::to_bits),
    }
}
fn sentinel(d: &ID3D11Device, c: &ID3D11DeviceContext) -> (Color, Color, State) {
    let target = color(d, 1);
    let source = color(d, 1);
    unsafe {
        c.ClearRenderTargetView(&target.rtv, &[0., 1., 0., 1.]);
        c.ClearRenderTargetView(&source.rtv, &[0., 0., 1., 1.]);
        c.OMSetRenderTargets(
            Some(&[Some(target.rtv.clone())]),
            None::<&ID3D11DepthStencilView>,
        );
        c.PSSetShaderResources(0, Some(&[Some(source.srv.clone())]));
        c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_LINELIST);
        c.RSSetViewports(Some(&[D3D11_VIEWPORT {
            TopLeftX: 1.,
            TopLeftY: 1.,
            Width: 1.,
            Height: 1.,
            MinDepth: 0.25,
            MaxDepth: 0.75,
        }]));
    }
    let before = state(c);
    assert_ne!(before.target, 0);
    assert_ne!(before.ps_read, 0);
    (target, source, before)
}
fn verify_sentinel(d: &ID3D11Device, c: &ID3D11DeviceContext, host: &(Color, Color, State)) {
    assert_eq!(state(c), host.2);
    assert_eq!(pixels(d, c, &host.0, 1), GREEN.repeat(PIXELS));
    assert_eq!(pixels(d, c, &host.1, 1), BLUE.repeat(PIXELS));
}
fn off_plan(samples: u8) -> CheckedExecutionPlan {
    let input = Resource {
        id: ResourceId(0),
        shape: Shape {
            width: SIZE,
            height: SIZE,
            samples,
            format: Format::Rgba8Unorm,
            domain: Domain::DisplayEncodedSrgb,
        },
        storage: Storage::Input { backing: 1 },
    };
    let resources = [input];
    let exports = [input.id];
    let variant = Variant::new(0).unwrap();
    let compiled = compile(&resources, &[], &exports, variant).unwrap();
    CheckedExecutionPlan::new(
        PLAN,
        Mode::Bypass { original: input.id },
        PlanSpec {
            resources: &resources,
            passes: &[],
            exports: &exports,
            history: &[],
            variant,
        },
        &compiled,
    )
    .unwrap()
}
fn binding(source: &Color) -> [NativeBinding<'_>; 1] {
    [NativeBinding {
        id: ResourceId(0),
        declared_backing: Some(1),
        source: Source::Input {
            texture: &source.texture,
            srv: &source.srv,
            producer_epoch: EPOCH,
            producer_submission: 0,
        },
    }]
}
#[test]
fn actual_current_scope_rejects_fl10_and_deferred_before_mutation() {
    let (low, low_ctx) = device(D3D_FEATURE_LEVEL_10_0);
    let host = sentinel(&low, &low_ctx);
    assert_eq!(unsafe { low_ctx.GetType() }, D3D11_DEVICE_CONTEXT_IMMEDIATE);
    assert!(matches!(
        unsafe { PassScope::attach(&low_ctx) },
        Err(PassError::UnsupportedLevel)
    ));
    assert!(matches!(
        unsafe { OwnedResources::new(&low, NonZeroU64::new(4096).unwrap()) },
        Err(ArenaError::UnsupportedLevel)
    ));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&low_ctx, EPOCH, vec![off_plan(1)], &[]) },
        Err(GraphError::Guard(PassError::UnsupportedLevel))
    ));
    verify_sentinel(&low, &low_ctx, &host);
    unsafe {
        low.GetDeviceRemovedReason().unwrap();
    }
    let (d, c) = device(D3D_FEATURE_LEVEL_11_0);
    let host = sentinel(&d, &c);
    let mut deferred = None;
    unsafe {
        d.CreateDeferredContext(0, Some(&mut deferred)).unwrap();
    }
    let deferred = deferred.unwrap();
    assert_eq!(unsafe { deferred.GetType() }, D3D11_DEVICE_CONTEXT_DEFERRED);
    assert_eq!(
        identity(&unsafe { deferred.GetDevice().unwrap() }),
        identity(&d)
    );
    assert!(matches!(
        unsafe { PassScope::attach(&deferred) },
        Err(PassError::NotImmediate)
    ));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&deferred, EPOCH, vec![off_plan(1)], &[]) },
        Err(GraphError::Guard(PassError::NotImmediate))
    ));
    verify_sentinel(&d, &c, &host);
    // Rightful actual immediate scope and exact original bypass still work.
    {
        let _scope = unsafe { PassScope::attach(&c).unwrap() };
    }
    let mut graph =
        unsafe { GraphExecutor::attach_mixed(&c, EPOCH, vec![off_plan(1)], &[]).unwrap() };
    let owned = color(&d, 1);
    unsafe {
        c.ClearRenderTargetView(&owned.rtv, &[1., 0., 0., 1.]);
    }
    let rows = binding(&owned);
    let receipt = unsafe { graph.execute_frame(PLAN, EPOCH, 0, None, &rows).unwrap() };
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&owned.texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
    assert_eq!(pixels(&d, &c, &owned, 1), RED.repeat(PIXELS));
    verify_sentinel(&d, &c, &host);
    unsafe { d.GetDeviceRemovedReason().unwrap() };
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    writeln!(out,"Q04_NATIVE_CONTEXT scope=owned_warp fl10_actual_rejections=3 fl11_deferred_actual_rejections=2 rightful_immediate_bypass=1 graph_dispatches=0 graph_draws=0").unwrap();
    out.flush().unwrap();
}
const SHADERS:&[u8]=br"
float4 VSMain(uint id:SV_VertexID):SV_Position {
    float2 pos=float2((id<<1)&2,id&2);
    return float4(pos*float2(2,-2)+float2(-1,1),0,1);
}
float4 PSMain():SV_Target { return float4(1,0,0,1); }
Texture2DMS<float,4> NativeDepth:register(t0);
RWTexture2D<float4> Diagnostic:register(u0);
[numthreads(1,1,1)]
void CSReadDepth(uint3 id:SV_DispatchThreadID) {
    Diagnostic[id.xy]=float4(NativeDepth.Load(int2(id.xy),0),NativeDepth.Load(int2(id.xy),1),NativeDepth.Load(int2(id.xy),2),NativeDepth.Load(int2(id.xy),3));
}
";
fn compile_shader(entry: PCSTR, profile: PCSTR) -> Vec<u8> {
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            SHADERS.as_ptr().cast(),
            SHADERS.len(),
            s!("native-scope-admission.hlsl"),
            None,
            None::<&ID3DInclude>,
            entry,
            profile,
            D3DCOMPILE_ENABLE_STRICTNESS
                | D3DCOMPILE_OPTIMIZATION_LEVEL3
                | D3DCOMPILE_WARNINGS_ARE_ERRORS,
            0,
            &mut code,
            Some(&mut diagnostic),
        )
    };
    if let Err(e) = result {
        let detail = diagnostic.map(|b| unsafe {
            String::from_utf8_lossy(std::slice::from_raw_parts(
                b.GetBufferPointer().cast::<u8>(),
                b.GetBufferSize(),
            ))
            .into_owned()
        });
        panic!("actual native scope shader compile: {e:?} {detail:?}");
    }
    let code = code.unwrap();
    unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    }
    .to_vec()
}
fn read_depth_samples(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    depth: &Depth,
    shader: &ID3D11ComputeShader,
) -> Vec<u32> {
    // Test-only actual Texture2DMS read. No graph input authority or
    // production MSAA support is implied by this independent diagnostic.
    let output = texture(
        d,
        DXGI_FORMAT_R32G32B32A32_FLOAT,
        1,
        D3D11_BIND_UNORDERED_ACCESS.0 as u32,
    );
    let mut u = None;
    unsafe {
        d.CreateUnorderedAccessView(&output, None, Some(&mut u))
            .unwrap();
    }
    let srvs = [Some(depth.srv.clone())];
    let uavs = [Some(u.unwrap())];
    let pass = Compute {
        shader: Shader {
            shader,
            classes: &[],
        },
        bindings: Bindings {
            reads: Range {
                start: 0,
                values: &srvs,
            },
            ..Default::default()
        },
        outputs: Range {
            start: 0,
            values: &uavs,
        },
        groups: [SIZE, SIZE, 1],
    };
    {
        let mut scope = unsafe { PassScope::attach(c).unwrap() };
        assert_eq!(
            unsafe { scope.with_compute(true, &pass, |op| op.dispatch()) },
            Ok(PassOutcome::Executed(()))
        );
    }
    read_bytes(d, c, &output, 16)
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| u32::from_le_bytes(*w))
        .collect()
}
#[test]
fn actual_msaa_native_targets_and_spoofed_graph_source_refuse_before_work() {
    let (d, c) = device(D3D_FEATURE_LEVEL_11_0);
    let color_quality = unsafe {
        d.CheckMultisampleQualityLevels(DXGI_FORMAT_R8G8B8A8_UNORM, 4)
            .unwrap()
    };
    let depth_quality = unsafe {
        d.CheckMultisampleQualityLevels(DXGI_FORMAT_D32_FLOAT, 4)
            .unwrap()
    };
    assert!(
        color_quality > 0 && depth_quality > 0,
        "actual mandatory WARP fixture 4x quality support"
    );
    let host = sentinel(&d, &c);
    let msaa = color(&d, 4);
    let ordinary = color(&d, 1);
    let depth = depth_msaa(&d);
    unsafe {
        c.ClearRenderTargetView(&msaa.rtv, &[0., 0., 1., 1.]);
        c.ClearRenderTargetView(&ordinary.rtv, &[0., 1., 0., 1.]);
        c.ClearDepthStencilView(&depth.dsv, D3D11_CLEAR_DEPTH.0, 0.375, 0);
    }
    let (mut vs, mut ps, mut cs) = (None, None, None);
    unsafe {
        d.CreateVertexShader(
            &compile_shader(s!("VSMain"), s!("vs_5_0")),
            None::<&ID3D11ClassLinkage>,
            Some(&mut vs),
        )
        .unwrap();
        d.CreatePixelShader(
            &compile_shader(s!("PSMain"), s!("ps_5_0")),
            None::<&ID3D11ClassLinkage>,
            Some(&mut ps),
        )
        .unwrap();
        d.CreateComputeShader(
            &compile_shader(s!("CSReadDepth"), s!("cs_5_0")),
            None::<&ID3D11ClassLinkage>,
            Some(&mut cs),
        )
        .unwrap();
    }
    let (vs, ps, cs) = (vs.unwrap(), ps.unwrap(), cs.unwrap());
    let depth_before = read_depth_samples(&d, &c, &depth, &cs);
    assert_eq!(depth_before, vec![0.375f32.to_bits(); PIXELS * 4]);
    assert_eq!(pixels(&d, &c, &msaa, 4), BLUE.repeat(PIXELS));
    verify_sentinel(&d, &c, &host);
    let msaa_targets = [Some(msaa.rtv.clone())];
    let normal_targets = [Some(ordinary.rtv.clone())];
    let vp = [D3D11_VIEWPORT {
        Width: SIZE as f32,
        Height: SIZE as f32,
        MaxDepth: 1.,
        ..Default::default()
    }];
    let mut raster = None;
    unsafe {
        d.CreateRasterizerState(
            &D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                DepthClipEnable: true.into(),
                ..Default::default()
            },
            Some(&mut raster),
        )
        .unwrap();
    }
    let raster = raster.unwrap();
    let mut pass = Graphics {
        vertex: Shader {
            shader: &vs,
            classes: &[],
        },
        pixel: Shader {
            shader: &ps,
            classes: &[],
        },
        vertex_bindings: Bindings::default(),
        pixel_bindings: Bindings::default(),
        targets: &msaa_targets,
        depth: None,
        blend: None,
        blend_factor: [1.; 4],
        sample_mask: u32::MAX,
        depth_stencil: None,
        stencil_ref: 0,
        rasterizer: Some(&raster),
        viewports: &vp,
        scissors: &[],
    };
    {
        let mut scope = unsafe { PassScope::attach(&c).unwrap() };
        assert_eq!(
            unsafe { scope.with_graphics(true, &pass, |_| panic!("MSAA color callback")) },
            Err::<PassOutcome<()>, _>(PassError::InvalidTarget)
        );
        pass.targets = &normal_targets;
        pass.depth = Some(&depth.dsv);
        assert_eq!(
            unsafe { scope.with_graphics(true, &pass, |_| panic!("MSAA depth callback")) },
            Err::<PassOutcome<()>, _>(PassError::InvalidTarget)
        );
    }
    assert_eq!(pixels(&d, &c, &msaa, 4), BLUE.repeat(PIXELS));
    assert_eq!(pixels(&d, &c, &ordinary, 1), GREEN.repeat(PIXELS));
    assert_eq!(read_depth_samples(&d, &c, &depth, &cs), depth_before);
    verify_sentinel(&d, &c, &host);
    // Positive native same shaders/compatible single-sample target. Real
    // red draw proves refused callbacks were meaningful, not empty shader.
    pass.depth = None;
    {
        let mut scope = unsafe { PassScope::attach(&c).unwrap() };
        assert_eq!(
            unsafe { scope.with_graphics(true, &pass, |op| op.draw()) },
            Ok(PassOutcome::Executed(()))
        );
    }
    assert_eq!(pixels(&d, &c, &ordinary, 1), RED.repeat(PIXELS));
    verify_sentinel(&d, &c, &host);
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, EPOCH, vec![off_plan(4)], &[]) },
        Err(GraphError::UnsupportedShape(ResourceId(0)))
    ));
    let mut graph =
        unsafe { GraphExecutor::attach_mixed(&c, EPOCH, vec![off_plan(1)], &[]).unwrap() };
    let bad = binding(&msaa);
    assert!(matches!(
        unsafe { graph.execute_frame(PLAN, EPOCH, 0, None, &bad) },
        Err(GraphError::NativeView(ResourceId(0)))
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
    assert_eq!(pixels(&d, &c, &msaa, 4), BLUE.repeat(PIXELS));
    // The failed native view cannot consume the rightful submission.
    let rightful = binding(&ordinary);
    let receipt = unsafe {
        graph
            .execute_frame(PLAN, EPOCH, 0, None, &rightful)
            .unwrap()
    };
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&ordinary.texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
    assert_eq!(pixels(&d, &c, &ordinary, 1), RED.repeat(PIXELS));
    assert_eq!(pixels(&d, &c, &msaa, 4), BLUE.repeat(PIXELS));
    assert_eq!(read_depth_samples(&d, &c, &depth, &cs), depth_before);
    assert_eq!(
        identity(&depth.texture),
        identity(&unsafe { depth.dsv.GetResource().unwrap() })
    );
    verify_sentinel(&d, &c, &host);
    unsafe {
        d.GetDeviceRemovedReason().unwrap();
    }
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout,"Q04_NATIVE_SCOPE scope=warp_fl11_0 samples=4 actual_color_quality_levels={color_quality} actual_depth_quality_levels={depth_quality} rejected_msaa_targets=2 rejected_msaa_graph_declaration=1 rejected_msaa_source=1 positive_single_sample_draws=1 graph_dispatches=0 graph_draws=0").unwrap();
    stdout.flush().unwrap();
}
