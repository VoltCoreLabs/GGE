//! Closed owned G10 native recipe admission. The actual verified shader source,
//! same-frame owned scene provenance and physical semantics remain the trusted
//! local adapter's responsibility; no game acquisition or GPU wait.
use super::*;
use std::{cell::Cell, marker::PhantomData, rc::Rc};

pub const MATERIAL_CONSTANT_BYTES: usize = 80;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MaterialControlError {
    InvalidEpoch,
    InvalidExtent,
    NotImmediate,
    ForeignContext,
    StaleSubmission,
    InvalidControls,
    Native(i32),
    MissingBuffer,
}
fn n<T>(value: windows::core::Result<T>) -> Result<T, MaterialControlError> {
    value.map_err(|e| MaterialControlError::Native(e.code().0))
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
/// Exact byte agreement with the approved material SM5 80-byte ABI. In particular
/// extent mismatch can return *before* any shader output is initialized, and
/// zero/subnormal effect strength belongs to the original bypass, not ON.
pub(super) fn controls_valid(bytes: &[u8; MATERIAL_CONSTANT_BYTES], extent: [u32; 2]) -> bool {
    let words: [u32; 20] = std::array::from_fn(|i| {
        u32::from_le_bytes(
            bytes[i * 4..(i + 1) * 4]
                .try_into()
                .expect("fixed material ABI"),
        )
    });
    let f = words.map(f32::from_bits);
    let zero = |i: usize| words[i] & 0x7fff_ffff == 0;
    let nonnegative = |i: usize| words[i] & 0x8000_0000 == 0 || zero(i);
    let normal_or_zero = |i: usize| zero(i) || words[i] & 0x7fff_ffff >= 0x0080_0000;
    if f[..16].iter().any(|v| !v.is_finite())
        || words[16] != extent[0]
        || words[17] != extent[1]
        || words[18] != 0
        || words[19] != 0
    {
        return false;
    }
    if !(0.05..=10.).contains(&f[0])
        || f[1] <= f[0] + 0.01
        || f[1] > 1024.
        || f[1] / f[0] > 4096.
        || f[2..4].iter().any(|v| !(0.05..=2.).contains(v))
    {
        return false;
    }
    let [x, y, z] = [f[4], f[5], f[6]];
    if [x, y, z].iter().any(|v| v.abs() > 1.)
        || (((x * x + y * y) + z * z) - 1.).abs() > 1e-4
        || !nonnegative(7)
        || !(f32::MIN_POSITIVE..=1.).contains(&f[7])
    {
        return false;
    }
    for (start, cap) in [(8, 8.), (12, 4.)] {
        if (start..start + 3)
            .any(|i| !nonnegative(i) || !normal_or_zero(i) || !(0.0..=cap).contains(&f[i]))
            || !zero(start + 3)
        {
            return false;
        }
    }
    true
}
/// One private native constant buffer and one explicit owned immediate-context
/// identity, fixed to the graph epoch and extent. No public raw CB/view getter;
/// ordinary updates only between active-frame executions. Not a game/material
/// source or a guarantee of opaque shader semantics. This is thread-affine.
pub struct MaterialConstants {
    values: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: Cell<Option<u64>>,
    _thread: PhantomData<Rc<()>>,
}
impl MaterialConstants {
    /// # Safety
    /// Explicit legitimate private native immediate context/device on the owner
    /// thread. No foreign/shared device/context or interleaved raw alias work.
    /// Allocate a new private CB at graph setup; no uninitialized upload is usable.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, MaterialControlError> {
        if !epoch_valid(epoch) {
            return Err(MaterialControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(MaterialControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(MaterialControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        n(unsafe { device.GetDeviceRemovedReason() })?;
        let mut cb = None;
        // SAFETY: finite exact DEFAULT constant-buffer descriptor, no initial
        // caller pointer; execution refuses until a complete verified upload.
        n(unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: MATERIAL_CONSTANT_BYTES as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut cb),
            )
        })?;
        Ok(Self {
            values: [Some(cb.ok_or(MaterialControlError::MissingBuffer)?)],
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
    /// Owner supplies the current validated original material Work constants.
    /// A failed/foreign/stale attempt invalidates any old proof; only actual
    /// full native upload followed by device health publishes this submission.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        bytes: &[u8; MATERIAL_CONSTANT_BYTES],
    ) -> Result<(), MaterialControlError> {
        self.current.set(None);
        if epoch != self.epoch {
            return Err(MaterialControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(MaterialControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context
            || n(device.cast::<IUnknown>())? != self.device
        {
            return Err(MaterialControlError::ForeignContext);
        }
        if submission == 0 {
            return Err(MaterialControlError::StaleSubmission);
        }
        if self
            .last_attempt
            .get()
            .is_some_and(|last| submission <= last)
        {
            return Err(MaterialControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        if !controls_valid(bytes, self.extent) {
            return Err(MaterialControlError::InvalidControls);
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        // SAFETY: complete validated fixed-size CPU loan, exact private DEFAULT
        // CB from this actual device and same serialized immediate context.
        unsafe {
            context.UpdateSubresource(
                self.values[0].as_ref().expect("private material CB"),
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
/// Closed material pass: fixed 8×8 groups, t0..t7/u0..u3, private exact b0.
/// The trusted owner must use the exact approved original G10 program; an
/// opaque COM shader object by itself is not bytecode authentication.
#[derive(Clone, Copy)]
pub struct MaterialRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a MaterialConstants,
}

/// Distinct v2 graph route; t8 is a current owned coat mask, never an old G10
/// source or marker. The private b0 remains the same validated 80-byte wire.
#[derive(Clone, Copy)]
pub struct MaterialClearCoatRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a MaterialConstants,
}

pub(super) fn check_clear_coat_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: MaterialClearCoatRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3]), GraphError> {
    check_recipe(
        context,
        device,
        epoch,
        plan,
        pass,
        MaterialRecipe {
            plan: r.plan,
            pass: r.pass,
            shader: r.shader,
            constants: r.constants,
        },
        true,
    )
}

pub(super) fn check_material_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: MaterialRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3]), GraphError> {
    check_recipe(context, device, epoch, plan, pass, r, false)
}

fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: MaterialRecipe<'a>,
    coated: bool,
) -> Result<(ComputeRecipe<'a>, [u32; 3]), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let Some((reads, writes)) = pass.ports().split_at_checked(if coated { 9 } else { 8 }) else {
        return Err(error);
    };
    let [
        original,
        depth,
        normal,
        material,
        albedo,
        old_direct,
        old_ambient,
        skin,
        ..,
    ] = reads
    else {
        return Err(error);
    };
    let [out, direct_target, ambient_target, diagnostic] = writes else {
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
    let roles = [
        (
            original,
            PortRole::Read,
            Domain::SceneLinearRec709,
            Format::Rgba32Float,
        ),
        (
            depth,
            PortRole::Read,
            Domain::MaterialDeviceDepth,
            Format::R32DepthFamily,
        ),
        (
            normal,
            PortRole::Read,
            Domain::MaterialWorldNormal,
            Format::Rgba32Float,
        ),
        (
            material,
            PortRole::Read,
            Domain::MaterialClassMask,
            Format::Rgba32Float,
        ),
        (
            albedo,
            PortRole::Read,
            Domain::MaterialAlbedo,
            Format::Rgba32Float,
        ),
        (
            old_direct,
            PortRole::Read,
            Domain::MaterialOldDirect,
            Format::Rgba32Float,
        ),
        (
            old_ambient,
            PortRole::Read,
            Domain::MaterialOldAmbient,
            Format::Rgba32Float,
        ),
        (
            skin,
            PortRole::Read,
            Domain::MaterialSkinProfile,
            Format::Rgba32Float,
        ),
        (
            out,
            PortRole::Write,
            Domain::SceneLinearRec709,
            Format::Rgba32Float,
        ),
        (
            direct_target,
            PortRole::Write,
            Domain::MaterialDirectTarget,
            Format::Rgba32Float,
        ),
        (
            ambient_target,
            PortRole::Write,
            Domain::MaterialAmbientTarget,
            Format::Rgba32Float,
        ),
        (
            diagnostic,
            PortRole::Write,
            Domain::MaterialDiagnostic,
            Format::Rgba32Float,
        ),
    ];
    let coat = reads.get(8).map(|p| {
        (
            p,
            PortRole::Read,
            Domain::MaterialClearCoat,
            Format::Rgba32Float,
        )
    });
    for (p, role, domain, format) in roles.into_iter().chain(coat) {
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
            || p.shape.domain != domain
            || p.shape.format != format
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
    if desc.ByteWidth != MATERIAL_CONSTANT_BYTES as u32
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
