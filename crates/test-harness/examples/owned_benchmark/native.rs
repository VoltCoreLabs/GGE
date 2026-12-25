//! Genuine matched native owner submissions. Query polling/drain and pixel
//! qualification are outside the measured workload. No GPU wait in a timed frame.
use super::report::{
    self, Case, Config, Driver, Ledger, Metadata, Missing, Mode, PATCH, PATCH_COLOR, WARMUP_PAIRS,
};
use gge_gfx_d3d11::pass_state::{
    Bindings, Graphics, PassError, PassOutcome, PassScope, Range, Shader,
};
use gge_profiler::{
    Submission,
    d3d11::{InitError, TimestampRing},
};
use std::{
    io::{self, Write},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HMODULE, RECT},
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::{IUnknown, Interface},
};

const META: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const PS: &[u8] = include_bytes!("../../../../shaders/post/reference-sm5/copy_ps.dxbc");
const RING_CAPACITY: usize = 8;
const RUN_LIMIT: Duration = Duration::from_secs(60);
const DRAIN_LIMIT: Duration = Duration::from_secs(5);
const POISON: [u8; 4] = [231, 15, 187, 77];

#[derive(Debug)]
enum Error {
    Native(i32),
    MissingInterface,
    ShaderPack,
    DriverMismatch,
    State,
    PixelMismatch,
    Pass(PassError),
    Integrity(&'static str),
}
impl std::fmt::Display for Error {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Native(hr) => write!(out, "native HRESULT {hr:#010x}"),
            Self::Pass(error) => write!(out, "native pass {error:?}"),
            Self::Integrity(error) => out.write_str(error),
            other => write!(out, "{other:?}"),
        }
    }
}
impl From<windows::core::Error> for Error {
    fn from(value: windows::core::Error) -> Self {
        Self::Native(value.code().0)
    }
}
impl From<PassError> for Error {
    fn from(value: PassError) -> Self {
        Self::Pass(value)
    }
}
impl From<&'static str> for Error {
    fn from(value: &'static str) -> Self {
        Self::Integrity(value)
    }
}
type Result<T> = std::result::Result<T, Error>;
fn some<T>(value: Option<T>) -> Result<T> {
    value.ok_or(Error::MissingInterface)
}

fn create_device(
    driver: Driver,
    slots: usize,
    poll_each: bool,
) -> Result<(ID3D11Device, ID3D11DeviceContext, Metadata)> {
    let (mut device, mut context) = (None, None);
    // SAFETY: explicit local device type, exact finite FL list, valid writable outputs.
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            match driver {
                Driver::Warp => D3D_DRIVER_TYPE_WARP,
                Driver::Hardware => D3D_DRIVER_TYPE_HARDWARE,
            },
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    let (device, context) = (some(device)?, some(context)?);
    let actual = unsafe {
        device
            .cast::<IDXGIDevice>()?
            .GetAdapter()?
            .cast::<IDXGIAdapter1>()?
            .GetDesc1()?
    };
    let software = actual.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
    if software != (driver == Driver::Warp) {
        return Err(Error::DriverMismatch);
    }
    let feature_level = match unsafe { device.GetFeatureLevel() } {
        D3D_FEATURE_LEVEL_11_0 => "11_0",
        D3D_FEATURE_LEVEL_11_1 => "11_1",
        _ => return Err(Error::DriverMismatch),
    };
    Ok((
        device,
        context,
        Metadata {
            software,
            feature_level,
            vendor: actual.VendorId,
            device: actual.DeviceId,
            requested_query_slots: slots,
            poll_after_each_submission: poll_each,
        },
    ))
}
fn texture(
    device: &ID3D11Device,
    extent: [u32; 2],
    usage: D3D11_USAGE,
    binds: u32,
    cpu: u32,
) -> Result<ID3D11Texture2D> {
    let mut value = None;
    // SAFETY: one bounded RGBA8 subresource, no sharing/mips/MSAA or initial loan.
    unsafe {
        device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: extent[0],
                Height: extent[1],
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: usage,
                BindFlags: binds,
                CPUAccessFlags: cpu,
                ..Default::default()
            },
            None,
            Some(&mut value),
        )?;
    }
    some(value)
}
fn rtv(device: &ID3D11Device, texture: &ID3D11Texture2D) -> Result<ID3D11RenderTargetView> {
    let mut view = None;
    unsafe {
        device.CreateRenderTargetView(texture, None, Some(&mut view))?;
    }
    some(view)
}
fn floats(bytes: [u8; 4]) -> [f32; 4] {
    bytes.map(|v| f32::from(v) / 255.)
}
struct Workload<'a> {
    device: &'a ID3D11Device,
    ctx: &'a ID3D11DeviceContext,
    extent: [u32; 2],
    original: ID3D11Texture2D,
    original_rtv: ID3D11RenderTargetView,
    patch: ID3D11Texture2D,
    output: ID3D11Texture2D,
    output_rtv: [Option<ID3D11RenderTargetView>; 1],
    reads: [Option<ID3D11ShaderResourceView>; 1],
    consumer: ID3D11Texture2D,
    staging: ID3D11Texture2D,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    raster: ID3D11RasterizerState,
    depth: ID3D11DepthStencilState,
    viewport: [D3D11_VIEWPORT; 1],
    scissor: [RECT; 1],
}
impl<'a> Workload<'a> {
    fn new(
        device: &'a ID3D11Device,
        ctx: &'a ID3D11DeviceContext,
        extent: [u32; 2],
    ) -> Result<Self> {
        gge_shader_pack::verify_fullscreen_slices(META, VS, PS).map_err(|_| Error::ShaderPack)?;
        let rt = D3D11_BIND_RENDER_TARGET.0 as u32;
        let original = texture(
            device,
            extent,
            D3D11_USAGE_DEFAULT,
            rt | D3D11_BIND_SHADER_RESOURCE.0 as u32,
            0,
        )?;
        let original_rtv = rtv(device, &original)?;
        let patch = texture(device, PATCH, D3D11_USAGE_DEFAULT, rt, 0)?;
        let output = texture(device, extent, D3D11_USAGE_DEFAULT, rt, 0)?;
        let output_rtv = [Some(rtv(device, &output)?)];
        let consumer = texture(device, extent, D3D11_USAGE_DEFAULT, 0, 0)?;
        let staging = texture(
            device,
            extent,
            D3D11_USAGE_STAGING,
            0,
            D3D11_CPU_ACCESS_READ.0 as u32,
        )?;
        let (mut srv, mut vs, mut ps, mut raster, mut depth) = (None, None, None, None, None);
        let face = D3D11_DEPTH_STENCILOP_DESC {
            StencilFailOp: D3D11_STENCIL_OP_KEEP,
            StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
            StencilPassOp: D3D11_STENCIL_OP_KEEP,
            StencilFunc: D3D11_COMPARISON_ALWAYS,
        };
        // SAFETY: fixed actual native objects and verified original reference SM5 bytes;
        // each writable view and copy destination is a distinct ordinary allocation.
        unsafe {
            ctx.ClearRenderTargetView(&rtv(device, &patch)?, &floats(PATCH_COLOR));
            device.CreateShaderResourceView(&original, None, Some(&mut srv))?;
            device.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))?;
            device.CreatePixelShader(PS, None::<&ID3D11ClassLinkage>, Some(&mut ps))?;
            device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    DepthClipEnable: true.into(),
                    ScissorEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut raster),
            )?;
            device.CreateDepthStencilState(
                &D3D11_DEPTH_STENCIL_DESC {
                    DepthEnable: false.into(),
                    DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
                    DepthFunc: D3D11_COMPARISON_ALWAYS,
                    StencilEnable: false.into(),
                    StencilReadMask: u8::MAX,
                    StencilWriteMask: u8::MAX,
                    FrontFace: face,
                    BackFace: face,
                },
                Some(&mut depth),
            )?;
            // Deliberately nondefault original pipeline state; independent pre/post
            // correctness witness queries these real bits, outside timed frames.
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_LINELIST);
            ctx.RSSetViewports(Some(&[sentinel_viewport()]));
            ctx.RSSetScissorRects(Some(&[sentinel_scissor()]));
        }
        let ids = [&original, &patch, &output, &consumer, &staging].map(|t| t.cast::<IUnknown>());
        let ids = ids.into_iter().collect::<windows::core::Result<Vec<_>>>()?;
        for (i, id) in ids.iter().enumerate() {
            if ids[..i].contains(id) {
                return Err(Error::State);
            }
        }
        Ok(Self {
            device,
            ctx,
            extent,
            original,
            original_rtv,
            patch,
            output,
            output_rtv,
            reads: [Some(some(srv)?)],
            consumer,
            staging,
            vs: some(vs)?,
            ps: some(ps)?,
            raster: some(raster)?,
            depth: some(depth)?,
            viewport: [D3D11_VIEWPORT {
                Width: extent[0] as f32,
                Height: extent[1] as f32,
                MaxDepth: 1.,
                ..Default::default()
            }],
            scissor: [RECT {
                right: extent[0] as i32,
                bottom: extent[1] as i32,
                ..Default::default()
            }],
        })
    }
    /// Real same baseline commands in both modes. Copy stage is absent in OFF;
    /// native guard admits one fullscreen draw in ReferenceCopy. No per-frame
    /// allocations, Map, wait, sleep, file I/O or query poll in this routine.
    fn issue(&mut self, case: Case) -> Result<u8> {
        let (background, [x, y]) = report::scene(case.pair, self.extent);
        unsafe {
            self.ctx
                .ClearRenderTargetView(&self.original_rtv, &floats(background));
            self.ctx
                .CopySubresourceRegion(&self.original, 0, x, y, 0, &self.patch, 0, None);
        }
        let (selected, draws) = match case.mode {
            Mode::Off => (&self.original, 0),
            Mode::ReferenceCopy => {
                let pass = Graphics {
                    vertex: Shader {
                        shader: &self.vs,
                        classes: &[],
                    },
                    pixel: Shader {
                        shader: &self.ps,
                        classes: &[],
                    },
                    vertex_bindings: Bindings::default(),
                    pixel_bindings: Bindings {
                        reads: Range {
                            start: 0,
                            values: &self.reads,
                        },
                        ..Default::default()
                    },
                    targets: &self.output_rtv,
                    depth: None,
                    blend: None,
                    blend_factor: [0.; 4],
                    sample_mask: u32::MAX,
                    depth_stencil: Some(&self.depth),
                    stencil_ref: 0,
                    rasterizer: Some(&self.raster),
                    viewports: &self.viewport,
                    scissors: &self.scissor,
                };
                // SAFETY: exact current owned private context and verified shader.
                // Short lease only around this draw; the raw producer already ended,
                // no interleaved aliased context mutation while the guard is live.
                // Return/drop the scope before consumer copy, Flush or query polling.
                let actual = unsafe {
                    let mut scope = PassScope::attach(self.ctx)?;
                    scope.with_graphics(true, &pass, |draw| {
                        draw.draw();
                        1
                    })?
                };
                let PassOutcome::Executed(draws) = actual else {
                    return Err(Error::State);
                };
                (&self.output, draws)
            }
        };
        // Actual same native consumer operation in both modes. The query interval
        // covers the owner's clear, patch copy, optional guard/draw, and final copy.
        unsafe {
            self.ctx.CopyResource(&self.consumer, selected);
        }
        Ok(draws)
    }
    fn submit(&self) -> Result<()> {
        // Explicit standalone offscreen submission boundary, not GPU completion.
        unsafe {
            self.ctx.Flush();
            self.device.GetDeviceRemovedReason()?;
        }
        Ok(())
    }
    fn check_state(&self) -> Result<()> {
        let (mut viewport, mut scissor) = ([D3D11_VIEWPORT::default(); 16], [RECT::default(); 16]);
        let (mut vct, mut sct) = (16, 16);
        unsafe {
            self.ctx
                .RSGetViewports(&mut vct, Some(viewport.as_mut_ptr()));
            self.ctx
                .RSGetScissorRects(&mut sct, Some(scissor.as_mut_ptr()));
            if self.ctx.IAGetPrimitiveTopology() != D3D_PRIMITIVE_TOPOLOGY_LINELIST
                || vct != 1
                || sct != 1
                || viewport[0] != sentinel_viewport()
                || scissor[0] != sentinel_scissor()
            {
                return Err(Error::State);
            }
        }
        Ok(())
    }
    fn check_pixels(
        &self,
        texture: &ID3D11Texture2D,
        expected: impl Fn(u32, u32) -> [u8; 4],
    ) -> Result<()> {
        // Separate synchronous correctness control path. Actual native row pitch,
        // full pixels, no timed readback. A hung native driver still needs watchdog.
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.ctx.CopyResource(&self.staging, texture);
            self.ctx
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        }
        struct Unmap<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
        impl Drop for Unmap<'_> {
            fn drop(&mut self) {
                unsafe {
                    self.0.Unmap(self.1, 0);
                }
            }
        }
        let _unmap = Unmap(self.ctx, &self.staging);
        let pitch = mapped.RowPitch as usize;
        let width = self.extent[0] as usize * 4;
        if mapped.pData.is_null()
            || pitch < width
            || pitch
                .checked_mul(self.extent[1] as usize)
                .is_none_or(|n| n > isize::MAX as usize)
        {
            return Err(Error::PixelMismatch);
        }
        for y in 0..self.extent[1] {
            // SAFETY: mapped live owned staging RGBA8 texture and validated native
            // pitch; read only active pixel bytes per row, never driver padding.
            let row = unsafe {
                std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(y as usize * pitch), width)
            };
            for (x, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
                if *pixel != expected(x as u32, y) {
                    return Err(Error::PixelMismatch);
                }
            }
        }
        Ok(())
    }
    /// Last measured pair has ON followed by OFF because the pair count is
    /// bounded and even. Verify actual retained ON output plus OFF original
    /// and consumer before any later qualification command can replace them.
    fn check_measured_tail(&self, pair: u16) -> Result<()> {
        let oracle = self.scene_oracle(pair);
        self.check_state()?;
        self.check_pixels(&self.original, &oracle)?;
        self.check_pixels(&self.output, &oracle)?;
        self.check_pixels(&self.consumer, &oracle)
    }
    fn scene_oracle(&self, pair: u16) -> impl Fn(u32, u32) -> [u8; 4] + use<> {
        let (background, [left, top]) = report::scene(pair, self.extent);
        move |x, y| {
            if (left..left + PATCH[0]).contains(&x) && (top..top + PATCH[1]).contains(&y) {
                PATCH_COLOR
            } else {
                background
            }
        }
    }
    fn probe(&mut self, pair: u16) -> Result<()> {
        // Poison reference target, prove OFF does not touch it, ON fully overwrites.
        unsafe {
            self.ctx.ClearRenderTargetView(
                self.output_rtv[0].as_ref().ok_or(Error::State)?,
                &floats(POISON),
            );
        }
        let oracle = self.scene_oracle(pair);
        for mode in [Mode::Off, Mode::ReferenceCopy] {
            let actual = self.issue(Case {
                frame: 0,
                pair,
                order: 0,
                mode,
            })?;
            if actual != mode.draws() {
                return Err(Error::State);
            }
            self.submit()?;
            self.check_state()?;
            self.check_pixels(&self.original, &oracle)?;
            self.check_pixels(&self.consumer, &oracle)?;
            if mode == Mode::Off {
                self.check_pixels(&self.output, |_, _| POISON)?;
            } else {
                self.check_pixels(&self.output, &oracle)?;
            }
        }
        Ok(())
    }
}
fn sentinel_viewport() -> D3D11_VIEWPORT {
    D3D11_VIEWPORT {
        TopLeftX: 2.,
        TopLeftY: 3.,
        Width: 17.,
        Height: 19.,
        MinDepth: 0.25,
        MaxDepth: 0.75,
    }
}
fn sentinel_scissor() -> RECT {
    RECT {
        left: 2,
        top: 3,
        right: 19,
        bottom: 22,
    }
}

struct Run {
    report: Ledger,
    meta: Metadata,
    post_pixels_verified: bool,
    stop: &'static str,
}
impl Run {
    fn successful(&self) -> bool {
        self.stop == "complete"
            && self.post_pixels_verified
            && self.report.submissions_complete()
            && self.report.matched_pairs() > 0
    }
    fn csv(&self, out: &mut impl Write) -> io::Result<()> {
        self.report
            .write_csv(out, self.meta, self.post_pixels_verified, self.stop)
    }
}
fn query_setup_error(err: InitError) -> Missing {
    match err {
        InitError::Native(hr) => Missing::native(hr),
        _ => Missing::QuerySetup,
    }
}
fn collect(config: Config, slots: usize, poll_each: bool) -> Result<Run> {
    let (device, ctx, meta) = create_device(config.driver, slots, poll_each)?;
    let mut work = Workload::new(&device, &ctx, config.extent)?;
    // Actual before and after probes are separate from timing, as are warm-up commands.
    work.probe(config.pairs + WARMUP_PAIRS + 1)?;
    // SAFETY: no overlapping disjoint interval, one explicit owned private context.
    let (mut ring, init_failure) = match unsafe { TimestampRing::new(&ctx, slots) } {
        Ok(ring) => (Some(ring), None),
        Err(error) => (None, Some(query_setup_error(error))),
    };
    for i in 0..WARMUP_PAIRS {
        let pair = config.pairs + i;
        let modes = if i.is_multiple_of(2) {
            [Mode::Off, Mode::ReferenceCopy]
        } else {
            [Mode::ReferenceCopy, Mode::Off]
        };
        for mode in modes {
            if work.issue(Case {
                frame: 0,
                pair,
                order: 0,
                mode,
            })? != mode.draws()
            {
                return Err(Error::State);
            }
            work.submit()?;
        }
    }
    // Warm-up GPU work may still be queued after Flush. The separate pre-run
    // pixel probe drains via staging Map; never inside a timed submission.
    work.probe(config.pairs + WARMUP_PAIRS + 2)?;
    let mut ledger = Ledger::new(config, init_failure);
    let limit = Instant::now() + RUN_LIMIT;
    let mut stop = "complete";
    while let Some(case) = ledger.next_case() {
        if Instant::now() >= limit {
            stop = "submission_deadline";
            break;
        }
        let start = Instant::now();
        let (draws, admission) = if let Some(ring) = ring.as_mut() {
            ring.record(case.frame, |_| work.issue(case))
        } else {
            (work.issue(case), Submission::Unavailable)
        };
        let actual = draws.and_then(|draws| {
            if draws != case.mode.draws() {
                return Err(Error::State);
            }
            work.submit()?;
            Ok(draws)
        });
        let cpu_ns = start.elapsed().as_nanos();
        let draws = match actual {
            Ok(draws) => draws,
            Err(error) => {
                eprintln!("frame {} unacknowledged: {error}", case.frame);
                ledger.unacknowledged(case)?;
                stop = "native_submission_failure";
                break;
            }
        };
        ledger.submitted(case, cpu_ns, draws, admission)?;
        if poll_each && ledger.pending_count() > 0 {
            let ring = ring.as_mut().ok_or(Error::State)?;
            ledger.poll(ring.poll_oldest())?;
        }
    }
    if stop == "complete" {
        // Separate offline control drain, one bounded timeout for the whole run.
        // No subsequent render attempt begins within this poll/sleep loop.
        let end = Instant::now() + DRAIN_LIMIT;
        while ledger.pending_count() > 0 {
            if Instant::now() >= end {
                ledger.retire_pending(Missing::DrainTimeout)?;
                stop = "query_drain_timeout";
                break;
            }
            let ring = ring.as_mut().ok_or(Error::State)?;
            let poll = ring.poll_oldest();
            let pending = matches!(poll, gge_profiler::Poll::Pending { .. });
            ledger.poll(poll)?;
            if pending {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    } else {
        ledger.retire_pending(Missing::Interrupted)?;
    }
    // Never attempt blocking correctness readback after observed failed submission
    // or query-drain timeout. Preserve those raw rows as an incomplete run.
    let post_pixels_verified = if stop == "complete" {
        match work
            .check_measured_tail(config.pairs - 1)
            .and_then(|_| work.probe(config.pairs + WARMUP_PAIRS + 3))
        {
            Ok(()) => true,
            Err(error) => {
                eprintln!("postflight pixel/state qualification failed: {error}");
                stop = "postflight_failure";
                false
            }
        }
    } else {
        false
    };
    Ok(Run {
        report: ledger,
        meta,
        post_pixels_verified,
        stop,
    })
}

pub(super) fn run_cli(config: Config) -> std::result::Result<(), &'static str> {
    let run = collect(config, RING_CAPACITY, true).map_err(|error| {
        eprintln!("native setup/collection rejected: {error}");
        "no qualified complete raw receipt"
    })?;
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    run.csv(&mut stdout)
        .and_then(|_| stdout.flush())
        .map_err(|_| "failed to emit raw CSV")?;
    eprintln!(
        "owned benchmark: {} valid paired GPU intervals of {}; postflight pixels {}; result {}; no FPS or game performance metric",
        run.report.matched_pairs(),
        config.pairs,
        run.post_pixels_verified,
        run.stop
    );
    if !run.successful() {
        return Err("incomplete run or no pair with two actual calibrated native intervals");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
