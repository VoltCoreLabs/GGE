//! Closed actual owned HDR bloom stages, private stamped controls and exact
//! same-original four-pass lineage. No external image provenance inference.
use super::*;
use std::{cell::Cell, marker::PhantomData, rc::Rc};

pub const BLOOM_CONSTANT_BYTES: usize = 32;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BloomControlError {
    InvalidEpoch,
    InvalidExtent,
    NotImmediate,
    ForeignContext,
    StaleSubmission,
    InvalidControls,
    Native(i32),
    MissingBuffer,
}
fn n<T>(value: windows::core::Result<T>) -> Result<T, BloomControlError> {
    value.map_err(|e| BloomControlError::Native(e.code().0))
}
fn extent_valid(extent: [u32; 2]) -> bool {
    extent.into_iter().all(|v| (1..=4096).contains(&v))
        && extent[0]
            .checked_mul(extent[1])
            .is_some_and(|v| v <= 262144)
}
fn epoch_valid(epoch: GraphEpoch) -> bool {
    epoch.device_owner != 0 && epoch.device_generation != 0 && epoch.resource_generation != 0
}
/// Exact active-bloom 32B wire. Invalid extent/zero strength belongs to
/// refusal or the original bypass, not an active native dispatch.
fn controls_valid(bytes: &[u8; BLOOM_CONSTANT_BYTES], extent: [u32; 2]) -> bool {
    let words: [u32; 8] = std::array::from_fn(|i| {
        u32::from_le_bytes(
            bytes[i * 4..(i + 1) * 4]
                .try_into()
                .expect("fixed bloom ABI"),
        )
    });
    let nonnegative = |i: usize, cap: u32| {
        let v = words[i];
        let magnitude = v & 0x7fff_ffff;
        ((v & 0x8000_0000 == 0) || magnitude == 0) && magnitude <= cap
    };
    nonnegative(0, 16f32.to_bits())
        && (words[0] & 0x7fff_ffff) >= 0.25f32.to_bits()
        && nonnegative(1, words[0])
        && ((words[1] & 0x7fff_ffff) == 0 || (words[1] & 0x7fff_ffff) >= (1f32 / 256.).to_bits())
        && nonnegative(2, 0.5f32.to_bits())
        && (words[2] & 0x7fff_ffff) >= f32::MIN_POSITIVE.to_bits()
        && words[3] == 0
        && words[4..6] == extent
        && (1..=3).contains(&words[6])
        && words[7] == 0
}
/// One private native constant buffer and one explicit owned immediate-context
/// identity, fixed to the graph epoch and extent. No public raw CB/view getter;
/// ordinary updates only between active-frame executions. Not a game/bloom
/// source or a guarantee of opaque shader semantics. This is thread-affine.
pub struct BloomConstants {
    values: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: Cell<Option<u64>>,
    _thread: PhantomData<Rc<()>>,
}
impl BloomConstants {
    /// # Safety
    /// Explicit legitimate private native immediate context/device on the owner
    /// thread. No foreign/shared device/context or interleaved raw alias work.
    /// Allocate a new private CB at graph setup; no uninitialized upload is usable.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, BloomControlError> {
        if !epoch_valid(epoch) {
            return Err(BloomControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(BloomControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(BloomControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        n(unsafe { device.GetDeviceRemovedReason() })?;
        let mut cb = None;
        // SAFETY: finite exact DEFAULT constant-buffer descriptor, no initial
        // caller pointer; execution refuses until a complete verified upload.
        n(unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: BLOOM_CONSTANT_BYTES as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut cb),
            )
        })?;
        Ok(Self {
            values: [Some(cb.ok_or(BloomControlError::MissingBuffer)?)],
            context: n(context.cast())?,
            device: n(device.cast())?,
            epoch,
            extent,
            last_attempt: Cell::new(None),
            current: Cell::new(None),
            _thread: PhantomData,
        })
    }
    /// # Safety
    /// Same exact serialized owned immediate context and device. Call between
    /// graph executions, never inside a native guard or external context alias.
    /// Owner supplies the current validated original bloom Work constants.
    /// A failed/foreign/stale attempt invalidates any old proof; only actual
    /// full native upload followed by device health publishes this submission.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        bytes: &[u8; BLOOM_CONSTANT_BYTES],
    ) -> Result<(), BloomControlError> {
        self.current.set(None);
        if epoch != self.epoch {
            return Err(BloomControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(BloomControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context
            || n(device.cast::<IUnknown>())? != self.device
        {
            return Err(BloomControlError::ForeignContext);
        }
        if submission == 0 {
            return Err(BloomControlError::StaleSubmission);
        }
        if self
            .last_attempt
            .get()
            .is_some_and(|last| submission <= last)
        {
            return Err(BloomControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        if !controls_valid(bytes, self.extent) {
            return Err(BloomControlError::InvalidControls);
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        // SAFETY: complete validated fixed-size CPU loan, exact private DEFAULT
        // CB from this actual device and same serialized immediate context.
        unsafe {
            context.UpdateSubresource(
                self.values[0].as_ref().expect("private bloom CB"),
                0,
                None,
                bytes.as_ptr().cast(),
                0,
                0,
            );
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        self.current.set(Some(submission));
        Ok(())
    }
    pub(super) fn is_current(&self, epoch: GraphEpoch, submission: u64) -> bool {
        epoch == self.epoch && self.current.get() == Some(submission)
    }
}
/// One closed stage with the same exact current native controls. The shader
/// bytecode must be the verified first-party entry for this exact stage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BloomStage {
    Extract,
    Horizontal,
    Vertical,
    Compose,
}
#[derive(Clone, Copy)]
pub struct BloomRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub stage: BloomStage,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a BloomConstants,
}
pub(super) struct Registration<'a> {
    plan: PlanId,
    pass: PassId,
    stage: BloomStage,
    read0: ResourceId,
    read1: Option<ResourceId>,
    write: ResourceId,
    controls: &'a BloomConstants,
}
impl Registration<'_> {
    pub(super) fn check_current(
        &self,
        plan: PlanId,
        epoch: GraphEpoch,
        submission: u64,
    ) -> Result<(), GraphError> {
        if self.plan == plan && !self.controls.is_current(epoch, submission) {
            return Err(GraphError::InvalidBloomControls(plan, self.pass));
        }
        Ok(())
    }
}
/// One of each stage, using the exact same actual private controls, extraction
/// original and final composition original, and the one ordered current chain.
pub(super) fn check_plan(
    plan: PlanId,
    registrations: &[Registration<'_>],
) -> Result<(), GraphError> {
    let rows = registrations
        .iter()
        .filter(|r| r.plan == plan)
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return Ok(());
    }
    if rows.len() != 4 {
        return Err(GraphError::InvalidRecipe(plan, rows[0].pass));
    }
    let stage = |kind| rows.iter().find(|r| r.stage == kind).copied();
    let (Some(a), Some(b), Some(c), Some(d)) = (
        stage(BloomStage::Extract),
        stage(BloomStage::Horizontal),
        stage(BloomStage::Vertical),
        stage(BloomStage::Compose),
    ) else {
        return Err(GraphError::InvalidRecipe(plan, rows[0].pass));
    };
    if ![b, c, d]
        .iter()
        .all(|r| std::ptr::eq(a.controls, r.controls))
        || a.write != b.read0
        || b.write != c.read0
        || Some(c.write) != d.read1
        || a.read0 != d.read0
    {
        return Err(GraphError::InvalidRecipe(plan, d.pass));
    }
    Ok(())
}
pub(super) fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: BloomRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3], Registration<'a>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let extent = r.constants.extent;
    if !extent_valid(extent)
        || r.constants.epoch != epoch
        || identity(context)? != r.constants.context
        || identity(device)? != r.constants.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    let [w, h] = extent;
    let half = [w.div_ceil(2), h.div_ceil(2)];
    let shape = |domain, [width, height]: [u32; 2]| Shape {
        width,
        height,
        samples: 1,
        format: Format::Rgba32Float,
        domain,
    };
    let original = shape(Domain::SceneLinearRec709, extent);
    let extract = shape(Domain::BloomBrightHalf, half);
    let horizontal = shape(Domain::BloomHorizontalHalf, half);
    let vertical = shape(Domain::BloomVerticalHalf, half);
    let input = |p: &PlannedPort, expected: Shape, external: bool| {
        let storage = plan
            .resources()
            .iter()
            .find(|r| r.resource.id == p.id)
            .map(|r| r.resource.storage);
        p.role == PortRole::Read
            && p.shape == expected
            && if external {
                matches!(storage, Some(Storage::Input { .. }))
            } else {
                matches!(storage, Some(Storage::Transient | Storage::Retained))
            }
    };
    let output = |p: &PlannedPort, expected: Shape| {
        let storage = plan
            .resources()
            .iter()
            .find(|r| r.resource.id == p.id)
            .map(|r| r.resource.storage);
        p.role == PortRole::Write
            && p.shape == expected
            && matches!(storage, Some(Storage::Transient | Storage::Retained))
    };
    let (read0, read1, write) = match (r.stage, pass.ports()) {
        (BloomStage::Extract, [a, b]) if input(a, original, true) && output(b, extract) => {
            (a.id, None, b.id)
        }
        (BloomStage::Horizontal, [a, b]) if input(a, extract, false) && output(b, horizontal) => {
            (a.id, None, b.id)
        }
        (BloomStage::Vertical, [a, b]) if input(a, horizontal, false) && output(b, vertical) => {
            (a.id, None, b.id)
        }
        (BloomStage::Compose, [a, b, c])
            if input(a, original, true) && input(b, vertical, false) && output(c, original) =>
        {
            (a.id, Some(b.id), c.id)
        }
        _ => return Err(error),
    };
    let cb = r.constants.values[0].as_ref().ok_or(error)?;
    let mut desc = D3D11_BUFFER_DESC::default();
    unsafe {
        cb.GetDesc(&mut desc);
    }
    if desc.ByteWidth != BLOOM_CONSTANT_BYTES as u32
        || desc.Usage != D3D11_USAGE_DEFAULT
        || desc.BindFlags != D3D11_BIND_CONSTANT_BUFFER.0 as u32
        || desc.CPUAccessFlags != 0
        || desc.MiscFlags != 0
        || desc.StructureByteStride != 0
        || !same(device, &native(unsafe { cb.GetDevice() })?)?
    {
        return Err(error);
    }
    let [x, y] = if r.stage == BloomStage::Compose {
        extent
    } else {
        half
    };
    Ok((
        ComputeRecipe {
            plan: r.plan,
            pass: r.pass,
            shader: r.shader,
            classes: &[],
            constants: &r.constants.values,
            samplers: &[],
            threads: [8, 8],
        },
        [x.div_ceil(8), y.div_ceil(8), 1],
        Registration {
            plan: plan.id(),
            pass: pass.id(),
            stage: r.stage,
            read0,
            read1,
            write,
            controls: r.constants,
        },
    ))
}
