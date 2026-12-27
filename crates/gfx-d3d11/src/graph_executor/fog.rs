//! Closed owned G07 native recipe admission. The actual verified shader source,
//! same-frame owned scene provenance and physical semantics remain the trusted
//! local adapter's responsibility; no game acquisition or GPU wait.
use super::*;
use std::{cell::Cell, marker::PhantomData, rc::Rc};

pub const FOG_CONSTANT_BYTES: usize = 128;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FogControlError {
    InvalidEpoch,
    InvalidExtent,
    NotImmediate,
    ForeignContext,
    StaleSubmission,
    InvalidControls,
    Native(i32),
    MissingBuffer,
}
fn n<T>(value: windows::core::Result<T>) -> Result<T, FogControlError> {
    value.map_err(|e| FogControlError::Native(e.code().0))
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
/// Exact byte agreement with the approved fog SM5 128-byte ABI. In particular
/// extent mismatch can return *before* any shader output is initialized, and
/// zero/subnormal effective density belongs to the original bypass, not ON.
pub(super) fn controls_valid(bytes: &[u8; FOG_CONSTANT_BYTES], extent: [u32; 2]) -> bool {
    let words: [u32; 32] = std::array::from_fn(|i| {
        u32::from_le_bytes(bytes[i * 4..(i + 1) * 4].try_into().expect("fixed fog ABI"))
    });
    let f = words.map(f32::from_bits);
    let reserved_zero = |i: usize| words[i] & 0x7fff_ffff == 0;
    // Match the source shader's raw bit tests even if CPU FTZ/DAZ is enabled.
    let nonnegative = |i: usize| words[i] & 0x8000_0000 == 0 || reserved_zero(i);
    let normal_or_zero = |i: usize| reserved_zero(i) || words[i] & 0x7fff_ffff >= 0x0080_0000;
    if f[..28].iter().any(|v| !v.is_finite())
        || words[28] != extent[0]
        || words[29] != extent[1]
        || words[31] != 0
        || !matches!(words[30], 16 | 32 | 64)
    {
        return false;
    }
    // Projection and camera geometry.
    if !(0.05..=10.).contains(&f[0])
        || f[1] <= f[0] + 0.01
        || f[1] > 1024.
        || f[1] / f[0] > 4096.
        || f[2..4].iter().any(|v| !(0.05..=2.).contains(v))
        || f[4..7].iter().any(|v| v.abs() > 1024.)
        || !(5.0..=512.0).contains(&f[7])
    {
        return false;
    }
    // Explicit effective scattering/height/anisotropy, not inferred weather.
    if !(f32::MIN_POSITIVE..=0.15).contains(&f[8])
        || !nonnegative(9)
        || !(0.0..=2.0).contains(&f[9])
        || f[10].abs() > 1024.
        || !(-0.5..=0.85).contains(&f[11])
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
    for (start, cap) in [(16, 16.), (20, 16.), (24, 1.)] {
        if (start..start + 3)
            .any(|i| !nonnegative(i) || !(0.0..=cap).contains(&f[i]) || !normal_or_zero(i))
            || !reserved_zero(start + 3)
        {
            return false;
        }
    }
    true
}
/// One private native constant buffer and one explicit owned immediate-context
/// identity, fixed to the graph epoch and extent. No public raw CB/view getter;
/// ordinary updates only between active-frame executions. Not a game/weather
/// source or a guarantee of opaque shader semantics. This is thread-affine.
pub struct FogConstants {
    values: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: Cell<Option<u64>>,
    _thread: PhantomData<Rc<()>>,
}
impl FogConstants {
    /// # Safety
    /// Explicit legitimate private native immediate context/device on the owner
    /// thread. No foreign/shared device/context or interleaved raw alias work.
    /// Allocate a new private CB at graph setup; no uninitialized upload is usable.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, FogControlError> {
        if !epoch_valid(epoch) {
            return Err(FogControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(FogControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(FogControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        n(unsafe { device.GetDeviceRemovedReason() })?;
        let mut cb = None;
        // SAFETY: finite exact DEFAULT constant-buffer descriptor, no initial
        // caller pointer; execution refuses until a complete verified upload.
        n(unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: FOG_CONSTANT_BYTES as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut cb),
            )
        })?;
        Ok(Self {
            values: [Some(cb.ok_or(FogControlError::MissingBuffer)?)],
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
    /// Owner supplies the current validated `fog::Work::constants()` bytes.
    /// A failed/foreign/stale attempt invalidates any old proof; only actual
    /// full native upload followed by device health publishes this submission.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        bytes: &[u8; FOG_CONSTANT_BYTES],
    ) -> Result<(), FogControlError> {
        self.current.set(None);
        if epoch != self.epoch {
            return Err(FogControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(FogControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context
            || n(device.cast::<IUnknown>())? != self.device
        {
            return Err(FogControlError::ForeignContext);
        }
        if self
            .last_attempt
            .get()
            .is_some_and(|last| submission <= last)
        {
            return Err(FogControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        if !controls_valid(bytes, self.extent) {
            return Err(FogControlError::InvalidControls);
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        // SAFETY: complete validated fixed-size CPU loan, exact private DEFAULT
        // CB from this actual device and same serialized immediate context.
        unsafe {
            context.UpdateSubresource(
                self.values[0].as_ref().expect("private fog CB"),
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
/// Closed fog pass: fixed 8×8 groups, t0..t5/u0..u2, private exact b0.
/// The trusted owner must use the exact approved original G07 program; an
/// opaque COM shader object by itself is not bytecode authentication.
#[derive(Clone, Copy)]
pub struct FogRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a FogConstants,
}

pub(super) fn check_fog_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: FogRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3]), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [
        original,
        background,
        back_depth,
        front,
        front_depth,
        mask,
        out,
        optical,
        diagnostic,
    ] = pass.ports()
    else {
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
            background,
            PortRole::Read,
            Domain::FogBackground,
            Format::Rgba32Float,
        ),
        (
            back_depth,
            PortRole::Read,
            Domain::FogBackDepth,
            Format::R32DepthFamily,
        ),
        (
            front,
            PortRole::Read,
            Domain::FogFrontLayer,
            Format::Rgba32Float,
        ),
        (
            front_depth,
            PortRole::Read,
            Domain::FogFrontDepth,
            Format::R32DepthFamily,
        ),
        (
            mask,
            PortRole::Read,
            Domain::FogSurfaceMask,
            Format::Rgba32Float,
        ),
        (
            out,
            PortRole::Write,
            Domain::SceneLinearRec709,
            Format::Rgba32Float,
        ),
        (
            optical,
            PortRole::Write,
            Domain::FogOpticalDiagnostic,
            Format::Rgba32Float,
        ),
        (
            diagnostic,
            PortRole::Write,
            Domain::FogSampleDiagnostic,
            Format::Rgba32Float,
        ),
    ];
    for (p, role, domain, format) in roles {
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
    // Requalify the actual privately held CB descriptor and device before
    // registering the closed compute recipe. No arbitrary CB slice admitted.
    check_actual_cb(r.constants, device, error)?;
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

fn check_actual_cb(
    controls: &FogConstants,
    device: &ID3D11Device,
    error: GraphError,
) -> Result<(), GraphError> {
    let cb = controls.values[0].as_ref().ok_or(error)?;
    let mut desc = D3D11_BUFFER_DESC::default();
    unsafe {
        cb.GetDesc(&mut desc);
    }
    if desc.ByteWidth != FOG_CONSTANT_BYTES as u32
        || desc.Usage != D3D11_USAGE_DEFAULT
        || desc.BindFlags != D3D11_BIND_CONSTANT_BUFFER.0 as u32
        || desc.CPUAccessFlags != 0
        || desc.MiscFlags != 0
        || desc.StructureByteStride != 0
        || !same(device, &native(unsafe { cb.GetDevice() })?)?
    {
        return Err(error);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ReducedStage {
    Seed,
    Resolve,
}

/// Closed reduced G07 stages. Seed must use the exact approved half-field
/// program; resolve must use its matching exact full-resolution program.
/// The private owner supplies original scene planes and the same stamped
/// controls to both passes, not arbitrary opaque shaders or a game source.
#[derive(Clone, Copy)]
pub struct FogReducedRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a FogConstants,
}

pub(super) struct ReducedRegistration<'a> {
    pass: PassId,
    plan: PlanId,
    stage: ReducedStage,
    shader: IUnknown,
    controls: &'a FogConstants,
    sources: [ResourceId; 6],
    half: [ResourceId; 2],
    color: Option<ResourceId>,
}

pub(super) fn check_reduced_plan(
    plan: &CheckedExecutionPlan,
    registrations: &[ReducedRegistration<'_>],
) -> Result<(), GraphError> {
    let rows = registrations
        .iter()
        .filter(|r| r.plan == plan.id())
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return Ok(());
    }
    let error = GraphError::InvalidRecipe(plan.id(), rows[0].pass);
    let [a, b] = rows.as_slice() else {
        return Err(error);
    };
    if plan.passes().len() != 2
        || !plan.history().is_empty()
        || a.stage != ReducedStage::Seed
        || b.stage != ReducedStage::Resolve
        || a.shader == b.shader
        || !std::ptr::eq(a.controls, b.controls)
        || a.sources != b.sources
        || a.half != b.half
        || plan.exports().len() != 1
        || plan.exports().next() != b.color
    {
        return Err(error);
    }
    Ok(())
}

pub(super) fn check_reduced_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    stage: ReducedStage,
    r: FogReducedRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3], ReducedRegistration<'a>), GraphError> {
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
    let half_extent = extent.map(|v| v.div_ceil(2));
    let full = [
        Domain::SceneLinearRec709,
        Domain::FogBackground,
        Domain::FogBackDepth,
        Domain::FogFrontLayer,
        Domain::FogFrontDepth,
        Domain::FogSurfaceMask,
    ];
    let storage = |p: &PlannedPort| {
        plan.resources()
            .iter()
            .find(|r| r.resource.id == p.id)
            .map(|r| r.resource.storage)
    };
    let matches_shape = |p: &PlannedPort, role, domain, [width, height]: [u32; 2]| {
        let expected = Shape {
            width,
            height,
            samples: 1,
            format: if matches!(domain, Domain::FogBackDepth | Domain::FogFrontDepth) {
                Format::R32DepthFamily
            } else {
                Format::Rgba32Float
            },
            domain,
        };
        p.role == role && p.shape == expected
    };
    let Some((sources, rest)) = pass.ports().split_at_checked(full.len()) else {
        return Err(error);
    };
    if !sources.iter().zip(full).all(|(p, domain)| {
        matches_shape(p, PortRole::Read, domain, extent)
            && matches!(storage(p), Some(Storage::Input { .. }))
    }) {
        return Err(error);
    }
    let owned = |p: &PlannedPort, role, domain, size| {
        matches_shape(p, role, domain, size)
            && matches!(storage(p), Some(Storage::Transient | Storage::Retained))
    };
    let half = |a: &PlannedPort, b: &PlannedPort, role| {
        owned(a, role, Domain::FogReducedHalfOptical, half_extent)
            && owned(b, role, Domain::FogReducedHalfKey, half_extent)
    };
    let (a, b, color, size) = match (stage, rest) {
        (ReducedStage::Seed, [a, b]) if half(a, b, PortRole::Write) => (a, b, None, half_extent),
        (ReducedStage::Resolve, [a, b, out, optical, sample])
            if half(a, b, PortRole::Read)
                && owned(out, PortRole::Write, Domain::SceneLinearRec709, extent)
                && owned(
                    optical,
                    PortRole::Write,
                    Domain::FogReducedOpticalDiagnostic,
                    extent,
                )
                && owned(
                    sample,
                    PortRole::Write,
                    Domain::FogReducedSampleDiagnostic,
                    extent,
                ) =>
        {
            (a, b, Some(out.id), extent)
        }
        _ => return Err(error),
    };

    check_actual_cb(r.constants, device, error)?;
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
        [size[0].div_ceil(8), size[1].div_ceil(8), 1],
        ReducedRegistration {
            pass: r.pass,
            plan: r.plan,
            stage,
            shader: identity(r.shader)?,
            controls: r.constants,
            sources: std::array::from_fn(|i| sources[i].id),
            half: [a.id, b.id],
            color,
        },
    ))
}
