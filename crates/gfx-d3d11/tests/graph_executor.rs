#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual owned WARP graph. Original test-only SM5 and independent native readback/state
//! getters; no game, physical GPU, GPU timing or production shader compilation claims.
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{
    graph_executor::{
        ComputeRecipe, GraphError, GraphExecutor, GraphicsRecipe, NativeBinding, PassRecipe, Source,
    },
    graph_scratch::{GraphScratchLayout, ScratchError, Writer},
    graph_storage::{GraphStorageFamily, StorageError, StorageVariant},
    pass_state::PassError,
    resources::{
        ArenaError, CheckedRetireError, Configured, NativeView, OwnedResources, ResourceDesc,
        ResourceSet, TextureFormat, TextureRole, Ticket,
    },
};
use std::num::NonZeroU64;
use windows::{
    Win32::{
        Foundation::{HMODULE, RECT},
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
const W: u32 = 5;
const H: u32 = 3;
const SHAPE: Shape = Shape {
    width: W,
    height: H,
    samples: 1,
    format: Format::Rgba32Float,
    domain: Domain::SceneLinearRec709,
};
const OFF: PlanId = PlanId(0);
const COLD: PlanId = PlanId(1);
const WARM: PlanId = PlanId(2);
const HISTORY: [HistoryLink; 1] = [HistoryLink {
    key: HistoryKey(1),
    previous: ResourceId(5),
    next: ResourceId(6),
}];
const HLSL: &[u8] = include_bytes!("fixtures/graph-executor/passes.hlsl");
const fn r(id: u16, storage: Storage) -> Resource {
    Resource {
        id: ResourceId(id),
        shape: SHAPE,
        storage,
    }
}
const fn p(id: u16) -> Port {
    Port {
        id: ResourceId(id),
        expected: SHAPE,
    }
}
const DECLARATIONS: [Resource; 8] = [
    r(0, Storage::Input { backing: 10 }),
    r(1, Storage::Transient),
    r(2, Storage::Transient),
    r(3, Storage::Transient),
    r(4, Storage::Retained),
    r(5, Storage::PreviousHistory { backing: 15 }),
    r(6, Storage::NextHistory),
    r(7, Storage::ExternalOutput { backing: 17 }),
];
static P0: [Port; 1] = [p(0)];
static P1: [Port; 1] = [p(1)];
static P2: [Port; 1] = [p(2)];
static P3: [Port; 1] = [p(3)];
static P35: [Port; 2] = [p(3), p(5)];
static P467: [Port; 3] = [p(4), p(6), p(7)];
fn plan(id: PlanId) -> CheckedExecutionPlan {
    let v = |n| Variant::new(n).unwrap();
    let a = Variants::only(v(1)).union(Variants::only(v(2)));
    let passes = [
        Pass {
            id: PassId(10),
            name: "A",
            reads: &P0,
            writes: &P1,
            after: &[],
            variants: a,
        },
        Pass {
            id: PassId(20),
            name: "B",
            reads: &P1,
            writes: &P2,
            after: &[],
            variants: a,
        },
        Pass {
            id: PassId(30),
            name: "C reuses A",
            reads: &P2,
            writes: &P3,
            after: &[],
            variants: a,
        },
        Pass {
            id: PassId(40),
            name: "cold",
            reads: &P3,
            writes: &P467,
            after: &[],
            variants: Variants::only(v(1)),
        },
        Pass {
            id: PassId(41),
            name: "warm",
            reads: &P35,
            writes: &P467,
            after: &[],
            variants: Variants::only(v(2)),
        },
    ];
    let (mode, exports): (_, &[_]) = if id == OFF {
        (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &[ResourceId(0)],
        )
    } else {
        (
            Mode::Execute,
            &[ResourceId(4), ResourceId(6), ResourceId(7)],
        )
    };
    let compiled = compile(&DECLARATIONS, &passes, exports, v(id.0)).unwrap();
    CheckedExecutionPlan::new(
        id,
        mode,
        PlanSpec {
            resources: &DECLARATIONS,
            passes: &passes,
            exports,
            history: &HISTORY,
            variant: v(id.0),
        },
        &compiled,
    )
    .unwrap()
}
fn plans() -> Vec<CheckedExecutionPlan> {
    vec![plan(OFF), plan(COLD), plan(WARM)]
}
fn epoch(resource_generation: u64) -> GraphEpoch {
    GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation,
    }
}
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
    let d = d.unwrap();
    assert_eq!(unsafe { d.GetFeatureLevel() }, D3D_FEATURE_LEVEL_11_0);
    let dxgi: IDXGIDevice = d.cast().unwrap();
    let adapter: IDXGIAdapter1 = unsafe { dxgi.GetAdapter().unwrap().cast().unwrap() };
    assert_ne!(
        unsafe { adapter.GetDesc1().unwrap() }.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32,
        0
    );
    (d, c.unwrap())
}
fn shader(d: &ID3D11Device, entry: PCSTR, reads: u32, writes: u32) -> ID3D11ComputeShader {
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            HLSL.as_ptr().cast(),
            HLSL.len(),
            s!("gge-graph-executor-fixture.hlsl"),
            None,
            None::<&ID3DInclude>,
            entry,
            s!("cs_5_0"),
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
        panic!("actual graph SM5 compile {e:?} {detail:?}");
    }
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    assert!(!bytes.is_empty());
    // Independent actual FXC reflection checks the fixture's shader ABI, not a
    // hardcoded dispatch count or a manifest that could describe different DXBC.
    let mut raw = std::ptr::null_mut();
    unsafe {
        D3DReflect(
            bytes.as_ptr().cast(),
            bytes.len(),
            &ID3D11ShaderReflection::IID,
            &mut raw,
        )
        .unwrap();
    }
    assert!(!raw.is_null());
    let reflected = unsafe { ID3D11ShaderReflection::from_raw(raw) };
    let mut desc = D3D11_SHADER_DESC::default();
    unsafe {
        reflected.GetDesc(&mut desc).unwrap();
    }
    assert_eq!(desc.Version, 0x0005_0050); // cs_5_0, not a synthetic reflection description
    assert_eq!(desc.ConstantBuffers, 0);
    assert_eq!(desc.BoundResources, reads + writes);
    let (mut x, mut y, mut z) = (0, 0, 0);
    assert_eq!(
        unsafe { reflected.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
        16
    );
    assert_eq!((x, y, z), (4, 4, 1));
    let (mut srvs, mut uavs) = (0_u32, 0_u32);
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            reflected.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        assert_eq!(b.BindCount, 1);
        assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
        assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
        let (seen, max) = match b.Type {
            D3D_SIT_TEXTURE => (&mut srvs, reads),
            D3D_SIT_UAV_RWTYPED => (&mut uavs, writes),
            _ => panic!("undeclared fixture binding"),
        };
        assert!(b.BindPoint < max);
        let slot = 1u32 << b.BindPoint;
        assert_eq!(*seen & slot, 0);
        *seen |= slot;
    }
    assert_eq!(srvs, (1u32 << reads) - 1);
    assert_eq!(uavs, (1u32 << writes) - 1);
    let mut cs = None;
    unsafe {
        d.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut cs))
            .unwrap()
    };
    cs.unwrap()
}
struct Shaders {
    add: ID3D11ComputeShader,
    cold: ID3D11ComputeShader,
    warm: ID3D11ComputeShader,
    host: ID3D11ComputeShader,
}
impl Shaders {
    fn new(d: &ID3D11Device) -> Self {
        Self {
            add: shader(d, s!("CSAdd"), 1, 1),
            cold: shader(d, s!("CSCold"), 1, 3),
            warm: shader(d, s!("CSWarm"), 2, 3),
            host: shader(d, s!("CSHostSentinel"), 0, 1),
        }
    }
    fn recipes(&self) -> Vec<ComputeRecipe<'_>> {
        let mut out = Vec::new();
        for id in [COLD, WARM] {
            for pass in [10, 20, 30, if id == COLD { 40 } else { 41 }] {
                out.push(ComputeRecipe {
                    plan: id,
                    pass: PassId(pass),
                    shader: match pass {
                        40 => &self.cold,
                        41 => &self.warm,
                        _ => &self.add,
                    },
                    classes: &[],
                    constants: &[],
                    samplers: &[],
                    threads: [4, 4],
                });
            }
        }
        out
    }
}
fn identity<T: Interface>(v: &T) -> usize {
    v.cast::<IUnknown>().unwrap().as_raw() as usize
}
struct Tex {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    uav: ID3D11UnorderedAccessView,
    rtv: ID3D11RenderTargetView,
}
fn texture(d: &ID3D11Device) -> Tex {
    let (mut t, mut srv, mut uav, mut rtv) = (None, None, None, None);
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: W,
                Height: H,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE
                    | D3D11_BIND_UNORDERED_ACCESS
                    | D3D11_BIND_RENDER_TARGET)
                    .0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut t),
        )
        .unwrap();
    }
    let t = t.unwrap();
    unsafe {
        d.CreateShaderResourceView(&t, None, Some(&mut srv))
            .unwrap();
        d.CreateUnorderedAccessView(&t, None, Some(&mut uav))
            .unwrap();
        d.CreateRenderTargetView(&t, None, Some(&mut rtv)).unwrap();
    }
    Tex {
        texture: t,
        srv: srv.unwrap(),
        uav: uav.unwrap(),
        rtv: rtv.unwrap(),
    }
}
fn upload(c: &ID3D11DeviceContext, t: &Tex, pixels: &[[f32; 4]]) {
    assert_eq!(pixels.len(), (W * H) as usize);
    unsafe { c.UpdateSubresource(&t.texture, 0, None, pixels.as_ptr().cast(), W * 16, 0) };
}
fn read(d: &ID3D11Device, c: &ID3D11DeviceContext, source: &ID3D11Texture2D) -> Vec<[f32; 4]> {
    read_extent(d, c, source, [W, H])
}
fn read_extent(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    source: &ID3D11Texture2D,
    [w, h]: [u32; 2],
) -> Vec<[f32; 4]> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { source.GetDesc(&mut desc) };
    assert_eq!(
        (desc.Width, desc.Height, desc.Format),
        (w, h, DXGI_FORMAT_R32G32B32A32_FLOAT)
    );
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
        .unwrap()
    };
    let staging = staging.unwrap();
    unsafe { c.CopyResource(&staging, source) };
    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe { c.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap() };
    struct Unmap<'a> {
        ctx: &'a ID3D11DeviceContext,
        tex: &'a ID3D11Texture2D,
    }
    impl Drop for Unmap<'_> {
        fn drop(&mut self) {
            unsafe { self.ctx.Unmap(self.tex, 0) }
        }
    }
    let _unmap = Unmap {
        ctx: c,
        tex: &staging,
    };
    assert!(!m.pData.is_null() && m.RowPitch >= w * 16);
    let mut result = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        let bytes = unsafe {
            std::slice::from_raw_parts(
                m.pData.cast::<u8>().add((y * m.RowPitch) as usize),
                (w * 16) as usize,
            )
        };
        for px in bytes.as_chunks::<16>().0 {
            result.push(std::array::from_fn(|i| {
                f32::from_le_bytes(px[i * 4..(i + 1) * 4].try_into().unwrap())
            }));
        }
    }
    result
}
fn pixels(offset: f32) -> Vec<[f32; 4]> {
    (0..W * H)
        .map(|i| {
            [
                i as f32 + offset,
                (i % W) as f32 + 2. * offset,
                (i / W) as f32 + 3. * offset,
                1.,
            ]
        })
        .collect()
}
fn plus(pixels: &[[f32; 4]], delta: [f32; 4]) -> Vec<[f32; 4]> {
    pixels
        .iter()
        .map(|p| std::array::from_fn(|k| p[k] + delta[k]))
        .collect()
}
fn sum(a: &[[f32; 4]], b: &[[f32; 4]]) -> Vec<[f32; 4]> {
    a.iter()
        .zip(b)
        .map(|(a, b)| [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3]])
        .collect()
}
fn arena(d: &ID3D11Device) -> (OwnedResources, ResourceSet, [Ticket; 6]) {
    let mut a = unsafe { OwnedResources::new(d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let desc = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let Configured::Allocated(set) = a.configure(&[desc; 6]).unwrap() else {
        panic!()
    };
    let tickets = std::array::from_fn(|i| a.ticket(set, i).unwrap());
    (a, set, tickets)
}
fn arena_texture(
    a: &OwnedResources,
    t: Ticket,
) -> (
    &ID3D11Texture2D,
    &ID3D11ShaderResourceView,
    &ID3D11UnorderedAccessView,
) {
    let NativeView::Texture {
        texture,
        srv,
        uav: Some(uav),
        ..
    } = a.view(t).unwrap().native
    else {
        panic!()
    };
    (texture, srv, uav)
}
fn bindings<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    input: &'a Tex,
    external: &'a Tex,
    tickets: Option<&[Ticket; 6]>,
    history_indices: [usize; 2],
) -> Vec<NativeBinding<'a>> {
    let [previous, next] = history_indices;
    plan.resources()
        .iter()
        .map(|planned| {
            let r = planned.resource;
            let (declared_backing, source) = match r.storage {
                Storage::Input { backing } => (
                    Some(backing),
                    Source::Input {
                        texture: &input.texture,
                        srv: &input.srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                ),
                Storage::ExternalOutput { backing } => (
                    Some(backing),
                    Source::ExternalOutput {
                        texture: &external.texture,
                        srv: &external.srv,
                        uav: &external.uav,
                        epoch,
                    },
                ),
                Storage::Transient => (
                    None,
                    Source::Arena {
                        ticket: tickets.unwrap()[planned.transient_slot.unwrap() as usize],
                    },
                ),
                Storage::Retained => (
                    None,
                    Source::Arena {
                        ticket: tickets.unwrap()[2],
                    },
                ),
                Storage::PreviousHistory { backing } => (
                    Some(backing),
                    Source::Arena {
                        ticket: tickets.unwrap()[previous],
                    },
                ),
                Storage::NextHistory => (
                    None,
                    Source::Arena {
                        ticket: tickets.unwrap()[next],
                    },
                ),
            };
            NativeBinding {
                id: r.id,
                declared_backing,
                source,
            }
        })
        .collect()
}
fn binding_mut<'b, 'a>(
    bindings: &'b mut [NativeBinding<'a>],
    id: u16,
) -> &'b mut NativeBinding<'a> {
    bindings
        .iter_mut()
        .find(|r| r.id == ResourceId(id))
        .unwrap()
}
#[derive(Debug, Eq, PartialEq)]
struct State {
    shader: usize,
    srvs: [usize; 2],
    uavs: [usize; 3],
    high_ps: usize,
}
fn state(c: &ID3D11DeviceContext) -> State {
    let (mut shader, mut srvs, mut uavs, mut high) =
        (None, [None, None], [None, None, None], [None]);
    unsafe {
        c.CSGetShader(&mut shader, None, None);
        c.CSGetShaderResources(0, Some(&mut srvs));
        c.CSGetUnorderedAccessViews(0, Some(&mut uavs));
        c.PSGetShaderResources(127, Some(&mut high));
    }
    let opt = |s: Option<&ID3D11ShaderResourceView>| s.map_or(0, identity);
    State {
        shader: shader.as_ref().map_or(0, identity),
        srvs: srvs.each_ref().map(|r| opt(r.as_ref())),
        uavs: uavs.each_ref().map(|r| r.as_ref().map_or(0, identity)),
        high_ps: opt(high[0].as_ref()),
    }
}
fn bind_sentinel(c: &ID3D11DeviceContext, shaders: &Shaders, src: &Tex, out: &Tex) {
    unsafe {
        c.CSSetShader(&shaders.host, None);
        c.CSSetShaderResources(0, Some(&[Some(src.srv.clone())]));
        c.CSSetUnorderedAccessViews(0, 1, Some([Some(out.uav.clone())].as_ptr()), None);
    }
}

#[test]
fn actual_owned_graph_cold_warm_off_native_pixels_history_and_state() {
    let (d, c) = device();
    let shaders = Shaders::new(&d);
    let recipes = shaders.recipes();
    let input = texture(&d);
    let external = texture(&d);
    let host_read = texture(&d);
    let host_write = texture(&d);
    // Independent host state and pixels. A graph callback must not execute the old CS.
    let original_host = pixels(70.);
    upload(&c, &host_write, &original_host);
    bind_sentinel(&c, &shaders, &host_read, &host_write);
    let state_before = state(&c);
    let initial = pixels(0.);
    upload(&c, &input, &initial);
    // OFF-only session does not need or create a graph arena at all.
    let mut off = unsafe { GraphExecutor::attach(&c, epoch(1), vec![plan(OFF)], &[]).unwrap() };
    let off_bindings = bindings(
        off.plan(OFF).unwrap(),
        epoch(1),
        0,
        &input,
        &external,
        None,
        [0, 0],
    );
    let receipt = unsafe {
        off.execute_frame(OFF, epoch(1), 0, None, &off_bindings)
            .unwrap()
    };
    assert!(receipt.logical().bypass());
    let original = receipt.exports().next().unwrap();
    assert_eq!(identity(original.texture()), identity(&input.texture));
    assert_eq!(read(&d, &c, original.texture()), initial);
    assert_eq!(off.issued_dispatches(), 0);
    assert_eq!(state(&c), state_before);
    drop(off);
    let (mut a, set, tickets) = arena(&d);
    let ep = epoch(set.generation());
    let baseline_alloc = a.stats();
    // Missing, duplicate, malformed and different-device recipe objects are setup
    // refusals. No active native scope or graph pass can be reached by them.
    assert!(matches!(
        unsafe { GraphExecutor::attach(&c, ep, plans(), &recipes[..recipes.len() - 1]) },
        Err(GraphError::InvalidRecipe(..))
    ));
    let mut duplicate = recipes.clone();
    duplicate.push(recipes[0]);
    assert!(matches!(
        unsafe { GraphExecutor::attach(&c, ep, plans(), &duplicate) },
        Err(GraphError::InvalidRecipe(..))
    ));
    let mut bad_recipe = recipes.clone();
    bad_recipe[0].threads = [0, 4];
    assert!(matches!(
        unsafe { GraphExecutor::attach(&c, ep, plans(), &bad_recipe) },
        Err(GraphError::InvalidRecipe(..))
    ));
    let (other_device, _) = device();
    let other_shader = shader(&other_device, s!("CSAdd"), 1, 1);
    bad_recipe = recipes.clone();
    bad_recipe[0].shader = &other_shader;
    assert!(matches!(
        unsafe { GraphExecutor::attach(&c, ep, plans(), &bad_recipe) },
        Err(GraphError::InvalidRecipe(..))
    ));
    assert_eq!(state(&c), state_before);
    let mut graph = unsafe { GraphExecutor::attach(&c, ep, plans(), &recipes).unwrap() };
    let cold = bindings(
        graph.plan(COLD).unwrap(),
        ep,
        0,
        &input,
        &external,
        Some(&tickets),
        [4, 3],
    );
    for (producer_epoch, producer_submission) in [
        (
            GraphEpoch {
                resource_generation: ep.resource_generation + 1,
                ..ep
            },
            0,
        ),
        (ep, 1),
    ] {
        let mut bad = cold.clone();
        binding_mut(&mut bad, 0).source = Source::Input {
            texture: &input.texture,
            srv: &input.srv,
            producer_epoch,
            producer_submission,
        };
        assert!(matches!(
            unsafe { graph.execute_frame(COLD, ep, 0, Some(&a), &bad) },
            Err(GraphError::ForeignEpoch(ResourceId(0)))
        ));
    }
    let mut bad = cold.clone();
    binding_mut(&mut bad, 0).declared_backing = Some(999);
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, ep, 0, Some(&a), &bad) },
        Err(GraphError::Logical(ExecutionError::BindingMismatch(
            ResourceId(0)
        )))
    ));
    let bad_view = texture(&d);
    let mut bad = cold.clone();
    binding_mut(&mut bad, 0).source = Source::Input {
        texture: &input.texture,
        srv: &bad_view.srv,
        producer_epoch: ep,
        producer_submission: 0,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, ep, 0, Some(&a), &bad) },
        Err(GraphError::NativeView(ResourceId(0)))
    ));
    let mut bad = cold.clone();
    binding_mut(&mut bad, 7).source = Source::ExternalOutput {
        texture: &input.texture,
        srv: &input.srv,
        uav: &input.uav,
        epoch: ep,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, ep, 0, Some(&a), &bad) },
        Err(GraphError::Logical(ExecutionError::Aliased(..)))
    ));
    let (foreign_device, _) = device();
    let foreign = texture(&foreign_device);
    let mut bad = cold.clone();
    binding_mut(&mut bad, 0).source = Source::Input {
        texture: &foreign.texture,
        srv: &foreign.srv,
        producer_epoch: ep,
        producer_submission: 0,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, ep, 0, Some(&a), &bad) },
        Err(GraphError::ForeignDevice(ResourceId(0)))
    ));
    let mut bad = cold.clone();
    binding_mut(&mut bad, 3).source = Source::Arena { ticket: tickets[5] };
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, ep, 0, Some(&a), &bad) },
        Err(GraphError::Logical(ExecutionError::ScratchIdentity(..)))
    ));
    assert_eq!(graph.issued_dispatches(), 0);
    assert_eq!(state(&c), state_before);
    let c0 = plus(&initial, [3., 6., 9., 0.]);
    let h0 = plus(&c0, [0., 20., 0., 0.]);
    let receipt = unsafe { graph.execute_frame(COLD, ep, 0, Some(&a), &cold).unwrap() };
    let exports: Vec<_> = receipt
        .exports()
        .map(|e| {
            (
                e.receipt().binding().id,
                identity(e.texture()),
                read(&d, &c, e.texture()),
            )
        })
        .collect();
    assert_eq!(
        exports,
        [
            (
                ResourceId(4),
                identity(arena_texture(&a, tickets[2]).0),
                plus(&c0, [10., 0., 0., 0.])
            ),
            (
                ResourceId(6),
                identity(arena_texture(&a, tickets[3]).0),
                h0.clone()
            ),
            (
                ResourceId(7),
                identity(&external.texture),
                plus(&c0, [0., 0., 30., 0.])
            )
        ]
    );
    assert_eq!(read(&d, &c, arena_texture(&a, tickets[0]).0), c0);
    assert_eq!(graph.issued_dispatches(), 4);
    assert_eq!(state(&c), state_before);
    assert_eq!(a.stats(), baseline_alloc);
    // Same physical arena, ping-pong previous and next. A foreign same-generation arena and wrong history backing both refuse.
    let source1 = pixels(2.);
    upload(&c, &input, &source1);
    let warm = bindings(
        graph.plan(WARM).unwrap(),
        ep,
        1,
        &input,
        &external,
        Some(&tickets),
        [3, 4],
    );
    let (a2, _s2, t2) = arena(&d);
    let foreign_rows = bindings(
        graph.plan(WARM).unwrap(),
        ep,
        1,
        &input,
        &external,
        Some(&t2),
        [3, 4],
    );
    assert!(matches!(
        unsafe { graph.execute_frame(WARM, ep, 1, Some(&a2), &foreign_rows) },
        Err(GraphError::ForeignArena)
    ));
    let mut bad = warm.clone();
    binding_mut(&mut bad, 5).source = Source::Arena { ticket: t2[3] };
    assert!(matches!(
        unsafe { graph.execute_frame(WARM, ep, 1, Some(&a), &bad) },
        Err(GraphError::Arena(ArenaError::ForeignTicket))
    ));
    let mut bad = warm.clone();
    binding_mut(&mut bad, 5).source = Source::Arena { ticket: tickets[5] };
    assert!(matches!(
        unsafe { graph.execute_frame(WARM, ep, 1, Some(&a), &bad) },
        Err(GraphError::Logical(ExecutionError::HistoryMismatch(
            HistoryKey(1)
        )))
    ));
    let mut bad = warm.clone();
    binding_mut(&mut bad, 5).source = Source::Arena { ticket: tickets[4] };
    assert!(matches!(
        unsafe { graph.execute_frame(WARM, ep, 1, Some(&a), &bad) },
        Err(GraphError::Logical(ExecutionError::Aliased(..)))
    ));
    let base = sum(&plus(&source1, [3., 6., 9., 0.]), &h0);
    let h1 = plus(&base, [0., 20., 0., 0.]);
    let out1 = plus(&base, [0., 0., 30., 0.]);
    let receipt = unsafe { graph.execute_frame(WARM, ep, 1, Some(&a), &warm).unwrap() };
    let exports: Vec<_> = receipt
        .exports()
        .map(|e| {
            (
                e.receipt().binding().id,
                identity(e.texture()),
                read(&d, &c, e.texture()),
            )
        })
        .collect();
    assert_eq!(
        exports,
        [
            (
                ResourceId(4),
                identity(arena_texture(&a, tickets[2]).0),
                plus(&base, [10., 0., 0., 0.])
            ),
            (ResourceId(6), identity(arena_texture(&a, tickets[4]).0), h1),
            (ResourceId(7), identity(&external.texture), out1.clone())
        ]
    );
    assert_eq!(read(&d, &c, arena_texture(&a, tickets[3]).0), h0);
    assert_eq!(graph.issued_dispatches(), 8);
    let source2 = pixels(4.);
    upload(&c, &input, &source2);
    let off = bindings(
        graph.plan(OFF).unwrap(),
        ep,
        2,
        &input,
        &external,
        None,
        [0, 0],
    );
    let receipt = unsafe { graph.execute_frame(OFF, ep, 2, None, &off).unwrap() };
    assert!(receipt.logical().bypass());
    let orig = receipt.exports().next().unwrap();
    assert_eq!(identity(orig.texture()), identity(&input.texture));
    assert_eq!(read(&d, &c, orig.texture()), source2);
    assert_eq!(read(&d, &c, &external.texture), out1);
    assert_eq!(graph.issued_dispatches(), 8);
    let warm = bindings(
        graph.plan(WARM).unwrap(),
        ep,
        3,
        &input,
        &external,
        Some(&tickets),
        [4, 3],
    );
    assert!(matches!(
        unsafe { graph.execute_frame(WARM, ep, 3, Some(&a), &warm) },
        Err(GraphError::Logical(ExecutionError::HistoryUnavailable(
            HistoryKey(1)
        )))
    ));
    assert_eq!(state(&c), state_before);
    unsafe {
        c.CSSetUnorderedAccessViews(0, 1, Some([None].as_ptr()), None);
    }
    assert_eq!(read(&d, &c, &host_write.texture), original_host);
    assert_eq!(a.stats(), baseline_alloc);
    // Actual reconfigure/retirement creates a new native generation; neither a
    // new epoch nor old ticket may be retargeted through the previous graph.
    let Configured::Allocated(new_set) = a
        .configure(
            &[ResourceDesc::Texture {
                width: W + 1,
                height: H,
                format: TextureFormat::Rgba32Float,
                role: TextureRole::Storage,
            }; 6],
        )
        .unwrap()
    else {
        panic!()
    };
    assert!(matches!(a.view(tickets[0]), Err(ArenaError::StaleTicket)));
    let old = bindings(
        graph.plan(COLD).unwrap(),
        ep,
        4,
        &input,
        &external,
        Some(&tickets),
        [4, 3],
    );
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, ep, 4, Some(&a), &old) },
        Err(GraphError::ForeignArena)
    ));
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, epoch(new_set.generation()), 4, Some(&a), &old) },
        Err(GraphError::Logical(ExecutionError::ForeignEpoch))
    ));
    assert_eq!(graph.issued_dispatches(), 8);
}

#[test]
fn actual_partial_graph_guard_refusal_poison_no_export_or_history() {
    let (d, c) = device();
    let shaders = Shaders::new(&d);
    let recipes = shaders.recipes();
    let (a, set, tickets) = arena(&d);
    let ep = epoch(set.generation());
    let input = texture(&d);
    let external = texture(&d);
    let source = pixels(1.);
    upload(&c, &input, &source);
    let old_external = pixels(80.);
    upload(&c, &external, &old_external);
    let (b, srv, uav) = arena_texture(&a, tickets[1]);
    let sentinel = [51., 52., 53., 1.];
    unsafe {
        c.ClearUnorderedAccessViewFloat(uav, &sentinel);
        c.PSSetShaderResources(127, Some(&[Some(srv.clone())]));
    }
    let before = state(&c);
    let mut graph = unsafe { GraphExecutor::attach(&c, ep, plans(), &recipes).unwrap() };
    let rows = bindings(
        graph.plan(COLD).unwrap(),
        ep,
        0,
        &input,
        &external,
        Some(&tickets),
        [4, 3],
    );
    // Pass A can execute. Pass B would implicitly unbind the host's high SRV,
    // so the actual guard refuses it before writing B. A partial graph cannot finish.
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, ep, 0, Some(&a), &rows) },
        Err(GraphError::Guard(PassError::Aliased))
    ));
    assert_eq!(graph.issued_dispatches(), 1);
    assert_eq!(state(&c), before);
    unsafe {
        c.PSSetShaderResources(127, Some(&[None]));
    }
    assert_eq!(
        read(&d, &c, arena_texture(&a, tickets[0]).0),
        plus(&source, [1., 2., 3., 0.])
    );
    assert_eq!(read(&d, &c, b), vec![sentinel; (W * H) as usize]);
    assert_eq!(read(&d, &c, &external.texture), old_external);
    let next = bindings(
        graph.plan(COLD).unwrap(),
        ep,
        1,
        &input,
        &external,
        Some(&tickets),
        [4, 3],
    );
    assert!(matches!(
        unsafe { graph.execute_frame(COLD, ep, 1, Some(&a), &next) },
        Err(GraphError::Logical(ExecutionError::Poisoned))
    ));
    assert_eq!(graph.issued_dispatches(), 1);
}

#[test]
fn actual_depth_family_read_and_unsupported_depth_write_or_msaa_refuse() {
    let (d, c) = device();
    let mut arena = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena
        .configure(&[
            ResourceDesc::Depth {
                width: W,
                height: H,
                format: gge_gfx_d3d11::resources::DepthFormat::D32Float,
            },
            ResourceDesc::Texture {
                width: W,
                height: H,
                format: TextureFormat::Rgba32Float,
                role: TextureRole::Storage,
            },
        ])
        .unwrap()
    else {
        panic!()
    };
    let depth = arena.ticket(set, 0).unwrap();
    let target = arena.ticket(set, 1).unwrap();
    let NativeView::Depth { texture, srv, dsv } = arena.view(depth).unwrap().native else {
        panic!()
    };
    unsafe { c.ClearDepthStencilView(dsv, D3D11_CLEAR_DEPTH.0, 0.25, 0) };
    let depth_shape = Shape {
        format: Format::R32DepthFamily,
        domain: Domain::DeviceDepthLess,
        ..SHAPE
    };
    let cs = shader(&d, s!("CSDepth"), 1, 1);
    let recipe = [ComputeRecipe {
        plan: COLD,
        pass: PassId(10),
        shader: &cs,
        classes: &[],
        constants: &[],
        samplers: &[],
        threads: [4, 4],
    }];
    let make_plan = |from: Shape, to: Shape| {
        let resources = [
            Resource {
                id: ResourceId(0),
                shape: from,
                storage: Storage::Input { backing: 10 },
            },
            Resource {
                id: ResourceId(1),
                shape: to,
                storage: Storage::Retained,
            },
        ];
        let reads = [Port {
            id: ResourceId(0),
            expected: from,
        }];
        let writes = [Port {
            id: ResourceId(1),
            expected: to,
        }];
        let passes = [Pass {
            id: PassId(10),
            name: "typed depth input",
            reads: &reads,
            writes: &writes,
            after: &[],
            variants: Variants::ALL,
        }];
        let exports = [ResourceId(1)];
        let variant = Variant::new(0).unwrap();
        let compiled = compile(&resources, &passes, &exports, variant).unwrap();
        CheckedExecutionPlan::new(
            COLD,
            Mode::Execute,
            PlanSpec {
                resources: &resources,
                passes: &passes,
                exports: &exports,
                history: &[],
                variant,
            },
            &compiled,
        )
        .unwrap()
    };
    let ep = epoch(set.generation());
    assert!(matches!(
        unsafe {
            GraphExecutor::attach(&c, ep, vec![make_plan(depth_shape, depth_shape)], &recipe)
        },
        Err(GraphError::UnsupportedShape(ResourceId(1)))
    ));
    assert!(matches!(
        unsafe {
            GraphExecutor::attach(
                &c,
                ep,
                vec![make_plan(
                    Shape {
                        samples: 2,
                        ..depth_shape
                    },
                    SHAPE,
                )],
                &recipe,
            )
        },
        Err(GraphError::UnsupportedShape(ResourceId(0)))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach(&c, ep, vec![make_plan(depth_shape, SHAPE)], &recipe).unwrap()
    };
    let rows: Vec<_> = graph
        .plan(COLD)
        .unwrap()
        .resources()
        .iter()
        .map(|r| match r.resource.id.0 {
            0 => NativeBinding {
                id: ResourceId(0),
                declared_backing: Some(10),
                source: Source::Input {
                    texture,
                    srv,
                    producer_epoch: ep,
                    producer_submission: 0,
                },
            },
            1 => NativeBinding {
                id: ResourceId(1),
                declared_backing: None,
                source: Source::Arena { ticket: target },
            },
            _ => panic!(),
        })
        .collect();
    let receipt = unsafe {
        graph
            .execute_frame(COLD, ep, 0, Some(&arena), &rows)
            .unwrap()
    };
    assert_eq!(
        read(&d, &c, receipt.exports().next().unwrap().texture()),
        vec![[0.25, 0.25, 0.25, 1.]; (W * H) as usize]
    );
    assert_eq!(graph.issued_dispatches(), 1);
}

// Mixed fixture compiles and independently reflects actual VS/PS test-only
// bytecode. Graphics output signatures must match declared typed RTV/DSV roles.
fn graphics_code(
    entry: PCSTR,
    target: PCSTR,
    version: u32,
    srvs: u32,
    colors: u32,
    depth: bool,
) -> Vec<u8> {
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            HLSL.as_ptr().cast(),
            HLSL.len(),
            s!("gge-graph-executor-fixture.hlsl"),
            None,
            None::<&ID3DInclude>,
            entry,
            target,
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
        panic!("actual mixed graphics SM5 compile {e:?} {detail:?}");
    }
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    let mut raw = std::ptr::null_mut();
    unsafe {
        D3DReflect(
            bytes.as_ptr().cast(),
            bytes.len(),
            &ID3D11ShaderReflection::IID,
            &mut raw,
        )
        .unwrap()
    };
    assert!(!raw.is_null());
    let reflection = unsafe { ID3D11ShaderReflection::from_raw(raw) };
    let mut desc = D3D11_SHADER_DESC::default();
    unsafe { reflection.GetDesc(&mut desc).unwrap() };
    assert_eq!(desc.Version, version);
    assert_eq!(desc.ConstantBuffers, 0);
    assert_eq!(desc.BoundResources, srvs);
    let mut seen = 0_u32;
    for i in 0..srvs {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe { reflection.GetResourceBindingDesc(i, &mut b).unwrap() };
        assert_eq!(b.Type, D3D_SIT_TEXTURE);
        assert_eq!(b.Dimension, D3D_SRV_DIMENSION_TEXTURE2D);
        assert_eq!(b.ReturnType, D3D_RETURN_TYPE_FLOAT);
        assert_eq!(b.BindCount, 1);
        assert!(b.BindPoint < srvs);
        let bit = 1 << b.BindPoint;
        assert_eq!(seen & bit, 0);
        seen |= bit;
    }
    assert_eq!(seen, (1 << srvs) - 1);
    if version == 0x0001_0050 {
        assert_eq!(desc.InputParameters, 1);
        let mut input = D3D11_SIGNATURE_PARAMETER_DESC::default();
        unsafe { reflection.GetInputParameterDesc(0, &mut input).unwrap() };
        assert_eq!(input.SystemValueType, D3D_NAME_VERTEX_ID);
    } else {
        assert_eq!(desc.OutputParameters, colors + u32::from(depth));
        let mut mask = 0;
        let mut has_depth = false;
        for i in 0..desc.OutputParameters {
            let mut output = D3D11_SIGNATURE_PARAMETER_DESC::default();
            unsafe { reflection.GetOutputParameterDesc(i, &mut output).unwrap() };
            assert_eq!(output.ComponentType, D3D_REGISTER_COMPONENT_FLOAT32);
            match output.SystemValueType {
                D3D_NAME_TARGET => {
                    assert!(output.SemanticIndex < colors);
                    let bit = 1 << output.SemanticIndex;
                    assert_eq!(mask & bit, 0);
                    mask |= bit;
                    assert_eq!(output.Mask, 15);
                }
                D3D_NAME_DEPTH => {
                    assert!(!has_depth && depth);
                    has_depth = true;
                    assert_eq!(output.Mask, 1);
                }
                _ => panic!("unexpected graphics output"),
            }
        }
        assert_eq!(mask, (1 << colors) - 1);
        assert_eq!(has_depth, depth);
    }
    bytes.to_vec()
}
struct MixedShaders {
    stamp: ID3D11VertexShader,
    full: ID3D11VertexShader,
    color_depth: ID3D11PixelShader,
    depth_mix: ID3D11PixelShader,
    combine: ID3D11ComputeShader,
}
impl MixedShaders {
    fn new(d: &ID3D11Device) -> Self {
        let vertex = |entry, srvs| {
            let bytes = graphics_code(entry, s!("vs_5_0"), 0x0001_0050, srvs, 0, false);
            let mut vs = None;
            unsafe {
                d.CreateVertexShader(&bytes, None::<&ID3D11ClassLinkage>, Some(&mut vs))
                    .unwrap()
            };
            vs.unwrap()
        };
        let pixel = |entry, srvs, colors, depth| {
            let bytes = graphics_code(entry, s!("ps_5_0"), 0x0000_0050, srvs, colors, depth);
            let mut ps = None;
            unsafe {
                d.CreatePixelShader(&bytes, None::<&ID3D11ClassLinkage>, Some(&mut ps))
                    .unwrap()
            };
            ps.unwrap()
        };
        Self {
            stamp: vertex(s!("VSStamp"), 1),
            full: vertex(s!("VSFull"), 0),
            color_depth: pixel(s!("PSColorDepth"), 1, 1, true),
            depth_mix: pixel(s!("PSDepthMix"), 2, 2, false),
            combine: shader(d, s!("CSCombine"), 2, 1),
        }
    }
}
const MIXED: PlanId = PlanId(3);
const MIXED_ALT: PlanId = PlanId(4);
const DEPTH_SHAPE: Shape = Shape {
    format: Format::R32DepthFamily,
    domain: Domain::DeviceDepthLess,
    ..SHAPE
};
fn mixed_plan(id: PlanId) -> CheckedExecutionPlan {
    mixed_plan_with_scratch_depth(id, false)
}
fn mixed_plan_with_scratch_depth(id: PlanId, scratch_depth: bool) -> CheckedExecutionPlan {
    let v = Variant::new(if id == OFF {
        0
    } else if id == MIXED_ALT {
        2
    } else {
        1
    })
    .unwrap();
    let full = Variants::only(Variant::new(1).unwrap());
    let run = full.union(Variants::only(Variant::new(2).unwrap()));
    let resources = [
        r(0, Storage::Input { backing: 20 }),
        r(1, Storage::Input { backing: 21 }),
        r(2, Storage::Transient),
        r(3, Storage::Transient),
        Resource {
            id: ResourceId(4),
            shape: DEPTH_SHAPE,
            storage: if scratch_depth {
                Storage::Transient
            } else {
                Storage::Retained
            },
        },
        r(5, Storage::Transient),
        r(6, Storage::ExternalOutput { backing: 26 }),
        r(7, Storage::ExternalOutput { backing: 27 }),
    ];
    let depth = Port {
        id: ResourceId(4),
        expected: DEPTH_SHAPE,
    };
    let in0 = [p(0)];
    let a = [p(2)];
    let stamp_and_a = [p(1), p(2)];
    let b_and_depth = [p(3), depth];
    let c_and_color = [p(5), p(7)];
    let b_and_dsv = [p(3), depth];
    let c_and_external = [p(5), p(7)];
    let final_out = [p(6)];
    let passes = [
        Pass {
            id: PassId(10),
            name: "compute A",
            reads: &in0,
            writes: &a,
            after: &[],
            variants: run,
        },
        Pass {
            id: PassId(20),
            name: "fullscreen color + D32",
            reads: &stamp_and_a,
            writes: &b_and_dsv,
            after: &[],
            variants: run,
        },
        Pass {
            id: PassId(30),
            name: "fullscreen depth sampled + dual RTV",
            reads: &b_and_depth,
            writes: &c_and_external,
            after: &[],
            variants: run,
        },
        Pass {
            id: PassId(40),
            name: "compute compose",
            reads: &c_and_color,
            writes: &final_out,
            after: &[],
            variants: full,
        },
    ];
    let active_out = [ResourceId(4), ResourceId(6), ResourceId(7)];
    let bypass_out = [ResourceId(0)];
    let scratch_depth_out = [ResourceId(6), ResourceId(7)];
    let alternate_out = [ResourceId(4), ResourceId(7)];
    let alternate_scratch_depth_out = [ResourceId(7)];
    let (mode, exports): (_, &[_]) = if id == OFF {
        (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &bypass_out,
        )
    } else if id == MIXED_ALT {
        (
            Mode::Execute,
            if scratch_depth {
                &alternate_scratch_depth_out[..]
            } else {
                &alternate_out[..]
            },
        )
    } else {
        (
            Mode::Execute,
            if scratch_depth {
                &scratch_depth_out[..]
            } else {
                &active_out[..]
            },
        )
    };
    let compiled = compile(&resources, &passes, exports, v).unwrap();
    CheckedExecutionPlan::new(
        id,
        mode,
        PlanSpec {
            resources: &resources,
            passes: &passes,
            exports,
            history: &[],
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}
#[derive(Debug, Eq, PartialEq)]
struct GraphicsStateWitness {
    vs: usize,
    ps: usize,
    vs_srv: usize,
    ps_srv: usize,
    rtv: usize,
    dsv: usize,
    viewports: Vec<[u32; 6]>,
    scissors: Vec<[i32; 4]>,
    compute: State,
}
fn graphics_state(c: &ID3D11DeviceContext) -> GraphicsStateWitness {
    let (mut vs, mut ps, mut vread, mut pread, mut rtv, mut dsv) =
        (None, None, [None], [None], [None], None);
    let mut views = [D3D11_VIEWPORT::default(); 16];
    let mut scissors = [RECT::default(); 16];
    let (mut nv, mut ns) = (16, 16);
    unsafe {
        c.VSGetShader(&mut vs, None, None);
        c.PSGetShader(&mut ps, None, None);
        c.VSGetShaderResources(0, Some(&mut vread));
        c.PSGetShaderResources(0, Some(&mut pread));
        c.OMGetRenderTargets(Some(&mut rtv), Some(&mut dsv));
        c.RSGetViewports(&mut nv, Some(views.as_mut_ptr()));
        c.RSGetScissorRects(&mut ns, Some(scissors.as_mut_ptr()));
    }
    GraphicsStateWitness {
        vs: vs.as_ref().map_or(0, identity),
        ps: ps.as_ref().map_or(0, identity),
        vs_srv: vread[0].as_ref().map_or(0, identity),
        ps_srv: pread[0].as_ref().map_or(0, identity),
        rtv: rtv[0].as_ref().map_or(0, identity),
        dsv: dsv.as_ref().map_or(0, identity),
        viewports: views[..nv as usize]
            .iter()
            .map(|v| {
                [
                    v.TopLeftX.to_bits(),
                    v.TopLeftY.to_bits(),
                    v.Width.to_bits(),
                    v.Height.to_bits(),
                    v.MinDepth.to_bits(),
                    v.MaxDepth.to_bits(),
                ]
            })
            .collect(),
        scissors: scissors[..ns as usize]
            .iter()
            .map(|r| [r.left, r.top, r.right, r.bottom])
            .collect(),
        compute: state(c),
    }
}
#[test]
fn actual_mixed_compute_fullscreen_d32_depth_and_external_color_graph() {
    let (d, c) = device();
    let shaders = Shaders::new(&d);
    let mixed = MixedShaders::new(&d);
    let compute = |pass, shader| {
        PassRecipe::Compute(ComputeRecipe {
            plan: MIXED,
            pass: PassId(pass),
            shader,
            classes: &[],
            constants: &[],
            samplers: &[],
            threads: [4, 4],
        })
    };
    let graphics = |pass, vertex, pixel, vertex_reads| {
        PassRecipe::Fullscreen(GraphicsRecipe {
            plan: MIXED,
            pass: PassId(pass),
            vertex,
            vertex_classes: &[],
            vertex_constants: &[],
            vertex_samplers: &[],
            vertex_reads,
            pixel,
            pixel_classes: &[],
            pixel_constants: &[],
            pixel_samplers: &[],
        })
    };
    let recipes = [
        compute(10, &shaders.add),
        graphics(20, &mixed.stamp, &mixed.color_depth, 1),
        graphics(30, &mixed.full, &mixed.depth_mix, 0),
        compute(40, &mixed.combine),
    ];
    let active_plan = mixed_plan(MIXED);
    let writers = [
        (PassId(10), Writer::Compute),
        (PassId(20), Writer::Fullscreen),
        (PassId(30), Writer::Fullscreen),
    ];
    let retained = [ResourceDesc::Depth {
        width: W,
        height: H,
        format: gge_gfx_d3d11::resources::DepthFormat::D32Float,
    }];
    let layout = || GraphScratchLayout::new(&active_plan, &writers, &retained).unwrap();
    // Exact writers only, no empty/Off or invalid tail allocation.
    assert!(matches!(
        GraphScratchLayout::new(&active_plan, &writers[..2], &retained),
        Err(ScratchError::WriterMap)
    ));
    assert!(matches!(
        GraphScratchLayout::new(&mixed_plan(OFF), &[], &retained),
        Err(ScratchError::NoScratch)
    ));
    assert!(matches!(
        GraphScratchLayout::new(
            &active_plan,
            &writers,
            &[ResourceDesc::Constants { bytes: 1 }]
        ),
        Err(ScratchError::Arena(ArenaError::InvalidDesc))
    ));
    let depth_plan = mixed_plan_with_scratch_depth(MIXED, true);
    assert!(
        GraphScratchLayout::new(&depth_plan, &writers, &[])
            .unwrap()
            .scratch_descriptors()
            .contains(&retained[0])
    );
    let mut wrong_depth_writer = writers;
    wrong_depth_writer[1].1 = Writer::Compute;
    assert!(matches!(
        GraphScratchLayout::new(&depth_plan, &wrong_depth_writer, &[]),
        Err(ScratchError::UnsupportedShape(DEPTH_SHAPE))
    ));
    assert_eq!(
        layout().scratch_descriptors(),
        [
            ResourceDesc::Texture {
                width: W,
                height: H,
                format: TextureFormat::Rgba32Float,
                role: TextureRole::ColorStorage,
            },
            ResourceDesc::Texture {
                width: W,
                height: H,
                format: TextureFormat::Rgba32Float,
                role: TextureRole::Color,
            },
        ]
    );
    let logical = u64::from(W * H) * (16 * 2 + 4);
    assert_eq!(layout().logical_bytes(), logical);
    assert!(matches!(
        unsafe { layout().allocate(&d, NonZeroU64::new(logical - 1).unwrap()) },
        Err(ScratchError::Arena(ArenaError::OverBudget))
    ));
    // Keep the original single-plan native allocation/ticket/retirement
    // witness. It remains usable independently of the new unified family.
    {
        let mut single =
            unsafe { layout().allocate(&d, NonZeroU64::new(logical).unwrap()) }.unwrap();
        let a = single.scratch_ticket(&active_plan, ResourceId(2)).unwrap();
        let b = single.scratch_ticket(&active_plan, ResourceId(3)).unwrap();
        assert_eq!(
            single.scratch_ticket(&active_plan, ResourceId(5)).unwrap(),
            a
        );
        assert_ne!(a, b);
        assert!(matches!(
            single.scratch_ticket(&depth_plan, ResourceId(2)),
            Err(ScratchError::WrongPlan)
        ));
        assert!(matches!(
            single
                .arena()
                .view(single.extra_ticket(0).unwrap())
                .unwrap()
                .native,
            NativeView::Depth { .. }
        ));
        assert_eq!(
            (
                single.arena().stats().allocations,
                single.arena().stats().logical_bytes
            ),
            (3, logical)
        );
        single.check_health().unwrap();
        single.retire();
        assert!(matches!(
            single.scratch_ticket(&active_plan, ResourceId(2)),
            Err(ScratchError::Arena(ArenaError::StaleTicket))
        ));
        assert_eq!(single.arena().stats().allocations, 0);
    }
    let off_plan = mixed_plan(OFF);
    let alternate_plan = mixed_plan(MIXED_ALT);
    let variants = [
        StorageVariant {
            plan: &off_plan,
            writers: &[],
        },
        StorageVariant {
            plan: &active_plan,
            writers: &writers,
        },
        StorageVariant {
            plan: &alternate_plan,
            writers: &writers,
        },
    ];
    let family = || GraphStorageFamily::new(&variants, &[]).unwrap();
    // Two equivalent descriptor occurrences in one checked variant remain
    // separate slots, even though each may later be shared across variants.
    let homogeneous = plan(COLD);
    let homogeneous_writers = [
        (PassId(10), Writer::Compute),
        (PassId(20), Writer::Compute),
        (PassId(30), Writer::Compute),
        (PassId(40), Writer::Compute),
    ];
    let homogeneous_storage = GraphStorageFamily::new(
        &[StorageVariant {
            plan: &homogeneous,
            writers: &homogeneous_writers,
        }],
        &[],
    )
    .unwrap();
    assert_eq!(homogeneous_storage.scratch_descriptors().len(), 2);
    assert_eq!(
        homogeneous_storage.scratch_descriptors()[0],
        homogeneous_storage.scratch_descriptors()[1]
    );
    assert_eq!(
        family().scratch_descriptors(),
        layout().scratch_descriptors()
    );
    assert_eq!(family().retained_descriptors(), retained);
    assert_eq!(family().logical_bytes(), logical);
    assert_eq!(
        GraphStorageFamily::new(&variants, &[ResourceDesc::Constants { bytes: 16 }])
            .unwrap()
            .logical_bytes(),
        logical + 16
    );
    assert!(matches!(
        unsafe { family().allocate(&d, NonZeroU64::new(logical - 1).unwrap()) },
        Err(StorageError::Arena(ArenaError::OverBudget))
    ));
    assert!(matches!(
        GraphStorageFamily::new(
            &[StorageVariant {
                plan: &off_plan,
                writers: &[]
            }],
            &retained
        ),
        Err(StorageError::NoStorage)
    ));
    assert!(matches!(
        GraphStorageFamily::new(
            &[StorageVariant {
                plan: &active_plan,
                writers: &writers[..2]
            }],
            &[]
        ),
        Err(StorageError::WriterMap)
    ));
    let alternate_conflict = mixed_plan_with_scratch_depth(MIXED_ALT, true);
    assert!(matches!(
        GraphStorageFamily::new(
            &[
                StorageVariant {
                    plan: &active_plan,
                    writers: &writers
                },
                StorageVariant {
                    plan: &alternate_conflict,
                    writers: &writers
                }
            ],
            &[]
        ),
        Err(StorageError::RoleChanged(ResourceId(4)))
    ));
    let mut storage = unsafe { family().allocate(&d, NonZeroU64::new(logical).unwrap()) }.unwrap();
    let arena = storage.arena();
    let tickets = [
        storage.scratch_ticket(&active_plan, ResourceId(2)).unwrap(),
        storage.scratch_ticket(&active_plan, ResourceId(3)).unwrap(),
        storage
            .retained_ticket(&active_plan, ResourceId(4))
            .unwrap(),
    ];
    // Both *active* variants get the very same physical scratch tickets, but
    // distinct checked slots within either variant never collapse.
    for plan in [&active_plan, &alternate_plan] {
        assert_eq!(
            storage.scratch_ticket(plan, ResourceId(2)).unwrap(),
            tickets[0]
        );
        assert_eq!(
            storage.scratch_ticket(plan, ResourceId(5)).unwrap(),
            tickets[0]
        );
        assert_eq!(
            storage.scratch_ticket(plan, ResourceId(3)).unwrap(),
            tickets[1]
        );
        assert_eq!(
            storage.retained_ticket(plan, ResourceId(4)).unwrap(),
            tickets[2]
        );
    }
    assert!(tickets[0] != tickets[1] && tickets[0] != tickets[2] && tickets[1] != tickets[2]);
    assert!(matches!(
        storage.scratch_ticket(&depth_plan, ResourceId(2)),
        Err(StorageError::WrongPlan)
    ));
    assert!(matches!(
        storage.scratch_ticket(&active_plan, ResourceId(4)),
        Err(StorageError::NotScratch(ResourceId(4)))
    ));
    assert!(matches!(
        storage.retained_ticket(&active_plan, ResourceId(2)),
        Err(StorageError::NotRetained(ResourceId(2)))
    ));
    assert!(matches!(
        storage.scratch_ticket(&off_plan, ResourceId(2)),
        Err(StorageError::NotScratch(ResourceId(2)))
    ));
    assert!(matches!(
        storage.retained_ticket(&off_plan, ResourceId(4)),
        Err(StorageError::NotRetained(ResourceId(4)))
    ));
    assert!(matches!(
        storage.extra_ticket(0),
        Err(StorageError::ExtraIndex)
    ));
    assert_eq!(
        (arena.stats().allocations, arena.stats().logical_bytes),
        (3, logical)
    );
    let ep = epoch(storage.generation());
    let input = texture(&d);
    let stamp = texture(&d);
    let external_graphics = texture(&d);
    let external_compute = texture(&d);
    let host_color = texture(&d);
    let old_srv = texture(&d);
    let host_write = texture(&d);
    let source = pixels(1.);
    let stamp_pixels = pixels(7.);
    let host_pixels = pixels(90.);
    let old_compute = pixels(70.);
    upload(&c, &input, &source);
    upload(&c, &stamp, &stamp_pixels);
    upload(&c, &host_color, &host_pixels);
    upload(&c, &host_write, &old_compute);
    bind_sentinel(&c, &shaders, &old_srv, &host_write);
    // Distinct actual old graphics host state, restored after each mixed pass.
    unsafe {
        c.VSSetShader(&mixed.stamp, None);
        c.PSSetShader(&mixed.color_depth, None);
        c.VSSetShaderResources(0, Some(&[Some(old_srv.srv.clone())]));
        c.PSSetShaderResources(0, Some(&[Some(old_srv.srv.clone())]));
        c.OMSetRenderTargets(
            Some(&[Some(host_color.rtv.clone())]),
            None::<&ID3D11DepthStencilView>,
        );
        c.RSSetViewports(Some(&[D3D11_VIEWPORT {
            TopLeftX: 1.,
            TopLeftY: 0.,
            Width: 3.,
            Height: 2.,
            MinDepth: 0.1,
            MaxDepth: 0.8,
        }]));
        c.RSSetScissorRects(Some(&[RECT {
            left: 1,
            top: 0,
            right: 4,
            bottom: 2,
        }]));
    }
    let before = graphics_state(&c);
    let stats = arena.stats();
    let mut bad = recipes;
    bad[1] = graphics(20, &mixed.stamp, &mixed.color_depth, 3);
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(&c, ep, vec![mixed_plan(OFF), mixed_plan(MIXED)], &bad)
        },
        Err(GraphError::InvalidRecipe(MIXED, PassId(20)))
    ));
    assert_eq!(graphics_state(&c), before);
    // Native recipe setup refuses unsupported ordered DSV and unequal target
    // extent combinations, even though the pure graph itself is structurally valid.
    let bad_targets = |first: Shape, second: Shape| {
        let resources = [
            r(0, Storage::Input { backing: 10 }),
            Resource {
                id: ResourceId(2),
                shape: first,
                storage: Storage::Retained,
            },
            Resource {
                id: ResourceId(3),
                shape: second,
                storage: Storage::Retained,
            },
        ];
        let reads = [p(0)];
        let writes = [
            Port {
                id: ResourceId(2),
                expected: first,
            },
            Port {
                id: ResourceId(3),
                expected: second,
            },
        ];
        let passes = [Pass {
            id: PassId(20),
            name: "deliberately invalid native output topology",
            reads: &reads,
            writes: &writes,
            after: &[],
            variants: Variants::ALL,
        }];
        let exports = [ResourceId(2), ResourceId(3)];
        let variant = Variant::new(0).unwrap();
        let compiled = compile(&resources, &passes, &exports, variant).unwrap();
        CheckedExecutionPlan::new(
            MIXED,
            Mode::Execute,
            PlanSpec {
                resources: &resources,
                passes: &passes,
                exports: &exports,
                history: &[],
                variant,
            },
            &compiled,
        )
        .unwrap()
    };
    let bad_recipe = [graphics(20, &mixed.full, &mixed.color_depth, 0)];
    for (first, second) in [
        (DEPTH_SHAPE, SHAPE),
        (DEPTH_SHAPE, DEPTH_SHAPE),
        (
            SHAPE,
            Shape {
                width: W + 1,
                ..DEPTH_SHAPE
            },
        ),
    ] {
        assert!(matches!(
            unsafe {
                GraphExecutor::attach_mixed(&c, ep, vec![bad_targets(first, second)], &bad_recipe)
            },
            Err(GraphError::InvalidRecipe(MIXED, PassId(20)))
        ));
    }
    assert_eq!(graphics_state(&c), before);
    let mut family_recipes = recipes.to_vec();
    family_recipes.extend(recipes[..3].iter().map(|r| match r {
        PassRecipe::Compute(r) => PassRecipe::Compute(ComputeRecipe {
            plan: MIXED_ALT,
            ..*r
        }),
        PassRecipe::Fullscreen(r) => PassRecipe::Fullscreen(GraphicsRecipe {
            plan: MIXED_ALT,
            ..*r
        }),
        _ => unreachable!(),
    }));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(&c, ep, storage.plans().to_vec(), &family_recipes).unwrap()
    };
    let off = [NativeBinding {
        id: ResourceId(0),
        declared_backing: Some(20),
        source: Source::Input {
            texture: &input.texture,
            srv: &input.srv,
            producer_epoch: ep,
            producer_submission: 0,
        },
    }];
    let receipt = unsafe { graph.execute_frame(OFF, ep, 0, None, &off).unwrap() };
    assert!(receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&input.texture)
    );
    assert_eq!(graph.issued_dispatches(), 0);
    assert_eq!(graph.issued_draws(), 0);
    assert_eq!(graphics_state(&c), before);
    let active = graph.plan(MIXED).unwrap();
    assert_eq!(
        active
            .resources()
            .iter()
            .find(|r| r.resource.id == ResourceId(2))
            .unwrap()
            .transient_slot,
        active
            .resources()
            .iter()
            .find(|r| r.resource.id == ResourceId(5))
            .unwrap()
            .transient_slot
    );
    let rows: Vec<_> = active
        .resources()
        .iter()
        .map(|p| {
            let id = p.resource.id;
            let (key, source) = match id.0 {
                0 => (
                    Some(20),
                    Source::Input {
                        texture: &input.texture,
                        srv: &input.srv,
                        producer_epoch: ep,
                        producer_submission: 1,
                    },
                ),
                1 => (
                    Some(21),
                    Source::Input {
                        texture: &stamp.texture,
                        srv: &stamp.srv,
                        producer_epoch: ep,
                        producer_submission: 1,
                    },
                ),
                2 | 3 | 5 => (
                    None,
                    Source::Arena {
                        ticket: storage.scratch_ticket(active, id).unwrap(),
                    },
                ),
                4 => (
                    None,
                    Source::Arena {
                        ticket: storage.retained_ticket(active, id).unwrap(),
                    },
                ),
                6 => (
                    Some(26),
                    Source::ExternalOutput {
                        texture: &external_compute.texture,
                        srv: &external_compute.srv,
                        uav: &external_compute.uav,
                        epoch: ep,
                    },
                ),
                7 => (
                    Some(27),
                    Source::ExternalColor {
                        texture: &external_graphics.texture,
                        srv: &external_graphics.srv,
                        rtv: &external_graphics.rtv,
                        epoch: ep,
                    },
                ),
                _ => panic!(),
            };
            NativeBinding {
                id,
                declared_backing: key,
                source,
            }
        })
        .collect();
    // A real UAV is not a valid external RTV role, and a real D32 ticket cannot
    // stand in for the color slot. Refusal precedes the first compute draw.
    let mut bad = rows.clone();
    binding_mut(&mut bad, 7).source = Source::ExternalOutput {
        texture: &external_graphics.texture,
        srv: &external_graphics.srv,
        uav: &external_graphics.uav,
        epoch: ep,
    };
    assert!(matches!(
        unsafe { graph.execute_frame(MIXED, ep, 1, Some(arena), &bad) },
        Err(GraphError::BindingRole(ResourceId(7)))
    ));
    let mut bad = rows.clone();
    binding_mut(&mut bad, 3).source = Source::Arena { ticket: tickets[2] };
    assert!(matches!(
        unsafe { graph.execute_frame(MIXED, ep, 1, Some(arena), &bad) },
        Err(GraphError::NativeView(ResourceId(3)) | GraphError::BindingRole(ResourceId(3)))
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
    assert_eq!(graphics_state(&c), before);
    let after_a = plus(&source, [1., 2., 3., 0.]);
    let b = plus(&after_a, [stamp_pixels[0][0], 0., 0., 0.]);
    let c_expected = plus(&b, [0.25, 0.25, 0.25, 0.]);
    let ext = plus(&c_expected, [1., 0., 0., 0.]);
    let final_pixels = sum(&c_expected, &ext);
    let receipt = unsafe {
        graph
            .execute_frame(MIXED, ep, 1, Some(arena), &rows)
            .unwrap()
    };
    let exported: Vec<_> = receipt.exports().collect();
    assert_eq!(
        exported
            .iter()
            .map(|e| e.receipt().binding().id)
            .collect::<Vec<_>>(),
        [ResourceId(4), ResourceId(6), ResourceId(7)]
    );
    assert_eq!(
        identity(exported[1].texture()),
        identity(&external_compute.texture)
    );
    assert_eq!(
        identity(exported[2].texture()),
        identity(&external_graphics.texture)
    );
    assert_eq!(read(&d, &c, exported[1].texture()), final_pixels);
    assert_eq!(read(&d, &c, exported[2].texture()), ext);
    drop(exported);
    let NativeView::Texture {
        texture: a_reused, ..
    } = arena.view(tickets[0]).unwrap().native
    else {
        panic!()
    };
    let NativeView::Texture {
        texture: b_texture, ..
    } = arena.view(tickets[1]).unwrap().native
    else {
        panic!()
    };
    assert_eq!(read(&d, &c, a_reused), c_expected);
    assert_eq!(read(&d, &c, b_texture), b);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 2));
    assert_eq!(arena.stats(), stats);
    assert_eq!(graphics_state(&c), before);

    // Select a genuinely different checked route: pass40/compute export6 are
    // absent, but the same retained D32 and scratch region are freshly written
    // with a new actual native producer. The preceding compute output survives.
    let alt_source = pixels(11.);
    let alt_stamp = pixels(13.);
    upload(&c, &input, &alt_source);
    upload(&c, &stamp, &alt_stamp);
    let alt = graph.plan(MIXED_ALT).unwrap();
    let mut alt_rows: Vec<_> = rows
        .iter()
        .filter(|r| r.id != ResourceId(6))
        .copied()
        .collect();
    for row in &mut alt_rows {
        match row.id.0 {
            0 | 1 => {
                if let Source::Input {
                    producer_submission,
                    ..
                } = &mut row.source
                {
                    *producer_submission = 2;
                } else {
                    panic!()
                }
            }
            2 | 3 | 5 => {
                row.source = Source::Arena {
                    ticket: storage.scratch_ticket(alt, row.id).unwrap(),
                }
            }
            4 => {
                row.source = Source::Arena {
                    ticket: storage.retained_ticket(alt, row.id).unwrap(),
                }
            }
            _ => (),
        }
    }
    let alt_b = plus(
        &plus(&alt_source, [1., 2., 3., 0.]),
        [alt_stamp[0][0], 0., 0., 0.],
    );
    let alt_c = plus(&alt_b, [0.25, 0.25, 0.25, 0.]);
    let alt_ext = plus(&alt_c, [1., 0., 0., 0.]);
    let alt_receipt =
        unsafe { graph.execute_frame(MIXED_ALT, ep, 2, Some(arena), &alt_rows) }.unwrap();
    assert_eq!(
        (
            alt_receipt.logical().plan(),
            alt_receipt.logical().submission()
        ),
        (MIXED_ALT, 2)
    );
    let alt_exports: Vec<_> = alt_receipt.exports().collect();
    assert_eq!(
        alt_exports
            .iter()
            .map(|e| e.receipt().binding().id)
            .collect::<Vec<_>>(),
        [ResourceId(4), ResourceId(7)]
    );
    let NativeView::Depth { texture: depth, .. } = arena.view(tickets[2]).unwrap().native else {
        panic!()
    };
    assert_eq!(identity(alt_exports[0].texture()), identity(depth));
    assert_eq!(
        identity(alt_exports[1].texture()),
        identity(&external_graphics.texture)
    );
    assert_eq!(read(&d, &c, alt_exports[1].texture()), alt_ext);
    drop(alt_exports);
    assert_eq!(read(&d, &c, &external_compute.texture), final_pixels);
    assert_eq!(read(&d, &c, a_reused), alt_c);
    assert_eq!(read(&d, &c, b_texture), alt_b);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (3, 4));
    assert_eq!(arena.stats(), stats);
    assert_eq!(graphics_state(&c), before);
    // State was independently verified before explicit diagnostic unbinding.
    unsafe {
        c.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
        c.CSSetUnorderedAccessViews(0, 1, Some([None].as_ptr()), None);
    }
    assert_eq!(read(&d, &c, &host_color.texture), host_pixels);
    assert_eq!(read(&d, &c, &host_write.texture), old_compute);

    // Now genuinely execute a partial mixed frame. Pass 10 writes scratch A;
    // pass 20 would null the host's high-slot SRV of the actual B RTV. The
    // graphics guard must refuse before either its color or D32 write or any
    // external export. Prior complete external buffers remain exact, but do
    // not constitute a receipt for this failed frame.
    let NativeView::Texture { srv: b_srv, .. } = arena.view(tickets[1]).unwrap().native else {
        panic!()
    };
    let new_input = pixels(30.);
    upload(&c, &input, &new_input);
    unsafe {
        c.PSSetShaderResources(127, Some(&[Some(b_srv.clone())]));
    }
    let partial_before = graphics_state(&c);
    let mut second_rows = rows.clone();
    for row in &mut second_rows {
        if let Source::Input {
            producer_submission,
            ..
        } = &mut row.source
        {
            *producer_submission = 3;
        }
    }
    assert!(matches!(
        unsafe { graph.execute_frame(MIXED, ep, 3, Some(arena), &second_rows) },
        Err(GraphError::Guard(PassError::Aliased))
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (4, 4));
    assert_eq!(graphics_state(&c), partial_before);
    let mut high = [None];
    unsafe {
        c.PSGetShaderResources(127, Some(&mut high));
    }
    assert_eq!(identity(high[0].as_ref().unwrap()), identity(b_srv));
    unsafe {
        c.PSSetShaderResources(127, Some(&[None]));
    }
    drop(high);
    assert_eq!(read(&d, &c, a_reused), plus(&new_input, [1., 2., 3., 0.]));
    assert_eq!(read(&d, &c, b_texture), alt_b);
    assert_eq!(read(&d, &c, &external_graphics.texture), alt_ext);
    assert_eq!(read(&d, &c, &external_compute.texture), final_pixels);
    for row in &mut second_rows {
        if let Source::Input {
            producer_submission,
            ..
        } = &mut row.source
        {
            *producer_submission = 4;
        }
    }
    assert!(matches!(
        unsafe { graph.execute_frame(MIXED, ep, 4, Some(arena), &second_rows) },
        Err(GraphError::Logical(ExecutionError::Poisoned))
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (4, 4));
    assert_eq!(arena.stats(), stats);

    // Exact getter-only family retirement also sees the actual bound backing
    // after the graph lease has ended. Keep one fixture-only witness clone.
    let held = b_srv.clone();
    drop(graph);
    storage.check_health().unwrap();
    unsafe { c.PSSetShaderResources(127, Some(&[Some(held.clone())])) };
    let before_retire = graphics_state(&c);
    assert_eq!(
        unsafe { storage.retire_layout_unbound(&c) },
        Err(CheckedRetireError::StillBound)
    );
    assert_eq!(storage.arena().stats(), stats);
    assert_eq!(
        storage
            .scratch_ticket(&alternate_plan, ResourceId(3))
            .unwrap(),
        tickets[1]
    );
    assert_eq!(graphics_state(&c), before_retire);
    let mut observed = [None];
    unsafe {
        c.PSGetShaderResources(127, Some(&mut observed));
    }
    assert_eq!(identity(observed[0].as_ref().unwrap()), identity(&held));
    unsafe { c.PSSetShaderResources(127, Some(&[None])) };
    drop(observed);
    drop(held);
    unsafe { storage.retire_layout_unbound(&c) }.unwrap();
    assert!(matches!(
        storage.scratch_ticket(&active_plan, ResourceId(2)),
        Err(StorageError::Arena(ArenaError::StaleTicket))
    ));
    assert!(matches!(
        storage.retained_ticket(&alternate_plan, ResourceId(4)),
        Err(StorageError::Arena(ArenaError::StaleTicket))
    ));
    let gone = storage.arena().stats();
    assert!(!gone.active);
    assert_eq!(
        (gone.allocations, gone.native_refs, gone.logical_bytes),
        (0, 0, 0)
    );
}

#[path = "graph_executor/color_grade.rs"]
mod color_grade;

#[path = "graph_executor/color_lut.rs"]
mod color_lut;

#[path = "graph_executor/spatial_aa.rs"]
mod spatial_aa;

#[path = "graph_executor/sharpen.rs"]
mod sharpen;

#[path = "graph_executor/bloom.rs"]
mod bloom;
