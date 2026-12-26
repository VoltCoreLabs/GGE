//! Scoped bindings for just the known GGE fullscreen SDR pass on an owned output.
use crate::hazards::{self, Ids};
use std::{marker::PhantomData, rc::Rc};
use windows::{
    Win32::Graphics::{Direct3D::*, Direct3D11::*, Dxgi::Common::*},
    core::{IUnknown, Interface},
};

const FS: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/fullscreen_vs.dxbc");
const PS: &[u8] = include_bytes!("../../../shaders/post/preview-sdr-sm5/preview_sdr_ps.dxbc");
const MAX_CLASSES: usize = 256; // VSSetShader/PSSetShader contract
const MAX_VP: usize = D3D11_VIEWPORT_AND_SCISSORRECT_OBJECT_COUNT_PER_PIPELINE as usize;
const MAX_UAV: usize = D3D11_1_UAV_SLOT_COUNT as usize;
const MAX_RTV: usize = D3D11_SIMULTANEOUS_RENDER_TARGET_COUNT as usize;

/// Exact source semantics/generation before this operation must be verified by the owned
/// producer. D3D11 can verify view identity/shape, not the source's physical meaning.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    VerifiedOwnedLinear,
    Unknown,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PostError {
    NotImmediate,
    UnsupportedLevel,
    Device,
    ForeignDevice,
    UnknownSource,
    OutputBinding,
    Aliased,
    WrongView,
    WrongSize,
    UnqualifiedStages,
    UnqualifiedOutputState,
    UnexpectedCount,
}
fn same<A: Interface, B: Interface>(a: &A, b: &B) -> Result<bool, PostError> {
    let aa = a.cast::<IUnknown>().map_err(|_| PostError::Device)?;
    let bb = b.cast::<IUnknown>().map_err(|_| PostError::Device)?;
    Ok(aa.as_raw() == bb.as_raw())
}

struct Classes<S> {
    shader: Option<S>,
    instances: [Option<ID3D11ClassInstance>; MAX_CLASSES],
    len: usize,
}
impl<S> Classes<S> {
    fn capture(
        get: impl FnOnce(*mut Option<S>, *mut Option<ID3D11ClassInstance>, *mut u32),
    ) -> Result<Self, PostError> {
        let mut s = Self {
            shader: None,
            instances: std::array::from_fn(|_| None),
            len: 0,
        };
        let mut count = MAX_CLASSES as u32;
        get(&mut s.shader, s.instances.as_mut_ptr(), &mut count);
        if count as usize > MAX_CLASSES {
            return Err(PostError::UnexpectedCount);
        }
        s.len = count as usize;
        Ok(s)
    }
    fn slots(&self) -> Option<&[Option<ID3D11ClassInstance>]> {
        (self.len != 0).then_some(&self.instances[..self.len])
    }
}
struct Saved<'a> {
    ctx: &'a ID3D11DeviceContext,
    layout: Option<ID3D11InputLayout>,
    topology: D3D_PRIMITIVE_TOPOLOGY,
    vs: Classes<ID3D11VertexShader>,
    ps: Classes<ID3D11PixelShader>,
    t0: [Option<ID3D11ShaderResourceView>; 1],
    rs: Option<ID3D11RasterizerState>,
    viewports: [D3D11_VIEWPORT; MAX_VP],
    count: usize,
}
impl<'a> Saved<'a> {
    fn capture(ctx: &'a ID3D11DeviceContext) -> Result<Self, PostError> {
        // SAFETY: host owns/serializes this immediate context. All getter arrays have their
        // actual capacities. IAGetInputLayout/RSGetState wrap void native getters: null is
        // the valid default; the projection's null-to-error result here means no object.
        unsafe {
            let vs = Classes::capture(|s, arr, n| ctx.VSGetShader(s, Some(arr), Some(n)))?;
            let ps = Classes::capture(|s, arr, n| ctx.PSGetShader(s, Some(arr), Some(n)))?;
            let mut viewports = [D3D11_VIEWPORT::default(); MAX_VP];
            let mut count = MAX_VP as u32;
            ctx.RSGetViewports(&mut count, Some(viewports.as_mut_ptr()));
            if count as usize > MAX_VP {
                return Err(PostError::UnexpectedCount);
            }
            let mut t0 = [None];
            ctx.PSGetShaderResources(0, Some(&mut t0));
            Ok(Self {
                ctx,
                layout: ctx.IAGetInputLayout().ok(),
                topology: ctx.IAGetPrimitiveTopology(),
                vs,
                ps,
                t0,
                rs: ctx.RSGetState().ok(),
                viewports,
                count: count as usize,
            })
        }
    }
}
impl Drop for Saved<'_> {
    fn drop(&mut self) {
        // SAFETY: bounded, live AddRef'd originals. OM is unchanged or already restored; preflight
        // excludes output hazards, and the trusted callback cannot independently change them.
        unsafe {
            self.ctx.PSSetShaderResources(0, Some(&self.t0));
            self.ctx
                .PSSetShader(self.ps.shader.as_ref(), self.ps.slots());
            self.ctx
                .VSSetShader(self.vs.shader.as_ref(), self.vs.slots());
            self.ctx.RSSetState(self.rs.as_ref());
            self.ctx.RSSetViewports(Some(&self.viewports[..self.count]));
            self.ctx.IASetPrimitiveTopology(self.topology);
            self.ctx.IASetInputLayout(self.layout.as_ref());
        }
    }
}

/// The sole operation handed to the callback. Consume this witness to draw once, or
/// return without drawing. It does not expose a raw context, device, slots or new shaders.
/// A draw cannot be sent to a different thread:
/// ```compile_fail
/// use gge_gfx_d3d11::post_state::Triangle;
/// fn move_to_worker(op: Triangle<'_>) {
///     std::thread::scope(|scope| { scope.spawn(move || op.draw()); });
/// }
/// ```
pub struct Triangle<'a> {
    ctx: &'a ID3D11DeviceContext,
    _one_thread: PhantomData<Rc<()>>,
}
impl Triangle<'_> {
    pub fn draw(self) {
        // SAFETY: fixed vetted VS uses SV_VertexID and fixed PS loads one texture; exact known
        // prebound target/viewport and context validated immediately before this callback.
        unsafe {
            self.ctx.Draw(3, 0);
        }
    }
}

/// Immutable fixed preview program. Device-only setup holds no context lease;
/// the owner may generate the next source or read back a previous target while
/// this program is retained. It cannot be sent to a different render thread.
pub struct PreparedPost {
    device: ID3D11Device,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    rs: ID3D11RasterizerState,
    uav_slots: usize,
    _one_thread: PhantomData<Rc<()>>,
}
impl PreparedPost {
    /// Allocate the fixed shader and rasterizer objects once per owned device.
    /// # Safety
    /// The caller owns this native D3D11 device and calls from its owner thread
    /// (including devices created with SINGLETHREADED). No context is lent or
    /// bound by this setup. Never use an imported/unowned device.
    pub unsafe fn new(device: &ID3D11Device) -> Result<Self, PostError> {
        // SAFETY: device-only creation using fixed vetted bytecode/descriptor;
        // no immediate-context calls, no input/backing mutation.
        unsafe {
            let slots = match device.GetFeatureLevel() {
                D3D_FEATURE_LEVEL_11_0 => D3D11_PS_CS_UAV_REGISTER_COUNT as usize,
                D3D_FEATURE_LEVEL_11_1 => MAX_UAV,
                _ => return Err(PostError::UnsupportedLevel),
            };
            let (mut vs, mut ps, mut rs) = (None, None, None);
            device
                .CreateVertexShader(FS, None, Some(&mut vs))
                .map_err(|_| PostError::Device)?;
            device
                .CreatePixelShader(PS, None, Some(&mut ps))
                .map_err(|_| PostError::Device)?;
            let desc = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                DepthClipEnable: true.into(),
                ..Default::default()
            };
            device
                .CreateRasterizerState(&desc, Some(&mut rs))
                .map_err(|_| PostError::Device)?;
            Ok(Self {
                device: device.clone(),
                vs: vs.ok_or(PostError::Device)?,
                ps: ps.ok_or(PostError::Device)?,
                rs: rs.ok_or(PostError::Device)?,
                uav_slots: slots,
                _one_thread: PhantomData,
            })
        }
    }
}

pub struct PostScope<'a> {
    ctx: &'a ID3D11DeviceContext,
    device: ID3D11Device,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    rs: ID3D11RasterizerState,
    uav_slots: usize,
    _one_thread: PhantomData<Rc<()>>,
}
impl<'a> PostScope<'a> {
    /// One-shot setup and short lease, retained for existing callers. Repeated
    /// frames should prepare the immutable program once and attach per draw.
    /// # Safety
    /// The caller owns a real immediate context, confines it to the owner render thread
    /// for the entire lease, and does not issue interleaved calls through a second alias
    /// (including from the callback). All relevant resources must be ordinary owned native
    /// D3D11 allocations, not imported/shared/tiled/wrapped or otherwise aliased backing.
    /// This is *not* an API to acquire another process.
    pub unsafe fn attach(ctx: &'a ID3D11DeviceContext) -> Result<Self, PostError> {
        let device = Self::immediate_device(ctx)?;
        // SAFETY: same exact owned device on the exclusive owner thread.
        let program = unsafe { PreparedPost::new(&device) }?;
        Ok(Self::from_program(ctx, &program))
    }

    /// Short context lease over a previously prepared fixed program. The
    /// program is device-owned state, not an open lease on the producer.
    /// No shader/rasterizer creation, pipeline mutation or GPU wait occurs here;
    /// COM references are retained for the short draw scope only.
    /// # Safety
    /// Exactly the same exclusive context/thread/ordinary-resource contract as
    /// `attach`. Drop the returned scope *before* any producer/readback or
    /// other alias call. The fixed program must belong to this owned device.
    pub unsafe fn attach_prepared(
        ctx: &'a ID3D11DeviceContext,
        program: &PreparedPost,
    ) -> Result<Self, PostError> {
        let device = Self::immediate_device(ctx)?;
        if !same(&device, &program.device)? {
            return Err(PostError::ForeignDevice);
        }
        Ok(Self::from_program(ctx, program))
    }

    fn immediate_device(ctx: &ID3D11DeviceContext) -> Result<ID3D11Device, PostError> {
        // SAFETY: read-only actual live context qualification. Deferred or
        // foreign interfaces never grant a context lease.
        unsafe {
            if ctx.GetType() != D3D11_DEVICE_CONTEXT_IMMEDIATE {
                return Err(PostError::NotImmediate);
            }
            let device = ctx.GetDevice().map_err(|_| PostError::Device)?;
            let immediate = device
                .GetImmediateContext()
                .map_err(|_| PostError::Device)?;
            if !same(ctx, &immediate)? {
                return Err(PostError::NotImmediate);
            }
            Ok(device)
        }
    }

    fn from_program(ctx: &'a ID3D11DeviceContext, program: &PreparedPost) -> Self {
        Self {
            ctx,
            device: program.device.clone(),
            vs: program.vs.clone(),
            ps: program.ps.clone(),
            rs: program.rs.clone(),
            uav_slots: program.uav_slots,
            _one_thread: PhantomData,
        }
    }

    fn views(
        &self,
        input: &ID3D11ShaderResourceView,
        output: &ID3D11RenderTargetView,
    ) -> Result<(u32, u32), PostError> {
        // SAFETY: COM queries only; tagged unions read only after checking view dimensions.
        unsafe {
            if !same(
                &input.GetDevice().map_err(|_| PostError::Device)?,
                &self.device,
            )? || !same(
                &output.GetDevice().map_err(|_| PostError::Device)?,
                &self.device,
            )? {
                return Err(PostError::ForeignDevice);
            }
            let src = input.GetResource().map_err(|_| PostError::WrongView)?;
            let dst = output.GetResource().map_err(|_| PostError::WrongView)?;
            hazards::ordinary_resource(&src).map_err(|_| PostError::UnqualifiedOutputState)?;
            hazards::ordinary_resource(&dst).map_err(|_| PostError::UnqualifiedOutputState)?;
            if same(&src, &dst)? {
                return Err(PostError::Aliased);
            }
            let it: ID3D11Texture2D = src.cast().map_err(|_| PostError::WrongView)?;
            let ot: ID3D11Texture2D = dst.cast().map_err(|_| PostError::WrongView)?;
            let (mut i, mut o) = (
                D3D11_TEXTURE2D_DESC::default(),
                D3D11_TEXTURE2D_DESC::default(),
            );
            it.GetDesc(&mut i);
            ot.GetDesc(&mut o);
            let (mut sr, mut rt) = (
                D3D11_SHADER_RESOURCE_VIEW_DESC::default(),
                D3D11_RENDER_TARGET_VIEW_DESC::default(),
            );
            input.GetDesc(&mut sr);
            output.GetDesc(&mut rt);
            if [i, o].iter().any(|d| {
                d.MipLevels != 1
                    || d.ArraySize != 1
                    || d.SampleDesc.Count != 1
                    || d.SampleDesc.Quality != 0
            }) || sr.ViewDimension != D3D_SRV_DIMENSION_TEXTURE2D
                || rt.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE2D
                || sr.Format != DXGI_FORMAT_R32G32B32A32_FLOAT
                || i.Format != sr.Format
                || rt.Format != DXGI_FORMAT_R8G8B8A8_UNORM
                || o.Format != rt.Format
                || sr.Anonymous.Texture2D.MostDetailedMip != 0
                || sr.Anonymous.Texture2D.MipLevels != 1
                || rt.Anonymous.Texture2D.MipSlice != 0
            {
                return Err(PostError::WrongView);
            }
            if i.Width != o.Width
                || i.Height != o.Height
                || i.Width == 0
                || i.Height == 0
                || i.Width > 16384
                || i.Height > 16384
            {
                return Err(PostError::WrongSize);
            }
            Ok((i.Width, i.Height))
        }
    }

    fn allowed_state(&self, dst: Option<&ID3D11RenderTargetView>) -> Result<(), PostError> {
        let c = self.ctx;
        // SAFETY: read-only native getters over bounded arrays sized for FL11.0 or FL11.1.
        // Query bound RTVs first; when exactly slot zero is populated, pixel UAVs begin at 1.
        unsafe {
            let mut rtvs: [Option<ID3D11RenderTargetView>; MAX_RTV] = std::array::from_fn(|_| None);
            let mut depth = None;
            c.OMGetRenderTargets(Some(&mut rtvs), Some(&mut depth));
            if depth.is_some()
                || rtvs[1..].iter().any(Option::is_some)
                || match dst {
                    Some(dst) => !rtvs[0].as_ref().is_some_and(|v| same(v, dst) == Ok(true)),
                    None => rtvs[0].is_some(),
                }
            {
                return Err(PostError::OutputBinding);
            }
            let mut om: [Option<ID3D11UnorderedAccessView>; MAX_UAV] =
                std::array::from_fn(|_| None);
            let first_uav = usize::from(dst.is_some());
            c.OMGetRenderTargetsAndUnorderedAccessViews(
                None,
                None,
                first_uav as u32,
                Some(&mut om[first_uav..self.uav_slots]),
            );
            let mut cs: [Option<ID3D11UnorderedAccessView>; MAX_UAV] =
                std::array::from_fn(|_| None);
            c.CSGetUnorderedAccessViews(0, Some(&mut cs[..self.uav_slots]));
            let mut so: [Option<ID3D11Buffer>; D3D11_SO_BUFFER_SLOT_COUNT as usize] =
                std::array::from_fn(|_| None);
            c.SOGetTargets(Some(&mut so));
            let (mut gs, mut hs, mut ds, mut pred) = (None, None, None, None);
            c.GSGetShader(&mut gs, None, None);
            c.HSGetShader(&mut hs, None, None);
            c.DSGetShader(&mut ds, None, None);
            c.GetPredication(Some(&mut pred), None);
            if om.iter().any(Option::is_some)
                || cs.iter().any(Option::is_some)
                || so.iter().any(Option::is_some)
                || gs.is_some()
                || hs.is_some()
                || ds.is_some()
                || pred.is_some()
            {
                return Err(PostError::UnqualifiedStages);
            }
            let mut blend = None;
            let mut mask = 0;
            c.OMGetBlendState(Some(&mut blend), None, Some(&mut mask));
            if blend.is_some() || mask != u32::MAX {
                return Err(PostError::UnqualifiedOutputState);
            }
            Ok(())
        }
    }

    /// The caller separately attests a current owned scene-linear Rec.709 producer. The
    /// output must *already* be the sole writable RGBA8_UNORM RTV. This scope never rebinds
    /// OM, invents a source stage or resolves unsafe state by clearing the whole pipeline.
    pub fn with_post<T>(
        &mut self,
        source: Source,
        input: &ID3D11ShaderResourceView,
        output: &ID3D11RenderTargetView,
        callback: impl for<'scope> FnOnce(Triangle<'scope>) -> T,
    ) -> Result<T, PostError> {
        if source != Source::VerifiedOwnedLinear {
            return Err(PostError::UnknownSource);
        }
        let (w, h) = self.views(input, output)?;
        self.allowed_state(Some(output))?;
        let _restore = Saved::capture(self.ctx)?;
        Ok(self.bound_triangle(input, w, h, callback))
    }

    /// The same fixed pass, but the owned graph starts with an entirely empty OM.
    /// All refusal checks and the snapshot precede the first binding. The previous empty OM
    /// is restored on return/unwind. It does not make a target safe to bind by inspecting pixels.
    ///
    /// # Safety
    /// In addition to the attach lease, the caller owns output's backing resource exclusively:
    /// no alias may bind or otherwise use it during the operation. Native admission now
    /// inspects all shader stages and other readable bindings for backing-resource aliases;
    /// whole-resource conflicts refuse before any mutation.
    pub unsafe fn with_private_output<T>(
        &mut self,
        source: Source,
        input: &ID3D11ShaderResourceView,
        output: &ID3D11RenderTargetView,
        callback: impl for<'scope> FnOnce(Triangle<'scope>) -> T,
    ) -> Result<T, PostError> {
        if source != Source::VerifiedOwnedLinear {
            return Err(PostError::UnknownSource);
        }
        let (w, h) = self.views(input, output)?;
        self.allowed_state(None)?;
        let mut writes = Ids::default();
        writes
            .push_unique(hazards::resource(output).map_err(|_| PostError::Device)?)
            .map_err(|_| PostError::Aliased)?;
        hazards::reject_bound_reads(self.ctx, &writes).map_err(|error| match error {
            hazards::Hazard::Conflict => PostError::Aliased,
            hazards::Hazard::UnsupportedBacking => PostError::UnqualifiedOutputState,
            _ => PostError::Device,
        })?;
        let _restore = Saved::capture(self.ctx)?;
        struct EmptyOm<'a>(&'a ID3D11DeviceContext);
        impl Drop for EmptyOm<'_> {
            fn drop(&mut self) {
                // SAFETY: this scope changed the previously empty OM, no other aliases use it.
                unsafe {
                    self.0
                        .OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
                }
            }
        }
        let _empty = EmptyOm(self.ctx);
        // SAFETY: validated empty OM, exclusive private non-aliasing target from the lease.
        unsafe {
            self.ctx.OMSetRenderTargets(
                Some(&[Some(output.clone())]),
                None::<&ID3D11DepthStencilView>,
            );
        }
        Ok(self.bound_triangle(input, w, h, callback))
    }

    fn bound_triangle<T>(
        &self,
        input: &ID3D11ShaderResourceView,
        w: u32,
        h: u32,
        callback: impl for<'scope> FnOnce(Triangle<'scope>) -> T,
    ) -> T {
        // SAFETY: all failures above predate any state mutation; these fixed inputs form
        // the known post footprint. The guard owns every prior reference until callback exit.
        unsafe {
            self.ctx.IASetInputLayout(None);
            self.ctx
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.VSSetShader(&self.vs, None);
            self.ctx.PSSetShader(&self.ps, None);
            self.ctx
                .PSSetShaderResources(0, Some(&[Some(input.clone())]));
            self.ctx.RSSetState(&self.rs);
            self.ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: w as _,
                Height: h as _,
                MinDepth: 0.0,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
        }
        callback(Triangle {
            ctx: self.ctx,
            _one_thread: PhantomData,
        })
    }
}
