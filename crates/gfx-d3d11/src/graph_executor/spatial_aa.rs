//! Closed native owned display-linear spatial AA. The owner must attest the exact
//! post-tone-map pre-transfer source and verified program; native role and
//! current controls are checked without treating format as color authority.
use super::*;
use std::{cell::Cell, marker::PhantomData, rc::Rc};

pub const SPATIAL_AA_CONSTANT_BYTES: usize = 32;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpatialAaControlError {
    InvalidEpoch,
    InvalidExtent,
    NotImmediate,
    ForeignContext,
    StaleSubmission,
    InvalidControls,
    Native(i32),
    MissingBuffer,
}
fn n<T>(value: windows::core::Result<T>) -> Result<T, SpatialAaControlError> {
    value.map_err(|e| SpatialAaControlError::Native(e.code().0))
}
fn extent_valid(extent: [u32; 2]) -> bool {
    extent.into_iter().all(|v| (3..=4096).contains(&v))
        && extent[0]
            .checked_mul(extent[1])
            .is_some_and(|v| v <= 262144)
}
fn epoch_valid(epoch: GraphEpoch) -> bool {
    epoch.device_owner != 0 && epoch.device_generation != 0 && epoch.resource_generation != 0
}
/// Exact active spatial AA 32B wire. Invalid extent/zero would be
/// refusal or Original, not native full-overwrite work.
fn controls_valid(bytes: &[u8; SPATIAL_AA_CONSTANT_BYTES], extent: [u32; 2]) -> bool {
    let words: [u32; 8] = std::array::from_fn(|i| {
        u32::from_le_bytes(
            bytes[i * 4..(i + 1) * 4]
                .try_into()
                .expect("fixed spatial AA ABI"),
        )
    });
    ((1f32 / 256.).to_bits()..=0.5f32.to_bits()).contains(&words[0])
        && (f32::MIN_POSITIVE.to_bits()..=0.5f32.to_bits()).contains(&words[1])
        && words[2..4] == [0, 0]
        && words[4..8] == [extent[0], extent[1], 0, 0]
}
/// One private native constant buffer and one explicit owned immediate-context
/// identity, fixed to the graph epoch and extent. No public raw CB/view getter;
/// ordinary updates only between active-frame executions. Not a game/spatial AA
/// source or a guarantee of opaque shader semantics. This is thread-affine.
pub struct SpatialAaConstants {
    values: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: Cell<Option<u64>>,
    _thread: PhantomData<Rc<()>>,
}
impl SpatialAaConstants {
    /// # Safety
    /// Explicit legitimate private native immediate context/device on the owner
    /// thread. No foreign/shared device/context or interleaved raw alias work.
    /// Allocate a new private CB at graph setup; no uninitialized upload is usable.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, SpatialAaControlError> {
        if !epoch_valid(epoch) {
            return Err(SpatialAaControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(SpatialAaControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(SpatialAaControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        n(unsafe { device.GetDeviceRemovedReason() })?;
        let mut cb = None;
        // SAFETY: finite exact DEFAULT constant-buffer descriptor, no initial
        // caller pointer; execution refuses until a complete verified upload.
        n(unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: SPATIAL_AA_CONSTANT_BYTES as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut cb),
            )
        })?;
        Ok(Self {
            values: [Some(cb.ok_or(SpatialAaControlError::MissingBuffer)?)],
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
    /// Owner supplies the current validated original spatial AA Work constants.
    /// A failed/foreign/stale attempt invalidates any old proof; only actual
    /// full native upload followed by device health publishes this submission.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        bytes: &[u8; SPATIAL_AA_CONSTANT_BYTES],
    ) -> Result<(), SpatialAaControlError> {
        self.current.set(None);
        if epoch != self.epoch {
            return Err(SpatialAaControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(SpatialAaControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context
            || n(device.cast::<IUnknown>())? != self.device
        {
            return Err(SpatialAaControlError::ForeignContext);
        }
        if submission == 0 {
            return Err(SpatialAaControlError::StaleSubmission);
        }
        if self
            .last_attempt
            .get()
            .is_some_and(|last| submission <= last)
        {
            return Err(SpatialAaControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        if !controls_valid(bytes, self.extent) {
            return Err(SpatialAaControlError::InvalidControls);
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        // SAFETY: complete validated fixed-size CPU loan, exact private DEFAULT
        // CB from this actual device and same serialized immediate context.
        unsafe {
            context.UpdateSubresource(
                self.values[0].as_ref().expect("private spatial AA CB"),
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
/// Closed spatial AA pass: fixed 8×8 groups, t0/u0, private exact b0.
/// The trusted owner must use the exact approved owned spatial AA program; an
/// opaque COM shader object by itself is not bytecode authentication.
#[derive(Clone, Copy)]
pub struct SpatialAaRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a SpatialAaConstants,
}

pub(super) fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: SpatialAaRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3]), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [original, out] = pass.ports() else {
        return Err(error);
    };
    let extent = [original.shape.width, original.shape.height];
    if !extent_valid(extent)
        || r.constants.extent != extent
        || r.constants.epoch != epoch
        || identity(context)? != r.constants.context
        || identity(device)? != r.constants.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    for (p, role) in [(original, PortRole::Read), (out, PortRole::Write)] {
        let storage = plan
            .resources()
            .iter()
            .find(|r| r.resource.id == p.id)
            .map(|r| r.resource.storage);
        let ok_storage = match role {
            PortRole::Read => matches!(storage, Some(Storage::Input { .. })),
            PortRole::Write => matches!(storage, Some(Storage::Transient | Storage::Retained)),
        };
        if p.role != role
            || p.shape.domain != Domain::DisplayLinearRec709
            || p.shape.format != Format::Rgba32Float
            || p.shape.samples != 1
            || [p.shape.width, p.shape.height] != extent
            || !ok_storage
        {
            return Err(error);
        }
    }
    let cb = r.constants.values[0].as_ref().ok_or(error)?;
    let mut desc = D3D11_BUFFER_DESC::default();
    unsafe {
        cb.GetDesc(&mut desc);
    }
    if desc.ByteWidth != SPATIAL_AA_CONSTANT_BYTES as u32
        || desc.Usage != D3D11_USAGE_DEFAULT
        || desc.BindFlags != D3D11_BIND_CONSTANT_BUFFER.0 as u32
        || desc.CPUAccessFlags != 0
        || desc.MiscFlags != 0
        || desc.StructureByteStride != 0
        || !same(device, &native(unsafe { cb.GetDevice() })?)?
    {
        return Err(error);
    }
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
        [extent[0].div_ceil(8), extent[1].div_ceil(8), 1],
    ))
}
