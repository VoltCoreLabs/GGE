//! Closed owned finite angular contact-disk recipe with a private current CB.
//! This accepts explicit known owner light/geometry only; no temporal or game acquisition.
use super::*;
use std::{cell::Cell, marker::PhantomData, rc::Rc};

pub const CONTACT_DISK_CONSTANT_BYTES: usize = 80;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContactDiskControlError {
    InvalidEpoch,
    InvalidExtent,
    NotImmediate,
    ForeignContext,
    StaleSubmission,
    InvalidControls,
    Native(i32),
    MissingBuffer,
}
fn n<T>(value: windows::core::Result<T>) -> Result<T, ContactDiskControlError> {
    value.map_err(|e| ContactDiskControlError::Native(e.code().0))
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
/// Exact active disk 80B wire, private native extent. Zero/effective-empty
/// and the old hard directional route never authorize this optional pass.
fn controls_valid(bytes: &[u8; CONTACT_DISK_CONSTANT_BYTES], extent: [u32; 2]) -> bool {
    let words: [u32; 20] = std::array::from_fn(|i| {
        u32::from_le_bytes(
            bytes[i * 4..(i + 1) * 4]
                .try_into()
                .expect("fixed disk ABI"),
        )
    });
    let f = words.map(f32::from_bits);
    let dot = |a: [f32; 3], b: [f32; 3]| (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2];
    let light = [f[4], f[5], f[6]];
    let tangent = [f[16], f[17], f[18]];
    // Raw scalar sign/normal/range checks survive caller FTZ/DAZ. The
    // narrower CPU unit/orthogonality tolerance provides HLSL margin.
    f[..12].iter().chain(&f[16..]).all(|v| v.is_finite())
        && (0.05..=10.).contains(&f[0])
        && f[1] > f[0] + 0.01
        && f[1] <= 1024.
        && f[1] / f[0] <= 4096.
        && f[2..4].iter().all(|v| (0.05..=2.).contains(v))
        && light
            .into_iter()
            .chain(tangent)
            .all(|v| (-1. ..=1.).contains(&v))
        && (dot(light, light) - 1.).abs() <= 5e-5
        && (dot(tangent, tangent) - 1.).abs() <= 5e-5
        && dot(light, tangent).abs() <= 5e-5
        && (0x0080_0000..=1f32.to_bits()).contains(&words[7])
        && (0.25..=3.).contains(&f[8])
        && (0.015..=0.25).contains(&f[9])
        && (words[10] & 0x7fff_ffff) == 0
        && (words[11] & 0x7fff_ffff) == 0
        && words[12..16] == [extent[0], extent[1], 16, 4]
        && ((1f32 / 4096.).to_bits()..=0.125f32.to_bits()).contains(&words[19])
}
/// One private native constant buffer and one explicit owned immediate-context
/// identity, fixed to the graph epoch and extent. No public raw CB/view getter;
/// ordinary updates only between active-frame executions. Not a game/light
/// source or a guarantee of opaque shader semantics. This is thread-affine.
pub struct ContactDiskConstants {
    values: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: Cell<Option<u64>>,
    _thread: PhantomData<Rc<()>>,
}
impl ContactDiskConstants {
    /// # Safety
    /// Explicit legitimate private native immediate context/device on the owner
    /// thread. No foreign/shared device/context or interleaved raw alias work.
    /// Allocate a new private CB at graph setup; no uninitialized upload is usable.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, ContactDiskControlError> {
        if !epoch_valid(epoch) {
            return Err(ContactDiskControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(ContactDiskControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(ContactDiskControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        n(unsafe { device.GetDeviceRemovedReason() })?;
        let mut cb = None;
        // SAFETY: finite exact DEFAULT constant-buffer descriptor, no initial
        // caller pointer; execution refuses until a complete verified upload.
        n(unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: CONTACT_DISK_CONSTANT_BYTES as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut cb),
            )
        })?;
        Ok(Self {
            values: [Some(cb.ok_or(ContactDiskControlError::MissingBuffer)?)],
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
    /// Owner supplies current validated `contact_disk::Route::Disk` planned bytes.
    /// A failed/foreign/stale attempt invalidates any old proof; only actual
    /// full native upload followed by device health publishes this submission.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        bytes: &[u8; CONTACT_DISK_CONSTANT_BYTES],
    ) -> Result<(), ContactDiskControlError> {
        self.current.set(None);
        if epoch != self.epoch {
            return Err(ContactDiskControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(ContactDiskControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context
            || n(device.cast::<IUnknown>())? != self.device
        {
            return Err(ContactDiskControlError::ForeignContext);
        }
        if submission == 0 {
            return Err(ContactDiskControlError::StaleSubmission);
        }
        if self
            .last_attempt
            .get()
            .is_some_and(|last| submission <= last)
        {
            return Err(ContactDiskControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        if !controls_valid(bytes, self.extent) {
            return Err(ContactDiskControlError::InvalidControls);
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        // SAFETY: complete validated fixed-size CPU loan, exact private DEFAULT
        // CB from this actual device and same serialized immediate context.
        unsafe {
            context.UpdateSubresource(
                self.values[0].as_ref().expect("private contact disk CB"),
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
/// Closed disk pass: fixed 8×8 groups, t0..t4/u0..u1, private exact b0.
/// The trusted owner must use the exact approved original finite angular G06 program; an
/// opaque COM shader object by itself is not bytecode authentication.
#[derive(Clone, Copy)]
pub struct ContactDiskRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a ContactDiskConstants,
}

pub(super) fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: ContactDiskRecipe<'a>,
    registered: &[PassRecipe<'_>],
) -> Result<(ComputeRecipe<'a>, [u32; 3]), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [depth, normal, mask, direct, base, signal, diag] = pass.ports() else {
        return Err(error);
    };
    let extent = [depth.shape.width, depth.shape.height];
    if !extent_valid(extent)
        || r.constants.extent != extent
        || r.constants.epoch != epoch
        || identity(context)? != r.constants.context
        || identity(device)? != r.constants.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    let storage = |id| {
        plan.resources()
            .iter()
            .find(|p| p.resource.id == id)
            .map(|p| p.resource.storage)
    };
    let role = |p: &PlannedPort, role: PortRole, domain: Domain, format: Format| {
        p.role == role
            && p.shape.domain == domain
            && p.shape.format == format
            && p.shape.samples == 1
            && [p.shape.width, p.shape.height] == extent
    };
    let next = |id| storage(id) == Some(Storage::NextHistory);
    let input = |id| matches!(storage(id), Some(Storage::Input { .. }));
    let private = |id| matches!(storage(id), Some(Storage::Transient | Storage::Retained));
    let f = Format::Rgba32Float;
    if !role(
        depth,
        PortRole::Read,
        Domain::DeviceDepthLess,
        Format::R32DepthFamily,
    ) || !role(normal, PortRole::Read, Domain::WorldNormalAndValid, f)
        || !role(mask, PortRole::Read, Domain::ContactMask, f)
        || !role(direct, PortRole::Read, Domain::ContactDirectComponent, f)
        || !role(base, PortRole::Read, Domain::SceneLinearRec709, f)
        || !role(signal, PortRole::Write, Domain::ContactDiskSignal, f)
        || !role(diag, PortRole::Write, Domain::ContactDiskDiagnostic, f)
        || ![depth, normal, mask].iter().all(|p| next(p.id))
        || !input(direct.id)
        || !input(base.id)
        || !private(signal.id)
        || !private(diag.id)
    {
        return Err(error);
    }
    let writer = |id| {
        plan.passes().iter().find(|p| {
            p.ports()
                .iter()
                .any(|q| q.id == id && q.role == PortRole::Write)
        })
    };
    let registered_for = |id| {
        registered
            .iter()
            .find(|r| r.key() == (plan.id(), id))
            .copied()
    };
    let geo = writer(depth.id).ok_or(error)?;
    if writer(normal.id).map(|p| p.id()) != Some(geo.id())
        || writer(mask.id).map(|p| p.id()) != Some(geo.id())
        || !matches!(
            registered_for(geo.id()),
            Some(PassRecipe::ContactGeometry(_))
        )
    {
        return Err(error);
    }
    // Cold-only, no concurrent old contact history path and exactly one
    // matching actual direct-light compositor of this private disk signal.
    let mut compositors = 0;
    for p in plan.passes() {
        match registered_for(p.id()) {
            Some(PassRecipe::ContactTrace(_) | PassRecipe::ContactResolve(_)) => return Err(error),
            Some(PassRecipe::ContactDiskTrace(_)) if p.id() != pass.id() => return Err(error),
            Some(PassRecipe::ContactComposite(_)) => {
                let [b, d, m, s, _] = p.ports() else {
                    return Err(error);
                };
                if [b.id, d.id, m.id, s.id] != [base.id, direct.id, mask.id, signal.id] {
                    return Err(error);
                }
                compositors += 1;
            }
            _ => {}
        }
    }
    if compositors != 1 {
        return Err(error);
    }
    let compute = ComputeRecipe {
        plan: r.plan,
        pass: r.pass,
        shader: r.shader,
        classes: &[],
        constants: &r.constants.values,
        samplers: &[],
        threads: [8, 8],
    };
    Ok((compute, [extent[0].div_ceil(8), extent[1].div_ceil(8), 1]))
}
