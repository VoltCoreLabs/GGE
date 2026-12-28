//! Closed owned G11 native recipe admission. The actual verified shader source,
//! same-frame direct/ambient/sky/depth/mask provenance and component semantics
//! remain the trusted local adapter's responsibility; no game acquisition or GPU wait.
pub(super) mod sun_disk;
use super::*;
use std::{cell::Cell, marker::PhantomData, rc::Rc};

pub const WEATHER_CONSTANT_BYTES: usize = 64;
pub const ATMOSPHERE_CONSTANT_BYTES: usize = 112;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WeatherControlError {
    InvalidEpoch,
    InvalidExtent,
    NotImmediate,
    ForeignContext,
    StaleSubmission,
    InvalidControls,
    Native(i32),
    MissingBuffer,
}
fn n<T>(value: windows::core::Result<T>) -> Result<T, WeatherControlError> {
    value.map_err(|e| WeatherControlError::Native(e.code().0))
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
/// Match the exact approved G11 SM5 64-byte ABI including raw sign,
/// subnormal and reserved-field semantics. Zero coefficients deliberately
/// attenuate known components; identity coefficients preserve base bits in
/// the shader, whereas master OFF uses the original bypass variant.
fn controls_valid(bytes: &[u8; WEATHER_CONSTANT_BYTES], extent: [u32; 2]) -> bool {
    let words: [u32; 16] = std::array::from_fn(|i| {
        u32::from_le_bytes(
            bytes[i * 4..(i + 1) * 4]
                .try_into()
                .expect("fixed weather ABI"),
        )
    });
    let reserved_zero = |i: usize| words[i] & 0x7fff_ffff == 0;
    let coefficient = |i: usize| {
        let bits = words[i];
        let value = f32::from_bits(bits);
        reserved_zero(i)
            || (bits & 0x8000_0000 == 0 && bits >= 0x0080_0000 && value.is_finite() && value <= 2.0)
    };
    words[12] == extent[0]
        && words[13] == extent[1]
        && words[14] == 0
        && words[15] == 0
        && [0, 4, 8]
            .into_iter()
            .all(|i| (i..i + 3).all(coefficient) && reserved_zero(i + 3))
}
/// New wire retains exactly the old coefficient/extent prefix, followed by
/// separately bounded explicit current directional irradiance/density/ambient.
fn atmosphere_controls_valid(bytes: &[u8; ATMOSPHERE_CONSTANT_BYTES], extent: [u32; 2]) -> bool {
    let base: &[u8; WEATHER_CONSTANT_BYTES] = bytes[..WEATHER_CONSTANT_BYTES]
        .try_into()
        .expect("fixed weather prefix");
    if !controls_valid(base, extent) {
        return false;
    }
    let bits: [u32; 12] = std::array::from_fn(|i| {
        u32::from_le_bytes(
            bytes[64 + i * 4..68 + i * 4]
                .try_into()
                .expect("fixed atmosphere ABI"),
        )
    });
    let v = bits.map(f32::from_bits);
    let zero = |i: usize| bits[i] & 0x7fff_ffff == 0;
    let normal = |i: usize| zero(i) || bits[i] & 0x7fff_ffff >= 0x0080_0000;
    let positive = |i: usize, cap: f32| {
        zero(i) || (bits[i] & 0x8000_0000 == 0 && normal(i) && v[i].is_finite() && v[i] <= cap)
    };
    let density = |i: usize| zero(i) || (positive(i, 2.) && v[i] >= 0.01);
    let [x, y, z] = [v[0], v[1], v[2]];
    (0..3).all(|i| normal(i) && (-1. ..=1.).contains(&v[i]))
        && (((x * x + y * y) + z * z) - 1.).abs() <= 1e-4
        && density(3)
        && (4..7).all(|i| positive(i, 8.))
        && density(7)
        && (8..11).all(|i| positive(i, 4.))
        && zero(11)
}

/// One private native constant buffer and one explicit owned immediate-context
/// identity, fixed to the graph epoch and extent. No public raw CB/view getter;
/// ordinary updates only between active-frame executions. Not a game/weather
/// source or a guarantee of opaque shader semantics. This is thread-affine.
struct WeatherNative<const N: usize> {
    values: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: Cell<Option<u64>>,
    _thread: PhantomData<Rc<()>>,
}
impl<const N: usize> WeatherNative<N> {
    /// # Safety
    /// Explicit legitimate private native immediate context/device on the owner
    /// thread. No foreign/shared device/context or interleaved raw alias work.
    /// Allocate a new private CB at graph setup; no uninitialized upload is usable.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, WeatherControlError> {
        if !epoch_valid(epoch) {
            return Err(WeatherControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(WeatherControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(WeatherControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        n(unsafe { device.GetDeviceRemovedReason() })?;
        let mut cb = None;
        // SAFETY: finite exact DEFAULT constant-buffer descriptor, no initial
        // caller pointer; execution refuses until a complete verified upload.
        n(unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: N as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut cb),
            )
        })?;
        Ok(Self {
            values: [Some(cb.ok_or(WeatherControlError::MissingBuffer)?)],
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
    /// Owner supplies current explicitly qualified `weather_light::Lighting::constants()` bytes.
    /// A failed/foreign/stale attempt invalidates any old proof; only actual
    /// full native upload followed by device health publishes this submission.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        bytes: &[u8; N],
        valid: fn(&[u8; N], [u32; 2]) -> bool,
    ) -> Result<(), WeatherControlError> {
        self.current.set(None);
        if epoch != self.epoch {
            return Err(WeatherControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(WeatherControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context
            || n(device.cast::<IUnknown>())? != self.device
        {
            return Err(WeatherControlError::ForeignContext);
        }
        if self
            .last_attempt
            .get()
            .is_some_and(|last| submission <= last)
        {
            return Err(WeatherControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        if !valid(bytes, self.extent) {
            return Err(WeatherControlError::InvalidControls);
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        // SAFETY: complete validated fixed-size CPU loan, exact private DEFAULT
        // CB from this actual device and same serialized immediate context.
        unsafe {
            context.UpdateSubresource(
                self.values[0].as_ref().expect("private weather CB"),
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
/// Exact original private stamped 64-byte weather wire. Its public API and
/// original same-context, stale, extent and raw validation are unchanged.
pub struct WeatherConstants {
    native: WeatherNative<WEATHER_CONSTANT_BYTES>,
}
impl WeatherConstants {
    /// # Safety
    /// Same serialized private owned immediate context and device.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, WeatherControlError> {
        Ok(Self {
            native: unsafe { WeatherNative::new(context, epoch, extent) }?,
        })
    }
    /// # Safety
    /// Update the exact private buffer between owned graph submissions only.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        bytes: &[u8; WEATHER_CONSTANT_BYTES],
    ) -> Result<(), WeatherControlError> {
        unsafe {
            self.native
                .update(context, epoch, submission, bytes, controls_valid)
        }
    }
    pub(super) fn is_current(&self, epoch: GraphEpoch, submission: u64) -> bool {
        self.native.is_current(epoch, submission)
    }
}
/// Distinct current owner atmosphere wire. Cannot be retagged from an old
/// 64-byte constant block or a public raw buffer; same native identity guards.
pub struct AtmosphereConstants {
    native: WeatherNative<ATMOSPHERE_CONSTANT_BYTES>,
}
impl AtmosphereConstants {
    /// # Safety
    /// Same serialized private owned immediate context and device.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, WeatherControlError> {
        Ok(Self {
            native: unsafe { WeatherNative::new(context, epoch, extent) }?,
        })
    }
    /// # Safety
    /// Update the exact private buffer between owned graph submissions only.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        bytes: &[u8; ATMOSPHERE_CONSTANT_BYTES],
    ) -> Result<(), WeatherControlError> {
        if submission == 0 {
            self.native.current.set(None);
            return Err(WeatherControlError::StaleSubmission);
        }
        unsafe {
            self.native
                .update(context, epoch, submission, bytes, atmosphere_controls_valid)
        }
    }
    pub(super) fn is_current(&self, epoch: GraphEpoch, submission: u64) -> bool {
        self.native.is_current(epoch, submission)
    }
}

/// Closed weather pass: fixed 8×8 groups, t0..t5/u0..u1, private exact b0.
/// The trusted owner must use the exact approved original G11 program; an
/// opaque COM shader object by itself is not bytecode authentication.
#[derive(Clone, Copy)]
pub struct WeatherRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a WeatherConstants,
}

/// Separate sky atmosphere pass: fixed t0..t6/u0..u1, own exact 112B b0.
#[derive(Clone, Copy)]
pub struct AtmosphereRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a AtmosphereConstants,
}
pub(super) fn check_atmosphere_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: AtmosphereRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3]), GraphError> {
    check_recipe(
        context,
        device,
        epoch,
        plan,
        pass,
        r.shader,
        &r.constants.native,
    )
}

pub(super) fn check_weather_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: WeatherRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3]), GraphError> {
    check_recipe(
        context,
        device,
        epoch,
        plan,
        pass,
        r.shader,
        &r.constants.native,
    )
}
fn check_recipe<'a, const N: usize>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    shader: &'a ID3D11ComputeShader,
    constants: &'a WeatherNative<N>,
) -> Result<(ComputeRecipe<'a>, [u32; 3]), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let atmosphere = N == ATMOSPHERE_CONSTANT_BYTES;
    let Some((reads, writes)) = pass
        .ports()
        .split_at_checked(if atmosphere { 7 } else { 6 })
    else {
        return Err(error);
    };
    let [original, direct, ambient, sky, mask, depth, ..] = reads else {
        return Err(error);
    };
    let [out, diagnostic] = writes else {
        return Err(error);
    };
    let extent = [original.shape.width, original.shape.height];
    if !extent_valid(extent)
        || constants.extent != extent
        || constants.epoch != epoch
        || identity(context)? != constants.context
        || identity(device)? != constants.device
        || !same(device, &native(unsafe { shader.GetDevice() })?)?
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
            direct,
            PortRole::Read,
            Domain::WeatherDirect,
            Format::Rgba32Float,
        ),
        (
            ambient,
            PortRole::Read,
            Domain::WeatherAmbient,
            Format::Rgba32Float,
        ),
        (
            sky,
            PortRole::Read,
            if atmosphere {
                Domain::WeatherBoundarySky
            } else {
                Domain::WeatherSky
            },
            Format::Rgba32Float,
        ),
        (
            mask,
            PortRole::Read,
            Domain::WeatherSurfaceMask,
            Format::Rgba32Float,
        ),
        (
            depth,
            PortRole::Read,
            Domain::WeatherDeviceDepth,
            Format::R32DepthFamily,
        ),
        (
            out,
            PortRole::Write,
            Domain::SceneLinearRec709,
            Format::Rgba32Float,
        ),
        (
            diagnostic,
            PortRole::Write,
            Domain::WeatherDiagnostic,
            Format::Rgba32Float,
        ),
    ];
    let ray = reads.get(6).map(|p| {
        (
            p,
            PortRole::Read,
            Domain::WeatherSkyRay,
            Format::Rgba32Float,
        )
    });
    for (p, role, domain, format) in roles.into_iter().chain(ray) {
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
    let cb = constants.values[0].as_ref().ok_or(error)?;
    let mut desc = D3D11_BUFFER_DESC::default();
    unsafe {
        cb.GetDesc(&mut desc);
    }
    if desc.ByteWidth != N as u32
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
            plan: plan.id(),
            pass: pass.id(),
            shader,
            classes: &[],
            constants: &constants.values,
            samplers: &[],
            threads: [8, 8],
        },
        [extent[0].div_ceil(8), extent[1].div_ceil(8), 1],
    ))
}
