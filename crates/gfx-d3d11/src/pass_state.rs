//! Typed affected-state guard for explicitly owned D3D11 immediate-context passes.
//! No process/host acquisition, raw callback context, whole-pipeline ClearState,
//! GPU wait/readback or claim that bindings undo writes to resource contents.
mod stages;

use crate::{
    hazards::{self, CB, Ids, Outputs, RTV, SRV, UAV},
    raster::{self, Regions},
};
use stages::{Classes, SAMPLER, SavedBindings, Stage, classes};
use std::{marker::PhantomData, rc::Rc};
use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::Common::{
                DXGI_FORMAT, DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_D32_FLOAT_S8X24_UINT,
                DXGI_FORMAT_R32_UINT, DXGI_FORMAT_UNKNOWN,
            },
        },
    },
    core::{BOOL, Interface},
};

const REGIONS: usize = D3D11_VIEWPORT_AND_SCISSORRECT_OBJECT_COUNT_PER_PIPELINE as usize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PassError {
    NotImmediate,
    UnsupportedLevel,
    Device,
    ForeignDevice,
    UnsupportedBacking,
    Removed(i32),
    Range,
    InvalidClasses,
    InvalidConstants,
    InvalidTarget,
    InvalidRaster,
    InvalidOutputState,
    InvalidDispatch,
    Aliased,
    UnsupportedOutput,
    StreamOutput,
    UnexpectedCount,
    UnrestorableConstants,
}
impl From<hazards::Hazard> for PassError {
    fn from(error: hazards::Hazard) -> Self {
        match error {
            hazards::Hazard::Device => Self::Device,
            hazards::Hazard::ForeignDevice => Self::ForeignDevice,
            hazards::Hazard::UnsupportedBacking => Self::UnsupportedBacking,
            hazards::Hazard::Capacity => Self::Range,
            hazards::Hazard::Conflict => Self::Aliased,
            hazards::Hazard::UnsupportedOutput => Self::UnsupportedOutput,
            hazards::Hazard::StreamOutput => Self::StreamOutput,
        }
    }
}
#[derive(Debug, Eq, PartialEq)]
pub enum PassOutcome<T> {
    Bypassed,
    Executed(T),
}

/// One exact contiguous range of native slots. Empty means untouched, `None` within
/// the supplied range explicitly binds null. Ranges may start at nonzero/high slots.
pub struct Range<'a, T> {
    pub start: u32,
    pub values: &'a [Option<T>],
}
impl<T> Default for Range<'_, T> {
    fn default() -> Self {
        Self {
            start: 0,
            values: &[],
        }
    }
}
impl<T> Range<'_, T> {
    fn validate(&self, limit: usize) -> Result<(), PassError> {
        if (self.start as usize)
            .checked_add(self.values.len())
            .is_none_or(|end| end > limit)
        {
            return Err(PassError::Range);
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct Bindings<'a> {
    pub constants: Range<'a, ID3D11Buffer>,
    pub reads: Range<'a, ID3D11ShaderResourceView>,
    pub samplers: Range<'a, ID3D11SamplerState>,
}
impl Bindings<'_> {
    fn admit(&self, device: usize, reads: &mut Ids) -> Result<(), PassError> {
        self.constants.validate(CB)?;
        self.reads.validate(SRV)?;
        self.samplers.validate(SAMPLER)?;
        for buffer in self.constants.values.iter().flatten() {
            hazards::check_device(buffer, device)?;
            let mut desc = D3D11_BUFFER_DESC::default();
            // SAFETY: native owned device child; descriptor query does not bind anything.
            unsafe { buffer.GetDesc(&mut desc) };
            if desc.BindFlags & D3D11_BIND_CONSTANT_BUFFER.0 as u32 == 0
                || desc.ByteWidth == 0
                || !desc.ByteWidth.is_multiple_of(16)
                || desc.ByteWidth / 16 > D3D11_REQ_CONSTANT_BUFFER_ELEMENT_COUNT
            {
                return Err(PassError::InvalidConstants);
            }
            reads.read(hazards::buffer_identity(buffer)?)?;
        }
        for view in self.reads.values.iter().flatten() {
            hazards::check_device(view, device)?;
            reads.read(hazards::resource(view)?)?;
        }
        for sampler in self.samplers.values.iter().flatten() {
            hazards::check_device(sampler, device)?;
        }
        Ok(())
    }
}

/// Shader and exact compatible dynamic linkage instances, supplied by a trusted owned
/// SM5 producer. The caller must attest the compiled shader's declared resource slots.
pub struct Shader<'a, S> {
    pub shader: &'a S,
    pub classes: &'a [Option<ID3D11ClassInstance>],
}
impl<S: Interface> Shader<'_, S> {
    fn admit(&self, device: usize) -> Result<(), PassError> {
        hazards::check_device(self.shader, device)?;
        if self.classes.len() > 256 || self.classes.iter().any(Option::is_none) {
            return Err(PassError::InvalidClasses);
        }
        for instance in self.classes.iter().flatten() {
            hazards::check_device(instance, device)?;
        }
        Ok(())
    }
}

/// Fullscreen triangle graphics pass. The VS must consume only SV_VertexID and declared
/// inputs; no vertex/index buffer mutation or geometry/patch/stream-output programming.
/// Output views are distinct, single-mip, single-slice, single-sample Texture2D resources.
/// No pixel UAV writes: contexts with any attached OM UAV or SO target are refused.
pub struct Graphics<'a> {
    pub vertex: Shader<'a, ID3D11VertexShader>,
    pub pixel: Shader<'a, ID3D11PixelShader>,
    pub vertex_bindings: Bindings<'a>,
    pub pixel_bindings: Bindings<'a>,
    pub targets: &'a [Option<ID3D11RenderTargetView>],
    pub depth: Option<&'a ID3D11DepthStencilView>,
    pub blend: Option<&'a ID3D11BlendState>,
    pub blend_factor: [f32; 4],
    pub sample_mask: u32,
    pub depth_stencil: Option<&'a ID3D11DepthStencilState>,
    pub stencil_ref: u32,
    pub rasterizer: Option<&'a ID3D11RasterizerState>,
    pub viewports: &'a [D3D11_VIEWPORT],
    pub scissors: &'a [RECT],
}
fn texture_extent<T: Interface>(view: &T) -> Result<(u32, u32), PassError> {
    let view = view
        .cast::<ID3D11View>()
        .map_err(|_| PassError::InvalidTarget)?;
    // SAFETY: verify the live object's actual typed texture descriptor before binding.
    let native = unsafe { view.GetResource() }.map_err(|_| PassError::InvalidTarget)?;
    let texture = native
        .cast::<ID3D11Texture2D>()
        .map_err(|_| PassError::InvalidTarget)?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };
    if desc.Width == 0
        || desc.Height == 0
        || desc.ArraySize != 1
        || desc.MipLevels != 1
        || desc.SampleDesc.Count != 1
        || desc.SampleDesc.Quality != 0
    {
        return Err(PassError::InvalidTarget);
    }
    Ok((desc.Width, desc.Height))
}
fn extend_extent(extent: &mut Option<(u32, u32)>, next: (u32, u32)) -> Result<(), PassError> {
    if extent.is_some_and(|old| old != next) {
        return Err(PassError::InvalidTarget);
    }
    *extent = Some(next);
    Ok(())
}
fn dual_source(factor: D3D11_BLEND) -> bool {
    matches!(
        factor,
        D3D11_BLEND_SRC1_COLOR
            | D3D11_BLEND_INV_SRC1_COLOR
            | D3D11_BLEND_SRC1_ALPHA
            | D3D11_BLEND_INV_SRC1_ALPHA
    )
}
fn qualify_output_state(
    pass: &Graphics<'_>,
    device_id: usize,
    device: &ID3D11Device,
    formats: &[DXGI_FORMAT; RTV],
    depth_format: Option<DXGI_FORMAT>,
) -> Result<(), PassError> {
    if let Some(blend) = pass.blend {
        hazards::check_device(blend, device_id)?;
        let mut desc = D3D11_BLEND_DESC::default();
        // SAFETY: actual live state and exact initialized descriptor, read-only.
        unsafe { blend.GetDesc(&mut desc) };
        if let Ok(extended) = blend.cast::<ID3D11BlendState1>() {
            let mut extended_desc = D3D11_BLEND_DESC1::default();
            // SAFETY: native extended logic-op state is outside the qualified path.
            unsafe { extended.GetDesc1(&mut extended_desc) };
            if extended_desc
                .RenderTarget
                .iter()
                .any(|target| target.LogicOpEnable.as_bool())
            {
                return Err(PassError::InvalidOutputState);
            }
        }
        for (index, format) in formats.iter().enumerate() {
            if *format == DXGI_FORMAT_UNKNOWN {
                continue;
            }
            let actual = &desc.RenderTarget[if desc.IndependentBlendEnable.as_bool() {
                index
            } else {
                0
            }];
            if !actual.BlendEnable.as_bool() {
                continue;
            }
            if [
                actual.SrcBlend,
                actual.DestBlend,
                actual.SrcBlendAlpha,
                actual.DestBlendAlpha,
            ]
            .into_iter()
            .any(dual_source)
            {
                // Dual-source blend requires a special matching pixel output signature
                // (and render target restrictions) not qualified by this finite pass.
                return Err(PassError::InvalidOutputState);
            }
            // SAFETY: actual admitted typed RTV format; query native blendable support
            // before any setters, not after a potentially invalid draw.
            let support = unsafe { device.CheckFormatSupport(*format) }
                .map_err(|_| PassError::InvalidOutputState)?;
            if support & (D3D11_FORMAT_SUPPORT_BLENDABLE.0 as u32) == 0 {
                return Err(PassError::InvalidOutputState);
            }
        }
    }
    if let Some(state) = pass.depth_stencil {
        hazards::check_device(state, device_id)?;
        let mut desc = D3D11_DEPTH_STENCIL_DESC::default();
        unsafe { state.GetDesc(&mut desc) };
        if desc.StencilEnable.as_bool()
            && !matches!(
                depth_format,
                Some(DXGI_FORMAT_D24_UNORM_S8_UINT | DXGI_FORMAT_D32_FLOAT_S8X24_UINT)
            )
        {
            return Err(PassError::InvalidOutputState);
        }
    }
    Ok(())
}
impl Graphics<'_> {
    fn admit(
        &self,
        device: usize,
        native_device: &ID3D11Device,
        reads: &mut Ids,
        writes: &mut Ids,
    ) -> Result<(), PassError> {
        self.vertex.admit(device)?;
        self.pixel.admit(device)?;
        self.vertex_bindings.admit(device, reads)?;
        self.pixel_bindings.admit(device, reads)?;
        if self.targets.len() > RTV {
            return Err(PassError::Range);
        }
        let mut extent = None;
        let mut formats = [DXGI_FORMAT_UNKNOWN; RTV];
        let mut depth_format = None;
        for (index, view) in self.targets.iter().enumerate() {
            let Some(view) = view else {
                continue;
            };
            hazards::check_device(view, device)?;
            let mut desc = D3D11_RENDER_TARGET_VIEW_DESC::default();
            // SAFETY: actual RTV descriptor; read union member only for matching tag.
            unsafe {
                view.GetDesc(&mut desc);
                if desc.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE2D
                    || desc.Anonymous.Texture2D.MipSlice != 0
                    || desc.Format == DXGI_FORMAT_UNKNOWN
                {
                    return Err(PassError::InvalidTarget);
                }
            }
            formats[index] = desc.Format;
            extend_extent(&mut extent, texture_extent(view)?)?;
            writes.push_unique(hazards::resource(view)?)?;
        }
        if let Some(view) = self.depth {
            hazards::check_device(view, device)?;
            let mut desc = D3D11_DEPTH_STENCIL_VIEW_DESC::default();
            // SAFETY: checked DSV descriptor/view dimension, actual native object.
            unsafe {
                view.GetDesc(&mut desc);
                if desc.ViewDimension != D3D11_DSV_DIMENSION_TEXTURE2D
                    || desc.Anonymous.Texture2D.MipSlice != 0
                    || desc.Format == DXGI_FORMAT_UNKNOWN
                    || desc.Flags != 0
                {
                    return Err(PassError::InvalidTarget);
                }
            }
            depth_format = Some(desc.Format);
            extend_extent(&mut extent, texture_extent(view)?)?;
            writes.push_unique(hazards::resource(view)?)?;
        }
        let (width, height) = extent.ok_or(PassError::InvalidTarget)?;
        if self.viewports.is_empty()
            || raster::validate(Regions {
                viewports: Some(self.viewports),
                scissors: Some(self.scissors),
            })
            .is_err()
            || self.viewports.iter().any(|v| {
                v.TopLeftX < 0.0
                    || v.TopLeftY < 0.0
                    || f64::from(v.TopLeftX) + f64::from(v.Width) > f64::from(width)
                    || f64::from(v.TopLeftY) + f64::from(v.Height) > f64::from(height)
            })
        {
            return Err(PassError::InvalidRaster);
        }
        if self.stencil_ref > 255 || self.blend_factor.iter().any(|f| !(0.0..=1.0).contains(f)) {
            return Err(PassError::InvalidOutputState);
        }
        qualify_output_state(self, device, native_device, &formats, depth_format)?;
        if let Some(value) = self.rasterizer {
            hazards::check_device(value, device)?;
            if let Ok(extended) = value.cast::<ID3D11RasterizerState1>() {
                let mut desc = D3D11_RASTERIZER_DESC1::default();
                // SAFETY: actual extended state descriptor; forced sampling has OM/depth
                // constraints outside this ordinary single-sample graphics footprint.
                unsafe { extended.GetDesc1(&mut desc) };
                if desc.ForcedSampleCount != 0 {
                    return Err(PassError::InvalidRaster);
                }
            }
        }
        reads.reject_overlap(writes)?;
        Ok(())
    }
}

/// Compute pass with exact CS output UAV range; unrelated slots remain bound. Both new
/// and restored UAV bindings use KEEP counters; actual writes/counter activity in the
/// explicitly owned new outputs are not undone. The shader may read/write ONLY declared
/// slots (and its actual linked classes must match); no undisclosed UAV effects are safe.
pub struct Compute<'a> {
    pub shader: Shader<'a, ID3D11ComputeShader>,
    pub bindings: Bindings<'a>,
    pub outputs: Range<'a, ID3D11UnorderedAccessView>,
    pub groups: [u32; 3],
}
impl Compute<'_> {
    fn admit(
        &self,
        device: usize,
        limit: usize,
        reads: &mut Ids,
        writes: &mut Ids,
    ) -> Result<(), PassError> {
        self.shader.admit(device)?;
        self.bindings.admit(device, reads)?;
        self.outputs.validate(limit)?;
        if self.outputs.values.iter().all(Option::is_none)
            || self
                .groups
                .iter()
                .any(|n| !(1..=D3D11_CS_DISPATCH_MAX_THREAD_GROUPS_PER_DIMENSION).contains(n))
        {
            return Err(PassError::InvalidDispatch);
        }
        for view in self.outputs.values.iter().flatten() {
            hazards::check_device(view, device)?;
            writes.push_unique(hazards::resource(view)?)?;
        }
        reads.reject_overlap(writes)?;
        Ok(())
    }
}

/// Render-thread-only single-use witnesses. No raw context or setters escape the guard.
pub struct Draw<'a> {
    ctx: &'a ID3D11DeviceContext,
    _thread: PhantomData<Rc<()>>,
}
impl Draw<'_> {
    pub fn draw(self) {
        // SAFETY: admitted renderer owns the immediate context, exact fullscreen bindings.
        unsafe { self.ctx.Draw(3, 0) };
    }
}
pub struct Dispatch<'a> {
    ctx: &'a ID3D11DeviceContext,
    groups: [u32; 3],
    _thread: PhantomData<Rc<()>>,
}
impl Dispatch<'_> {
    pub fn dispatch(self) {
        let [x, y, z] = self.groups;
        // SAFETY: admitted exact group dimensions and checked owned CS bindings.
        unsafe { self.ctx.Dispatch(x, y, z) };
    }
}

struct Predicate {
    object: Option<ID3D11Predicate>,
    value: bool,
}
impl Predicate {
    fn capture(ctx: &ID3D11DeviceContext) -> Self {
        let (mut object, mut value) = (None, BOOL(0));
        // SAFETY: valid initialized outputs, exact native predication state.
        unsafe { ctx.GetPredication(Some(&mut object), Some(&mut value)) };
        Self {
            object,
            value: value.as_bool(),
        }
    }
    fn restore(&self, ctx: &ID3D11DeviceContext) {
        // SAFETY: retained original actual predicate with its exact BOOL semantics.
        unsafe { ctx.SetPredication(self.object.as_ref(), self.value) };
    }
}
fn set_uavs(ctx: &ID3D11DeviceContext, start: u32, values: &[Option<ID3D11UnorderedAccessView>]) {
    if values.is_empty() {
        return;
    }
    let keep = [u32::MAX; UAV];
    // SAFETY: validated feature-level bounded contiguous slots; KEEP avoids resetting
    // hidden append/consume counters of original views or caller-owned new outputs.
    unsafe {
        ctx.CSSetUnorderedAccessViews(
            start,
            values.len() as u32,
            Some(values.as_ptr()),
            Some(keep.as_ptr()),
        )
    };
}

struct GraphicsSaved<'a> {
    ctx: &'a ID3D11DeviceContext,
    ctx1: Option<&'a ID3D11DeviceContext1>,
    layout: Option<ID3D11InputLayout>,
    topology: D3D_PRIMITIVE_TOPOLOGY,
    vs: Classes<ID3D11VertexShader>,
    ps: Classes<ID3D11PixelShader>,
    gs: Classes<ID3D11GeometryShader>,
    hs: Classes<ID3D11HullShader>,
    ds: Classes<ID3D11DomainShader>,
    vertex: SavedBindings,
    pixel: SavedBindings,
    outputs: Outputs,
    blend: Option<ID3D11BlendState>,
    factor: [f32; 4],
    mask: u32,
    ds_state: Option<ID3D11DepthStencilState>,
    stencil_ref: u32,
    rs: Option<ID3D11RasterizerState>,
    viewports: [D3D11_VIEWPORT; REGIONS],
    viewport_count: usize,
    scissors: [RECT; REGIONS],
    scissor_count: usize,
    predicate: Predicate,
}
impl<'a> GraphicsSaved<'a> {
    fn capture(
        scope: &'a PassScope<'_>,
        pass: &Graphics<'_>,
        outputs: Outputs,
    ) -> Result<Self, PassError> {
        let ctx = scope.ctx;
        let ctx1 = scope.ctx1.as_ref();
        let vertex = SavedBindings::capture(
            ctx,
            ctx1,
            scope.offsetting,
            Stage::Vertex,
            &pass.vertex_bindings,
        )?;
        let pixel = SavedBindings::capture(
            ctx,
            ctx1,
            scope.offsetting,
            Stage::Pixel,
            &pass.pixel_bindings,
        )?;
        // SAFETY: owner controls the live context; fixed arrays are exactly Native API limits.
        unsafe {
            let vs = Classes::capture(|s, a, n| ctx.VSGetShader(s, Some(a), Some(n)))?;
            let ps = Classes::capture(|s, a, n| ctx.PSGetShader(s, Some(a), Some(n)))?;
            let gs = Classes::capture(|s, a, n| ctx.GSGetShader(s, Some(a), Some(n)))?;
            let hs = Classes::capture(|s, a, n| ctx.HSGetShader(s, Some(a), Some(n)))?;
            let ds = Classes::capture(|s, a, n| ctx.DSGetShader(s, Some(a), Some(n)))?;
            let (mut blend, mut factor, mut mask) = (None, [0.0; 4], 0);
            ctx.OMGetBlendState(Some(&mut blend), Some(&mut factor), Some(&mut mask));
            let (mut ds_state, mut stencil_ref) = (None, 0);
            ctx.OMGetDepthStencilState(Some(&mut ds_state), Some(&mut stencil_ref));
            let mut viewports = [D3D11_VIEWPORT::default(); REGIONS];
            let mut scissors = [RECT::default(); REGIONS];
            let (mut viewport_count, mut scissor_count) = (REGIONS as u32, REGIONS as u32);
            ctx.RSGetViewports(&mut viewport_count, Some(viewports.as_mut_ptr()));
            ctx.RSGetScissorRects(&mut scissor_count, Some(scissors.as_mut_ptr()));
            if viewport_count as usize > REGIONS || scissor_count as usize > REGIONS {
                return Err(PassError::UnexpectedCount);
            }
            Ok(Self {
                ctx,
                ctx1,
                layout: ctx.IAGetInputLayout().ok(),
                topology: ctx.IAGetPrimitiveTopology(),
                vs,
                ps,
                gs,
                hs,
                ds,
                vertex,
                pixel,
                outputs,
                blend,
                factor,
                mask,
                ds_state,
                stencil_ref,
                rs: ctx.RSGetState().ok(),
                viewports,
                viewport_count: viewport_count as usize,
                scissors,
                scissor_count: scissor_count as usize,
                predicate: Predicate::capture(ctx),
            })
        }
    }
}
impl Drop for GraphicsSaved<'_> {
    fn drop(&mut self) {
        // Remove temporary reads/outputs in hazard-safe order, restore old outputs
        // first, then old reads, and finally original program/IA/raster/predication.
        self.vertex.clear_reads(self.ctx);
        self.pixel.clear_reads(self.ctx);
        // SAFETY: exact native AddRef'd originals; OM UAV/SO remained untouched and were
        // admitted empty. D3D11 reports effective RTV slots, not trailing-null NumRTVs.
        unsafe {
            self.ctx
                .OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            let count = self.outputs.rtv_count();
            self.ctx.OMSetRenderTargets(
                (count != 0).then_some(&self.outputs.rtvs[..count]),
                self.outputs.depth.as_ref(),
            );
            self.ctx
                .OMSetBlendState(self.blend.as_ref(), Some(&self.factor), self.mask);
            self.ctx
                .OMSetDepthStencilState(self.ds_state.as_ref(), self.stencil_ref);
        }
        self.vertex.restore(self.ctx, self.ctx1);
        self.pixel.restore(self.ctx, self.ctx1);
        // SAFETY: each shader/class pair and exact viewport/scissor count from native snapshot.
        unsafe {
            self.ctx.VSSetShader(self.vs.shader(), self.vs.slots());
            self.ctx.PSSetShader(self.ps.shader(), self.ps.slots());
            self.ctx.GSSetShader(self.gs.shader(), self.gs.slots());
            self.ctx.HSSetShader(self.hs.shader(), self.hs.slots());
            self.ctx.DSSetShader(self.ds.shader(), self.ds.slots());
            self.ctx.RSSetState(self.rs.as_ref());
            self.ctx
                .RSSetViewports(Some(&self.viewports[..self.viewport_count]));
            self.ctx
                .RSSetScissorRects(Some(&self.scissors[..self.scissor_count]));
            self.ctx.IASetInputLayout(self.layout.as_ref());
            self.ctx.IASetPrimitiveTopology(self.topology);
        }
        self.predicate.restore(self.ctx);
    }
}

struct ComputeSaved<'a> {
    ctx: &'a ID3D11DeviceContext,
    ctx1: Option<&'a ID3D11DeviceContext1>,
    shader: Classes<ID3D11ComputeShader>,
    bindings: SavedBindings,
    outputs: [Option<ID3D11UnorderedAccessView>; UAV],
    start: u32,
    count: usize,
    predicate: Predicate,
}
impl<'a> ComputeSaved<'a> {
    fn capture(scope: &'a PassScope<'_>, pass: &Compute<'_>) -> Result<Self, PassError> {
        let ctx = scope.ctx;
        let ctx1 = scope.ctx1.as_ref();
        let bindings =
            SavedBindings::capture(ctx, ctx1, scope.offsetting, Stage::Compute, &pass.bindings)?;
        let mut outputs = std::array::from_fn(|_| None);
        let count = pass.outputs.values.len();
        // SAFETY: exact previously validated touched UAV interval, and native shader slots.
        let shader = unsafe {
            ctx.CSGetUnorderedAccessViews(pass.outputs.start, Some(&mut outputs[..count]));
            Classes::capture(|s, a, n| ctx.CSGetShader(s, Some(a), Some(n)))?
        };
        Ok(Self {
            ctx,
            ctx1,
            shader,
            bindings,
            outputs,
            start: pass.outputs.start,
            count,
            predicate: Predicate::capture(ctx),
        })
    }
}
impl Drop for ComputeSaved<'_> {
    fn drop(&mut self) {
        self.bindings.clear_reads(self.ctx);
        let empty: [Option<ID3D11UnorderedAccessView>; UAV] = std::array::from_fn(|_| None);
        set_uavs(self.ctx, self.start, &empty[..self.count]);
        set_uavs(self.ctx, self.start, &self.outputs[..self.count]);
        self.bindings.restore(self.ctx, self.ctx1);
        // SAFETY: captured native shader/class references, same serialized context.
        unsafe {
            self.ctx
                .CSSetShader(self.shader.shader(), self.shader.slots());
        }
        self.predicate.restore(self.ctx);
    }
}

/// Explicit single-owner immediate context lease. All snapshots are bounded stack arrays;
/// ordinary render-thread work does not allocate Rust vectors, wait for the GPU or map data.
/// No state restoration promise on a removed device, process abort or broken unsafe lease.
pub struct PassScope<'a> {
    ctx: &'a ID3D11DeviceContext,
    ctx1: Option<ID3D11DeviceContext1>,
    device: ID3D11Device,
    device_id: usize,
    uav_count: usize,
    offsetting: bool,
    _thread: PhantomData<Rc<()>>,
}
impl<'a> PassScope<'a> {
    /// # Safety
    /// The caller explicitly owns/legitimately controls this immediate context and device
    /// on one render thread, with no interleaved mutation through any other interface or
    /// callback alias for the entire lease. Every relevant binding/resource belongs to
    /// ordinary owned native D3D11 allocations; separately opened shared handles,
    /// tiled/page aliases, imported/wrapped DXGI backing and non-native adapters are
    /// not a supported resource-identity domain. No external process/hook can obtain a lease.
    pub unsafe fn attach(ctx: &'a ID3D11DeviceContext) -> Result<Self, PassError> {
        // SAFETY: caller provides live single-owner context; read-only queries only.
        unsafe {
            if ctx.GetType() != D3D11_DEVICE_CONTEXT_IMMEDIATE {
                return Err(PassError::NotImmediate);
            }
            let device = ctx.GetDevice().map_err(|_| PassError::Device)?;
            let uav_count = match device.GetFeatureLevel() {
                D3D_FEATURE_LEVEL_11_0 => D3D11_PS_CS_UAV_REGISTER_COUNT as usize,
                D3D_FEATURE_LEVEL_11_1 => UAV,
                _ => return Err(PassError::UnsupportedLevel),
            };
            device
                .GetDeviceRemovedReason()
                .map_err(|e| PassError::Removed(e.code().0))?;
            let mut options = D3D11_FEATURE_DATA_D3D11_OPTIONS::default();
            let offsetting = device
                .CheckFeatureSupport(
                    D3D11_FEATURE_D3D11_OPTIONS,
                    (&mut options as *mut D3D11_FEATURE_DATA_D3D11_OPTIONS).cast(),
                    size_of_val(&options) as u32,
                )
                .is_ok()
                && options.ConstantBufferOffsetting.as_bool();
            let ctx1 = ctx.cast::<ID3D11DeviceContext1>().ok();
            let device_id = hazards::identity(&device)?;
            Ok(Self {
                ctx,
                ctx1,
                device,
                device_id,
                uav_count,
                offsetting,
                _thread: PhantomData,
            })
        }
    }
    fn live(&self) -> Result<(), PassError> {
        // SAFETY: actual retained device; query does not wait or read pixels.
        unsafe { self.device.GetDeviceRemovedReason() }.map_err(|e| PassError::Removed(e.code().0))
    }
    fn reject_hazards(
        &self,
        reads: &Ids,
        writes: &Ids,
        outputs: &Outputs,
    ) -> Result<(), PassError> {
        outputs.reject_overlaps(reads)?;
        outputs.reject_overlaps(writes)?;
        hazards::reject_bound_reads(self.ctx, writes)?;
        Ok(())
    }
    /// A disabled pass neither validates nor binds anything, nor invokes the callback.
    ///
    /// # Safety
    /// The caller attests these are current owned resources (not stale cached views),
    /// writable backing belongs exclusively to this pass, shader linkage is compatible,
    /// VS consumes only SV_VertexID, both shaders read solely the declared bindings,
    /// and their actual linkage/output signatures are compatible with the typed views
    /// and native blend/depth/raster states. Admission rejects known unsupported state
    /// combinations, not arbitrary opaque shader signature mismatches.
    /// No pixel UAV/SO writes, imported/shared/tiled/wrapped/aliased backing or interleaved
    /// raw-context use. Native COM identity is not proof of distinct imported allocations.
    /// State restoration is not
    /// restoration of resource contents or a guarantee of valid shader semantics.
    pub unsafe fn with_graphics<T>(
        &mut self,
        enabled: bool,
        pass: &Graphics<'_>,
        callback: impl for<'scope> FnOnce(Draw<'scope>) -> T,
    ) -> Result<PassOutcome<T>, PassError> {
        if !enabled {
            return Ok(PassOutcome::Bypassed);
        }
        self.live()?;
        let (mut reads, mut writes) = (Ids::default(), Ids::default());
        pass.admit(self.device_id, &self.device, &mut reads, &mut writes)?;
        let outputs = Outputs::capture(self.ctx, self.uav_count)?;
        outputs.qualify_graphics()?;
        self.reject_hazards(&reads, &writes, &outputs)?;
        let saved = GraphicsSaved::capture(self, pass, outputs)?;
        // SAFETY: all admission, exact snapshots and output compatibility precede
        // any setter. Only the finite graphics footprint below is changed.
        unsafe {
            self.ctx.SetPredication(None::<&ID3D11Predicate>, false);
            self.ctx.IASetInputLayout(None);
            self.ctx
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.ctx.GSSetShader(None, None);
            self.ctx.HSSetShader(None, None);
            self.ctx.DSSetShader(None, None);
            self.ctx.OMSetRenderTargets(
                (!pass.targets.is_empty()).then_some(pass.targets),
                pass.depth,
            );
            self.ctx
                .OMSetBlendState(pass.blend, Some(&pass.blend_factor), pass.sample_mask);
            self.ctx
                .OMSetDepthStencilState(pass.depth_stencil, pass.stencil_ref);
            self.ctx.RSSetState(pass.rasterizer);
            self.ctx.RSSetViewports(Some(pass.viewports));
            self.ctx.RSSetScissorRects(Some(pass.scissors));
            self.ctx
                .VSSetShader(pass.vertex.shader, classes(&pass.vertex));
            self.ctx
                .PSSetShader(pass.pixel.shader, classes(&pass.pixel));
        }
        Stage::Vertex.bind(self.ctx, &pass.vertex_bindings);
        Stage::Pixel.bind(self.ctx, &pass.pixel_bindings);
        let value = callback(Draw {
            ctx: self.ctx,
            _thread: PhantomData,
        });
        drop(saved);
        self.live()?;
        Ok(PassOutcome::Executed(value))
    }
    /// # Safety
    /// The owner attests current, exclusive outputs and shader/class compatibility;
    /// the actual CS may use only the declared CB/SRV/sampler/UAV slots. All relevant
    /// native allocations are ordinary owned/nonshared/nontiled, not imported/wrapped.
    /// Unrelated
    /// bindings remain live, not permission for the shader to access them. Neither
    /// a dispatch nor this guard promises to restore any modified data/counters.
    pub unsafe fn with_compute<T>(
        &mut self,
        enabled: bool,
        pass: &Compute<'_>,
        callback: impl for<'scope> FnOnce(Dispatch<'scope>) -> T,
    ) -> Result<PassOutcome<T>, PassError> {
        // SAFETY: identical admitted owner contract; no extra target mutation.
        unsafe { self.with_compute_inner(enabled, pass, None, callback) }
    }
    /// Narrow crate-owned graph histogram writer. Qualify the exact whole
    /// ordinary 256-element R32_UINT buffer view before any mutation; its zero
    /// clear occurs only after the regular hazard/admission/state snapshot.
    /// No arbitrary clear view or counter operations escape the guard.
    pub(crate) unsafe fn with_histogram_compute<T>(
        &mut self,
        pass: &Compute<'_>,
        callback: impl for<'scope> FnOnce(Dispatch<'scope>) -> T,
    ) -> Result<PassOutcome<T>, PassError> {
        let [Some(uav)] = pass.outputs.values else {
            return Err(PassError::InvalidTarget);
        };
        if pass.outputs.start != 0 {
            return Err(PassError::InvalidTarget);
        }
        // SAFETY: read-only actual descriptor queries, exact live owned view.
        unsafe {
            let mut view = D3D11_UNORDERED_ACCESS_VIEW_DESC::default();
            uav.GetDesc(&mut view);
            if view.Format != DXGI_FORMAT_R32_UINT
                || view.ViewDimension != D3D11_UAV_DIMENSION_BUFFER
                || view.Anonymous.Buffer.FirstElement != 0
                || view.Anonymous.Buffer.NumElements != 256
                || view.Anonymous.Buffer.Flags != 0
            {
                return Err(PassError::InvalidTarget);
            }
            let buffer = uav
                .GetResource()
                .map_err(|_| PassError::Device)?
                .cast::<ID3D11Buffer>()
                .map_err(|_| PassError::InvalidTarget)?;
            let mut desc = D3D11_BUFFER_DESC::default();
            buffer.GetDesc(&mut desc);
            if desc.ByteWidth != 1024
                || desc.Usage != D3D11_USAGE_DEFAULT
                || desc.BindFlags
                    != (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32
                || desc.CPUAccessFlags != 0
                || desc.MiscFlags != 0
                || desc.StructureByteStride != 0
            {
                return Err(PassError::InvalidTarget);
            }
            self.with_compute_inner(true, pass, Some(uav), callback)
        }
    }
    unsafe fn with_compute_inner<T>(
        &mut self,
        enabled: bool,
        pass: &Compute<'_>,
        zero_histogram: Option<&ID3D11UnorderedAccessView>,
        callback: impl for<'scope> FnOnce(Dispatch<'scope>) -> T,
    ) -> Result<PassOutcome<T>, PassError> {
        if !enabled {
            return Ok(PassOutcome::Bypassed);
        }
        self.live()?;
        let (mut reads, mut writes) = (Ids::default(), Ids::default());
        pass.admit(self.device_id, self.uav_count, &mut reads, &mut writes)?;
        let outputs = Outputs::capture(self.ctx, self.uav_count)?;
        self.reject_hazards(&reads, &writes, &outputs)?;
        let saved = ComputeSaved::capture(self, pass)?;
        drop(outputs);
        // SAFETY: the finite admitted CS bindings and outputs are isolated from all
        // existing resource aliases; state snapshot and no mutation failures precede.
        unsafe {
            self.ctx.SetPredication(None::<&ID3D11Predicate>, false);
            self.ctx
                .CSSetShader(pass.shader.shader, classes(&pass.shader));
        }
        set_uavs(self.ctx, pass.outputs.start, pass.outputs.values);
        Stage::Compute.bind(self.ctx, &pass.bindings);
        if let Some(histogram) = zero_histogram {
            // SAFETY: exact qualified currently admitted whole u0 buffer,
            // regular hazard checks and complete restore snapshot succeeded.
            unsafe { self.ctx.ClearUnorderedAccessViewUint(histogram, &[0; 4]) };
        }
        let value = callback(Dispatch {
            ctx: self.ctx,
            groups: pass.groups,
            _thread: PhantomData,
        });
        drop(saved);
        self.live()?;
        Ok(PassOutcome::Executed(value))
    }
}
