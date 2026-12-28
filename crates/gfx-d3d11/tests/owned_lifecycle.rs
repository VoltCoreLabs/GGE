#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual private WARP lifecycle, native pixels/state, owned DXGI resize and
//! conservative owner-reported loss (not a physical TDR).
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{
    device_session::{Driver, Fault, NativeOutcome, Phase, StateError},
    graph_executor::{GraphicsRecipe, PassRecipe},
    owned_lifecycle::{
        ArenaBinding, GenerationLease, GraphGeneration, Layout, LifecycleError, OwnedLifecycle,
        RenderChoice,
    },
    resources::{ArenaError, CheckedRetireError, ResourceDesc, TextureFormat, TextureRole},
};
use std::num::NonZeroU64;
use windows::{
    Win32::{
        Foundation::{HWND, RECT, S_OK},
        Graphics::{
            Direct3D::{Fxc::*, *},
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        UI::WindowsAndMessaging::*,
    },
    core::{IUnknown, Interface, s, w},
};

const OFF: PlanId = PlanId(0);
const ON: PlanId = PlanId(1);
const ORIGINAL: ResourceId = ResourceId(0);
const OUTPUT: ResourceId = ResourceId(1);
const PASS: PassId = PassId(1);
const VS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const PS: &[u8] = br#"
Texture2D<float4> source_texture : register(t0);
float4 PSMain(float4 pixel : SV_Position) : SV_Target {
    const float4 v = source_texture.Load(int3(int2(pixel.xy), 0));
    return v.grba;
}
"#;

fn layout(w: u32, h: u32) -> Layout {
    Layout::new(w, h, TextureFormat::Rgba8Unorm).unwrap()
}
fn budget() -> NonZeroU64 {
    NonZeroU64::new(1024 * 1024).unwrap()
}
fn output_desc(layout: Layout) -> ResourceDesc {
    let [width, height] = layout.extent();
    ResourceDesc::Texture {
        width,
        height,
        format: TextureFormat::Rgba8Unorm,
        role: TextureRole::Color,
    }
}

fn plans(layout: Layout) -> Vec<CheckedExecutionPlan> {
    let [width, height] = layout.extent();
    let shape = Shape {
        width,
        height,
        samples: 1,
        format: Format::Rgba8Unorm,
        domain: Domain::DisplayEncodedSrgb,
    };
    let declarations = [
        Resource {
            id: ORIGINAL,
            shape,
            storage: Storage::Input { backing: 10 },
        },
        Resource {
            id: OUTPUT,
            shape,
            storage: Storage::Retained,
        },
    ];
    let reads = [Port {
        id: ORIGINAL,
        expected: shape,
    }];
    let writes = [Port {
        id: OUTPUT,
        expected: shape,
    }];
    let off = Variant::new(0).unwrap();
    let on = Variant::new(1).unwrap();
    let passes = [Pass {
        id: PASS,
        name: "original owned color channel witness",
        reads: &reads,
        writes: &writes,
        after: &[],
        variants: Variants::only(on),
    }];
    let mut result = Vec::new();
    for (id, variant, mode, exported) in [
        (OFF, off, Mode::Bypass { original: ORIGINAL }, ORIGINAL),
        (ON, on, Mode::Execute, OUTPUT),
    ] {
        let exports = [exported];
        let compiled = compile(&declarations, &passes, &exports, variant).unwrap();
        result.push(
            CheckedExecutionPlan::new(
                id,
                mode,
                PlanSpec {
                    resources: &declarations,
                    passes: &passes,
                    exports: &exports,
                    history: &[],
                    variant,
                },
                &compiled,
            )
            .unwrap(),
        );
    }
    result
}

fn shaders(device: &ID3D11Device) -> (ID3D11VertexShader, ID3D11PixelShader) {
    let (mut vertex, mut pixel, mut code, mut diagnostic) = (None, None, None, None);
    unsafe {
        // Original test-only SM5; production lifecycle never invokes a compiler.
        D3DCompile(
            PS.as_ptr().cast(),
            PS.len(),
            s!("owned-lifecycle-test.hlsl"),
            None,
            None::<&ID3DInclude>,
            s!("PSMain"),
            s!("ps_5_0"),
            D3DCOMPILE_ENABLE_STRICTNESS | D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut diagnostic),
        )
        .unwrap_or_else(|error| {
            let text = diagnostic.as_ref().map(|b| {
                String::from_utf8_lossy(std::slice::from_raw_parts(
                    b.GetBufferPointer().cast::<u8>(),
                    b.GetBufferSize(),
                ))
                .into_owned()
            });
            panic!("actual native test compiler refused: {error:?}; {text:?}");
        });
        let code = code.unwrap();
        let blob =
            std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
        device
            .CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vertex))
            .unwrap();
        device
            .CreatePixelShader(blob, None::<&ID3D11ClassLinkage>, Some(&mut pixel))
            .unwrap();
    }
    (vertex.unwrap(), pixel.unwrap())
}

fn graph_result<T>(
    lease: GenerationLease<'_>,
    work: impl for<'scope, 'graph> FnOnce(&'scope mut GraphGeneration<'graph>) -> T,
) -> Result<T, LifecycleError> {
    let plans = plans(lease.generation().layout());
    let (vs, ps) = shaders(lease.device());
    let recipes = [PassRecipe::Fullscreen(GraphicsRecipe {
        plan: ON,
        pass: PASS,
        vertex: &vs,
        vertex_classes: &[],
        vertex_constants: &[],
        vertex_samplers: &[],
        vertex_reads: 0,
        pixel: &ps,
        pixel_classes: &[],
        pixel_constants: &[],
        pixel_samplers: &[],
    })];
    unsafe { lease.with_graph(plans, &recipes, OFF, work) }
}
fn graph<T>(
    lease: GenerationLease<'_>,
    work: impl for<'scope, 'graph> FnOnce(&'scope mut GraphGeneration<'graph>) -> T,
) -> T {
    graph_result(lease, work).unwrap()
}

fn identity<T: Interface>(value: &T) -> IUnknown {
    value.cast().unwrap()
}
fn pixels(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    color: [u8; 4],
) {
    pixel_rows(device, context, texture, |y, row| {
        assert!(
            row.as_chunks::<4>().0.iter().all(|p| *p == color),
            "actual native pixel mismatch at row {y}: {row:?}"
        );
    });
}
fn pixel_rows(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    mut inspect: impl FnMut(usize, &[u8]),
) {
    unsafe {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        assert_eq!(desc.Format, DXGI_FORMAT_R8G8B8A8_UNORM);
        desc.BindFlags = 0;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        device
            .CreateTexture2D(&desc, None, Some(&mut staging))
            .unwrap();
        let staging = staging.unwrap();
        context.CopyResource(&staging, texture);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .unwrap();
        assert!(!mapped.pData.is_null() && mapped.RowPitch >= desc.Width * 4);
        for y in 0..desc.Height as usize {
            let row = std::slice::from_raw_parts(
                mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize),
                (desc.Width * 4) as usize,
            );
            inspect(y, row);
        }
        context.Unmap(&staging, 0);
    }
}

struct Window(HWND);
impl Window {
    fn new() -> Self {
        Self(unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("GGE private lifecycle fixture"),
                WS_POPUP,
                0,
                0,
                64,
                64,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        })
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0).unwrap() }
    }
}

#[derive(Clone, Copy)]
struct AdapterWitness {
    feature_level: &'static str,
    vendor_id: u32,
    device_id: u32,
    software: bool,
}

fn swapchain(device: &ID3D11Device, window: HWND, layout: Layout) -> IDXGISwapChain1 {
    swapchain_for_driver(device, window, layout, Driver::Warp).0
}

fn swapchain_for_driver(
    device: &ID3D11Device,
    window: HWND,
    layout: Layout,
    driver: Driver,
) -> (IDXGISwapChain1, AdapterWitness) {
    let dxgi = device.cast::<IDXGIDevice>().unwrap();
    let adapter = unsafe { dxgi.GetAdapter() }.unwrap();
    let adapter1 = adapter.cast::<IDXGIAdapter1>().unwrap();
    let desc = unsafe { adapter1.GetDesc1() }.unwrap();
    let software = desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
    assert_eq!(
        software,
        driver == Driver::Warp,
        "actual adapter must match explicitly requested driver"
    );
    let feature_level = match unsafe { device.GetFeatureLevel() } {
        D3D_FEATURE_LEVEL_11_0 => "11_0",
        D3D_FEATURE_LEVEL_11_1 => "11_1",
        _ => panic!("unqualified actual native feature level"),
    };
    if driver == Driver::Hardware {
        assert_ne!(desc.VendorId, 0, "missing actual hardware vendor ID");
        assert_ne!(desc.DeviceId, 0, "missing actual hardware device ID");
    }
    let witness = AdapterWitness {
        feature_level,
        vendor_id: desc.VendorId,
        device_id: desc.DeviceId,
        software,
    };
    let factory: IDXGIFactory2 = unsafe { adapter.GetParent() }.unwrap();
    let [width, height] = layout.extent();
    let chain = unsafe {
        factory
            .CreateSwapChainForHwnd(
                device,
                window,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: width,
                    Height: height,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                    AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                    ..Default::default()
                },
                None,
                None::<&IDXGIOutput>,
            )
            .unwrap()
    };
    (chain, witness)
}
fn copy_to_backbuffer(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    chain: &IDXGISwapChain1,
    selected: &ID3D11Texture2D,
    extent: [u32; 2],
    color: [u8; 4],
) {
    let back: ID3D11Texture2D = unsafe { chain.GetBuffer(0) }.unwrap();
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        back.GetDesc(&mut desc);
        assert_eq!([desc.Width, desc.Height], extent);
        context.CopyResource(&back, selected);
    }
    pixels(device, context, &back, color);
    // No claim of physical presentation: hidden owned backbuffer is only
    // validated by actual CopyResource/readback.
}

#[derive(Debug, PartialEq)]
struct NativeState {
    rtvs: [usize; 8],
    srvs: [usize; 2],
    blend_factor: [u32; 4],
    blend_mask: u32,
    topology: D3D_PRIMITIVE_TOPOLOGY,
    viewport: Vec<[u32; 6]>,
    scissors: Vec<RECT>,
}
fn snapshot(context: &ID3D11DeviceContext) -> NativeState {
    unsafe {
        let mut rtvs = std::array::from_fn::<_, 8, _>(|_| None);
        let mut srvs = std::array::from_fn::<_, 2, _>(|_| None);
        context.OMGetRenderTargets(Some(&mut rtvs), None);
        context.PSGetShaderResources(0, Some(&mut srvs));
        let (mut factor, mut mask) = ([0.0; 4], 0);
        context.OMGetBlendState(None, Some(&mut factor), Some(&mut mask));
        let (mut n, mut m) = (0, 0);
        context.RSGetViewports(&mut n, None);
        context.RSGetScissorRects(&mut m, None);
        let mut vp = vec![D3D11_VIEWPORT::default(); n as usize];
        let mut sc = vec![RECT::default(); m as usize];
        if n != 0 {
            context.RSGetViewports(&mut n, Some(vp.as_mut_ptr()));
        }
        if m != 0 {
            context.RSGetScissorRects(&mut m, Some(sc.as_mut_ptr()));
        }
        NativeState {
            rtvs: rtvs
                .each_ref()
                .map(|v| v.as_ref().map_or(0, |v| identity(v).as_raw() as usize)),
            srvs: srvs
                .each_ref()
                .map(|v| v.as_ref().map_or(0, |v| identity(v).as_raw() as usize)),
            blend_factor: factor.map(f32::to_bits),
            blend_mask: mask,
            topology: context.IAGetPrimitiveTopology(),
            viewport: vp
                .iter()
                .map(|v| {
                    [
                        v.TopLeftX, v.TopLeftY, v.Width, v.Height, v.MinDepth, v.MaxDepth,
                    ]
                    .map(f32::to_bits)
                })
                .collect(),
            scissors: sc,
        }
    }
}
fn set_sentinel(device: &ID3D11Device, context: &ID3D11DeviceContext) -> NativeState {
    // Independent private host bindings. No lifecycle/graph targets alias these.
    let texture = |bind: u32| {
        let mut created = None;
        unsafe {
            device
                .CreateTexture2D(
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
                        ..Default::default()
                    },
                    None,
                    Some(&mut created),
                )
                .unwrap();
        }
        created.unwrap()
    };
    let target = texture(D3D11_BIND_RENDER_TARGET.0 as u32);
    let read = texture(D3D11_BIND_SHADER_RESOURCE.0 as u32);
    let (mut rtv, mut srv) = (None, None);
    unsafe {
        device
            .CreateRenderTargetView(&target, None, Some(&mut rtv))
            .unwrap();
        device
            .CreateShaderResourceView(&read, None, Some(&mut srv))
            .unwrap();
        context.OMSetRenderTargets(Some(&[rtv]), None::<&ID3D11DepthStencilView>);
        context.PSSetShaderResources(0, Some(&[srv.clone(), srv]));
        context.OMSetBlendState(
            None::<&ID3D11BlendState>,
            Some(&[0.1, 0.3, 0.5, 0.7]),
            0x5a5a1234,
        );
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_LINESTRIP);
        context.RSSetViewports(Some(&[D3D11_VIEWPORT {
            TopLeftX: 1.0,
            TopLeftY: 2.0,
            Width: 3.0,
            Height: 4.0,
            MinDepth: 0.2,
            MaxDepth: 0.9,
        }]));
        context.RSSetScissorRects(Some(&[RECT {
            left: 1,
            top: 2,
            right: 3,
            bottom: 4,
        }]));
    }
    let before = snapshot(context);
    assert_ne!(before.rtvs[0], 0);
    assert_ne!(before.srvs[0], 0);
    before
}
fn produce(graph: &mut GraphGeneration<'_>, submission: u64, color: [f32; 4]) {
    unsafe {
        graph.produce_original(submission, |context, original| {
            context.ClearRenderTargetView(original, &color);
            Ok::<_, ()>(())
        })
    }
    .unwrap()
    .unwrap();
}
fn original_id(graph: &GraphGeneration<'_>) -> IUnknown {
    identity(graph.original_texture())
}

#[test]
fn actual_owned_warp_master_off_resize_rebind_conservative_retire_and_cleanup() {
    let host = Window::new();
    let a = layout(4, 3);
    let b = layout(7, 5);
    let mut owner = OwnedLifecycle::new().unwrap();
    let initial = owner.start(Driver::Warp, budget()).unwrap();
    assert_eq!(owner.phase(), Phase::Active);
    let startup = owner.device_qualification(initial).unwrap();
    assert_eq!(startup.driver(), Driver::Warp);
    assert!(startup.software_adapter());
    assert_eq!(startup.epoch().generation(), initial.device_generation());
    let generation_a = owner.configure(initial, a, &[output_desc(a)]).unwrap();
    assert_eq!(
        owner.device_qualification(initial),
        Err(LifecycleError::StaleState)
    );
    assert_eq!(
        owner.device_qualification(generation_a.state()),
        Ok(startup)
    );
    assert!(matches!(
        owner.suspend_layout(initial),
        Err(LifecycleError::StaleState)
    ));
    let first = owner
        .with_generation(generation_a, |lease| {
            graph(lease, |g| {
                let chain = swapchain(g.device(), host.0, a);
                let device = g.device().clone();
                let context = g.context().clone();
                let sentinel = set_sentinel(&device, &context);
                let original = g.original_texture().clone(); // deliberate independent test clone
                let id = original_id(g);
                let effect = g.effect_ticket(0).unwrap();
                let bindings = [ArenaBinding {
                    id: OUTPUT,
                    ticket: effect,
                }];
                assert_eq!(g.stats().allocations, 2);
                assert_eq!(g.stats().logical_bytes, 4 * 3 * 4 * 2);
                produce(g, 1, [1.0, 0.0, 0.0, 1.0]);
                unsafe {
                    g.run_frame(1, RenderChoice::Off, |receipt| {
                        let export = receipt.exports().next().unwrap();
                        assert_eq!(receipt.exports().len(), 1);
                        assert_eq!(identity(export.texture()), id);
                        assert_eq!(export.receipt().origin(), ExportOrigin::OriginalInput);
                        assert_eq!(receipt.logical().submission(), 1);
                        assert!(receipt.logical().bypass());
                        pixels(&device, &context, export.texture(), [255, 0, 0, 255]);
                        copy_to_backbuffer(
                            &device,
                            &context,
                            &chain,
                            export.texture(),
                            a.extent(),
                            [255, 0, 0, 255],
                        );
                    })
                }
                .unwrap();
                assert_eq!(g.issued_draws(), 0);
                assert_eq!(g.issued_dispatches(), 0);
                assert_eq!(snapshot(&context), sentinel);
                assert!(matches!(
                    unsafe { g.run_frame(1, RenderChoice::Off, |_| panic!("old stamp consumed")) },
                    Err(LifecycleError::MissingProducedFrame)
                ));
                assert!(matches!(
                    unsafe {
                        g.produce_original(1, |_, _| -> Result<(), ()> {
                            panic!("old producer invoked")
                        })
                    },
                    Err(LifecycleError::OlderProducerFrame)
                ));

                produce(g, 2, [1.0, 0.0, 0.0, 1.0]);
                unsafe {
                    g.run_frame(
                        2,
                        RenderChoice::On {
                            plan: ON,
                            bindings: &bindings,
                        },
                        |receipt| {
                            let export = receipt.exports().next().unwrap();
                            assert_ne!(identity(export.texture()), id);
                            assert_eq!(export.receipt().origin(), ExportOrigin::DeclaredWrite);
                            pixels(&device, &context, export.texture(), [0, 255, 0, 255]);
                            copy_to_backbuffer(
                                &device,
                                &context,
                                &chain,
                                export.texture(),
                                a.extent(),
                                [0, 255, 0, 255],
                            );
                        },
                    )
                }
                .unwrap();
                assert_eq!(g.issued_draws(), 1);
                assert_eq!(g.issued_dispatches(), 0);
                pixels(&device, &context, &original, [255, 0, 0, 255]);
                assert_eq!(snapshot(&context), sentinel);

                produce(g, 3, [0.0, 0.0, 1.0, 1.0]);
                unsafe {
                    g.run_frame(3, RenderChoice::Off, |receipt| {
                        let export = receipt.exports().next().unwrap();
                        assert_eq!(identity(export.texture()), id);
                        assert_eq!(export.receipt().origin(), ExportOrigin::OriginalInput);
                        pixels(&device, &context, export.texture(), [0, 0, 255, 255]);
                    })
                }
                .unwrap();
                assert_eq!(g.issued_draws(), 1);
                let failed = unsafe {
                    g.produce_original(4, |context, original| {
                        context.ClearRenderTargetView(original, &[1.0, 1.0, 0.0, 1.0]);
                        Err::<(), _>("injected producer failure")
                    })
                }
                .unwrap();
                assert_eq!(failed, Err("injected producer failure"));
                assert!(matches!(
                    unsafe {
                        g.run_frame(4, RenderChoice::Off, |_| panic!("failed producer exported"))
                    },
                    Err(LifecycleError::MissingProducedFrame)
                ));
                produce(g, 5, [1.0, 0.0, 0.0, 1.0]);
                assert!(matches!(
                    unsafe {
                        g.run_frame(
                            5,
                            RenderChoice::On {
                                plan: OFF,
                                bindings: &[],
                            },
                            |_| panic!("wrong mode exported"),
                        )
                    },
                    Err(LifecycleError::InvalidPlans)
                ));
                produce(g, 6, [1.0, 0.0, 0.0, 1.0]);
                produce(g, 7, [0.0, 0.0, 1.0, 1.0]);
                assert!(matches!(
                    unsafe {
                        g.run_frame(6, RenderChoice::Off, |_| {
                            panic!("superseded producer exported")
                        })
                    },
                    Err(LifecycleError::MissingProducedFrame)
                ));
                unsafe {
                    g.run_frame(7, RenderChoice::Off, |receipt| {
                        pixels(
                            &device,
                            &context,
                            receipt.exports().next().unwrap().texture(),
                            [0, 0, 255, 255],
                        )
                    })
                }
                .unwrap();
                assert_eq!(g.issued_draws(), 1);
                assert_eq!(snapshot(&context), sentinel);
                (chain, effect, original, identity(&device), sentinel)
            })
        })
        .unwrap();
    let (chain, old_effect, old_original, old_device, old_state) = first.value;
    assert!(!first.retired_arena.active);
    assert_eq!(
        (
            first.retired_arena.allocations,
            first.retired_arena.native_refs,
            first.retired_arena.logical_bytes
        ),
        (0, 0, 0)
    );
    assert!(first.fault.is_none());
    let state_after_a = first.next_state.unwrap();
    assert!(matches!(
        owner.with_generation(generation_a, |_| panic!("old lease reacquired")),
        Err(LifecycleError::StaleGeneration)
    ));
    let generation_b = owner
        .configure(state_after_a, b, &[output_desc(b)])
        .unwrap();
    assert_eq!(
        generation_a.epoch().device_generation,
        generation_b.epoch().device_generation
    );
    assert!(generation_b.epoch().resource_generation > generation_a.epoch().resource_generation);
    assert!(matches!(
        owner.suspend_device(generation_a.state()),
        Err(LifecycleError::StaleState)
    ));

    let second = owner
        .with_generation(generation_b, |lease| {
            graph(lease, |g| {
                let device = g.device().clone();
                let context = g.context().clone();
                assert_eq!(identity(&device), old_device);
                assert_eq!(
                    snapshot(&context),
                    old_state,
                    "lease expiry did not clear host bindings"
                );
                assert_ne!(identity(g.original_texture()), identity(&old_original));
                let mut old_desc = D3D11_TEXTURE2D_DESC::default();
                unsafe { old_original.GetDesc(&mut old_desc) };
                assert_eq!([old_desc.Width, old_desc.Height], a.extent());
                let [width, height] = b.extent();
                unsafe {
                    chain.ResizeBuffers(
                        0,
                        width,
                        height,
                        DXGI_FORMAT_UNKNOWN,
                        DXGI_SWAP_CHAIN_FLAG(0),
                    )
                }
                .unwrap();
                let stale = [ArenaBinding {
                    id: OUTPUT,
                    ticket: old_effect,
                }];
                produce(g, 1, [1.0, 0.0, 0.0, 1.0]);
                assert!(matches!(
                    unsafe {
                        g.run_frame(
                            1,
                            RenderChoice::On {
                                plan: ON,
                                bindings: &stale,
                            },
                            |_| panic!("stale arena exported"),
                        )
                    },
                    Err(LifecycleError::Arena(ArenaError::StaleTicket))
                ));
                assert_eq!(g.issued_draws(), 0);
                assert_eq!(snapshot(&context), old_state);
                pixels(&device, &context, g.original_texture(), [255, 0, 0, 255]);
                pixels(&device, &context, &old_original, [0, 0, 255, 255]);
                let current = [ArenaBinding {
                    id: OUTPUT,
                    ticket: g.effect_ticket(0).unwrap(),
                }];
                produce(g, 2, [1.0, 0.0, 0.0, 1.0]);
                unsafe {
                    g.run_frame(
                        2,
                        RenderChoice::On {
                            plan: ON,
                            bindings: &current,
                        },
                        |receipt| {
                            copy_to_backbuffer(
                                &device,
                                &context,
                                &chain,
                                receipt.exports().next().unwrap().texture(),
                                b.extent(),
                                [0, 255, 0, 255],
                            )
                        },
                    )
                }
                .unwrap();
                assert_eq!(g.issued_draws(), 1);
                assert_eq!(snapshot(&context), old_state);
                // Actual native old COM clone is still readable, not accepted as a
                // new resource ticket; no claim that external refs were destroyed.
            })
        })
        .unwrap();
    drop(chain);
    assert_eq!(second.retired_arena.native_refs, 0);
    let after_b = second.next_state.unwrap();
    let empty = owner.suspend_layout(after_b).unwrap();
    assert!(owner.generation().is_none());
    assert!(matches!(
        owner.configure(after_b, a, &[]),
        Err(LifecycleError::StaleState)
    ));
    assert!(empty.revision() > after_b.revision());
    assert_eq!(
        owner.check_health(empty).unwrap(),
        NativeOutcome::Forward(S_OK)
    );

    // Explicit owner-reported failure fixture on a real still-healthy WARP
    // device: do not claim a hardware TDR, the independently queried reason is None.
    assert_eq!(
        owner
            .observe_dxgi(empty, DXGI_ERROR_DEVICE_REMOVED)
            .unwrap(),
        NativeOutcome::Retired(Fault::HostReported {
            operation: DXGI_ERROR_DEVICE_REMOVED,
            device_reason: None,
        })
    );
    assert_eq!(owner.phase(), Phase::Faulted);
    assert!(owner.state().is_none());
    assert_eq!(
        owner.device_qualification(empty),
        Err(LifecycleError::StaleState)
    );
    assert!(matches!(
        owner.observe_dxgi(empty, S_OK),
        Err(LifecycleError::StaleState)
    ));

    let fresh = owner.start(Driver::Warp, budget()).unwrap();
    assert!(fresh.device_generation() > empty.device_generation());
    let fresh_startup = owner.device_qualification(fresh).unwrap();
    assert_eq!(
        fresh_startup.epoch().generation(),
        fresh.device_generation()
    );
    assert_ne!(fresh_startup.epoch(), startup.epoch());
    assert_eq!(
        owner.device_qualification(empty),
        Err(LifecycleError::StaleState)
    );
    let fresh_generation = owner.configure(fresh, a, &[output_desc(a)]).unwrap();
    assert_eq!(
        owner.device_qualification(fresh_generation.state()),
        Ok(fresh_startup)
    );
    let final_lease = owner
        .with_generation(fresh_generation, |lease| {
            graph(lease, |g| {
                assert_ne!(identity(g.device()), old_device);
                let current = [ArenaBinding {
                    id: OUTPUT,
                    ticket: g.effect_ticket(0).unwrap(),
                }];
                let old = [ArenaBinding {
                    id: OUTPUT,
                    ticket: old_effect,
                }];
                produce(g, 1, [1.0, 0.0, 0.0, 1.0]);
                assert!(matches!(
                    unsafe {
                        g.run_frame(
                            1,
                            RenderChoice::On {
                                plan: ON,
                                bindings: &old,
                            },
                            |_| panic!("old device ticket exported"),
                        )
                    },
                    Err(LifecycleError::Arena(ArenaError::ForeignTicket))
                ));
                assert_eq!(g.issued_draws(), 0);
                produce(g, 2, [1.0, 0.0, 0.0, 1.0]);
                let (device, context) = (g.device().clone(), g.context().clone());
                unsafe {
                    g.run_frame(
                        2,
                        RenderChoice::On {
                            plan: ON,
                            bindings: &current,
                        },
                        |receipt| {
                            pixels(
                                &device,
                                &context,
                                receipt.exports().next().unwrap().texture(),
                                [0, 255, 0, 255],
                            )
                        },
                    )
                }
                .unwrap();
            })
        })
        .unwrap();
    assert_eq!(final_lease.retired_arena.allocations, 0);
    drop(old_original);
    drop(old_device);
    owner.shutdown();
    assert_eq!(owner.phase(), Phase::Shutdown);
    assert!(matches!(
        owner.start(Driver::Warp, budget()),
        Err(LifecycleError::State(StateError::ShutDown))
    ));
}

#[test]
fn actual_failed_resize_empty_state_and_unwind_retire_without_aba() {
    let mut owner = OwnedLifecycle::new().unwrap();
    let start = owner
        .start(Driver::Warp, NonZeroU64::new(256).unwrap())
        .unwrap();
    let a = layout(4, 3);
    let first = owner.configure(start, a, &[output_desc(a)]).unwrap();
    let huge = layout(128, 128);
    assert!(matches!(
        owner.configure(first.state(), huge, &[]),
        Err(LifecycleError::Arena(ArenaError::OverBudget))
    ));
    assert!(owner.generation().is_none());
    let retry = owner.state().unwrap();
    assert!(retry.revision() > first.state().revision());
    assert!(matches!(
        owner.with_generation(first, |_| panic!("failed resize retained old generation")),
        Err(LifecycleError::StaleGeneration)
    ));
    let second = owner.configure(retry, a, &[output_desc(a)]).unwrap();
    assert!(second.epoch().resource_generation > first.epoch().resource_generation);
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = owner.with_generation(second, |lease| {
                graph(lease, |g| {
                    produce(g, 1, [1.0, 0.0, 0.0, 1.0]);
                    let (device, context) = (g.device().clone(), g.context().clone());
                    unsafe {
                        g.run_frame(1, RenderChoice::Off, |r| {
                            pixels(
                                &device,
                                &context,
                                r.exports().next().unwrap().texture(),
                                [255, 0, 0, 255],
                            )
                        })
                    }
                    .unwrap();
                    panic!("actual owned generation unwind");
                })
            });
        }))
        .is_err()
    );
    assert_eq!(owner.phase(), Phase::Faulted);
    assert_eq!(owner.last_fault(), Some(Fault::WorkUnwound));
    assert!(owner.state().is_none());
    let recreated = owner.start(Driver::Warp, budget()).unwrap();
    assert!(recreated.device_generation() > retry.device_generation());
    owner.suspend_device(recreated).unwrap();
    assert_eq!(owner.phase(), Phase::Suspended);
    assert!(owner.state().is_none());
    let third = owner.start(Driver::Warp, budget()).unwrap();
    assert!(third.device_generation() > recreated.device_generation());
    assert!(matches!(
        owner.suspend_device(recreated),
        Err(LifecycleError::StaleState)
    ));
    // Off-only setup needs no optional effect arena allocations or shader
    // recipes. The actual original producer still runs and is exported.
    let original_only = owner.configure(third, a, &[]).unwrap();
    let ended = owner
        .with_generation_checked(original_only, |lease| {
            let off = plans(a)
                .into_iter()
                .filter(|plan| plan.id() == OFF)
                .collect();
            unsafe {
                lease.with_graph(off, &[], OFF, |g| {
                    assert_eq!(g.stats().allocations, 1);
                    produce(g, 0, [0.0, 1.0, 0.0, 1.0]);
                    let (device, context) = (g.device().clone(), g.context().clone());
                    let original = original_id(g);
                    g.run_frame(0, RenderChoice::Off, |r| {
                        let export = r.exports().next().unwrap();
                        assert_eq!(identity(export.texture()), original);
                        assert_eq!(export.receipt().origin(), ExportOrigin::OriginalInput);
                        pixels(&device, &context, export.texture(), [0, 255, 0, 255]);
                    })
                    .unwrap();
                    assert_eq!((g.issued_draws(), g.issued_dispatches()), (0, 0));
                })
            }
            .unwrap()
        })
        .unwrap();
    assert!(ended.fault.is_none());
    assert!(!ended.retired_arena.active);
    assert_eq!(
        (
            ended.retired_arena.allocations,
            ended.retired_arena.native_refs,
            ended.retired_arena.logical_bytes
        ),
        (0, 0, 0)
    );
    let next = ended.next_state.unwrap();
    assert_eq!(next.revision(), original_only.state().revision() + 1);
    assert_eq!(owner.state(), Some(next));
    assert!(owner.generation().is_none());

    // Deliberately leave an actual arena original SRV bound on the same
    // canonical immediate context after a normal callback return. Only the
    // fixture retains independent native witness clones, not arena tickets.
    let bound_generation = owner.configure(next, a, &[output_desc(a)]).unwrap();
    let mut witness = None;
    let refused = owner.with_generation_checked(bound_generation, |lease| {
        graph(lease, |g| {
            produce(g, 1, [1.0, 0.0, 0.0, 1.0]);
            let srv = unsafe {
                g.run_frame(1, RenderChoice::Off, |r| {
                    r.exports().next().unwrap().srv().clone()
                })
            }
            .unwrap();
            let backing = unsafe { srv.GetResource() }.unwrap();
            assert_eq!(identity(&backing), identity(g.original_texture()));
            let context = g.context().clone();
            unsafe { context.PSSetShaderResources(5, Some(&[Some(srv.clone())])) };
            let before = snapshot(&context);
            let mut observed = [None];
            unsafe { context.PSGetShaderResources(5, Some(&mut observed)) };
            assert_eq!(identity(observed[0].as_ref().unwrap()), identity(&srv));
            witness = Some((context, srv, before));
            // This normal callback value must not become a successful handoff.
            17u32
        })
    });
    assert!(matches!(
        refused,
        Err(LifecycleError::CheckedRetirement(
            CheckedRetireError::StillBound
        ))
    ));
    assert_eq!(owner.phase(), Phase::Suspended);
    assert!(owner.last_fault().is_none());
    assert!(owner.state().is_none() && owner.generation().is_none());
    assert!(matches!(
        owner.with_generation_checked::<()>(bound_generation, |_| panic!("refused lease reused")),
        Err(LifecycleError::StaleGeneration)
    ));
    assert!(matches!(
        owner.check_health(bound_generation.state()),
        Err(LifecycleError::StaleState)
    ));
    let (context, srv, before) = witness.unwrap();
    // Independent actual getters through fixture-only retained clones:
    // refusal did not unbind, restore, flush or ClearState on our behalf.
    assert_eq!(snapshot(&context), before);
    let mut observed = [None];
    unsafe { context.PSGetShaderResources(5, Some(&mut observed)) };
    assert_eq!(identity(observed[0].as_ref().unwrap()), identity(&srv));
    // Release the deliberate fixture binding and external references ourselves.
    unsafe { context.PSSetShaderResources(5, Some(&[None])) };
    drop(observed);
    drop(srv);
    drop(context);
    let fresh = owner.start(Driver::Warp, budget()).unwrap();
    assert!(fresh.device_generation() > bound_generation.state().device_generation());
    assert!(matches!(
        owner.with_generation_checked::<()>(bound_generation, |_| panic!("old device lease")),
        Err(LifecycleError::StaleGeneration)
    ));
    assert_eq!(owner.state(), Some(fresh));
    owner.shutdown();
}

/// Optional actual native callback capability (not exposed by every FL11 runtime).
/// Run explicitly on a supported WARP runtime; ordinary mandatory tests prove
/// owned arena reference counts and independent external COM lifetime instead.
#[test]
#[ignore = "explicit WARP native destruction notifier qualification"]
fn actual_owned_lifecycle_native_destruction_notifications() {
    use std::{
        ffi::c_void,
        sync::atomic::{AtomicUsize, Ordering},
        time::{Duration, Instant},
    };
    static DEVICE: AtomicUsize = AtomicUsize::new(0);
    static ORIGINAL_TEXTURE: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "system" fn observe(ctx: *mut c_void) {
        unsafe { &*ctx.cast::<AtomicUsize>() }.fetch_add(1, Ordering::SeqCst);
    }
    fn monitor<T: Interface>(value: &T, count: &'static AtomicUsize) {
        let notifier = value
            .cast::<ID3DDestructionNotifier>()
            .expect("runtime must expose actual native destruction notifier");
        unsafe {
            notifier.RegisterDestructionCallback(Some(observe), std::ptr::from_ref(count).cast())
        }
        .unwrap();
    }
    let mut lifecycle = OwnedLifecycle::new().unwrap();
    let state = lifecycle.start(Driver::Warp, budget()).unwrap();
    let extent = layout(2, 2);
    let generation = lifecycle.configure(state, extent, &[]).unwrap();
    let end = lifecycle
        .with_generation(generation, |lease| {
            let off = plans(extent)
                .into_iter()
                .filter(|plan| plan.id() == OFF)
                .collect();
            unsafe {
                lease.with_graph(off, &[], OFF, |g| {
                    monitor(g.device(), &DEVICE);
                    monitor(g.original_texture(), &ORIGINAL_TEXTURE);
                    produce(g, 0, [1.0, 0.0, 0.0, 1.0]);
                    let (device, context) = (g.device().clone(), g.context().clone());
                    g.run_frame(0, RenderChoice::Off, |receipt| {
                        pixels(
                            &device,
                            &context,
                            receipt.exports().next().unwrap().texture(),
                            [255, 0, 0, 255],
                        );
                    })
                    .unwrap();
                    // Explicit test-only own submission after readback. The production
                    // lifecycle never clears/flushes unrelated context state.
                    context.Flush();
                })
            }
            .unwrap()
        })
        .unwrap();
    assert_eq!(end.retired_arena.native_refs, 0);
    assert_eq!(DEVICE.load(Ordering::SeqCst), 0);
    lifecycle.suspend_device(end.next_state.unwrap()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while [
        DEVICE.load(Ordering::SeqCst),
        ORIGINAL_TEXTURE.load(Ordering::SeqCst),
    ] != [1, 1]
    {
        assert!(Instant::now() < deadline, "actual notifier release missing");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn actual_caught_nested_producer_and_consumer_unwind_revoke_generation_and_device() {
    use std::{
        cell::Cell,
        panic::{AssertUnwindSafe, catch_unwind},
    };
    let mut lifecycle = OwnedLifecycle::new().unwrap();
    let a = layout(4, 3);
    let mut last_device_generation = 0;
    for producer_panics in [true, false] {
        let start = lifecycle.start(Driver::Warp, budget()).unwrap();
        assert!(start.device_generation() > last_device_generation);
        last_device_generation = start.device_generation();
        let generation = lifecycle.configure(start, a, &[output_desc(a)]).unwrap();
        let actually_called = Cell::new(false);
        let later_called = Cell::new(false);
        let ended = lifecycle.with_generation(generation, |lease| {
            let result = graph_result(lease, |g| {
                let unwind = if producer_panics {
                    // Real own native partial work, including a binding the
                    // trusted producer never got a chance to release.
                    catch_unwind(AssertUnwindSafe(|| {
                        let _ = unsafe { g.produce_original(1, |context, original| -> Result<(), ()> {
                            actually_called.set(true);
                            context.ClearRenderTargetView(original, &[1., 0., 0., 1.]);
                            context.OMSetRenderTargets(Some(&[Some(original.clone())]), None::<&ID3D11DepthStencilView>);
                            panic!("actual producer callback unwind");
                        }) };
                    }))
                } else {
                    produce(g, 1, [1., 0., 0., 1.]);
                    let bind = [ArenaBinding { id: OUTPUT, ticket: g.effect_ticket(0).unwrap() }];
                    let (device, context) = (g.device().clone(), g.context().clone());
                    catch_unwind(AssertUnwindSafe(|| {
                        let _ = unsafe { g.run_frame(1, RenderChoice::On { plan: ON, bindings: &bind }, |receipt| {
                            actually_called.set(true);
                            pixels(&device, &context, receipt.exports().next().unwrap().texture(), [0, 255, 0, 255]);
                            panic!("actual consumer callback unwind after native graph draw");
                        }) };
                    }))
                };
                assert!(unwind.is_err(), "caller caught inner, not outer owner callback");
                assert!(actually_called.get());
                assert_eq!(g.issued_draws(), if producer_panics { 0 } else { 1 });
                // A genuinely caught native unwind must permanently revoke the
                // framework lease even if the outer generation callback returns.
                assert!(matches!(g.effect_ticket(0), Err(LifecycleError::WorkUnwound)));
                assert!(matches!(unsafe { g.produce_original(2, |_, _| {
                    later_called.set(true);
                    Ok::<_, ()>(())
                }) }, Err(LifecycleError::WorkUnwound)));
                assert!(matches!(unsafe { g.run_frame(1, RenderChoice::Off, |_| later_called.set(true)) }, Err(LifecycleError::WorkUnwound)));
                assert!(matches!(unsafe { g.run_frame(2, RenderChoice::Off, |_| later_called.set(true)) }, Err(LifecycleError::WorkUnwound)));
                assert!(!later_called.get());
                assert_eq!(g.issued_draws(), if producer_panics { 0 } else { 1 });
            });
            assert!(matches!(result, Err(LifecycleError::WorkUnwound)));
            // Deliberately normal return; DeviceSession's outer catch does not
            // see a panic. The independent generation latch must retire it.
            true
        }).unwrap();
        assert!(ended.value);
        assert!(actually_called.get() && !later_called.get());
        assert_eq!(ended.next_state, None);
        assert_eq!(ended.fault, Some(Fault::WorkUnwound));
        assert_eq!(ended.retired_arena.native_refs, 0);
        assert_eq!(lifecycle.phase(), Phase::Faulted);
        assert!(lifecycle.state().is_none());
        assert!(matches!(
            lifecycle.with_generation(generation, |_| panic!("poisoned generation reopened")),
            Err(LifecycleError::StaleGeneration)
        ));
        assert!(matches!(
            lifecycle.check_health(generation.state()),
            Err(LifecycleError::StaleState)
        ));
    }
    let fresh = lifecycle.start(Driver::Warp, budget()).unwrap();
    assert!(fresh.device_generation() > last_device_generation);
    lifecycle.shutdown();
}

#[path = "owned_lifecycle/stress.rs"]
mod stress;

#[path = "owned_lifecycle/borrowed_color.rs"]
mod borrowed_color;
