//! Closed owned G09 native recipe admission. The actual verified shader source,
//! same-frame owned scene provenance and physical semantics remain the trusted
//! local adapter's responsibility; no game acquisition or GPU wait.
use super::*;
use std::{cell::Cell, marker::PhantomData, rc::Rc};

pub const WATER_CONSTANT_BYTES: usize = 96;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WaterControlError {
    InvalidEpoch,
    InvalidExtent,
    NotImmediate,
    ForeignContext,
    StaleSubmission,
    InvalidControls,
    Native(i32),
    MissingBuffer,
}
fn n<T>(value: windows::core::Result<T>) -> Result<T, WaterControlError> {
    value.map_err(|e| WaterControlError::Native(e.code().0))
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
/// Exact byte admission of the approved original water SM5 96-byte ABI.
/// Both effective controls zero means original bypass, not ON. Mismatched
/// dimensions can return before any UAV is initialized, hence proof before
/// the graph admits even resource bindings.
pub(super) fn controls_valid(bytes: &[u8; WATER_CONSTANT_BYTES], extent: [u32; 2]) -> bool {
    let words: [u32; 24] = std::array::from_fn(|i| {
        u32::from_le_bytes(
            bytes[i * 4..(i + 1) * 4]
                .try_into()
                .expect("fixed water ABI"),
        )
    });
    let f = words.map(f32::from_bits);
    let reserved_zero = |i: usize| words[i] & 0x7fff_ffff == 0;
    let nonnegative = |i: usize| words[i] & 0x8000_0000 == 0 || reserved_zero(i);
    let normal_or_zero = |i: usize| reserved_zero(i) || words[i] & 0x7fff_ffff >= 0x0080_0000;
    if f[..20].iter().any(|v| !v.is_finite())
        || words[20] != extent[0]
        || words[21] != extent[1]
        || !matches!(words[22], 16 | 32 | 64)
        || words[23] != 5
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
    if !(1. ..=16.).contains(&f[4])
        || !(0.025..=0.5).contains(&f[5])
        || (6..8).any(|i| !nonnegative(i) || !normal_or_zero(i) || !(0. ..=1.).contains(&f[i]))
        || (reserved_zero(6) && reserved_zero(7))
    {
        return false;
    }
    if (8..11).any(|i| !nonnegative(i) || !normal_or_zero(i) || !(0. ..=2.).contains(&f[i]))
        || !reserved_zero(11)
    {
        return false;
    }
    let [x, y, z] = [f[12], f[13], f[14]];
    if [x, y, z].iter().any(|v| v.abs() > 1.)
        || (((x * x + y * y) + z * z) - 1.).abs() > 1e-4
        || !reserved_zero(15)
    {
        return false;
    }
    if (16..19).any(|i| !nonnegative(i) || !normal_or_zero(i) || !(0. ..=16.).contains(&f[i]))
        || !reserved_zero(19)
    {
        return false;
    }
    true
}
/// One private native constant buffer and one explicit owned immediate-context
/// identity, fixed to the graph epoch and extent. No public raw CB/view getter;
/// ordinary updates only between active-frame executions. Not a game/weather
/// source or a guarantee of opaque shader semantics. This is thread-affine.
pub struct WaterConstants {
    values: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: Cell<Option<u64>>,
    _thread: PhantomData<Rc<()>>,
}
impl WaterConstants {
    /// # Safety
    /// Explicit legitimate private native immediate context/device on the owner
    /// thread. No foreign/shared device/context or interleaved raw alias work.
    /// Allocate a new private CB at graph setup; no uninitialized upload is usable.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, WaterControlError> {
        if !epoch_valid(epoch) {
            return Err(WaterControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(WaterControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(WaterControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        n(unsafe { device.GetDeviceRemovedReason() })?;
        let mut cb = None;
        // SAFETY: finite exact DEFAULT constant-buffer descriptor, no initial
        // caller pointer; execution refuses until a complete verified upload.
        n(unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: WATER_CONSTANT_BYTES as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut cb),
            )
        })?;
        Ok(Self {
            values: [Some(cb.ok_or(WaterControlError::MissingBuffer)?)],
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
    /// Owner supplies the current validated `water::Work::constants()` bytes.
    /// A failed/foreign/stale attempt invalidates any old proof; only actual
    /// full native upload followed by device health publishes this submission.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        bytes: &[u8; WATER_CONSTANT_BYTES],
    ) -> Result<(), WaterControlError> {
        self.current.set(None);
        if epoch != self.epoch {
            return Err(WaterControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(WaterControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context
            || n(device.cast::<IUnknown>())? != self.device
        {
            return Err(WaterControlError::ForeignContext);
        }
        if submission == 0
            || self
                .last_attempt
                .get()
                .is_some_and(|last| submission <= last)
        {
            return Err(WaterControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        if !controls_valid(bytes, self.extent) {
            return Err(WaterControlError::InvalidControls);
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        // SAFETY: complete validated fixed-size CPU loan, exact private DEFAULT
        // CB from this actual device and same serialized immediate context.
        unsafe {
            context.UpdateSubresource(
                self.values[0].as_ref().expect("private water CB"),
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
/// Closed water pass: fixed 8×8 groups, t0..t7/u0..u3, private exact b0.
/// The trusted owner must use the exact approved original G09 program; an
/// opaque COM shader object by itself is not bytecode authentication.
#[derive(Clone, Copy)]
pub struct WaterRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a WaterConstants,
}

/// Distinct current owner wave/detail and foam source, not the old G09 marker.
#[derive(Clone, Copy)]
pub struct WaterDetailFoamRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a WaterConstants,
}
pub(super) fn check_detail_foam_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: WaterDetailFoamRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3]), GraphError> {
    check_recipe(
        context,
        device,
        epoch,
        plan,
        pass,
        WaterRecipe {
            plan: r.plan,
            pass: r.pass,
            shader: r.shader,
            constants: r.constants,
        },
        true,
    )
}
pub(super) fn check_water_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: WaterRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3]), GraphError> {
    check_recipe(context, device, epoch, plan, pass, r, false)
}
fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: WaterRecipe<'a>,
    detail: bool,
) -> Result<(ComputeRecipe<'a>, [u32; 3]), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let Some((reads, writes)) = pass.ports().split_at_checked(if detail { 9 } else { 8 }) else {
        return Err(error);
    };
    let [
        original,
        surface_depth,
        surface_normal,
        material,
        diffuse,
        background_depth,
        background_normal,
        background_color,
        ..,
    ] = reads
    else {
        return Err(error);
    };
    let [out, reflection, transmission, diagnostic] = writes else {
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
            surface_depth,
            PortRole::Read,
            Domain::WaterSurfaceDepth,
            Format::R32DepthFamily,
        ),
        (
            surface_normal,
            PortRole::Read,
            Domain::WaterSurfaceNormal,
            Format::Rgba32Float,
        ),
        (
            material,
            PortRole::Read,
            Domain::WaterMaterial,
            Format::Rgba32Float,
        ),
        (
            diffuse,
            PortRole::Read,
            Domain::WaterDiffuseComponent,
            Format::Rgba32Float,
        ),
        (
            background_depth,
            PortRole::Read,
            Domain::WaterBackgroundDepth,
            Format::R32DepthFamily,
        ),
        (
            background_normal,
            PortRole::Read,
            Domain::WaterBackgroundNormal,
            Format::Rgba32Float,
        ),
        (
            background_color,
            PortRole::Read,
            Domain::WaterBackgroundColor,
            Format::Rgba32Float,
        ),
        (
            out,
            PortRole::Write,
            Domain::SceneLinearRec709,
            Format::Rgba32Float,
        ),
        (
            reflection,
            PortRole::Write,
            Domain::WaterReflectionHit,
            Format::Rgba32Float,
        ),
        (
            transmission,
            PortRole::Write,
            Domain::WaterTransmissionHit,
            Format::Rgba32Float,
        ),
        (
            diagnostic,
            PortRole::Write,
            Domain::WaterDiagnostic,
            Format::Rgba32Float,
        ),
    ];
    let detail = reads.get(8).map(|p| {
        (
            p,
            PortRole::Read,
            Domain::WaterDetailFoam,
            Format::Rgba32Float,
        )
    });
    for (p, role, domain, format) in roles.into_iter().chain(detail) {
        let storage = plan
            .resources()
            .iter()
            .find(|r| r.resource.id == p.id)
            .map(|r| r.resource.storage);
        let allowed = match role {
            PortRole::Read => matches!(storage, Some(Storage::Input { .. })),
            PortRole::Write => matches!(storage, Some(Storage::Transient | Storage::Retained)),
        };
        if p.role != role
            || p.shape.domain != domain
            || p.shape.format != format
            || p.shape.samples != 1
            || [p.shape.width, p.shape.height] != extent
            || !allowed
        {
            return Err(error);
        }
    }
    // Requalify the actual privately held CB descriptor and device before
    // registering the closed compute recipe. No arbitrary CB slice admitted.
    let cb = r.constants.values[0].as_ref().ok_or(error)?;
    let mut desc = D3D11_BUFFER_DESC::default();
    unsafe {
        cb.GetDesc(&mut desc);
    }
    if desc.ByteWidth != WATER_CONSTANT_BYTES as u32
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
