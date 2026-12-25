//! Closed G08 sparse cloud-shadow graph. Actual source/volume provenance and
//! verified original shader bytecode remain explicit trusted owner authority.
//! No inferred game lighting, shared external resources or GPU wait.
use super::*;
use std::{cell::Cell, marker::PhantomData, rc::Rc};

pub const CLOUD_SHADOW_VOLUME_BYTES: usize = 144;
pub const CLOUD_SHADOW_RECEIVER_BYTES: usize = 32;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloudShadowControlError {
    InvalidEpoch,
    InvalidExtent,
    NotImmediate,
    ForeignContext,
    StaleSubmission,
    InvalidControls,
    Native(i32),
    MissingBuffer,
}
fn n<T>(value: windows::core::Result<T>) -> Result<T, CloudShadowControlError> {
    value.map_err(|e| CloudShadowControlError::Native(e.code().0))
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
/// Match the exact admitted current P06.1 CloudWeatherReference b0 and G08
/// receiver b1 shader wire, including binary32 precision-empty cutoff, original
/// bounded weather controls and explicit positive upward sun/strength. OFF
/// belongs to the original bypass, not a dispatch with globally empty controls.
fn controls_valid(
    volume: &[u8; CLOUD_SHADOW_VOLUME_BYTES],
    receiver: &[u8; CLOUD_SHADOW_RECEIVER_BYTES],
    extent: [u32; 2],
) -> bool {
    let v: [u32; 36] = std::array::from_fn(|i| {
        u32::from_le_bytes(
            volume[i * 4..(i + 1) * 4]
                .try_into()
                .expect("fixed volume ABI"),
        )
    });
    let w: [u32; 8] = std::array::from_fn(|i| {
        u32::from_le_bytes(
            receiver[i * 4..(i + 1) * 4]
                .try_into()
                .expect("fixed receiver ABI"),
        )
    });
    let f = v.map(f32::from_bits);
    let r = w.map(f32::from_bits);
    if f[..28]
        .iter()
        .chain(&f[32..])
        .chain(&r)
        .any(|x| !x.is_finite())
        || v[28] != extent[0]
        || v[29] != extent[1]
        || !matches!(v[30], 16 | 32 | 64)
    {
        return false;
    }
    let raw_zero = |i: usize| v[i] & 0x7fff_ffff == 0;
    let nonnegative = |i: usize| v[i] & 0x8000_0000 == 0 || raw_zero(i);
    let in_range = |value: f32, min: f32, max: f32| (min..=max).contains(&value);
    let bounded = |range: std::ops::Range<usize>, min, max| {
        range.into_iter().all(|i| in_range(f[i], min, max))
    };
    if !bounded(0..3, -100000., 100000.)
        || !nonnegative(3)
        || !in_range(f[3], 0., 10000.)
        || !bounded(4..7, -100000., 100000.)
        || !bounded(8..11, -100000., 100000.)
        || (0..3).any(|i| f[8 + i] - f[4 + i] < 0.01)
        || !nonnegative(7)
        || !in_range(f[7], 0., 1.)
        || !nonnegative(11)
        || !in_range(f[11], 0., 1.)
        || !in_range(f[12], -100., 100.)
        || !raw_zero(13)
        || !in_range(f[14], -100., 100.)
        || !in_range(f[15], 0.00001, 1.)
        || !bounded(16..19, -1., 1.)
        || f[17] < f32::MIN_POSITIVE
        || !in_range(f[19], -0.8, 0.8)
    {
        return false;
    }
    let [x, y, z] = [f[16], f[17], f[18]];
    if (((x * x + y * y) + z * z) - 1.).abs() > 1e-4 {
        return false;
    }
    for start in [20, 24] {
        if !(start..start + 3).all(|i| nonnegative(i) && in_range(f[i], 0., 1000.))
            || !raw_zero(start + 3)
        {
            return false;
        }
    }
    if !nonnegative(32)
        || !in_range(f[32], 0., 1.)
        || !nonnegative(33)
        || !in_range(f[33], 0., 1.)
        || !in_range(f[34], 0.125, 0.1875)
        || !in_range(f[35], 0.09375, 0.25)
        || 1.0_f32 - f[32] == 1.0
        || f[7] * f[33] < f32::MIN_POSITIVE
    {
        return false;
    }
    in_range(r[0], 0.05, 10.)
        && r[1] > r[0] + 0.01
        && r[1] <= 1024.
        && r[1] / r[0] <= 4096.
        && in_range(r[2], 0.05, 2.)
        && in_range(r[3], 0.05, 2.)
        && in_range(r[4], f32::MIN_POSITIVE, 1.)
        && w[5..8].iter().all(|x| x & 0x7fff_ffff == 0)
}
#[derive(Clone, Copy)]
struct Uploaded {
    submission: u64,
    volume: [u8; CLOUD_SHADOW_VOLUME_BYTES],
    receiver: [u8; CLOUD_SHADOW_RECEIVER_BYTES],
}
/// Two private actual native CBs: exact existing P06.1 weather-shaped volume
/// bytes and exact G08 receiver projection/strength. They are published as one
/// proof only after both full uploads and post-upload device health. No raw
/// buffer getter, no independent partial update, thread-affine owner.
pub struct CloudShadowConstants {
    values: [Option<ID3D11Buffer>; 2],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    // Both exact immutable wire receipts publish and clear together.
    current: Cell<Option<Uploaded>>,
    _thread: PhantomData<Rc<()>>,
}
impl CloudShadowConstants {
    /// # Safety
    /// Exact serialized private native immediate context/device on owner thread.
    /// No foreign/shared device/context or interleaved raw alias work. Both CBs
    /// are setup-only allocation; no uninitialized contents can be admitted.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, CloudShadowControlError> {
        if !epoch_valid(epoch) {
            return Err(CloudShadowControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(CloudShadowControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(CloudShadowControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        n(unsafe { device.GetDeviceRemovedReason() })?;
        let mut values = [None, None];
        for (cb, bytes) in values
            .iter_mut()
            .zip([CLOUD_SHADOW_VOLUME_BYTES, CLOUD_SHADOW_RECEIVER_BYTES])
        {
            n(unsafe {
                device.CreateBuffer(
                    &D3D11_BUFFER_DESC {
                        ByteWidth: bytes as u32,
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(cb),
                )
            })?;
            if cb.is_none() {
                return Err(CloudShadowControlError::MissingBuffer);
            }
        }
        Ok(Self {
            values,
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
    /// Same exact serialized immediate context, between graph executions. Owner
    /// attests both wires are the exact current qualified owned
    /// `cloud_shadow::Work::constants()` from the same existing P06.1 volume
    /// and matching actual current geometry provider, not independently
    /// fabricated or retagged inputs. This native graph does not acquire a
    /// separate cloud-volume timeline or game source. No raw alias work.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        volume: &[u8; CLOUD_SHADOW_VOLUME_BYTES],
        receiver: &[u8; CLOUD_SHADOW_RECEIVER_BYTES],
    ) -> Result<(), CloudShadowControlError> {
        self.current.set(None);
        if epoch != self.epoch {
            return Err(CloudShadowControlError::InvalidEpoch);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(CloudShadowControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        if n(context.cast::<IUnknown>())? != self.context
            || n(device.cast::<IUnknown>())? != self.device
        {
            return Err(CloudShadowControlError::ForeignContext);
        }
        if submission == 0
            || self
                .last_attempt
                .get()
                .is_some_and(|last| submission <= last)
        {
            return Err(CloudShadowControlError::StaleSubmission);
        }
        self.last_attempt.set(Some(submission));
        if !controls_valid(volume, receiver, self.extent) {
            return Err(CloudShadowControlError::InvalidControls);
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        for (cb, bytes) in self
            .values
            .iter()
            .zip([volume.as_slice(), receiver.as_slice()])
        {
            unsafe {
                context.UpdateSubresource(
                    cb.as_ref().expect("private native shadow CB"),
                    0,
                    None,
                    bytes.as_ptr().cast(),
                    0,
                    0,
                );
            }
        }
        n(unsafe { device.GetDeviceRemovedReason() })?;
        self.current.set(Some(Uploaded {
            submission,
            volume: *volume,
            receiver: *receiver,
        }));
        Ok(())
    }
    /// Read-only current exact native-upload receipt for a future combined
    /// P06.1 march+G08 shadow graph. Not a raw CB getter or an external source
    /// authority; both recipes must share the qualified owner/epoch/submission.
    pub(crate) fn volume_wire(
        &self,
        epoch: GraphEpoch,
        submission: u64,
    ) -> Option<[u8; CLOUD_SHADOW_VOLUME_BYTES]> {
        self.current
            .get()
            .filter(|uploaded| epoch == self.epoch && uploaded.submission == submission)
            .map(|uploaded| uploaded.volume)
    }
    /// Read-only matching receiver CB proof, published atomically with the
    /// exact volume wire. Future combined march/shadow admission can verify
    /// current fixed-axis camera and matching tan half-FOV before native work.
    /// The actual D32 near/far and source/ray meaning remain independently
    /// qualified owner attestations, not inferred camera/game information.
    pub(crate) fn receiver_wire(
        &self,
        epoch: GraphEpoch,
        submission: u64,
    ) -> Option<[u8; CLOUD_SHADOW_RECEIVER_BYTES]> {
        self.current
            .get()
            .filter(|uploaded| epoch == self.epoch && uploaded.submission == submission)
            .map(|uploaded| uploaded.receiver)
    }
    pub(super) fn is_current(&self, epoch: GraphEpoch, submission: u64) -> bool {
        self.volume_wire(epoch, submission).is_some()
            && self.receiver_wire(epoch, submission).is_some()
    }
}
/// Closed original G08 actual sparse SM5 shader: t2..6/u2..4, exact 8×8,
/// dual private b0/b1. Native COM object alone is not approved bytecode proof.
#[derive(Clone, Copy)]
pub struct CloudShadowRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a CloudShadowConstants,
}
pub(super) fn check_cloud_shadow_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: CloudShadowRecipe<'a>,
) -> Result<(ComputeRecipe<'a>, [u32; 3]), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [
        original,
        direct,
        depth,
        normal,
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
            direct,
            PortRole::Read,
            Domain::CloudShadowDirect,
            Format::Rgba32Float,
        ),
        (
            depth,
            PortRole::Read,
            Domain::CloudShadowDepth,
            Format::R32DepthFamily,
        ),
        (
            normal,
            PortRole::Read,
            Domain::CloudShadowNormal,
            Format::Rgba32Float,
        ),
        (
            mask,
            PortRole::Read,
            Domain::CloudShadowReceiverMask,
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
            Domain::CloudShadowOptical,
            Format::Rgba32Float,
        ),
        (
            diagnostic,
            PortRole::Write,
            Domain::CloudShadowDiagnostic,
            Format::Rgba32Float,
        ),
    ];
    for (p, role, domain, format) in roles {
        let storage = plan
            .resources()
            .iter()
            .find(|r| r.resource.id == p.id)
            .map(|r| r.resource.storage);
        let ok = match role {
            PortRole::Read => matches!(storage, Some(Storage::Input { .. })),
            PortRole::Write => matches!(storage, Some(Storage::Transient | Storage::Retained)),
        };
        if p.role != role
            || p.shape.domain != domain
            || p.shape.format != format
            || p.shape.samples != 1
            || [p.shape.width, p.shape.height] != extent
            || !ok
        {
            return Err(error);
        }
    }
    for (cb, bytes) in r
        .constants
        .values
        .iter()
        .zip([CLOUD_SHADOW_VOLUME_BYTES, CLOUD_SHADOW_RECEIVER_BYTES])
    {
        let cb = cb.as_ref().ok_or(error)?;
        let mut desc = D3D11_BUFFER_DESC::default();
        unsafe {
            cb.GetDesc(&mut desc);
        }
        if desc.ByteWidth != bytes as u32
            || desc.Usage != D3D11_USAGE_DEFAULT
            || desc.BindFlags != D3D11_BIND_CONSTANT_BUFFER.0 as u32
            || desc.CPUAccessFlags != 0
            || desc.MiscFlags != 0
            || desc.StructureByteStride != 0
            || !same(device, &native(unsafe { cb.GetDevice() })?)?
        {
            return Err(error);
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0},
            Dxgi::IDXGIAdapter,
        },
    };
    fn context() -> ID3D11DeviceContext {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .unwrap();
        }
        assert_eq!(
            unsafe { device.unwrap().GetFeatureLevel() },
            D3D_FEATURE_LEVEL_11_0
        );
        context.unwrap()
    }
    fn wires(
        tan: f32,
    ) -> (
        [u8; CLOUD_SHADOW_VOLUME_BYTES],
        [u8; CLOUD_SHADOW_RECEIVER_BYTES],
    ) {
        let f: [f32; 28] = [
            0., 0., 0., 2., -20., 5., 0., 0.1, 20., 15., 20., 0.5, 1., 0., -0.5, 0.1, 0., 1., 0.,
            0., 1., 0.5, 0.25, 0., 0.125, 0.25, 0.375, 0.,
        ];
        let mut words = [0u32; 36];
        for (dst, value) in words[..28].iter_mut().zip(f) {
            *dst = value.to_bits();
        }
        words[28..32].copy_from_slice(&[2, 2, 16, 0x1234]);
        words[32..36].copy_from_slice(&[
            1.0f32.to_bits(),
            1.0f32.to_bits(),
            0.1875f32.to_bits(),
            0.15625f32.to_bits(),
        ]);
        let mut v = [0u8; CLOUD_SHADOW_VOLUME_BYTES];
        for (dst, w) in v.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *dst = w.to_le_bytes();
        }
        let mut r = [0u8; CLOUD_SHADOW_RECEIVER_BYTES];
        for (dst, w) in r
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip([1., 64., tan, 0.3, 0.75, 0., 0., 0.])
        {
            *dst = w.to_bits().to_le_bytes();
        }
        (v, r)
    }
    #[test]
    fn actual_private_dual_upload_receipts_are_atomic_current_and_copied() {
        let c = context();
        let other = context();
        let ep = GraphEpoch {
            device_owner: 1,
            device_generation: 1,
            resource_generation: 1,
        };
        let stale_ep = GraphEpoch {
            resource_generation: 2,
            ..ep
        };
        let controls = unsafe { CloudShadowConstants::new(&c, ep, [2, 2]).unwrap() };
        let (v, r) = wires(0.2);
        let (_, changed_receiver) = wires(0.4);
        let none = |submission| {
            assert_eq!(controls.volume_wire(ep, submission), None);
            assert_eq!(controls.receiver_wire(ep, submission), None);
            assert!(!controls.is_current(ep, submission));
        };
        none(1);
        unsafe {
            controls.update(&c, ep, 1, &v, &r).unwrap();
        }
        assert_eq!(controls.volume_wire(ep, 1), Some(v));
        assert_eq!(controls.receiver_wire(ep, 1), Some(r));
        assert!(controls.is_current(ep, 1));
        assert_eq!(controls.receiver_wire(stale_ep, 1), None);
        assert_eq!(controls.volume_wire(stale_ep, 1), None);
        none(2);
        // Caller can edit its copy; the privately sealed receipt remains exact.
        let mut copied = controls.receiver_wire(ep, 1).unwrap();
        copied[0] ^= 1;
        assert_ne!(copied, r);
        assert_eq!(controls.receiver_wire(ep, 1), Some(r));
        assert_eq!(
            unsafe { controls.update(&c, ep, 1, &v, &changed_receiver) },
            Err(CloudShadowControlError::StaleSubmission)
        );
        none(1);
        let mut bad = changed_receiver;
        bad[24] = 1;
        assert_eq!(
            unsafe { controls.update(&c, ep, 2, &v, &bad) },
            Err(CloudShadowControlError::InvalidControls)
        );
        none(2);
        unsafe {
            controls.update(&c, ep, 3, &v, &changed_receiver).unwrap();
        }
        none(1);
        assert_eq!(controls.volume_wire(ep, 3), Some(v));
        assert_eq!(controls.receiver_wire(ep, 3), Some(changed_receiver));
        assert!(controls.is_current(ep, 3));
        assert_eq!(
            unsafe { controls.update(&other, ep, 4, &v, &r) },
            Err(CloudShadowControlError::ForeignContext)
        );
        none(3);
        none(4);
        unsafe {
            controls.update(&c, ep, 4, &v, &r).unwrap();
        }
        assert_eq!(controls.volume_wire(ep, 4), Some(v));
        assert_eq!(controls.receiver_wire(ep, 4), Some(r));
        assert_eq!(
            unsafe { controls.update(&c, stale_ep, 5, &v, &r) },
            Err(CloudShadowControlError::InvalidEpoch)
        );
        none(4);
        unsafe {
            c.GetDevice().unwrap().GetDeviceRemovedReason().unwrap();
        }
    }
}
