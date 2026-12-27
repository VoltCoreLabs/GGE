//! Bounded owned D3D11 resource generations. No imports, allocator impersonation,
//! implicit context binding, CPU readback or physical-VRAM accounting. All native
//! creation occurs during explicit configure/rebind, never on a frame lookup.
use crate::hazards;
use std::{
    marker::PhantomData,
    num::NonZeroU64,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use windows::Win32::Graphics::{Direct3D::*, Direct3D11::*, Dxgi::Common::*};

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);
pub const MAX_RESOURCES: usize = 128;
pub const MAX_LOGICAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_ALLOCATION: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextureFormat {
    Rgba8Unorm,
    Rgba16Float,
    Rgba32Float,
    R32Float,
    R32Uint,
    R16Float,
    Rg16Float,
}
impl TextureFormat {
    pub const fn dxgi(self) -> DXGI_FORMAT {
        match self {
            Self::Rgba8Unorm => DXGI_FORMAT_R8G8B8A8_UNORM,
            Self::Rgba16Float => DXGI_FORMAT_R16G16B16A16_FLOAT,
            Self::Rgba32Float => DXGI_FORMAT_R32G32B32A32_FLOAT,
            Self::R32Float => DXGI_FORMAT_R32_FLOAT,
            Self::R32Uint => DXGI_FORMAT_R32_UINT,
            Self::R16Float => DXGI_FORMAT_R16_FLOAT,
            Self::Rg16Float => DXGI_FORMAT_R16G16_FLOAT,
        }
    }
    const fn bytes(self) -> u64 {
        match self {
            Self::Rgba8Unorm | Self::R32Float | Self::R32Uint | Self::Rg16Float => 4,
            Self::Rgba16Float => 8,
            Self::Rgba32Float => 16,
            Self::R16Float => 2,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextureRole {
    Color,
    Storage,
    ColorStorage,
}
impl TextureRole {
    const fn render(self) -> bool {
        matches!(self, Self::Color | Self::ColorStorage)
    }
    const fn unordered(self) -> bool {
        matches!(self, Self::Storage | Self::ColorStorage)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DepthFormat {
    D32Float,
    D24UnormS8Uint,
}
impl DepthFormat {
    /// Resource / writable depth-stencil view / shader-readable depth-only view.
    const fn formats(self) -> (DXGI_FORMAT, DXGI_FORMAT, DXGI_FORMAT) {
        match self {
            Self::D32Float => (
                DXGI_FORMAT_R32_TYPELESS,
                DXGI_FORMAT_D32_FLOAT,
                DXGI_FORMAT_R32_FLOAT,
            ),
            Self::D24UnormS8Uint => (
                DXGI_FORMAT_R24G8_TYPELESS,
                DXGI_FORMAT_D24_UNORM_S8_UINT,
                DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
            ),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StructuredRole {
    ReadOnly,
    ReadWrite,
    Append,
    Counter,
}
impl StructuredRole {
    const fn writable(self) -> bool {
        !matches!(self, Self::ReadOnly)
    }
    const fn flags(self) -> u32 {
        match self {
            Self::Append => D3D11_BUFFER_UAV_FLAG_APPEND.0 as u32,
            Self::Counter => D3D11_BUFFER_UAV_FLAG_COUNTER.0 as u32,
            _ => 0,
        }
    }
}

/// Finite type vocabulary; no arbitrary DXGI flags, raw import handles, shared/tiled
/// resources, staging/readback, MSAA, mip chains or typeless reinterpretation beyond
/// the explicit depth family. Textures are 2D, single-mip/slice/sample.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResourceDesc {
    Texture {
        width: u32,
        height: u32,
        format: TextureFormat,
        role: TextureRole,
    },
    Depth {
        width: u32,
        height: u32,
        format: DepthFormat,
    },
    Constants {
        bytes: u32,
    },
    /// Exact typed R32_UINT Buffer[256] SRV/UAV, no RAW/structured/counter flags.
    LuminanceHistogram,
    Structured {
        elements: u32,
        stride: u32,
        role: StructuredRole,
    },
}
impl ResourceDesc {
    pub fn logical_bytes(self) -> Result<u64, ArenaError> {
        let texture = |w: u32, h: u32, b: u64| -> Result<u64, ArenaError> {
            if w == 0
                || h == 0
                || w > D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION
                || h > D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION
            {
                return Err(ArenaError::InvalidDesc);
            }
            u64::from(w)
                .checked_mul(u64::from(h))
                .and_then(|n| n.checked_mul(b))
                .ok_or(ArenaError::OverBudget)
        };
        let bytes = match self {
            Self::Texture {
                width,
                height,
                format,
                ..
            } => texture(width, height, format.bytes())?,
            Self::Depth { width, height, .. } => texture(width, height, 4)?,
            Self::Constants { bytes } => {
                if bytes == 0
                    || !bytes.is_multiple_of(16)
                    || bytes / 16 > D3D11_REQ_CONSTANT_BUFFER_ELEMENT_COUNT
                {
                    return Err(ArenaError::InvalidDesc);
                }
                u64::from(bytes)
            }
            Self::LuminanceHistogram => 256 * 4,
            Self::Structured {
                elements, stride, ..
            } => {
                if elements == 0
                    || stride == 0
                    || !stride.is_multiple_of(4)
                    || stride > D3D11_REQ_MULTI_ELEMENT_STRUCTURE_SIZE_IN_BYTES
                {
                    return Err(ArenaError::InvalidDesc);
                }
                u64::from(elements)
                    .checked_mul(u64::from(stride))
                    .ok_or(ArenaError::OverBudget)?
            }
        };
        if bytes == 0 || bytes > MAX_ALLOCATION {
            return Err(ArenaError::OverBudget);
        }
        Ok(bytes)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResourceSet {
    owner: u64,
    generation: u64,
}
impl ResourceSet {
    pub fn generation(self) -> u64 {
        self.generation
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    set: ResourceSet,
    index: u16,
}
impl Ticket {
    pub fn generation(self) -> u64 {
        self.set.generation
    }
    pub fn index(self) -> usize {
        usize::from(self.index)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Configured {
    Suspended,
    Unchanged(ResourceSet),
    Allocated(ResourceSet),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArenaError {
    OwnerExhausted,
    GenerationExhausted,
    UnsupportedLevel,
    NoDevice,
    DeviceRemoved(i32),
    InvalidDesc,
    Capacity,
    OverBudget,
    UnsupportedFormat,
    ForeignTicket,
    StaleTicket,
    Slot,
    Allocation,
    Native(i32),
    MissingComObject,
    NativeMismatch,
}
/// A refused checked retirement does not change the active set. Actual
/// retained-device removal is reported separately through `Arena`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedRetireError {
    Arena(ArenaError),
    NotImmediate,
    ForeignDevice,
    UnqualifiedState,
    StillBound,
}
impl From<ArenaError> for CheckedRetireError {
    fn from(error: ArenaError) -> Self {
        Self::Arena(error)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stats {
    pub generation: u64,
    pub active: bool,
    /// Count of actual owned allocations and explicit native resource/view references
    /// held by this arena, not the driver's internal refs or physical memory residency.
    pub allocations: usize,
    pub native_refs: usize,
    pub logical_bytes: u64,
}

// Views drop before their explicit backing texture/buffer reference. No destructors clear
// bindings or Flush a context; other legitimate references/GPU work keep normal lifetimes.
struct TextureObjects {
    srv: ID3D11ShaderResourceView,
    rtv: Option<ID3D11RenderTargetView>,
    uav: Option<ID3D11UnorderedAccessView>,
    texture: ID3D11Texture2D,
}
struct DepthObjects {
    srv: ID3D11ShaderResourceView,
    dsv: ID3D11DepthStencilView,
    texture: ID3D11Texture2D,
}
struct HistogramObjects {
    srv: ID3D11ShaderResourceView,
    uav: ID3D11UnorderedAccessView,
    buffer: ID3D11Buffer,
}
struct StructuredObjects {
    srv: ID3D11ShaderResourceView,
    uav: Option<ID3D11UnorderedAccessView>,
    buffer: ID3D11Buffer,
}
enum ResourceObjects {
    Texture(TextureObjects),
    Depth(DepthObjects),
    Constants(ID3D11Buffer),
    Structured(StructuredObjects),
    Histogram(HistogramObjects),
}
impl ResourceObjects {
    fn backing(&self) -> Result<usize, ArenaError> {
        match self {
            Self::Texture(t) => hazards::identity(&t.texture),
            Self::Depth(t) => hazards::identity(&t.texture),
            Self::Constants(b) => hazards::buffer_identity(b),
            Self::Structured(b) => hazards::buffer_identity(&b.buffer),
            Self::Histogram(b) => hazards::buffer_identity(&b.buffer),
        }
        .map_err(|_| ArenaError::NativeMismatch)
    }
    fn refs(&self) -> usize {
        match self {
            Self::Texture(t) => 2 + usize::from(t.rtv.is_some()) + usize::from(t.uav.is_some()),
            Self::Depth(_) => 3,
            Self::Constants(_) => 1,
            Self::Structured(b) => 2 + usize::from(b.uav.is_some()),
            Self::Histogram(_) => 3,
        }
    }
}
struct Entry {
    desc: ResourceDesc,
    objects: ResourceObjects,
}
struct Active {
    entries: Vec<Entry>,
    logical_bytes: u64,
}

/// Borrowed current native objects. A ticket only controls access through this owner;
/// it is not proof of initialized pixels/bytes, completed GPU work, scene semantics, or a
/// frame/history receipt. A cooperating owner may retain a COM clone only deliberately,
/// accepting its normal lifetime and the requirement never to re-admit stale backing.
pub struct ResourceView<'a> {
    pub desc: ResourceDesc,
    pub native: NativeView<'a>,
}
pub enum NativeView<'a> {
    Texture {
        texture: &'a ID3D11Texture2D,
        srv: &'a ID3D11ShaderResourceView,
        rtv: Option<&'a ID3D11RenderTargetView>,
        uav: Option<&'a ID3D11UnorderedAccessView>,
    },
    Depth {
        texture: &'a ID3D11Texture2D,
        srv: &'a ID3D11ShaderResourceView,
        dsv: &'a ID3D11DepthStencilView,
    },
    Constants {
        buffer: &'a ID3D11Buffer,
    },
    LuminanceHistogram {
        buffer: &'a ID3D11Buffer,
        srv: &'a ID3D11ShaderResourceView,
        uav: &'a ID3D11UnorderedAccessView,
    },
    Structured {
        buffer: &'a ID3D11Buffer,
        srv: &'a ID3D11ShaderResourceView,
        uav: Option<&'a ID3D11UnorderedAccessView>,
    },
}
impl Entry {
    fn view(&self) -> ResourceView<'_> {
        let native = match &self.objects {
            ResourceObjects::Texture(t) => NativeView::Texture {
                texture: &t.texture,
                srv: &t.srv,
                rtv: t.rtv.as_ref(),
                uav: t.uav.as_ref(),
            },
            ResourceObjects::Depth(t) => NativeView::Depth {
                texture: &t.texture,
                srv: &t.srv,
                dsv: &t.dsv,
            },
            ResourceObjects::Constants(b) => NativeView::Constants { buffer: b },
            ResourceObjects::Histogram(b) => NativeView::LuminanceHistogram {
                buffer: &b.buffer,
                srv: &b.srv,
                uav: &b.uav,
            },
            ResourceObjects::Structured(b) => NativeView::Structured {
                buffer: &b.buffer,
                srv: &b.srv,
                uav: b.uav.as_ref(),
            },
        };
        ResourceView {
            desc: self.desc,
            native,
        }
    }
}

/// Render-thread-affine generational table. A changed allocation is retired before
/// any new creation (no simultaneously owned old/new sets). Validation or native
/// allocation failure publishes nothing and keeps all former tickets stale. Rebind
/// invalidates old generation before checking the new device; no implicit recovery.
pub struct OwnedResources {
    active: Option<Active>,
    device: Option<ID3D11Device>,
    owner: u64,
    generation: u64,
    budget: NonZeroU64,
    _thread: PhantomData<Rc<()>>,
}
impl OwnedResources {
    /// # Safety
    /// The caller explicitly owns this real native D3D11 device and serializes its use
    /// on the owning render thread, including SINGLETHREADED creation semantics. This
    /// arena does not accept imported/wrapped devices or resources from another owner.
    pub unsafe fn new(device: &ID3D11Device, budget: NonZeroU64) -> Result<Self, ArenaError> {
        if budget.get() > MAX_LOGICAL_BYTES {
            return Err(ArenaError::OverBudget);
        }
        qualify(device)?;
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| ArenaError::OwnerExhausted)?;
        Ok(Self {
            active: None,
            device: Some(device.clone()),
            owner,
            generation: 0,
            budget,
            _thread: PhantomData,
        })
    }
    pub fn suspend(&mut self) {
        self.active = None;
    }
    pub fn retire_device(&mut self) {
        self.active = None;
        self.device = None;
    }

    /// Explicit non-emergency retirement of this exact active layout, only
    /// after a getter-only whole-resource binding scan of the arena device's
    /// actual canonical immediate context. No implicit unbind, wait, Flush,
    /// ClearState, other-owner destruction or physical memory claim.
    ///
    /// Foreign/stale set, wrong context or an unqualified/bound resource
    /// leaves the active table and tickets unchanged. A genuine reported
    /// device removal revokes the table via the existing health path.
    ///
    /// # Safety
    /// The caller is the serialized legitimate owning render thread of these
    /// ordinary resources and this exact actual device/context. No concurrent
    /// or reentrant native use through any alias during the entire operation.
    /// No deferred/external/shared/native backing outside the arena contract.
    /// The result is not proof of GPU completion or absence of other COM refs.
    pub unsafe fn retire_layout_unbound(
        &mut self,
        set: ResourceSet,
        context: &ID3D11DeviceContext,
    ) -> Result<(), CheckedRetireError> {
        // Refuse a stale, foreign or unpublished set before any native query.
        self.validate_set(set)?;
        self.check_health()?;
        let observed = (|| {
            let device = self.device.as_ref().ok_or(ArenaError::NoDevice)?;
            let unqualified = |_| CheckedRetireError::UnqualifiedState;
            let device_id = hazards::identity(device).map_err(unqualified)?;
            // SAFETY: explicitly owned serialized native device/context. All
            // calls here are property/identity getters, not context mutation.
            let slots = unsafe {
                if context.GetType() != D3D11_DEVICE_CONTEXT_IMMEDIATE {
                    return Err(CheckedRetireError::NotImmediate);
                }
                let actual = context
                    .GetDevice()
                    .map_err(|_| CheckedRetireError::UnqualifiedState)?;
                if hazards::identity(&actual).map_err(unqualified)? != device_id {
                    return Err(CheckedRetireError::ForeignDevice);
                }
                let canonical = device
                    .GetImmediateContext()
                    .map_err(|_| CheckedRetireError::UnqualifiedState)?;
                if hazards::identity(context).map_err(unqualified)?
                    != hazards::identity(&canonical).map_err(unqualified)?
                {
                    return Err(CheckedRetireError::NotImmediate);
                }
                match device.GetFeatureLevel() {
                    D3D_FEATURE_LEVEL_11_0 => D3D11_PS_CS_UAV_REGISTER_COUNT as usize,
                    D3D_FEATURE_LEVEL_11_1 => hazards::UAV,
                    _ => return Err(CheckedRetireError::UnqualifiedState),
                }
            };
            let mut ids = hazards::Ids::default();
            for entry in &self.validate_set(set)?.entries {
                let backing = entry
                    .objects
                    .backing()
                    .map_err(|_| CheckedRetireError::UnqualifiedState)?;
                ids.push_unique(backing).map_err(unqualified)?;
            }
            let binding = |error| match error {
                hazards::Hazard::Conflict => CheckedRetireError::StillBound,
                _ => CheckedRetireError::UnqualifiedState,
            };
            // Both native read/output scans include the complete applicable
            // slot bounds; only overlap with this exact table is prohibited.
            hazards::reject_bound_reads(context, &ids).map_err(binding)?;
            hazards::Outputs::capture(context, slots)
                .map_err(binding)?
                .reject_overlaps(&ids)
                .map_err(binding)
        })();
        // All getter-held COM refs have dropped. Actual native removal
        // during qualification takes precedence over a binding refusal.
        self.check_health()?;
        observed?;
        self.suspend();
        Ok(())
    }
    /// # Safety
    /// Same explicit native, single-owner device/thread contract as `new`.
    pub unsafe fn rebind_device(&mut self, device: &ID3D11Device) -> Result<(), ArenaError> {
        self.retire_device();
        qualify(device)?;
        self.device = Some(device.clone());
        Ok(())
    }
    /// Query the actual retained device; a reported removal immediately revokes the
    /// arena's published generation. This does not induce a physical GPU reset.
    pub fn check_health(&mut self) -> Result<(), ArenaError> {
        let d = self.device.as_ref().ok_or(ArenaError::NoDevice)?;
        // SAFETY: retained owned native device; no GPU wait or reset operation.
        if let Err(e) = unsafe { d.GetDeviceRemovedReason() } {
            let code = e.code().0;
            self.retire_device();
            return Err(ArenaError::DeviceRemoved(code));
        }
        Ok(())
    }
    pub fn current(&self) -> Option<ResourceSet> {
        self.active.as_ref().map(|_| ResourceSet {
            owner: self.owner,
            generation: self.generation,
        })
    }
    pub fn stats(&self) -> Stats {
        let (allocations, native_refs, logical_bytes) =
            self.active.as_ref().map_or((0, 0, 0), |a| {
                (
                    a.entries.len(),
                    a.entries.iter().map(|e| e.objects.refs()).sum(),
                    a.logical_bytes,
                )
            });
        Stats {
            generation: self.generation,
            active: self.active.is_some(),
            allocations,
            native_refs,
            logical_bytes,
        }
    }
    pub fn configure(&mut self, descs: &[ResourceDesc]) -> Result<Configured, ArenaError> {
        if descs.is_empty() {
            self.suspend();
            return Ok(Configured::Suspended);
        }
        self.check_health()?;
        if self.active.as_ref().is_some_and(|a| {
            a.entries.len() == descs.len()
                && a.entries
                    .iter()
                    .zip(descs)
                    .all(|(entry, desc)| entry.desc == *desc)
        }) {
            return Ok(Configured::Unchanged(
                self.current().ok_or(ArenaError::StaleTicket)?,
            ));
        }
        self.suspend();
        if descs.len() > MAX_RESOURCES {
            return Err(ArenaError::Capacity);
        }
        let mut logical_bytes = 0u64;
        for desc in descs {
            logical_bytes = logical_bytes
                .checked_add(desc.logical_bytes()?)
                .filter(|n| *n <= self.budget.get())
                .ok_or(ArenaError::OverBudget)?;
        }
        let generation = self
            .generation
            .checked_add(1)
            .ok_or(ArenaError::GenerationExhausted)?;
        let mut entries = Vec::new();
        entries
            .try_reserve_exact(descs.len())
            .map_err(|_| ArenaError::Allocation)?;
        let result = (|| -> Result<(), ArenaError> {
            let device = self.device.as_ref().ok_or(ArenaError::NoDevice)?;
            // Setup-only native allocations; all descriptors and total budget validated
            // before first creation. Partial native allocations are dropped on failure.
            let device_id = hazards::identity(device).map_err(|_| ArenaError::NativeMismatch)?;
            let mut ids = [0usize; MAX_RESOURCES];
            for (index, desc) in descs.iter().enumerate() {
                let objects = allocate(device, *desc)?;
                let backing = verify_native(device_id, *desc, &objects)?;
                if backing == 0 || ids[..index].contains(&backing) {
                    return Err(ArenaError::NativeMismatch);
                }
                ids[index] = backing;
                entries.push(Entry {
                    desc: *desc,
                    objects,
                });
            }
            Ok(())
        })();
        if let Err(error) = result {
            drop(entries);
            self.check_health()?;
            return Err(error);
        }
        // Native loss during creation leaves the temporary entries unpublished.
        self.check_health()?;
        self.active = Some(Active {
            entries,
            logical_bytes,
        });
        self.generation = generation;
        Ok(Configured::Allocated(ResourceSet {
            owner: self.owner,
            generation,
        }))
    }
    fn validate_set(&self, set: ResourceSet) -> Result<&Active, ArenaError> {
        if set.owner != self.owner {
            return Err(ArenaError::ForeignTicket);
        }
        self.active
            .as_ref()
            .filter(|_| set.generation == self.generation)
            .ok_or(ArenaError::StaleTicket)
    }
    pub fn ticket(&self, set: ResourceSet, index: usize) -> Result<Ticket, ArenaError> {
        let active = self.validate_set(set)?;
        if index >= active.entries.len() {
            return Err(ArenaError::Slot);
        }
        Ok(Ticket {
            set,
            index: u16::try_from(index).map_err(|_| ArenaError::Slot)?,
        })
    }
    /// Generation-checked borrow; call `check_health` at the owning frame boundary.
    /// A native device can fail after any observation, so the pass guard independently
    /// checks removal before/after use. No implicit blocking or retirement from a borrow.
    pub fn view(&self, ticket: Ticket) -> Result<ResourceView<'_>, ArenaError> {
        self.validate_set(ticket.set)?
            .entries
            .get(ticket.index())
            .map(Entry::view)
            .ok_or(ArenaError::Slot)
    }
}

fn qualify(device: &ID3D11Device) -> Result<(), ArenaError> {
    // SAFETY: read-only native device verification under explicit owner contract.
    unsafe {
        if !matches!(
            device.GetFeatureLevel(),
            D3D_FEATURE_LEVEL_11_0 | D3D_FEATURE_LEVEL_11_1
        ) {
            return Err(ArenaError::UnsupportedLevel);
        }
        device
            .GetDeviceRemovedReason()
            .map_err(|e| ArenaError::DeviceRemoved(e.code().0))?;
    }
    Ok(())
}
fn require_format(d: &ID3D11Device, format: DXGI_FORMAT, flags: u32) -> Result<(), ArenaError> {
    let actual =
        unsafe { d.CheckFormatSupport(format) }.map_err(|e| ArenaError::Native(e.code().0))?;
    if actual & flags != flags {
        return Err(ArenaError::UnsupportedFormat);
    }
    Ok(())
}
fn texture(
    d: &ID3D11Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    bind: u32,
) -> Result<ID3D11Texture2D, ArenaError> {
    let mut result = None;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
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
    };
    // SAFETY: fixed validated native ordinary Texture2D descriptor, no initial data.
    unsafe { d.CreateTexture2D(&desc, None, Some(&mut result)) }
        .map_err(|e| ArenaError::Native(e.code().0))?;
    result.ok_or(ArenaError::MissingComObject)
}
fn texture_srv(
    d: &ID3D11Device,
    t: &ID3D11Texture2D,
    format: DXGI_FORMAT,
) -> Result<ID3D11ShaderResourceView, ArenaError> {
    let mut result = None;
    let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
            },
        },
    };
    // SAFETY: compatible exact typed single-subresource view on the just-created texture.
    unsafe { d.CreateShaderResourceView(t, Some(&desc), Some(&mut result)) }
        .map_err(|e| ArenaError::Native(e.code().0))?;
    result.ok_or(ArenaError::MissingComObject)
}
fn texture_rtv(
    d: &ID3D11Device,
    t: &ID3D11Texture2D,
    format: DXGI_FORMAT,
) -> Result<ID3D11RenderTargetView, ArenaError> {
    let mut result = None;
    let desc = D3D11_RENDER_TARGET_VIEW_DESC {
        Format: format,
        ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 },
        },
    };
    unsafe { d.CreateRenderTargetView(t, Some(&desc), Some(&mut result)) }
        .map_err(|e| ArenaError::Native(e.code().0))?;
    result.ok_or(ArenaError::MissingComObject)
}
fn texture_uav(
    d: &ID3D11Device,
    t: &ID3D11Texture2D,
    format: DXGI_FORMAT,
) -> Result<ID3D11UnorderedAccessView, ArenaError> {
    let mut result = None;
    let desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
        Format: format,
        ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_UAV { MipSlice: 0 },
        },
    };
    unsafe { d.CreateUnorderedAccessView(t, Some(&desc), Some(&mut result)) }
        .map_err(|e| ArenaError::Native(e.code().0))?;
    result.ok_or(ArenaError::MissingComObject)
}
fn native_buffer(
    d: &ID3D11Device,
    bytes: u32,
    bind: u32,
    stride: u32,
) -> Result<ID3D11Buffer, ArenaError> {
    let mut result = None;
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind,
        MiscFlags: if stride != 0 {
            D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32
        } else {
            0
        },
        StructureByteStride: stride,
        ..Default::default()
    };
    unsafe { d.CreateBuffer(&desc, None, Some(&mut result)) }
        .map_err(|e| ArenaError::Native(e.code().0))?;
    result.ok_or(ArenaError::MissingComObject)
}
fn allocate(d: &ID3D11Device, desc: ResourceDesc) -> Result<ResourceObjects, ArenaError> {
    let bytes = desc.logical_bytes()?;
    match desc {
        ResourceDesc::Texture {
            width,
            height,
            format,
            role,
        } => {
            let fmt = format.dxgi();
            let mut support =
                (D3D11_FORMAT_SUPPORT_TEXTURE2D.0 | D3D11_FORMAT_SUPPORT_SHADER_LOAD.0) as u32;
            let mut bind = D3D11_BIND_SHADER_RESOURCE.0 as u32;
            if role.render() {
                support |= D3D11_FORMAT_SUPPORT_RENDER_TARGET.0 as u32;
                bind |= D3D11_BIND_RENDER_TARGET.0 as u32;
            }
            if role.unordered() {
                support |= D3D11_FORMAT_SUPPORT_TYPED_UNORDERED_ACCESS_VIEW.0 as u32;
                bind |= D3D11_BIND_UNORDERED_ACCESS.0 as u32;
            }
            require_format(d, fmt, support)?;
            let texture = texture(d, width, height, fmt, bind)?;
            let srv = texture_srv(d, &texture, fmt)?;
            let rtv = role
                .render()
                .then(|| texture_rtv(d, &texture, fmt))
                .transpose()?;
            let uav = role
                .unordered()
                .then(|| texture_uav(d, &texture, fmt))
                .transpose()?;
            Ok(ResourceObjects::Texture(TextureObjects {
                srv,
                rtv,
                uav,
                texture,
            }))
        }
        ResourceDesc::Depth {
            width,
            height,
            format,
        } => {
            let (backing, depth, read) = format.formats();
            require_format(d, backing, D3D11_FORMAT_SUPPORT_TEXTURE2D.0 as u32)?;
            require_format(d, depth, D3D11_FORMAT_SUPPORT_DEPTH_STENCIL.0 as u32)?;
            require_format(d, read, D3D11_FORMAT_SUPPORT_SHADER_LOAD.0 as u32)?;
            let texture = texture(
                d,
                width,
                height,
                backing,
                (D3D11_BIND_DEPTH_STENCIL.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            )?;
            let srv = texture_srv(d, &texture, read)?;
            let mut dsv = None;
            let desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
                Format: depth,
                ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
                Flags: 0,
                Anonymous: D3D11_DEPTH_STENCIL_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_DSV { MipSlice: 0 },
                },
            };
            // SAFETY: explicitly paired typeless backing and compatible typed depth view.
            unsafe { d.CreateDepthStencilView(&texture, Some(&desc), Some(&mut dsv)) }
                .map_err(|e| ArenaError::Native(e.code().0))?;
            Ok(ResourceObjects::Depth(DepthObjects {
                srv,
                dsv: dsv.ok_or(ArenaError::MissingComObject)?,
                texture,
            }))
        }
        ResourceDesc::Constants { bytes } => Ok(ResourceObjects::Constants(native_buffer(
            d,
            bytes,
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
        )?)),
        ResourceDesc::LuminanceHistogram => {
            let fmt = DXGI_FORMAT_R32_UINT;
            require_format(
                d,
                fmt,
                (D3D11_FORMAT_SUPPORT_BUFFER.0
                    | D3D11_FORMAT_SUPPORT_SHADER_LOAD.0
                    | D3D11_FORMAT_SUPPORT_TYPED_UNORDERED_ACCESS_VIEW.0) as u32,
            )?;
            let buffer = native_buffer(
                d,
                1024,
                (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
                0,
            )?;
            let mut srv = None;
            let read = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: fmt,
                ViewDimension: D3D_SRV_DIMENSION_BUFFER,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Buffer: D3D11_BUFFER_SRV {
                        Anonymous1: D3D11_BUFFER_SRV_0 { FirstElement: 0 },
                        Anonymous2: D3D11_BUFFER_SRV_1 { NumElements: 256 },
                    },
                },
            };
            let mut uav = None;
            let write = D3D11_UNORDERED_ACCESS_VIEW_DESC {
                Format: fmt,
                ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
                Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D11_BUFFER_UAV {
                        FirstElement: 0,
                        NumElements: 256,
                        Flags: 0,
                    },
                },
            };
            // SAFETY: exact ordinary typed whole buffer with checked capacity and no hidden counter.
            unsafe {
                d.CreateShaderResourceView(&buffer, Some(&read), Some(&mut srv))
                    .map_err(|e| ArenaError::Native(e.code().0))?;
                d.CreateUnorderedAccessView(&buffer, Some(&write), Some(&mut uav))
                    .map_err(|e| ArenaError::Native(e.code().0))?;
            }
            Ok(ResourceObjects::Histogram(HistogramObjects {
                buffer,
                srv: srv.ok_or(ArenaError::MissingComObject)?,
                uav: uav.ok_or(ArenaError::MissingComObject)?,
            }))
        }
        ResourceDesc::Structured {
            elements,
            stride,
            role,
        } => {
            let bind = (D3D11_BIND_SHADER_RESOURCE.0
                | if role.writable() {
                    D3D11_BIND_UNORDERED_ACCESS.0
                } else {
                    0
                }) as u32;
            let buffer = native_buffer(
                d,
                u32::try_from(bytes).map_err(|_| ArenaError::OverBudget)?,
                bind,
                stride,
            )?;
            let mut srv = None;
            let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_UNKNOWN,
                ViewDimension: D3D_SRV_DIMENSION_BUFFER,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Buffer: D3D11_BUFFER_SRV {
                        Anonymous1: D3D11_BUFFER_SRV_0 { FirstElement: 0 },
                        Anonymous2: D3D11_BUFFER_SRV_1 {
                            NumElements: elements,
                        },
                    },
                },
            };
            // SAFETY: exact structured view in checked element count/stride, format UNKNOWN.
            unsafe { d.CreateShaderResourceView(&buffer, Some(&desc), Some(&mut srv)) }
                .map_err(|e| ArenaError::Native(e.code().0))?;
            let srv = srv.ok_or(ArenaError::MissingComObject)?;
            let uav = if role.writable() {
                let mut result = None;
                let desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_UNKNOWN,
                    ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D11_BUFFER_UAV {
                            FirstElement: 0,
                            NumElements: elements,
                            Flags: role.flags(),
                        },
                    },
                };
                unsafe { d.CreateUnorderedAccessView(&buffer, Some(&desc), Some(&mut result)) }
                    .map_err(|e| ArenaError::Native(e.code().0))?;
                Some(result.ok_or(ArenaError::MissingComObject)?)
            } else {
                None
            };
            Ok(ResourceObjects::Structured(StructuredObjects {
                srv,
                uav,
                buffer,
            }))
        }
    }
}

fn same_device<T: windows::core::Interface>(object: &T, expected: usize) -> Result<(), ArenaError> {
    hazards::check_device(object, expected).map_err(|_| ArenaError::NativeMismatch)
}
fn same_view<T: windows::core::Interface>(
    view: &T,
    device: usize,
    backing: usize,
) -> Result<(), ArenaError> {
    same_device(view, device)?;
    if hazards::resource(view).map_err(|_| ArenaError::NativeMismatch)? != backing {
        return Err(ArenaError::NativeMismatch);
    }
    Ok(())
}
fn verify_texture(
    device: usize,
    object: &ID3D11Texture2D,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    binding: u32,
) -> Result<(), ArenaError> {
    same_device(object, device)?;
    let mut actual = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: returned actual owned typed texture; only read its native descriptor.
    unsafe { object.GetDesc(&mut actual) };
    if actual.Width != width
        || actual.Height != height
        || actual.Format != format
        || actual.MipLevels != 1
        || actual.ArraySize != 1
        || actual.SampleDesc.Count != 1
        || actual.SampleDesc.Quality != 0
        || actual.Usage != D3D11_USAGE_DEFAULT
        || actual.BindFlags != binding
        || actual.CPUAccessFlags != 0
        || actual.MiscFlags != 0
    {
        return Err(ArenaError::NativeMismatch);
    }
    Ok(())
}
fn verify_texture_read(
    view: &ID3D11ShaderResourceView,
    device: usize,
    backing: usize,
    format: DXGI_FORMAT,
) -> Result<(), ArenaError> {
    same_view(view, device, backing)?;
    let mut actual = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
    // SAFETY: checked view kind before reading the matching native union arm.
    unsafe {
        view.GetDesc(&mut actual);
        if actual.Format != format
            || actual.ViewDimension != D3D_SRV_DIMENSION_TEXTURE2D
            || actual.Anonymous.Texture2D.MostDetailedMip != 0
            || actual.Anonymous.Texture2D.MipLevels != 1
        {
            return Err(ArenaError::NativeMismatch);
        }
    }
    Ok(())
}
fn verify_buffer(
    device: usize,
    object: &ID3D11Buffer,
    bytes: u32,
    binding: u32,
    stride: u32,
) -> Result<(), ArenaError> {
    same_device(object, device)?;
    let mut actual = D3D11_BUFFER_DESC::default();
    unsafe {
        object.GetDesc(&mut actual);
    }
    let misc = if stride == 0 {
        0
    } else {
        D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32
    };
    if actual.ByteWidth != bytes
        || actual.Usage != D3D11_USAGE_DEFAULT
        || actual.BindFlags != binding
        || actual.CPUAccessFlags != 0
        || actual.MiscFlags != misc
        || actual.StructureByteStride != stride
    {
        return Err(ArenaError::NativeMismatch);
    }
    Ok(())
}
fn verify_native(
    device: usize,
    expected: ResourceDesc,
    objects: &ResourceObjects,
) -> Result<usize, ArenaError> {
    let backing = objects.backing()?;
    match (expected, objects) {
        (
            ResourceDesc::Texture {
                width,
                height,
                format,
                role,
            },
            ResourceObjects::Texture(t),
        ) => {
            let fmt = format.dxgi();
            let binding = (D3D11_BIND_SHADER_RESOURCE.0
                | if role.render() {
                    D3D11_BIND_RENDER_TARGET.0
                } else {
                    0
                }
                | if role.unordered() {
                    D3D11_BIND_UNORDERED_ACCESS.0
                } else {
                    0
                }) as u32;
            verify_texture(device, &t.texture, width, height, fmt, binding)?;
            verify_texture_read(&t.srv, device, backing, fmt)?;
            if t.rtv.is_some() != role.render() || t.uav.is_some() != role.unordered() {
                return Err(ArenaError::NativeMismatch);
            }
            if let Some(view) = &t.rtv {
                same_view(view, device, backing)?;
                let mut desc = D3D11_RENDER_TARGET_VIEW_DESC::default();
                unsafe {
                    view.GetDesc(&mut desc);
                    if desc.Format != fmt
                        || desc.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE2D
                        || desc.Anonymous.Texture2D.MipSlice != 0
                    {
                        return Err(ArenaError::NativeMismatch);
                    }
                }
            }
            if let Some(view) = &t.uav {
                same_view(view, device, backing)?;
                let mut desc = D3D11_UNORDERED_ACCESS_VIEW_DESC::default();
                unsafe {
                    view.GetDesc(&mut desc);
                    if desc.Format != fmt
                        || desc.ViewDimension != D3D11_UAV_DIMENSION_TEXTURE2D
                        || desc.Anonymous.Texture2D.MipSlice != 0
                    {
                        return Err(ArenaError::NativeMismatch);
                    }
                }
            }
        }
        (
            ResourceDesc::Depth {
                width,
                height,
                format,
            },
            ResourceObjects::Depth(t),
        ) => {
            let (fmt, depth, read) = format.formats();
            verify_texture(
                device,
                &t.texture,
                width,
                height,
                fmt,
                (D3D11_BIND_DEPTH_STENCIL.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            )?;
            verify_texture_read(&t.srv, device, backing, read)?;
            same_view(&t.dsv, device, backing)?;
            let mut desc = D3D11_DEPTH_STENCIL_VIEW_DESC::default();
            unsafe {
                t.dsv.GetDesc(&mut desc);
                if desc.Format != depth
                    || desc.ViewDimension != D3D11_DSV_DIMENSION_TEXTURE2D
                    || desc.Flags != 0
                    || desc.Anonymous.Texture2D.MipSlice != 0
                {
                    return Err(ArenaError::NativeMismatch);
                }
            }
        }
        (ResourceDesc::Constants { bytes }, ResourceObjects::Constants(buffer)) => verify_buffer(
            device,
            buffer,
            bytes,
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
        )?,
        (ResourceDesc::LuminanceHistogram, ResourceObjects::Histogram(b)) => {
            verify_buffer(
                device,
                &b.buffer,
                1024,
                (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
                0,
            )?;
            same_view(&b.srv, device, backing)?;
            same_view(&b.uav, device, backing)?;
            let mut read = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
            let mut write = D3D11_UNORDERED_ACCESS_VIEW_DESC::default();
            unsafe {
                b.srv.GetDesc(&mut read);
                b.uav.GetDesc(&mut write);
                if read.Format != DXGI_FORMAT_R32_UINT
                    || read.ViewDimension != D3D_SRV_DIMENSION_BUFFER
                    || read.Anonymous.Buffer.Anonymous1.FirstElement != 0
                    || read.Anonymous.Buffer.Anonymous2.NumElements != 256
                    || write.Format != DXGI_FORMAT_R32_UINT
                    || write.ViewDimension != D3D11_UAV_DIMENSION_BUFFER
                    || write.Anonymous.Buffer.FirstElement != 0
                    || write.Anonymous.Buffer.NumElements != 256
                    || write.Anonymous.Buffer.Flags != 0
                {
                    return Err(ArenaError::NativeMismatch);
                }
            }
        }
        (
            ResourceDesc::Structured {
                elements,
                stride,
                role,
            },
            ResourceObjects::Structured(b),
        ) => {
            let binding = (D3D11_BIND_SHADER_RESOURCE.0
                | if role.writable() {
                    D3D11_BIND_UNORDERED_ACCESS.0
                } else {
                    0
                }) as u32;
            verify_buffer(
                device,
                &b.buffer,
                elements
                    .checked_mul(stride)
                    .ok_or(ArenaError::NativeMismatch)?,
                binding,
                stride,
            )?;
            same_view(&b.srv, device, backing)?;
            let mut s = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
            unsafe {
                b.srv.GetDesc(&mut s);
                if s.Format != DXGI_FORMAT_UNKNOWN
                    || s.ViewDimension != D3D_SRV_DIMENSION_BUFFER
                    || s.Anonymous.Buffer.Anonymous1.FirstElement != 0
                    || s.Anonymous.Buffer.Anonymous2.NumElements != elements
                {
                    return Err(ArenaError::NativeMismatch);
                }
            }
            if b.uav.is_some() != role.writable() {
                return Err(ArenaError::NativeMismatch);
            }
            if let Some(view) = &b.uav {
                same_view(view, device, backing)?;
                let mut desc = D3D11_UNORDERED_ACCESS_VIEW_DESC::default();
                unsafe {
                    view.GetDesc(&mut desc);
                    if desc.Format != DXGI_FORMAT_UNKNOWN
                        || desc.ViewDimension != D3D11_UAV_DIMENSION_BUFFER
                        || desc.Anonymous.Buffer.FirstElement != 0
                        || desc.Anonymous.Buffer.NumElements != elements
                        || desc.Anonymous.Buffer.Flags != role.flags()
                    {
                        return Err(ArenaError::NativeMismatch);
                    }
                }
            }
        }
        _ => return Err(ArenaError::NativeMismatch),
    }
    Ok(backing)
}
