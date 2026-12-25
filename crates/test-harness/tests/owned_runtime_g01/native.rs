//! Actual owned v2 RuntimeOwner -> checked G01 + separate authored HUD -> real
//! native selected offscreen consumer boundary. Native test-only exact HUD FXC;
//! no game, display/FPS, release shader compiler or effect capability claim.
use gge_core::{execution_plan::*, frame_graph::*};
use gge_gfx_d3d11::{graph_executor::*, resources::*};
use gge_ipc::{
    protocol::{ProtocolError, SessionId},
    runtime::{FrameError, RuntimeOwner},
};
use gge_presets::{Preset, ToneMapping};
use std::num::NonZeroU64;
use windows::{
    Win32::Graphics::{
        Direct3D::{Fxc::*, *},
        Direct3D11::*,
        Dxgi::Common::*,
    },
    core::{IUnknown, Interface, s},
};
pub(super) const W: u32 = 17;
pub(super) const H: u32 = 19;
pub(super) const COUNT: usize = (W * H) as usize;
const OFF: PlanId = PlanId(0);
const COLD: PlanId = PlanId(1);
const WARM: PlanId = PlanId(2);
const HDR: Shape = Shape {
    width: W,
    height: H,
    samples: 1,
    format: Format::Rgba32Float,
    domain: Domain::SceneLinearRec709,
};
const HIST: Shape = Shape {
    width: 256,
    height: 1,
    samples: 1,
    format: Format::R32Uint,
    domain: Domain::LuminanceHistogram,
};
const METER: Shape = Shape {
    width: 1,
    height: 1,
    samples: 1,
    format: Format::Rgba32Float,
    domain: Domain::ExposureMeter,
};
const SDR: Shape = Shape {
    format: Format::Rgba8Unorm,
    domain: Domain::DisplayEncodedSrgb,
    ..HDR
};
const META: &[u8] = include_bytes!("../../../../shaders/post/exposure-sm5/manifest.json");
const HCS: &[u8] =
    include_bytes!("../../../../shaders/post/exposure-sm5/exposure_histogram_cs.dxbc");
const RESET: &[u8] = include_bytes!("../../../../shaders/post/exposure-sm5/exposure_reset_cs.dxbc");
const ADAPT: &[u8] = include_bytes!("../../../../shaders/post/exposure-sm5/exposure_adapt_cs.dxbc");
const PREVIEW: &[u8] =
    include_bytes!("../../../../shaders/post/exposure-sm5/exposure_preview_ps.dxbc");
const COPY_META: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const COPY: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/copy_ps.dxbc");
// Dedicated checked display lineage: a scene SDR intermediate is not an
// external straight-alpha HUD input or the final ordinary display export.
const PRE_SDR: Shape = Shape {
    domain: Domain::G01SceneDisplay,
    ..SDR
};
const HUD_SDR: Shape = Shape {
    domain: Domain::G01HudDisplay,
    ..SDR
};
const HUD_HLSL: &[u8] = include_bytes!("../../../../shaders/post/owned_hud_composite_ps.hlsl");
const fn resource(id: u16, shape: Shape, storage: Storage) -> Resource {
    Resource {
        id: ResourceId(id),
        shape,
        storage,
    }
}
const fn port(id: u16, shape: Shape) -> Port {
    Port {
        id: ResourceId(id),
        expected: shape,
    }
}

const DECL: [Resource; 7] = [
    resource(0, HDR, Storage::Input { backing: 10 }),
    resource(1, HIST, Storage::Retained),
    resource(2, METER, Storage::PreviousHistory { backing: 12 }),
    resource(3, METER, Storage::NextHistory),
    resource(4, PRE_SDR, Storage::Retained),
    resource(5, HUD_SDR, Storage::Input { backing: 15 }),
    resource(6, SDR, Storage::Retained),
];
const HISTORY: [HistoryLink; 1] = [HistoryLink {
    key: HistoryKey(1),
    previous: ResourceId(2),
    next: ResourceId(3),
}];
fn plan(which: PlanId) -> CheckedExecutionPlan {
    let v = |id| Variant::new(id).unwrap();
    let active = Variants::only(v(1)).union(Variants::only(v(2)));
    let passes = [
        Pass {
            id: PassId(10),
            name: "actual pre-HUD luminance histogram",
            reads: &[port(0, HDR)],
            writes: &[port(1, HIST)],
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(20),
            name: "actual cold automatic exposure",
            reads: &[port(1, HIST)],
            writes: &[port(3, METER)],
            after: &[],
            variants: Variants::only(v(1)),
        },
        Pass {
            id: PassId(21),
            name: "actual warm automatic exposure",
            reads: &[port(1, HIST), port(2, METER)],
            writes: &[port(3, METER)],
            after: &[],
            variants: Variants::only(v(2)),
        },
        Pass {
            id: PassId(30),
            name: "actual pre-HUD SDR exposure preview",
            reads: &[port(0, HDR), port(3, METER)],
            writes: &[port(4, PRE_SDR)],
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(40),
            name: "actual separate display HUD composite",
            reads: &[
                port(4, PRE_SDR),
                port(5, HUD_SDR),
                port(3, METER),
                port(0, HDR),
            ],
            writes: &[port(6, SDR)],
            after: &[],
            variants: active,
        },
    ];
    let (mode, exports): (Mode, &[ResourceId]) = if which == OFF {
        (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &[ResourceId(0)],
        )
    } else {
        (Mode::Execute, &[ResourceId(6)])
    };
    let compiled = compile(&DECL, &passes, exports, v(which.0)).unwrap();
    CheckedExecutionPlan::new(
        which,
        mode,
        PlanSpec {
            resources: &DECL,
            passes: &passes,
            exports,
            history: &HISTORY,
            variant: v(which.0),
        },
        &compiled,
    )
    .unwrap()
}
fn id<T: Interface>(v: &T) -> usize {
    v.cast::<IUnknown>().unwrap().as_raw() as usize
}
fn texture(d: &ID3D11Device, w: u32, h: u32, format: DXGI_FORMAT, bind: u32) -> ID3D11Texture2D {
    let mut t = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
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
struct Input {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
}
fn input(d: &ID3D11Device, format: DXGI_FORMAT, extra: u32) -> Input {
    let texture = texture(d, W, H, format, D3D11_BIND_SHADER_RESOURCE.0 as u32 | extra);
    let mut srv = None;
    unsafe {
        d.CreateShaderResourceView(&texture, None, Some(&mut srv))
            .unwrap();
    }
    Input {
        texture,
        srv: srv.unwrap(),
    }
}
fn scene(frame: u64) -> [[f32; 4]; COUNT] {
    let v = [0.18, 0.045, 0.72][(frame % 3) as usize];
    std::array::from_fn(|i| [v, v, v, [1., 0.5, 0.25, 0.75][i % 4]])
}
fn hud_pixels(frame: u64) -> [[u8; 4]; COUNT] {
    std::array::from_fn(|i| {
        let a = [0, 255, 64, 128, 191][i % 5];
        if frame.is_multiple_of(2) {
            [(i * 19 + 5) as u8, (i * 13 + 49) as u8, 93, a]
        } else {
            [221, (i * 7 + 99) as u8, (i * 11 + 23) as u8, a]
        }
    })
}
fn scene_bytes(frame: u64) -> Vec<u8> {
    scene(frame)
        .into_iter()
        .flatten()
        .flat_map(f32::to_le_bytes)
        .collect()
}
fn hud_bytes(frame: u64) -> Vec<u8> {
    hud_pixels(frame).into_iter().flatten().collect()
}
fn hud_shader(device: &ID3D11Device) -> ID3D11PixelShader {
    let (mut code, mut diagnostic) = (None, None);
    let result = unsafe {
        D3DCompile(
            HUD_HLSL.as_ptr().cast(),
            HUD_HLSL.len(),
            s!("owned_hud_composite_ps.hlsl"),
            None,
            None::<&ID3DInclude>,
            s!("PSOwnedHudComposite"),
            s!("ps_5_0"),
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
        panic!("actual original HUD SM5 compile {e:?} {detail:?}");
    }
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    assert!(bytes.len() <= 1024 * 1024 && bytes.starts_with(b"DXBC"));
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
    let reflection = unsafe { ID3D11ShaderReflection::from_raw(raw) };
    let mut desc = D3D11_SHADER_DESC::default();
    unsafe {
        reflection.GetDesc(&mut desc).unwrap();
    }
    assert_eq!(
        (
            desc.Version,
            desc.ConstantBuffers,
            desc.BoundResources,
            desc.OutputParameters
        ),
        (0x0000_0050, 0, 4, 1)
    );
    let names = [
        "SceneDisplay",
        "HudDisplay",
        "ResolvedExposure",
        "CurrentHdr",
    ];
    let mut seen = [false; 4];
    for i in 0..4 {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe {
            reflection.GetResourceBindingDesc(i, &mut b).unwrap();
        }
        assert_eq!(
            (b.Type, b.Dimension, b.ReturnType, b.BindCount),
            (
                D3D_SIT_TEXTURE,
                D3D_SRV_DIMENSION_TEXTURE2D,
                D3D_RETURN_TYPE_FLOAT,
                1
            )
        );
        let slot = b.BindPoint as usize;
        assert!(slot < names.len() && !seen[slot]);
        assert_eq!(unsafe { b.Name.to_string().unwrap() }, names[slot]);
        seen[slot] = true;
    }
    assert_eq!(seen, [true; 4]);
    let mut output = D3D11_SIGNATURE_PARAMETER_DESC::default();
    unsafe {
        reflection.GetOutputParameterDesc(0, &mut output).unwrap();
    }
    assert_eq!(
        (
            output.SystemValueType,
            output.SemanticIndex,
            output.ComponentType,
            output.Mask
        ),
        (D3D_NAME_TARGET, 0, D3D_REGISTER_COMPONENT_FLOAT32, 15)
    );
    let mut ps = None;
    unsafe {
        device
            .CreatePixelShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut ps))
            .unwrap();
    }
    ps.unwrap()
}
fn texture_bytes(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    t: &ID3D11Texture2D,
    bpp: usize,
) -> Vec<u8> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { t.GetDesc(&mut desc) };
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    let mut s = None;
    unsafe {
        d.CreateTexture2D(&desc, None, Some(&mut s)).unwrap();
    }
    let s = s.unwrap();
    let row = desc.Width as usize * bpp;
    let mut data = vec![0; row * desc.Height as usize];
    unsafe {
        c.CopyResource(&s, t);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        assert!(!m.pData.is_null() && m.RowPitch as usize >= row);
        for y in 0..desc.Height as usize {
            std::ptr::copy_nonoverlapping(
                m.pData.cast::<u8>().add(y * m.RowPitch as usize),
                data.as_mut_ptr().add(y * row),
                row,
            );
        }
        c.Unmap(&s, 0);
    }
    data
}
fn histogram_bytes(d: &ID3D11Device, c: &ID3D11DeviceContext, b: &ID3D11Buffer) -> [u32; 256] {
    let mut s = None;
    unsafe {
        d.CreateBuffer(
            &D3D11_BUFFER_DESC {
                ByteWidth: 1024,
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut s),
        )
        .unwrap();
    }
    let s = s.unwrap();
    let mut bins = [0; 256];
    unsafe {
        c.CopyResource(&s, b);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        assert!(!m.pData.is_null());
        std::ptr::copy_nonoverlapping(m.pData.cast::<u32>(), bins.as_mut_ptr(), 256);
        c.Unmap(&s, 0);
    }
    bins
}
fn arena_tex(a: &OwnedResources, t: Ticket) -> &ID3D11Texture2D {
    let NativeView::Texture { texture, .. } = a.view(t).unwrap().native else {
        panic!()
    };
    texture
}
fn oracle(value: f32, previous: Option<f64>) -> (usize, [f64; 4], u8) {
    let v = f64::from(value);
    let bin = (((v.log2() + 12.) * (256. / 24.)).floor() as usize).min(255);
    let mean = -12. + (bin as f64 + 0.5) * (24. / 256.);
    let target = (0.18f64.log2() - mean).clamp(-6., 6.);
    let ev = previous
        .map(|old| {
            let half = if target > old { 1. } else { 0.25 };
            old + (target - old) * (1. - 2f64.powf(-0.25 / half))
        })
        .unwrap_or(target);
    let x = v * 2f64.powf(ev);
    let peak = if x <= 0.25 {
        x
    } else if x >= 4. {
        1.
    } else {
        1. - 0.75 * ((4. - x) / 3.75).powi(5)
    };
    let srgb = if peak <= 0.0031308 {
        12.92 * peak
    } else {
        1.055 * peak.powf(1. / 2.4) - 0.055
    };
    (
        bin,
        [ev, target, mean, f64::from(W * H)],
        (srgb * 255.).round() as u8,
    )
}
fn decode(code: u8) -> f64 {
    let x = f64::from(code) / 255.;
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}
fn encode(linear: f64) -> u8 {
    let x = linear.clamp(0., 1.);
    let y = if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1. / 2.4) - 0.055
    };
    (y * 255.).round_ties_even() as u8
}
fn blend(scene: [u8; 4], hud: [u8; 4]) -> [u8; 4] {
    if hud[3] == 0 {
        return scene;
    }
    if hud[3] == 255 || scene[3] == 0 {
        return hud;
    }
    let ha = f64::from(hud[3]) / 255.;
    let keep = f64::from(scene[3]) / 255. * (1. - ha);
    let a = ha + keep;
    let mut result = [0; 4];
    for k in 0..3 {
        result[k] = encode((decode(hud[k]) * ha + decode(scene[k]) * keep) / a);
    }
    result[3] = (a * 255.).round_ties_even() as u8;
    result
}
#[derive(Debug, Eq, PartialEq)]
pub(super) struct State {
    vs: usize,
    cs: usize,
    ps: usize,
    cb: usize,
    cs_srvs: [usize; 2],
    ps_srvs: [usize; 4],
    uav: usize,
    high: usize,
    rtv: usize,
    topology: D3D_PRIMITIVE_TOPOLOGY,
    viewport: [u32; 6],
}
fn view<T: Interface>(a: &Option<T>) -> usize {
    a.as_ref().map(id).unwrap_or(0)
}
pub(super) fn state(c: &ID3D11DeviceContext) -> State {
    let (mut vs, mut cs, mut ps) = (None, None, None);
    let (mut csrc, mut psrc) = ([None, None], [None, None, None, None]);
    let (mut u, mut high, mut rt, mut cb) = ([None], [None], [None], [None]);
    let mut vp = [D3D11_VIEWPORT::default()];
    let mut count = 1;
    unsafe {
        c.VSGetShader(&mut vs, None, None);
        c.CSGetShader(&mut cs, None, None);
        c.PSGetShader(&mut ps, None, None);
        c.CSGetConstantBuffers(0, Some(&mut cb));
        c.CSGetShaderResources(0, Some(&mut csrc));
        c.PSGetShaderResources(0, Some(&mut psrc));
        c.CSGetUnorderedAccessViews(0, Some(&mut u));
        c.PSGetShaderResources(127, Some(&mut high));
        c.OMGetRenderTargets(Some(&mut rt), None);
        c.RSGetViewports(&mut count, Some(vp.as_mut_ptr()));
    }
    assert_eq!(count, 1);
    let a = vp[0];
    State {
        vs: view(&vs),
        cs: view(&cs),
        ps: view(&ps),
        cb: view(&cb[0]),
        cs_srvs: csrc.each_ref().map(view),
        ps_srvs: psrc.each_ref().map(view),
        uav: view(&u[0]),
        high: view(&high[0]),
        rtv: view(&rt[0]),
        topology: unsafe { c.IAGetPrimitiveTopology() },
        viewport: [
            a.TopLeftX, a.TopLeftY, a.Width, a.Height, a.MinDepth, a.MaxDepth,
        ]
        .map(f32::to_bits),
    }
}
impl State {
    pub(super) fn exact(&self, other: &Self) {
        assert_eq!(self, other);
    }
}
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(super) enum Error {
    UnsupportedToneMapping,
    InvalidConfig,
    Poisoned,
    Graph(GraphError),
    Profile(ProfileError),
    Native(i32),
    Receipt,
    InjectedBeforeBoundary,
    Protocol(ProtocolError),
    Capacity,
}
impl From<GraphError> for Error {
    fn from(v: GraphError) -> Self {
        Self::Graph(v)
    }
}
impl From<windows::core::Error> for Error {
    fn from(v: windows::core::Error) -> Self {
        Self::Native(v.code().0)
    }
}
pub(super) type Result<T> = std::result::Result<T, Error>;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Route {
    Off,
    Cold,
    Warm,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SubmitMode {
    Normal,
    FailBeforeBoundaryIfAuto,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Observation {
    pub frame: u64,
    pub revision: u64,
    pub session: SessionId,
    pub epoch: GraphEpoch,
    pub route: Route,
    pub master: bool,
    pub post: bool,
    pub meter_slot: Option<usize>,
    pub dispatches: u64,
    pub draws: u64,
}
/// Actual selected native consumer submission, with no synthetic runtime
/// session or revision. The old IPC test wraps these exact labels only after
/// its own RuntimeOwner callback returns. Standalone profile test uses this
/// sealed result and separate explicitly owned local config state instead.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct NativeObservation {
    frame: u64,
    epoch: GraphEpoch,
    route: Route,
    master: bool,
    post: bool,
    meter_slot: Option<usize>,
    dispatches: u64,
    draws: u64,
}
#[allow(
    dead_code,
    reason = "Standalone profiled owner test consumes the sealed native receipt"
)]
impl NativeObservation {
    pub(super) fn frame(self) -> u64 {
        self.frame
    }
    pub(super) fn epoch(self) -> GraphEpoch {
        self.epoch
    }
    pub(super) fn route(self) -> Route {
        self.route
    }
    pub(super) fn work(self) -> (u64, u64) {
        (self.dispatches, self.draws)
    }
    pub(super) fn master(self) -> bool {
        self.master
    }
    fn with_runtime(self, session: SessionId) -> Observation {
        Observation {
            frame: self.frame,
            revision: 0,
            session,
            epoch: self.epoch,
            route: self.route,
            master: self.master,
            post: self.post,
            meter_slot: self.meter_slot,
            dispatches: self.dispatches,
            draws: self.draws,
        }
    }
}
impl From<Observation> for NativeObservation {
    fn from(v: Observation) -> Self {
        Self {
            frame: v.frame,
            epoch: v.epoch,
            route: v.route,
            master: v.master,
            post: v.post,
            meter_slot: v.meter_slot,
            dispatches: v.dispatches,
            draws: v.draws,
        }
    }
}
struct Shaders {
    hist: ID3D11ComputeShader,
    reset: ID3D11ComputeShader,
    adapt: ID3D11ComputeShader,
    vs: ID3D11VertexShader,
    preview: ID3D11PixelShader,
    hud: ID3D11PixelShader,
    cb: [Option<ID3D11Buffer>; 1],
}
impl Shaders {
    fn new(d: &ID3D11Device) -> Self {
        gge_shader_pack::verify_exposure_slices(META, HCS, RESET, ADAPT, PREVIEW).unwrap();
        gge_shader_pack::verify_fullscreen_slices(COPY_META, VS, COPY).unwrap();
        let mut shaders = [None, None, None];
        for (p, bytes) in shaders.iter_mut().zip([HCS, RESET, ADAPT]) {
            unsafe {
                d.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(p))
                    .unwrap();
            }
        }
        let [hist, reset, adapt] = shaders.map(Option::unwrap);
        let (mut vs, mut preview) = (None, None);
        unsafe {
            d.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
                .unwrap();
            d.CreatePixelShader(PREVIEW, None::<&ID3D11ClassLinkage>, Some(&mut preview))
                .unwrap();
        }
        let hud = hud_shader(d);
        // Existing deterministic G01 exposure settings, including fixed
        // synthetic adaptation dt .25s. Not measured runtime elapsed/FPS.
        let constants = [0.18f32, -6., 6., 0., 0.25, 1., 0.25, 0.];
        let mut cb = None;
        unsafe {
            d.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: 32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                Some(&D3D11_SUBRESOURCE_DATA {
                    pSysMem: constants.as_ptr().cast(),
                    ..Default::default()
                }),
                Some(&mut cb),
            )
            .unwrap();
        }
        Self {
            hist,
            reset,
            adapt,
            vs: vs.unwrap(),
            preview: preview.unwrap(),
            hud,
            cb: [cb],
        }
    }
    fn recipes(&self) -> [PassRecipe<'_>; 8] {
        let hist = |p| ComputeRecipe {
            plan: p,
            pass: PassId(10),
            shader: &self.hist,
            classes: &[],
            constants: &[],
            samplers: &[],
            threads: [16, 16],
        };
        let resolve = |p, pass, shader| ComputeRecipe {
            plan: p,
            pass: PassId(pass),
            shader,
            classes: &[],
            constants: &self.cb,
            samplers: &[],
            threads: [1, 1],
        };
        let graphics = |p, pass, pixel| GraphicsRecipe {
            plan: p,
            pass: PassId(pass),
            vertex: &self.vs,
            vertex_classes: &[],
            vertex_constants: &[],
            vertex_samplers: &[],
            vertex_reads: 0,
            pixel,
            pixel_classes: &[],
            pixel_constants: &[],
            pixel_samplers: &[],
        };
        [
            PassRecipe::LuminanceHistogram(hist(COLD)),
            PassRecipe::ExposureResolve(resolve(COLD, 20, &self.reset)),
            PassRecipe::ExposurePreview(graphics(COLD, 30, &self.preview)),
            PassRecipe::HudComposite(graphics(COLD, 40, &self.hud)),
            PassRecipe::LuminanceHistogram(hist(WARM)),
            PassRecipe::ExposureResolve(resolve(WARM, 21, &self.adapt)),
            PassRecipe::ExposurePreview(graphics(WARM, 30, &self.preview)),
            PassRecipe::HudComposite(graphics(WARM, 40, &self.hud)),
        ]
    }
}
pub(super) struct Setup {
    epoch: GraphEpoch,
    arena: OwnedResources,
    tickets: [Ticket; 5],
    hdr: Input,
    hud: Input,
    consumer_hdr: ID3D11Texture2D,
    consumer_sdr: ID3D11Texture2D,
    shaders: Shaders,
}
impl Setup {
    pub(super) fn new(
        d: &ID3D11Device,
        c: &ID3D11DeviceContext,
        owner: u64,
        device_generation: u64,
    ) -> Self {
        let mut arena =
            unsafe { OwnedResources::new(d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
        let meter = ResourceDesc::Texture {
            width: 1,
            height: 1,
            format: TextureFormat::Rgba32Float,
            role: TextureRole::Storage,
        };
        let sdr = ResourceDesc::Texture {
            width: W,
            height: H,
            format: TextureFormat::Rgba8Unorm,
            role: TextureRole::Color,
        };
        let Configured::Allocated(set) = arena
            .configure(&[ResourceDesc::LuminanceHistogram, meter, meter, sdr, sdr])
            .unwrap()
        else {
            panic!("actual G01 arena")
        };
        let tickets = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
        let epoch = GraphEpoch {
            device_owner: owner,
            device_generation,
            resource_generation: set.generation(),
        };
        let hdr = input(d, DXGI_FORMAT_R32G32B32A32_FLOAT, 0);
        let hud = input(d, DXGI_FORMAT_R8G8B8A8_UNORM, 0);
        let consumer_hdr = texture(d, W, H, DXGI_FORMAT_R32G32B32A32_FLOAT, 0);
        let consumer_sdr = texture(d, W, H, DXGI_FORMAT_R8G8B8A8_UNORM, 0);
        // Deliberate actual initialized optional state for OFF/fail no-work checks.
        unsafe {
            c.UpdateSubresource(
                &hdr.texture,
                0,
                None,
                [[0f32; 4]; COUNT].as_ptr().cast(),
                W * 16,
                0,
            );
            c.UpdateSubresource(
                &hud.texture,
                0,
                None,
                [[0x55u8; 4]; COUNT].as_ptr().cast(),
                W * 4,
                0,
            );
            c.UpdateSubresource(
                &consumer_sdr,
                0,
                None,
                [[0x77u8; 4]; COUNT].as_ptr().cast(),
                W * 4,
                0,
            );
            c.UpdateSubresource(
                &consumer_hdr,
                0,
                None,
                [[0f32; 4]; COUNT].as_ptr().cast(),
                W * 16,
                0,
            );
            let NativeView::LuminanceHistogram { uav, .. } = arena.view(tickets[0]).unwrap().native
            else {
                panic!()
            };
            c.ClearUnorderedAccessViewUint(uav, &[97; 4]);
            for i in [1, 2] {
                let NativeView::Texture { uav: Some(uav), .. } =
                    arena.view(tickets[i]).unwrap().native
                else {
                    panic!()
                };
                c.ClearUnorderedAccessViewFloat(uav, &[-1.; 4]);
            }
            for i in [3, 4] {
                let NativeView::Texture { rtv: Some(rtv), .. } =
                    arena.view(tickets[i]).unwrap().native
                else {
                    panic!()
                };
                c.ClearRenderTargetView(rtv, &[0.25, 0.5, 0.75, 1.]);
            }
        }
        let shaders = Shaders::new(d);
        Self {
            epoch,
            arena,
            tickets,
            hdr,
            hud,
            consumer_hdr,
            consumer_sdr,
            shaders,
        }
    }
    pub(super) fn epoch(&self) -> GraphEpoch {
        self.epoch
    }
    pub(super) fn attach<'a>(&'a self, d: &'a ID3D11Device, c: &'a ID3D11DeviceContext) -> Lab<'a> {
        let recipes = self.shaders.recipes();
        let graph = unsafe {
            GraphExecutor::attach_mixed(
                c,
                self.epoch,
                vec![plan(OFF), plan(COLD), plan(WARM)],
                &recipes,
            )
            .unwrap()
        };
        Lab {
            setup: self,
            d,
            c,
            graph,
            last_meter: None,
            poisoned: false,
        }
    }
    fn histogram(&self) -> &ID3D11Buffer {
        let NativeView::LuminanceHistogram { buffer, .. } =
            self.arena.view(self.tickets[0]).unwrap().native
        else {
            panic!()
        };
        buffer
    }
    fn target(&self, i: usize) -> &ID3D11Texture2D {
        arena_tex(&self.arena, self.tickets[i])
    }
    pub(super) fn initial_sentinel(&self, d: &ID3D11Device, c: &ID3D11DeviceContext) -> State {
        let host = input(d, DXGI_FORMAT_R32G32B32A32_FLOAT, 0);
        let target = texture(
            d,
            W,
            H,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D11_BIND_RENDER_TARGET.0 as u32,
        );
        let (mut rtv, mut buffer, mut uav, mut old_cb) = (None, None, None, None);
        unsafe {
            d.CreateRenderTargetView(&target, None, Some(&mut rtv))
                .unwrap();
            d.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: 1024,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut buffer),
            )
            .unwrap();
            d.CreateUnorderedAccessView(
                buffer.as_ref().unwrap(),
                Some(&D3D11_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_UINT,
                    ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D11_BUFFER_UAV {
                            FirstElement: 0,
                            NumElements: 256,
                            Flags: 0,
                        },
                    },
                }),
                Some(&mut uav),
            )
            .unwrap();
            c.UpdateSubresource(
                &host.texture,
                0,
                None,
                [[0.125f32; 4]; COUNT].as_ptr().cast(),
                W * 16,
                0,
            );
            c.ClearUnorderedAccessViewUint(uav.as_ref().unwrap(), &[23; 4]);
            c.ClearRenderTargetView(rtv.as_ref().unwrap(), &[0.25, 0.5, 0.75, 1.]);
            c.OMSetRenderTargets(Some(&[rtv]), None::<&ID3D11DepthStencilView>);
            c.CSSetUnorderedAccessViews(0, 1, Some([uav].as_ptr()), None);
            d.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: 16,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut old_cb),
            )
            .unwrap();
            c.CSSetConstantBuffers(0, Some(&[old_cb]));
            c.VSSetShader(&self.shaders.vs, None);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 1.,
                TopLeftY: 2.,
                Width: 3.,
                Height: 4.,
                MinDepth: 0.25,
                MaxDepth: 0.75,
            }]));
            c.CSSetShader(&self.shaders.hist, None);
            c.PSSetShader(&self.shaders.preview, None);
            c.PSSetShaderResources(
                0,
                Some(&[
                    Some(host.srv.clone()),
                    None,
                    Some(host.srv.clone()),
                    Some(host.srv.clone()),
                ]),
            );
            c.CSSetShaderResources(0, Some(&[Some(host.srv.clone()), None]));
            c.PSSetShaderResources(127, Some(&[Some(host.srv)]));
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_LINELIST);
        }
        let observed = state(c);
        assert!(
            observed.vs != 0
                && observed.cs != 0
                && observed.ps != 0
                && observed.cb != 0
                && observed.uav != 0
                && observed.high != 0
                && observed.rtv != 0
        );
        observed
    }
}
pub(super) struct Lab<'a> {
    setup: &'a Setup,
    d: &'a ID3D11Device,
    c: &'a ID3D11DeviceContext,
    graph: GraphExecutor<'a>,
    last_meter: Option<usize>,
    poisoned: bool,
}
impl<'a> Lab<'a> {
    pub(super) fn counts(&self) -> (u64, u64) {
        (self.graph.issued_dispatches(), self.graph.issued_draws())
    }
    pub(super) fn poisoned(&self) -> bool {
        self.poisoned
    }
    pub(super) fn state(&self) -> State {
        state(self.c)
    }
    fn route(&self, p: &Preset) -> Result<Route> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        let effects = p.effects().ok_or(Error::InvalidConfig)?;
        if !p.master_requested() || !effects.post.enabled {
            return Ok(Route::Off);
        }
        if effects.post.tone_mapping != ToneMapping::Auto {
            return Err(Error::UnsupportedToneMapping);
        }
        Ok(if self.last_meter.is_some() {
            Route::Warm
        } else {
            Route::Cold
        })
    }
    fn submit(
        &mut self,
        frame: u64,
        p: &Preset,
        mode: SubmitMode,
        session: SessionId,
    ) -> Result<Observation> {
        self.submit_inner(frame, p, mode, None, &mut None)
            .map(|native| native.with_runtime(session))
    }
    // Shared exact source preparation, native checked graph receipt, consumer
    // and owner callback boundary. Profiled path differs only in the native
    // graph invocation; existing unprofiled fixtures retain identical work.
    fn submit_inner(
        &mut self,
        frame: u64,
        p: &Preset,
        mode: SubmitMode,
        profiler: Option<&mut GraphProfiler<'a>>,
        timing: &mut Option<ProfileSubmission>,
    ) -> Result<NativeObservation> {
        let route = self.route(p)?;
        let master = p.master_requested();
        let post = p.effects().ok_or(Error::InvalidConfig)?.post.enabled;
        let s = self.setup;
        let (before_dispatch, before_draw) = self.counts();
        self.poisoned = true; // any actual work failure requires new generation; only full boundary clears
        let image = scene(frame);
        unsafe {
            self.c
                .UpdateSubresource(&s.hdr.texture, 0, None, image.as_ptr().cast(), W * 16, 0);
        }
        let (which, prior, next) = match route {
            Route::Off => (OFF, 2, 1),
            Route::Cold => (COLD, 2, 1),
            Route::Warm => {
                let old = self.last_meter.expect("committed native meter");
                (WARM, old, if old == 1 { 2 } else { 1 })
            }
        };
        if route != Route::Off {
            let hud = hud_pixels(frame);
            unsafe {
                self.c
                    .UpdateSubresource(&s.hud.texture, 0, None, hud.as_ptr().cast(), W * 4, 0);
            }
        }
        let source = NativeBinding {
            id: ResourceId(0),
            declared_backing: Some(10),
            source: Source::Input {
                texture: &s.hdr.texture,
                srv: &s.hdr.srv,
                producer_epoch: s.epoch,
                producer_submission: frame,
            },
        };
        let mut rows = [source; 7];
        let planned = self
            .graph
            .plan(which)
            .expect("fixed admitted plan")
            .resources();
        let count = planned.len();
        for (i, r) in planned.iter().enumerate() {
            rows[i] = match r.resource.id.0 {
                0 => source,
                1 => NativeBinding {
                    id: ResourceId(1),
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: s.tickets[0],
                    },
                },
                2 => NativeBinding {
                    id: ResourceId(2),
                    declared_backing: Some(12),
                    source: Source::Arena {
                        ticket: s.tickets[prior],
                    },
                },
                3 => NativeBinding {
                    id: ResourceId(3),
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: s.tickets[next],
                    },
                },
                4 => NativeBinding {
                    id: ResourceId(4),
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: s.tickets[3],
                    },
                },
                5 => NativeBinding {
                    id: ResourceId(5),
                    declared_backing: Some(15),
                    source: Source::Input {
                        texture: &s.hud.texture,
                        srv: &s.hud.srv,
                        producer_epoch: s.epoch,
                        producer_submission: frame,
                    },
                },
                6 => NativeBinding {
                    id: ResourceId(6),
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: s.tickets[4],
                    },
                },
                _ => return Err(Error::Receipt),
            };
        }
        let profiled;
        let plain;
        let receipt = if let Some(profiler) = profiler {
            profiled = match unsafe {
                self.graph.execute_profiled_frame(
                    which,
                    s.epoch,
                    frame,
                    (route != Route::Off).then_some(&s.arena),
                    &rows[..count],
                    profiler,
                )
            } {
                Ok(v) => v,
                Err(err) => {
                    if let ProfileError::Graph {
                        timing: attempt, ..
                    } = err
                    {
                        *timing = attempt;
                    }
                    return Err(Error::Profile(err));
                }
            };
            *timing = Some(profiled.timing());
            // Actual removal observed by the timing ring is device-health
            // failure, never an owner ACK. Ring full/unavailable is different:
            // valid native graph work and the consumer continue as usual.
            if let gge_profiler::frame_query::FrameStatus::DeviceLost(hr) =
                profiled.timing().status()
            {
                return Err(Error::Native(hr));
            }
            profiled.native()
        } else {
            plain = unsafe {
                self.graph.execute_frame(
                    which,
                    s.epoch,
                    frame,
                    (route != Route::Off).then_some(&s.arena),
                    &rows[..count],
                )
            }?;
            &plain
        };
        if receipt.logical().epoch() != s.epoch
            || receipt.logical().submission() != frame
            || receipt.logical().plan() != which
            || receipt.logical().bypass() != (route == Route::Off)
            || receipt.exports().len() != 1
        {
            return Err(Error::Receipt);
        }
        let selected = receipt.exports().next().ok_or(Error::Receipt)?;
        let (expected, consumer, format, origin) = if route == Route::Off {
            (
                &s.hdr.texture,
                &s.consumer_hdr,
                DXGI_FORMAT_R32G32B32A32_FLOAT,
                ExportOrigin::OriginalInput,
            )
        } else {
            (
                s.target(4),
                &s.consumer_sdr,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                ExportOrigin::DeclaredWrite,
            )
        };
        if selected.receipt().origin() != origin
            || selected.receipt().submission() != frame
            || id(selected.texture()) != id(expected)
            || id(expected) == id(consumer)
        {
            return Err(Error::Receipt);
        }
        for texture in [selected.texture(), consumer] {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe {
                texture.GetDesc(&mut desc);
            }
            if [desc.Width, desc.Height] != [W, H]
                || desc.Format != format
                || desc.SampleDesc.Count != 1
                || desc.SampleDesc.Quality != 0
                || desc.MipLevels != 1
                || desc.ArraySize != 1
            {
                return Err(Error::Receipt);
            }
        }
        if mode == SubmitMode::FailBeforeBoundaryIfAuto && route != Route::Off {
            return Err(Error::InjectedBeforeBoundary);
        }
        unsafe {
            self.c.CopyResource(consumer, selected.texture());
            self.c.Flush();
            self.d.GetDeviceRemovedReason()?;
        }
        let (dispatches, draws) = self.counts();
        let actual = (
            dispatches
                .checked_sub(before_dispatch)
                .ok_or(Error::Receipt)?,
            draws.checked_sub(before_draw).ok_or(Error::Receipt)?,
        );
        if actual != if route == Route::Off { (0, 0) } else { (2, 2) } {
            return Err(Error::Receipt);
        }
        self.last_meter = (route != Route::Off).then_some(next);
        self.poisoned = false;
        Ok(NativeObservation {
            frame,
            epoch: s.epoch,
            route,
            master,
            post,
            meter_slot: self.last_meter,
            dispatches: actual.0,
            draws: actual.1,
        })
    }
    pub(super) fn step(
        &mut self,
        runtime: &mut RuntimeOwner,
        mode: SubmitMode,
    ) -> Result<Observation> {
        let frame = runtime
            .submitted_frames()
            .checked_add(1)
            .ok_or(Error::Capacity)?;
        let session = runtime.session();
        let mut result = None;
        runtime
            .submit_frame(|p| {
                result = Some(self.submit(frame, p, mode, session)?);
                Ok(())
            })
            .map_err(|why| match why {
                FrameError::Submit(e) => e,
                FrameError::Protocol(e) => Error::Protocol(e),
                FrameError::Capacity => Error::Capacity,
            })?;
        let mut actual = result.ok_or(Error::Receipt)?;
        if runtime.submitted_frames() != frame {
            return Err(Error::Receipt);
        }
        actual.revision = runtime.revision();
        Ok(actual)
    }
    /// One ring for the actual same serialized checked G01 graph only. No
    /// other profiling interval is opened by this test fixture while active.
    #[allow(
        dead_code,
        reason = "Independent standalone profiled native owner fixture"
    )]
    pub(super) fn profiler(&self, slots: usize) -> GraphProfiler<'a> {
        unsafe { self.graph.create_profiler(&[OFF, COLD, WARM], slots) }.unwrap()
    }
    /// Actual logical allocation descriptions of the optional arena; not
    /// measured video-memory residency or all device allocations.
    #[allow(
        dead_code,
        reason = "Independent standalone profiled native owner fixture"
    )]
    pub(super) fn arena_logical_bytes(&self) -> u64 {
        self.setup.arena.stats().logical_bytes
    }
    #[allow(
        dead_code,
        reason = "Independent standalone profiled native owner fixture"
    )]
    pub(super) fn submit_profiled(
        &mut self,
        frame: u64,
        preset: &Preset,
        mode: SubmitMode,
        profiler: &mut GraphProfiler<'a>,
        timing: &mut Option<ProfileSubmission>,
    ) -> Result<NativeObservation> {
        *timing = None;
        self.submit_inner(frame, preset, mode, Some(profiler), timing)
    }
    pub(super) fn native_snapshot(&self) -> Snapshot {
        Snapshot::read(self.d, self.c, self.setup)
    }
}
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Snapshot {
    pub hdr: Vec<u8>,
    pub hud: Vec<u8>,
    pub hist: [u32; 256],
    pub meters: [Vec<u8>; 2],
    pub pre: Vec<u8>,
    pub sdr: Vec<u8>,
    pub consumer_hdr: Vec<u8>,
    pub consumer_sdr: Vec<u8>,
}
impl Snapshot {
    fn read(d: &ID3D11Device, c: &ID3D11DeviceContext, s: &Setup) -> Self {
        Self {
            hdr: texture_bytes(d, c, &s.hdr.texture, 16),
            hud: texture_bytes(d, c, &s.hud.texture, 4),
            hist: histogram_bytes(d, c, s.histogram()),
            meters: [
                texture_bytes(d, c, s.target(1), 16),
                texture_bytes(d, c, s.target(2), 16),
            ],
            pre: texture_bytes(d, c, s.target(3), 4),
            sdr: texture_bytes(d, c, s.target(4), 4),
            consumer_hdr: texture_bytes(d, c, &s.consumer_hdr, 16),
            consumer_sdr: texture_bytes(d, c, &s.consumer_sdr, 4),
        }
    }
}
pub(super) struct Oracle {
    previous: Option<f64>,
    pub snapshot: Snapshot,
}
impl Oracle {
    pub(super) fn new(lab: &Lab<'_>) -> Self {
        Self {
            previous: None,
            snapshot: lab.native_snapshot(),
        }
    }
    pub(super) fn verify(&mut self, lab: &Lab<'_>, actual: Observation) {
        self.verify_native(lab, actual.into());
    }
    pub(super) fn verify_native(&mut self, lab: &Lab<'_>, actual: NativeObservation) {
        let snapshot = lab.native_snapshot();
        assert_eq!(snapshot.hdr, scene_bytes(actual.frame));
        if actual.route == Route::Off {
            assert_eq!(actual.meter_slot, None);
            assert_eq!((actual.dispatches, actual.draws), (0, 0));
            assert_eq!(snapshot.consumer_hdr, snapshot.hdr);
            assert_eq!(snapshot.hud, self.snapshot.hud);
            assert_eq!(snapshot.hist, self.snapshot.hist);
            assert_eq!(snapshot.meters, self.snapshot.meters);
            assert_eq!(snapshot.pre, self.snapshot.pre);
            assert_eq!(snapshot.sdr, self.snapshot.sdr);
            assert_eq!(snapshot.consumer_sdr, self.snapshot.consumer_sdr);
            self.previous = None;
        } else {
            assert_eq!(
                actual.route,
                if self.previous.is_some() {
                    Route::Warm
                } else {
                    Route::Cold
                }
            );
            assert!(actual.master && actual.post);
            assert_eq!((actual.dispatches, actual.draws), (2, 2));
            assert_eq!(snapshot.hud, hud_bytes(actual.frame));
            assert_eq!(snapshot.consumer_hdr, self.snapshot.consumer_hdr);
            let source = scene(actual.frame);
            let (bin, meter, code) = oracle(source[0][0], self.previous);
            for (i, &n) in snapshot.hist.iter().enumerate() {
                assert_eq!(n, if i == bin { W * H } else { 0 });
            }
            let slot = actual.meter_slot.unwrap();
            assert!((1..=2).contains(&slot));
            assert_eq!(snapshot.meters[2 - slot], self.snapshot.meters[2 - slot]);
            for (raw, expected) in snapshot.meters[slot - 1]
                .as_chunks::<4>()
                .0
                .iter()
                .zip(meter)
            {
                assert!(
                    (f64::from(f32::from_le_bytes(*raw)) - expected).abs() < 2e-4,
                    "actual owned runtime G01 EV/population"
                );
            }
            let hud = hud_pixels(actual.frame);
            for (i, (pre, out)) in snapshot
                .pre
                .as_chunks::<4>()
                .0
                .iter()
                .zip(snapshot.sdr.as_chunks::<4>().0)
                .enumerate()
            {
                assert!(pre[..3].iter().all(|v| v.abs_diff(code) <= 1));
                assert_eq!(pre[3], (source[i][3] * 255.).round_ties_even() as u8);
                let expected = blend(*pre, hud[i]);
                if matches!(hud[i][3], 0 | 255) || pre[3] == 0 {
                    assert_eq!(*out, expected);
                } else {
                    for k in 0..3 {
                        assert!(
                            out[k].abs_diff(expected[k]) <= 1,
                            "actual HUD pixel {i}:{k}"
                        );
                    }
                    assert_eq!(out[3], expected[3]);
                }
            }
            assert_eq!(snapshot.consumer_sdr, snapshot.sdr);
            self.previous = Some(meter[0]);
        }
        self.snapshot = snapshot;
    }
}
