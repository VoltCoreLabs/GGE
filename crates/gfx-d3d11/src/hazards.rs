//! Bounded, read-only canonical resource-identity admission for owned D3D11 passes.
//! Comparing entire resource identities is deliberately conservative: disjoint subresources
//! are not admitted as aliases. Imported/shared/tiled backing may have distinct COM objects
//! for one allocation, so refuse detectable such resources in every relevant binding. The
//! owner must also attest ordinary local native D3D11 allocations, never imported/wrapped
//! or otherwise independently aliased backing. No setter, readback or GPU wait here.
use windows::{
    Win32::Graphics::Direct3D11::*,
    core::{IUnknown, Interface},
};

pub(crate) const SRV: usize = D3D11_COMMONSHADER_INPUT_RESOURCE_SLOT_COUNT as usize;
pub(crate) const CB: usize = D3D11_COMMONSHADER_CONSTANT_BUFFER_API_SLOT_COUNT as usize;
pub(crate) const RTV: usize = D3D11_SIMULTANEOUS_RENDER_TARGET_COUNT as usize;
pub(crate) const UAV: usize = D3D11_1_UAV_SLOT_COUNT as usize;
const VB: usize = D3D11_IA_VERTEX_INPUT_RESOURCE_SLOT_COUNT as usize;
const SO: usize = D3D11_SO_BUFFER_SLOT_COUNT as usize;
// Maximum declared reads: two complete graphics stages of CB/SRV; compute needs less.
const PASSES: usize = 2 * (SRV + CB) + UAV + RTV + 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Hazard {
    Device,
    ForeignDevice,
    UnsupportedBacking,
    Capacity,
    Conflict,
    UnsupportedOutput,
    StreamOutput,
}

pub(crate) fn identity<T: Interface>(object: &T) -> Result<usize, Hazard> {
    let canonical = object.cast::<IUnknown>().map_err(|_| Hazard::Device)?;
    Ok(canonical.as_raw() as usize)
}
pub(crate) fn resource<T: Interface>(view: &T) -> Result<usize, Hazard> {
    let view = view.cast::<ID3D11View>().map_err(|_| Hazard::Device)?;
    // SAFETY: checked COM view is live, GetResource returns its own reference. The view
    // retains the resource throughout admission and subsequent use; only compare identity.
    let object = unsafe { view.GetResource() }.map_err(|_| Hazard::Device)?;
    ordinary_resource(&object)?;
    identity(&object)
}
pub(crate) fn buffer_identity(buffer: &ID3D11Buffer) -> Result<usize, Hazard> {
    let mut desc = D3D11_BUFFER_DESC::default();
    // SAFETY: exact live native buffer; descriptor is read-only.
    unsafe { buffer.GetDesc(&mut desc) };
    ordinary_flags(desc.MiscFlags)?;
    identity(buffer)
}
fn ordinary_flags(flags: u32) -> Result<(), Hazard> {
    const UNQUALIFIED: u32 = (D3D11_RESOURCE_MISC_SHARED.0
        | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0
        | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0
        | D3D11_RESOURCE_MISC_SHARED_DISPLAYABLE.0
        | D3D11_RESOURCE_MISC_SHARED_EXCLUSIVE_WRITER.0
        | D3D11_RESOURCE_MISC_TILED.0
        | D3D11_RESOURCE_MISC_TILE_POOL.0
        | D3D11_RESOURCE_MISC_RESTRICTED_CONTENT.0
        | D3D11_RESOURCE_MISC_RESTRICT_SHARED_RESOURCE.0
        | D3D11_RESOURCE_MISC_RESTRICT_SHARED_RESOURCE_DRIVER.0
        | D3D11_RESOURCE_MISC_GUARDED.0
        | D3D11_RESOURCE_MISC_HW_PROTECTED.0
        | D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0) as u32;
    if flags & UNQUALIFIED != 0 {
        Err(Hazard::UnsupportedBacking)
    } else {
        Ok(())
    }
}
pub(crate) fn ordinary_resource(value: &ID3D11Resource) -> Result<(), Hazard> {
    // SAFETY: inspect the native dimension before the checked typed COM cast and
    // exact descriptor query; no allocation, mapping or external handle acquisition.
    let flags = unsafe {
        match value.GetType() {
            D3D11_RESOURCE_DIMENSION_BUFFER => {
                let mut d = D3D11_BUFFER_DESC::default();
                value
                    .cast::<ID3D11Buffer>()
                    .map_err(|_| Hazard::Device)?
                    .GetDesc(&mut d);
                d.MiscFlags
            }
            D3D11_RESOURCE_DIMENSION_TEXTURE1D => {
                let mut d = D3D11_TEXTURE1D_DESC::default();
                value
                    .cast::<ID3D11Texture1D>()
                    .map_err(|_| Hazard::Device)?
                    .GetDesc(&mut d);
                d.MiscFlags
            }
            D3D11_RESOURCE_DIMENSION_TEXTURE2D => {
                let mut d = D3D11_TEXTURE2D_DESC::default();
                value
                    .cast::<ID3D11Texture2D>()
                    .map_err(|_| Hazard::Device)?
                    .GetDesc(&mut d);
                d.MiscFlags
            }
            D3D11_RESOURCE_DIMENSION_TEXTURE3D => {
                let mut d = D3D11_TEXTURE3D_DESC::default();
                value
                    .cast::<ID3D11Texture3D>()
                    .map_err(|_| Hazard::Device)?
                    .GetDesc(&mut d);
                d.MiscFlags
            }
            _ => return Err(Hazard::UnsupportedBacking),
        }
    };
    ordinary_flags(flags)
}
pub(crate) fn check_device<T: Interface>(object: &T, expected: usize) -> Result<(), Hazard> {
    let child = object
        .cast::<ID3D11DeviceChild>()
        .map_err(|_| Hazard::Device)?;
    // SAFETY: actual live device child; the getter returns its device reference.
    let dev = unsafe { child.GetDevice() }.map_err(|_| Hazard::Device)?;
    if identity(&dev)? != expected {
        return Err(Hazard::ForeignDevice);
    }
    Ok(())
}

pub(crate) struct Ids {
    items: [usize; PASSES],
    len: usize,
}
impl Default for Ids {
    fn default() -> Self {
        Self {
            items: [0; PASSES],
            len: 0,
        }
    }
}
impl Ids {
    pub(crate) fn contains(&self, id: usize) -> bool {
        self.items[..self.len].contains(&id)
    }
    pub(crate) fn read(&mut self, id: usize) -> Result<(), Hazard> {
        if !self.contains(id) {
            self.push_unique(id)?;
        }
        Ok(())
    }
    pub(crate) fn push_unique(&mut self, id: usize) -> Result<(), Hazard> {
        if id == 0 || self.contains(id) {
            return Err(Hazard::Conflict);
        }
        let slot = self.items.get_mut(self.len).ok_or(Hazard::Capacity)?;
        *slot = id;
        self.len += 1;
        Ok(())
    }
    pub(crate) fn reject_overlap(&self, other: &Self) -> Result<(), Hazard> {
        if self.items[..self.len].iter().any(|id| other.contains(*id)) {
            Err(Hazard::Conflict)
        } else {
            Ok(())
        }
    }
}

fn reject_views<T: Interface>(slots: &[Option<T>], set: &Ids) -> Result<(), Hazard> {
    for view in slots.iter().flatten() {
        if set.contains(resource(view)?) {
            return Err(Hazard::Conflict);
        }
    }
    Ok(())
}
fn reject_buffers(slots: &[Option<ID3D11Buffer>], set: &Ids) -> Result<(), Hazard> {
    for object in slots.iter().flatten() {
        if set.contains(buffer_identity(object)?) {
            return Err(Hazard::Conflict);
        }
    }
    Ok(())
}

/// Check every native read slot that could be implicitly unbound by a new writable
/// resource. The arrays live on the stack, getters own/release their returned COM refs.
pub(crate) fn reject_bound_reads(ctx: &ID3D11DeviceContext, writes: &Ids) -> Result<(), Hazard> {
    if writes.len == 0 {
        return Ok(());
    }
    // SAFETY: exclusively owned immediate context and arrays sized to native API limits.
    unsafe {
        macro_rules! stage {
            ($srv:ident, $cb:ident) => {{
                let mut reads: [Option<ID3D11ShaderResourceView>; SRV] =
                    std::array::from_fn(|_| None);
                ctx.$srv(0, Some(&mut reads));
                reject_views(&reads, writes)?;
                let mut constants: [Option<ID3D11Buffer>; CB] = std::array::from_fn(|_| None);
                ctx.$cb(0, Some(&mut constants));
                reject_buffers(&constants, writes)?;
            }};
        }
        stage!(VSGetShaderResources, VSGetConstantBuffers);
        stage!(PSGetShaderResources, PSGetConstantBuffers);
        stage!(GSGetShaderResources, GSGetConstantBuffers);
        stage!(HSGetShaderResources, HSGetConstantBuffers);
        stage!(DSGetShaderResources, DSGetConstantBuffers);
        stage!(CSGetShaderResources, CSGetConstantBuffers);
        let mut vertices: [Option<ID3D11Buffer>; VB] = std::array::from_fn(|_| None);
        ctx.IAGetVertexBuffers(0, VB as u32, Some(vertices.as_mut_ptr()), None, None);
        reject_buffers(&vertices, writes)?;
        let mut index = None;
        ctx.IAGetIndexBuffer(Some(&mut index), None, None);
        reject_buffers(&[index], writes)?;
    }
    Ok(())
}

pub(crate) struct Outputs {
    pub(crate) rtvs: [Option<ID3D11RenderTargetView>; RTV],
    pub(crate) depth: Option<ID3D11DepthStencilView>,
    om: [Option<ID3D11UnorderedAccessView>; UAV],
    cs: [Option<ID3D11UnorderedAccessView>; UAV],
    so: [Option<ID3D11Buffer>; SO],
}
impl Outputs {
    pub(crate) fn capture(ctx: &ID3D11DeviceContext, uav_count: usize) -> Result<Self, Hazard> {
        if !matches!(uav_count, 8 | UAV) {
            return Err(Hazard::Capacity);
        }
        let mut this = Self {
            rtvs: std::array::from_fn(|_| None),
            depth: None,
            om: std::array::from_fn(|_| None),
            cs: std::array::from_fn(|_| None),
            so: std::array::from_fn(|_| None),
        };
        // SAFETY: exact native feature-level limits. Pixel UAVs share the RTV register
        // namespace: all possibly populated UAV slots are at/after the highest actual
        // RTV slot + 1, including slot 0 when there are no RTVs. Trailing null RTVs are
        // not observable as bindings; no occupied RTV overlaps a legal pixel UAV.
        unsafe {
            ctx.OMGetRenderTargets(Some(&mut this.rtvs), Some(&mut this.depth));
            let start = this.rtv_count();
            if start < uav_count {
                ctx.OMGetRenderTargetsAndUnorderedAccessViews(
                    None,
                    None,
                    start as u32,
                    Some(&mut this.om[start..uav_count]),
                );
            }
            ctx.CSGetUnorderedAccessViews(0, Some(&mut this.cs[..uav_count]));
            ctx.SOGetTargets(Some(&mut this.so));
        }
        Ok(this)
    }
    pub(crate) fn rtv_count(&self) -> usize {
        self.rtvs
            .iter()
            .rposition(Option::is_some)
            .map_or(0, |i| i + 1)
    }
    pub(crate) fn qualify_graphics(&self) -> Result<(), Hazard> {
        // The API doesn't expose SO offsets or a full explicit pixel UAV state block.
        // Refuse rather than unset either group or reset hidden counters.
        if self.om.iter().any(Option::is_some) {
            return Err(Hazard::UnsupportedOutput);
        }
        if self.so.iter().any(Option::is_some) {
            return Err(Hazard::StreamOutput);
        }
        Ok(())
    }
    /// Reject new reads or writes overlapping any old output, even if a later setter
    /// would replace that old binding. This is intentionally whole-resource admission.
    pub(crate) fn reject_overlaps(&self, ids: &Ids) -> Result<(), Hazard> {
        reject_views(&self.rtvs, ids)?;
        if let Some(depth) = &self.depth
            && ids.contains(resource(depth)?)
        {
            return Err(Hazard::Conflict);
        }
        reject_views(&self.om, ids)?;
        reject_views(&self.cs, ids)?;
        reject_buffers(&self.so, ids)
    }
}
