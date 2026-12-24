//! Setup-time physical color scratch pool for one checked owned-graph variant.
//! This is an owned D3D11 lab resource lease, not a game scheduler, alias detector
//! for arbitrary host resources, or proof of residency, memory savings or FPS.
use gge_core::{
    frame_graph::{Format, MAX_RESOURCES, PassId, ResourceId, Shape},
    transient_plan::{Access, AccessKind, CheckedTransientPlan, PassUses},
};
use std::{
    marker::PhantomData,
    num::NonZeroU64,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use windows::{
    Win32::Graphics::{Direct3D::*, Direct3D11::*, Dxgi::Common::*},
    core::{IUnknown, Interface},
};

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PoolTicket {
    owner: u64,
    generation: NonZeroU64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameKey {
    pub generation: NonZeroU64,
    pub submission: NonZeroU64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PoolError {
    OwnerIdsExhausted,
    UnsupportedDevice,
    ForeignContext,
    UnsupportedShape(Shape),
    OverBudget,
    Native(i32),
    MissingObject,
    DescriptorMismatch,
    Retired,
    Poisoned,
    Inactive,
    ForeignTicket,
    StaleGeneration,
    StaleSubmission,
    WrongPass,
    AccessMismatch,
    LifetimeMismatch,
    UninitializedRead(ResourceId),
    Incomplete,
}

#[derive(Debug, Eq, PartialEq)]
pub enum RunError<E> {
    Policy(PoolError),
    Callback(E),
}

fn native<T>(result: windows::core::Result<T>) -> Result<T, PoolError> {
    result.map_err(|e| PoolError::Native(e.code().0))
}

fn same<A: Interface, B: Interface>(a: &A, b: &B) -> Result<bool, PoolError> {
    Ok(native(a.cast::<IUnknown>())? == native(b.cast::<IUnknown>())?)
}

fn description(shape: Shape) -> Result<(D3D11_TEXTURE2D_DESC, u64), PoolError> {
    // All supported descriptors come from the checked plan and model a whole,
    // single-mip, single-slice resource with exactly these two view capabilities.
    let (format, bpp) = match shape.format {
        Format::Rgba8Unorm => (DXGI_FORMAT_R8G8B8A8_UNORM, 4),
        Format::Rgba16Float => (DXGI_FORMAT_R16G16B16A16_FLOAT, 8),
        Format::Rgba32Float => (DXGI_FORMAT_R32G32B32A32_FLOAT, 16),
        _ => return Err(PoolError::UnsupportedShape(shape)),
    };
    if shape.samples != 1
        || !(1..=D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION).contains(&shape.width)
        || !(1..=D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION).contains(&shape.height)
    {
        return Err(PoolError::UnsupportedShape(shape));
    }
    let bytes = u64::from(shape.width) * u64::from(shape.height) * bpp;
    Ok((
        D3D11_TEXTURE2D_DESC {
            Width: shape.width,
            Height: shape.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            ..Default::default()
        },
        bytes,
    ))
}

struct Slot {
    // Release the two views before our last explicit texture reference.
    rtv: ID3D11RenderTargetView,
    srv: ID3D11ShaderResourceView,
    texture: ID3D11Texture2D,
    shape: Shape,
}

impl Slot {
    fn create(
        device: &ID3D11Device,
        shape: Shape,
        expected: &D3D11_TEXTURE2D_DESC,
    ) -> Result<Self, PoolError> {
        // SAFETY: this is the serialized owner's device and a checked, bounded,
        // single-mip/slice descriptor. The three output pointers have their
        // actual types and are checked before use.
        unsafe {
            let (mut texture, mut srv, mut rtv) = (None, None, None);
            native(device.CreateTexture2D(expected, None, Some(&mut texture)))?;
            let texture = texture.ok_or(PoolError::MissingObject)?;
            native(device.CreateShaderResourceView(&texture, None, Some(&mut srv)))?;
            native(device.CreateRenderTargetView(&texture, None, Some(&mut rtv)))?;
            let srv = srv.ok_or(PoolError::MissingObject)?;
            let rtv = rtv.ok_or(PoolError::MissingObject)?;

            let mut actual = D3D11_TEXTURE2D_DESC::default();
            let mut sd = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
            let mut rd = D3D11_RENDER_TARGET_VIEW_DESC::default();
            texture.GetDesc(&mut actual);
            srv.GetDesc(&mut sd);
            rtv.GetDesc(&mut rd);
            if actual.Width != expected.Width
                || actual.Height != expected.Height
                || actual.Format != expected.Format
                || actual.MipLevels != 1
                || actual.ArraySize != 1
                || actual.SampleDesc.Count != 1
                || actual.SampleDesc.Quality != 0
                || actual.Usage != D3D11_USAGE_DEFAULT
                || actual.BindFlags != expected.BindFlags
                || actual.CPUAccessFlags != 0
                || actual.MiscFlags != 0
                || sd.ViewDimension != D3D_SRV_DIMENSION_TEXTURE2D
                || rd.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE2D
                || sd.Format != expected.Format
                || rd.Format != expected.Format
                || sd.Anonymous.Texture2D.MostDetailedMip != 0
                || sd.Anonymous.Texture2D.MipLevels != 1
                || rd.Anonymous.Texture2D.MipSlice != 0
                || !same(&native(texture.GetDevice())?, device)?
                || !same(&native(srv.GetResource())?, &texture)?
                || !same(&native(rtv.GetResource())?, &texture)?
            {
                return Err(PoolError::DescriptorMismatch);
            }
            Ok(Self {
                rtv,
                srv,
                texture,
                shape,
            })
        }
    }
}

/// One physical slot per checked compiler assignment, allocated only during
/// setup. Never binds, draws, changes host state or creates frame-time GPU
/// resources. The budget counts logical texel bytes, not driver allocations.
pub struct TransientPool {
    plan: CheckedTransientPlan,
    slots: Vec<Slot>,
    context: Option<IUnknown>,
    device: Option<ID3D11Device>,
    ticket: PoolTicket,
    logical_bytes: u64,
    last_submission: u64,
    // Independent of the callback/Drop poison bit: safe mem::forget can
    // suppress a frame's destructor. Only a successful finish clears this.
    unfinished_frame: bool,
    poisoned: bool,
    _render_thread: PhantomData<Rc<()>>,
}

impl TransientPool {
    /// # Safety
    /// The caller owns this device and exact immediate context, confines them
    /// and this pool to the serialized render thread, and owns lifecycle and
    /// generation changes. No other alias may submit interleaved commands.
    /// This does not discover or grant access to anybody else's device.
    pub unsafe fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        generation: NonZeroU64,
        plan: CheckedTransientPlan,
        budget: NonZeroU64,
    ) -> Result<Self, PoolError> {
        // SAFETY: owner-supplied native objects, read-only identity/feature
        // probes. All descriptor/budget checks precede the first allocation.
        let identity = native(context.cast::<IUnknown>())?;
        unsafe {
            if !matches!(
                device.GetFeatureLevel(),
                D3D_FEATURE_LEVEL_11_0 | D3D_FEATURE_LEVEL_11_1
            ) || context.GetType() != D3D11_DEVICE_CONTEXT_IMMEDIATE
            {
                return Err(PoolError::UnsupportedDevice);
            }
            if !same(&native(context.GetDevice())?, device)?
                || !same(&native(device.GetImmediateContext())?, context)?
            {
                return Err(PoolError::ForeignContext);
            }
            native(device.GetDeviceRemovedReason())?;
        }
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| PoolError::OwnerIdsExhausted)?;

        let mut logical_bytes = 0u64;
        let mut descriptions = Vec::with_capacity(plan.slot_shapes().len());
        for &shape in plan.slot_shapes() {
            let (desc, bytes) = description(shape)?;
            logical_bytes = logical_bytes
                .checked_add(bytes)
                .ok_or(PoolError::OverBudget)?;
            if logical_bytes > budget.get() {
                return Err(PoolError::OverBudget);
            }
            let support = unsafe { native(device.CheckFormatSupport(desc.Format))? };
            let required = (D3D11_FORMAT_SUPPORT_TEXTURE2D.0
                | D3D11_FORMAT_SUPPORT_SHADER_LOAD.0
                | D3D11_FORMAT_SUPPORT_RENDER_TARGET.0) as u32;
            if support & required != required {
                return Err(PoolError::UnsupportedShape(shape));
            }
            descriptions.push(desc);
        }

        let mut slots: Vec<Slot> = Vec::with_capacity(descriptions.len());
        for (&shape, desc) in plan.slot_shapes().iter().zip(&descriptions) {
            let slot = Slot::create(device, shape, desc)?;
            // One unique native whole-resource identity per physical slot.
            for existing in &slots {
                if same(&existing.texture, &slot.texture)? {
                    return Err(PoolError::DescriptorMismatch);
                }
            }
            slots.push(slot);
        }
        Ok(Self {
            plan,
            slots,
            context: Some(identity),
            device: Some(device.clone()),
            ticket: PoolTicket { owner, generation },
            logical_bytes,
            last_submission: 0,
            unfinished_frame: false,
            poisoned: false,
            _render_thread: PhantomData,
        })
    }

    pub fn ticket(&self) -> PoolTicket {
        self.ticket
    }

    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    pub fn logical_bytes(&self) -> u64 {
        self.logical_bytes
    }

    /// Retire this generation on resize, quality change or device failure.
    /// Release only owned references; never clear or flush an external context.
    pub fn retire(&mut self) {
        self.slots.clear();
        self.logical_bytes = 0;
        self.context = None;
        self.device = None;
    }

    /// Admission, not a frame receipt. No new GPU allocations or bindings.
    /// Off and empty scratch plans do not invoke any pass callback or consume a
    /// submission. A previous frame's physical contents are never readable
    /// through a new frame until it has successfully run a declared writer.
    pub fn begin(
        &mut self,
        ticket: PoolTicket,
        context: &ID3D11DeviceContext,
        key: FrameKey,
        enabled: bool,
    ) -> Result<PoolFrame<'_>, PoolError> {
        if !enabled || self.plan.slot_shapes().is_empty() {
            return Err(PoolError::Inactive);
        }
        let owner_context = self.context.as_ref().ok_or(PoolError::Retired)?;
        if self.poisoned || self.unfinished_frame {
            return Err(PoolError::Poisoned);
        }
        if ticket.owner != self.ticket.owner {
            return Err(PoolError::ForeignTicket);
        }
        if ticket.generation != self.ticket.generation || key.generation != self.ticket.generation {
            return Err(PoolError::StaleGeneration);
        }
        if key.submission.get() <= self.last_submission {
            return Err(PoolError::StaleSubmission);
        }
        if native(context.cast::<IUnknown>())? != *owner_context {
            return Err(PoolError::ForeignContext);
        }
        // SAFETY: exact checked immediate context identity and live owner
        // device on its serialized thread. This is a query, not recovery.
        let reason = unsafe {
            self.device
                .as_ref()
                .ok_or(PoolError::Retired)?
                .GetDeviceRemovedReason()
        };
        if let Err(error) = reason {
            self.poisoned = true;
            return Err(PoolError::Native(error.code().0));
        }
        self.last_submission = key.submission.get();
        self.unfinished_frame = true;
        Ok(PoolFrame {
            plan: &self.plan,
            slots: &self.slots,
            occupied: [None; MAX_RESOURCES],
            next: 0,
            finished: false,
            unfinished_frame: &mut self.unfinished_frame,
            poisoned: &mut self.poisoned,
            _render_thread: PhantomData,
        })
    }
}

/// Only the pass's declared read port; the borrowed texture is available for a
/// native copy, not permission to write or expose it across pass boundaries.
pub struct Read<'a> {
    pub texture: &'a ID3D11Texture2D,
    pub srv: &'a ID3D11ShaderResourceView,
    pub shape: Shape,
    _render_thread: PhantomData<Rc<()>>,
}

/// Only the pass's declared writer port. Commit of a full write is the caller's
/// assertion; old contents can belong to a different dead logical resource.
pub struct Write<'a> {
    pub texture: &'a ID3D11Texture2D,
    pub rtv: &'a ID3D11RenderTargetView,
    pub shape: Shape,
    _render_thread: PhantomData<Rc<()>>,
}

pub struct PassViews<'a> {
    step: &'a PassUses,
    slots: &'a [Slot],
    _render_thread: PhantomData<Rc<()>>,
}

impl PassViews<'_> {
    fn find(&self, id: ResourceId, kind: AccessKind) -> Option<&Slot> {
        let (_, slot) = self
            .step
            .entries()
            .find(|(request, _)| request.resource == id && request.kind == kind)?;
        self.slots.get(slot)
    }

    pub fn read(&self, id: ResourceId) -> Option<Read<'_>> {
        let slot = self.find(id, AccessKind::Read)?;
        Some(Read {
            texture: &slot.texture,
            srv: &slot.srv,
            shape: slot.shape,
            _render_thread: PhantomData,
        })
    }

    pub fn write(&self, id: ResourceId) -> Option<Write<'_>> {
        let slot = self.find(id, AccessKind::Write)?;
        Some(Write {
            texture: &slot.texture,
            rtv: &slot.rtv,
            shape: slot.shape,
            _render_thread: PhantomData,
        })
    }
}

/// A frame loan cannot move to another render thread, even within a Rust scope.
/// ```compile_fail
/// use gge_gfx_d3d11::transient_pool::PoolFrame;
/// fn move_to_worker(frame: PoolFrame<'_>) {
///     std::thread::scope(|s| { s.spawn(move || drop(frame)); });
/// }
/// ```
pub struct PoolFrame<'a> {
    plan: &'a CheckedTransientPlan,
    slots: &'a [Slot],
    occupied: [Option<ResourceId>; MAX_RESOURCES],
    next: usize,
    finished: bool,
    unfinished_frame: &'a mut bool,
    poisoned: &'a mut bool,
    _render_thread: PhantomData<Rc<()>>,
}

impl PoolFrame<'_> {
    /// Execute only the exact next pass and complete declared scratch request
    /// list. Policy rejection has no callback and cannot advance the cursor.
    /// No allocations, binds or draws are performed by this method itself.
    ///
    /// # Safety
    /// The caller issues only serialized calls for the admitted views. It must
    /// fully initialize every declared writer before returning Ok, must not
    /// retain any borrowed or cloned view/texture for later use, and is
    /// responsible for native state restoration/unbinding, including
    /// on error and unwind. The typed loans fence ordinary Rust references;
    /// they cannot prevent independent COM cloning or inspect GPU writes.
    /// Never interpret an accepted writer as an independent pixel audit.
    ///
    /// A callback error or panic poisons this pool, as does abandoning a
    /// frame without finishing it; re-create on the owner thread, never
    /// silently reuse its partially written resources.
    pub unsafe fn with_pass<T, E>(
        &mut self,
        pass: PassId,
        requests: &[Access],
        execute: impl for<'scope> FnOnce(PassViews<'scope>) -> Result<T, E>,
    ) -> Result<T, RunError<E>> {
        let gate = RunError::Policy;
        if *self.poisoned {
            return Err(gate(PoolError::Poisoned));
        }
        let step = self
            .plan
            .passes()
            .get(self.next)
            .filter(|s| s.id() == pass)
            .ok_or(gate(PoolError::WrongPass))?;
        if requests != step.requests() {
            return Err(gate(PoolError::AccessMismatch));
        }
        for (request, index) in step.entries() {
            let assignment = self
                .plan
                .assignments()
                .iter()
                .find(|a| a.resource == request.resource)
                .ok_or(gate(PoolError::LifetimeMismatch))?;
            if self
                .slots
                .get(index)
                .is_none_or(|s| s.shape != request.shape)
                || assignment.slot != index
                || !(assignment.first..=assignment.last).contains(&self.next)
            {
                return Err(gate(PoolError::LifetimeMismatch));
            }
            match request.kind {
                AccessKind::Read => {
                    if self.occupied[index] != Some(request.resource) {
                        return Err(gate(PoolError::UninitializedRead(request.resource)));
                    }
                }
                AccessKind::Write => {
                    if assignment.first != self.next
                        || self.occupied[index].is_some_and(|id| {
                            self.plan
                                .assignments()
                                .iter()
                                .any(|a| a.resource == id && a.last >= self.next)
                        })
                    {
                        return Err(gate(PoolError::LifetimeMismatch));
                    }
                }
            }
        }

        *self.poisoned = true;
        let result = execute(PassViews {
            step,
            slots: self.slots,
            _render_thread: PhantomData,
        })
        .map_err(RunError::Callback)?;
        for (request, index) in step.entries() {
            if request.kind == AccessKind::Write {
                self.occupied[index] = Some(request.resource);
            }
        }
        self.next += 1;
        *self.poisoned = false;
        Ok(result)
    }

    pub fn finish(mut self) -> Result<(), PoolError> {
        if *self.poisoned {
            return Err(PoolError::Poisoned);
        }
        if self.next != self.plan.passes().len() {
            return Err(PoolError::Incomplete);
        }
        *self.unfinished_frame = false;
        self.finished = true;
        Ok(())
    }
}

impl Drop for PoolFrame<'_> {
    fn drop(&mut self) {
        if !self.finished {
            *self.poisoned = true;
        }
    }
}
