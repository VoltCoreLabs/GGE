//! Exact owned cloud march/resolve graph controls and paired history. Native
//! shader identity, source rays and camera meaning remain the trusted owner's
//! responsibility. No game acquisition, GPU wait or independent present ACK.
use super::*;
use gge_core::execution_plan::SessionTicket;
use std::{
    cell::{Cell, RefCell},
    marker::PhantomData,
    rc::Rc,
};

pub const CLOUD_VOLUME_BYTES: usize = 144;
pub const CLOUD_JITTER_BYTES: usize = 160;
pub const CLOUD_RESOLVE_BYTES: usize = 112;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloudControlError {
    InvalidEpoch,
    InvalidExtent,
    NotImmediate,
    ForeignContext,
    StaleSubmission,
    InvalidControls,
    HistoryMismatch,
    InvalidInputs,
    Native(i32),
    MissingBuffer,
}
fn n<T>(value: windows::core::Result<T>) -> Result<T, CloudControlError> {
    value.map_err(|e| CloudControlError::Native(e.code().0))
}
fn extent_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|v| (1..=4096).contains(&v))
        && e[0].checked_mul(e[1]).is_some_and(|v| v <= 262144)
}
fn words<const N: usize>(bytes: &[u8]) -> [u32; N] {
    assert_eq!(bytes.len(), N * 4);
    std::array::from_fn(|i| {
        u32::from_le_bytes(
            bytes[i * 4..(i + 1) * 4]
                .try_into()
                .expect("fixed cloud ABI"),
        )
    })
}
fn dot32(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}
fn unit(v: [f32; 3]) -> bool {
    v.into_iter().all(|x| x.is_finite() && x.abs() <= 1.) && (dot32(v, v) - 1.).abs() <= 1e-4
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn row3(f: &[f32], start: usize) -> [f32; 3] {
    [f[start], f[start + 1], f[start + 2]]
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudCamera {
    pub origin: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub forward: [f32; 3],
    pub tan_half_fov: [f32; 2],
}
impl CloudCamera {
    fn valid(self) -> bool {
        self.origin
            .into_iter()
            .all(|x| x.is_finite() && x.abs() <= 100000.)
            && self
                .tan_half_fov
                .into_iter()
                .all(|x| (0.05..=2.).contains(&x))
            && [self.right, self.up, self.forward].into_iter().all(unit)
            && [
                dot32(self.right, self.up),
                dot32(self.right, self.forward),
                dot32(self.up, self.forward),
            ]
            .into_iter()
            .all(|x| x.abs() <= 1e-4)
            && dot32(cross(self.right, self.up), self.forward) >= 0.9999
    }
}
pub(super) fn volume_valid(bytes: &[u8; CLOUD_VOLUME_BYTES], extent: [u32; 2]) -> bool {
    let w = words::<36>(bytes);
    let f = w.map(f32::from_bits);
    let zero = |i: usize| w[i] & 0x7fff_ffff == 0;
    let nn = |i: usize| w[i] & 0x8000_0000 == 0 || zero(i);
    if f[..28].iter().chain(&f[32..]).any(|x| !x.is_finite())
        || w[28] != extent[0]
        || w[29] != extent[1]
        || !matches!(w[30], 16 | 32 | 64)
    {
        return false;
    }
    if f[..3]
        .iter()
        .chain(&f[4..7])
        .chain(&f[8..11])
        .any(|x| x.abs() > 100000.)
        || !nn(3)
        || !(0.0..=10000.).contains(&f[3])
        || (0..3).any(|k| f[8 + k] - f[4 + k] < 0.01)
        || !nn(7)
        || !(0.0..=1.).contains(&f[7])
        || !nn(11)
        || !(0.0..=1.).contains(&f[11])
    {
        return false;
    }
    if f[12].abs() > 100.
        || f[14].abs() > 100.
        || !zero(13)
        || !(0.00001..=1.).contains(&f[15])
        || !unit(row3(&f, 16))
        || f[19].abs() > 0.8
    {
        return false;
    }
    for start in [20, 24] {
        if (start..start + 3).any(|i| !nn(i) || !(0.0..=1000.).contains(&f[i])) || !zero(start + 3)
        {
            return false;
        }
    }
    !(!nn(32)
        || !nn(33)
        || !(0.0..=1.).contains(&f[32])
        || !(0.0..=1.).contains(&f[33])
        || !(0.125..=0.1875).contains(&f[34])
        || !(0.09375..=0.25).contains(&f[35])
        || 1. - f[32] == 1.
        || f[7] * f[33] < f32::MIN_POSITIVE)
}
#[derive(Clone, Copy)]
struct FrameEvidence {
    submission: u64,
    volume: [u8; CLOUD_VOLUME_BYTES],
    camera: CloudCamera,
}
#[derive(Clone, Copy)]
struct Uploaded {
    frame: FrameEvidence,
    history: bool,
}
#[derive(Clone, Copy)]
struct Committed {
    owner: SessionTicket,
    frame: FrameEvidence,
}
fn history_valid(current: FrameEvidence, previous: FrameEvidence, wire: &[f32; 28]) -> bool {
    if previous.submission.checked_add(1) != Some(current.submission)
        || current.camera.tan_half_fov != previous.camera.tan_half_fov
        || current.volume[16..128] != previous.volume[16..128]
    {
        return false;
    }
    let c = words::<36>(&current.volume).map(f32::from_bits);
    let p = words::<36>(&previous.volume).map(f32::from_bits);
    let dt = c[3] - p[3];
    let displacement: [f64; 3] = std::array::from_fn(|i| {
        f64::from(current.camera.origin[i]) - f64::from(previous.camera.origin[i])
    });
    let dot64 = |a: [f32; 3], b: [f32; 3]| {
        a.into_iter()
            .zip(b)
            .map(|(x, y)| f64::from(x) * f64::from(y))
            .sum::<f64>()
    };
    if !(0.0..=0.25).contains(&dt)
        || displacement.into_iter().map(|x| x * x).sum::<f64>().sqrt() > 40.
        || dot64(current.camera.forward, previous.camera.forward) < 0.98
        || dot64(current.camera.up, previous.camera.up) < 0.98
        || (32..36).any(|i| (c[i] - p[i]).abs() > 0.02)
    {
        return false;
    }
    row3(wire, 4) == previous.camera.origin
        && wire[7] == previous.camera.tan_half_fov[0]
        && row3(wire, 8) == previous.camera.right
        && wire[11] == previous.camera.tan_half_fov[1]
        && row3(wire, 12) == previous.camera.up
        && wire[15].to_bits() == 0.75f32.to_bits()
        && row3(wire, 16) == previous.camera.forward
        && [wire[20], wire[21], wire[22]] == [c[12] * dt, 0., c[14] * dt]
}
fn resolve_valid(
    frame: FrameEvidence,
    bytes: &[u8; CLOUD_RESOLVE_BYTES],
    extent: [u32; 2],
    prior: Option<Committed>,
) -> Result<bool, CloudControlError> {
    let w = words::<28>(bytes);
    let f = w.map(f32::from_bits);
    let volume = words::<36>(&frame.volume).map(f32::from_bits);
    if f[..24].iter().any(|x| !x.is_finite())
        || w[24] != extent[0]
        || w[25] != extent[1]
        || w[26] > 1
        || w[27] != 0
        || !frame.camera.valid()
        || row3(&volume, 0) != frame.camera.origin
        || row3(&f, 0) != frame.camera.origin
        || [f[3], f[19], f[21], f[23]] != [0.; 4]
        || row3(&f, 20).into_iter().any(|x| x.abs() > 25.)
    {
        return Err(CloudControlError::InvalidControls);
    }
    if w[26] == 0 {
        if row3(&f, 4) != frame.camera.origin
            || f[7] != frame.camera.tan_half_fov[0]
            || row3(&f, 8) != frame.camera.right
            || f[11] != frame.camera.tan_half_fov[1]
            || row3(&f, 12) != frame.camera.up
            || f[15] != 0.
            || row3(&f, 16) != frame.camera.forward
            || row3(&f, 20) != [0.; 3]
        {
            return Err(CloudControlError::InvalidControls);
        }
        Ok(false)
    } else if prior.is_some_and(|p| history_valid(frame, p.frame, &f)) {
        Ok(true)
    } else {
        Err(CloudControlError::HistoryMismatch)
    }
}
/// Explicit current owner-native scene-linear and metric ray/depth pair.
#[derive(Clone, Copy)]
pub struct CloudJitterNativeInputs<'a> {
    pub source: &'a ID3D11Texture2D,
    pub source_srv: &'a ID3D11ShaderResourceView,
    pub rays: &'a ID3D11Texture2D,
    pub rays_srv: &'a ID3D11ShaderResourceView,
}
struct JitterPins {
    submission: u64,
    source: IUnknown,
    source_srv: IUnknown,
    rays: IUnknown,
    rays_srv: IUnknown,
}
/// Two private DEFAULT b0s, actual native context/epoch, and an exact
/// successful graph-submission camera/volume receipt tied to its session.
/// No public handles, no stale or independently supplied previous authority.
pub struct CloudTemporalConstants {
    march: [Option<ID3D11Buffer>; 1],
    resolve: [Option<ID3D11Buffer>; 1],
    context: IUnknown,
    device: IUnknown,
    epoch: GraphEpoch,
    extent: [u32; 2],
    last_attempt: Cell<Option<u64>>,
    current: Cell<Option<Uploaded>>,
    committed: Cell<Option<Committed>>,
    jitter: bool,
    jitter_pins: RefCell<Option<JitterPins>>,
    _thread: PhantomData<Rc<()>>,
}
impl CloudTemporalConstants {
    /// # Safety
    /// Only actual legitimate private immediate context/device on serialized
    /// owner thread. Both native buffers are allocated once, not in frame work.
    pub unsafe fn new(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, CloudControlError> {
        unsafe { Self::new_mode(context, epoch, extent, false) }
    }
    /// # Safety
    /// The actual serialized private owner creates a separate jitter-only graph
    /// family and history session. Never retag midpoint resources as its prior.
    pub unsafe fn new_jitter(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
    ) -> Result<Self, CloudControlError> {
        unsafe { Self::new_mode(context, epoch, extent, true) }
    }
    unsafe fn new_mode(
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        extent: [u32; 2],
        jitter: bool,
    ) -> Result<Self, CloudControlError> {
        if epoch.device_owner == 0 || epoch.device_generation == 0 || epoch.resource_generation == 0
        {
            return Err(CloudControlError::InvalidEpoch);
        }
        if !extent_valid(extent) {
            return Err(CloudControlError::InvalidExtent);
        }
        if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err(CloudControlError::NotImmediate);
        }
        let device = n(unsafe { context.GetDevice() })?;
        n(unsafe { device.GetDeviceRemovedReason() })?;
        let create = |bytes: usize| {
            let mut b = None;
            n(unsafe {
                device.CreateBuffer(
                    &D3D11_BUFFER_DESC {
                        ByteWidth: bytes as u32,
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut b),
                )
            })?;
            Ok::<_, CloudControlError>([Some(b.ok_or(CloudControlError::MissingBuffer)?)])
        };
        Ok(Self {
            march: create(if jitter {
                CLOUD_JITTER_BYTES
            } else {
                CLOUD_VOLUME_BYTES
            })?,
            resolve: create(CLOUD_RESOLVE_BYTES)?,
            context: n(context.cast())?,
            device: n(device.cast())?,
            epoch,
            extent,
            last_attempt: Cell::new(None),
            current: Cell::new(None),
            committed: Cell::new(None),
            jitter,
            jitter_pins: RefCell::new(None),
            _thread: PhantomData,
        })
    }
    /// # Safety
    /// Same actual serialized owned context/device, no raw alias interleaving
    /// during graph work. Supply exact current qualified world camera/rays and
    /// original reviewed cloud and Resolve::constants wire. Cut/quality or
    /// weather discontinuities must select a cold work or explicit OFF.
    pub unsafe fn update(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        volume: &[u8; CLOUD_VOLUME_BYTES],
        resolve: &[u8; CLOUD_RESOLVE_BYTES],
        camera: CloudCamera,
    ) -> Result<(), CloudControlError> {
        unsafe {
            self.update_wires(
                context,
                epoch,
                FrameEvidence {
                    submission,
                    volume: *volume,
                    camera,
                },
                resolve,
                None,
            )
        }
    }
    /// # Safety
    /// Only actual current immutable owner-native source/ray views, with the
    /// qualified camera's world-ray convention; no arbitrary game stage. The
    /// selected covered work is for this exact current resource generation and
    /// native submission. Mode switches use another holder/session and cold work.
    pub unsafe fn update_jitter(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        submission: u64,
        work: gge_shader_pack::cloud::temporal::CoveredResolve,
        inputs: CloudJitterNativeInputs<'_>,
    ) -> Result<(), CloudControlError> {
        self.current.set(None);
        drop(self.jitter_pins.replace(None));
        let f = work.current().frame;
        let wires = (|| {
            if !self.jitter
                || f.generation != epoch.resource_generation
                || f.sequence != submission
                || f.extent != self.extent
            {
                return Err(CloudControlError::InvalidControls);
            }
            Ok((
                work.march_constants()
                    .map_err(|_| CloudControlError::InvalidControls)?,
                work.constants()
                    .map_err(|_| CloudControlError::InvalidControls)?,
            ))
        })();
        let (volume, resolve) = match wires {
            Ok(wires) => wires,
            Err(error) => {
                self.committed.set(None);
                return Err(error);
            }
        };
        let camera = CloudCamera {
            origin: f.camera.origin,
            right: f.camera.right,
            up: f.camera.up,
            forward: f.camera.forward,
            tan_half_fov: f.camera.tan_half_fov,
        };
        unsafe {
            self.update_wires(
                context,
                epoch,
                FrameEvidence {
                    submission,
                    volume,
                    camera,
                },
                &resolve,
                Some(inputs),
            )
        }
    }
    unsafe fn update_wires(
        &self,
        context: &ID3D11DeviceContext,
        epoch: GraphEpoch,
        frame: FrameEvidence,
        resolve: &[u8; CLOUD_RESOLVE_BYTES],
        inputs: Option<CloudJitterNativeInputs<'_>>,
    ) -> Result<(), CloudControlError> {
        self.current.set(None);
        drop(self.jitter_pins.replace(None));
        let submission = frame.submission;
        let attempt = (|| {
            if self.jitter != inputs.is_some() {
                return Err(CloudControlError::InvalidControls);
            }
            if epoch != self.epoch {
                return Err(CloudControlError::InvalidEpoch);
            }
            if unsafe { context.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE {
                return Err(CloudControlError::NotImmediate);
            }
            let device = n(unsafe { context.GetDevice() })?;
            if n(context.cast::<IUnknown>())? != self.context
                || n(device.cast::<IUnknown>())? != self.device
            {
                return Err(CloudControlError::ForeignContext);
            }
            if submission == 0
                || self
                    .last_attempt
                    .get()
                    .is_some_and(|last| submission <= last)
            {
                return Err(CloudControlError::StaleSubmission);
            }
            self.last_attempt.set(Some(submission));
            if !volume_valid(&frame.volume, self.extent) {
                return Err(CloudControlError::InvalidControls);
            }
            let history = resolve_valid(frame, resolve, self.extent, self.committed.get())?;
            let pins = inputs
                .map(|inputs| self.qualify_jitter(&device, submission, inputs))
                .transpose()?;
            let mut jitter_wire = [0u8; CLOUD_JITTER_BYTES];
            let volume = if self.jitter {
                jitter_wire[..CLOUD_VOLUME_BYTES].copy_from_slice(&frame.volume);
                jitter_wire[CLOUD_VOLUME_BYTES..CLOUD_VOLUME_BYTES + 4]
                    .copy_from_slice(&((submission % 8) as u32).to_le_bytes());
                jitter_wire.as_slice()
            } else {
                frame.volume.as_slice()
            };
            n(unsafe { device.GetDeviceRemovedReason() })?;
            unsafe {
                context.UpdateSubresource(
                    self.march[0].as_ref().expect("private march CB"),
                    0,
                    None,
                    volume.as_ptr().cast(),
                    0,
                    0,
                );
                context.UpdateSubresource(
                    self.resolve[0].as_ref().expect("private resolve CB"),
                    0,
                    None,
                    resolve.as_ptr().cast(),
                    0,
                    0,
                );
            }
            n(unsafe { device.GetDeviceRemovedReason() })?;
            drop(self.jitter_pins.replace(pins));
            self.current.set(Some(Uploaded { frame, history }));
            Ok(())
        })();
        if attempt.is_err() {
            self.committed.set(None);
        }
        attempt
    }
    fn qualify_jitter(
        &self,
        device: &ID3D11Device,
        submission: u64,
        inputs: CloudJitterNativeInputs<'_>,
    ) -> Result<JitterPins, CloudControlError> {
        let qualified = |texture, srv, rays| {
            qualify(
                device,
                ResourceId(if rays { 1 } else { 0 }),
                Shape {
                    width: self.extent[0],
                    height: self.extent[1],
                    samples: 1,
                    format: Format::Rgba32Float,
                    domain: if rays {
                        Domain::CloudRayDepth
                    } else {
                        Domain::SceneLinearRec709
                    },
                },
                RequiredView::Read,
                ResourceViews {
                    texture: Some(texture),
                    histogram: None,
                    srv,
                    uav: None,
                    rtv: None,
                    dsv: None,
                },
            )
            .map(|_| ())
            .map_err(|_| CloudControlError::InvalidInputs)
        };
        qualified(inputs.source, inputs.source_srv, false)?;
        qualified(inputs.rays, inputs.rays_srv, true)?;
        let source = n(inputs.source.cast::<IUnknown>())?;
        let rays = n(inputs.rays.cast::<IUnknown>())?;
        if source == rays {
            return Err(CloudControlError::InvalidInputs);
        }
        Ok(JitterPins {
            submission,
            source,
            source_srv: n(inputs.source_srv.cast::<IUnknown>())?,
            rays,
            rays_srv: n(inputs.rays_srv.cast::<IUnknown>())?,
        })
    }
    // Used by the graph preadmission, and eventual shared exact volume wire
    // comparison with the independently registered cloud-shadow controls.
    pub(crate) fn volume_wire(
        &self,
        epoch: GraphEpoch,
        submission: u64,
    ) -> Option<[u8; CLOUD_VOLUME_BYTES]> {
        if epoch != self.epoch {
            return None;
        }
        self.current
            .get()
            .filter(|v| v.frame.submission == submission)
            .map(|v| v.frame.volume)
    }
    /// Both selected effects must be based on the same sealed current native
    /// weather wire. The sparse shadow shader reconstructs fixed-axis +Z
    /// perspective ground positions, so also qualify that exact camera basis
    /// and half-FOV against its own current receiver b1 proof. Near/far and
    /// physical meaning of the independently owned source/rays are still
    /// the authorized producer's responsibility, never inferred game data.
    pub(super) fn matches_shadow(
        &self,
        shadow: &CloudShadowConstants,
        epoch: GraphEpoch,
        submission: u64,
    ) -> bool {
        let Some(active) = self
            .current
            .get()
            .filter(|v| epoch == self.epoch && v.frame.submission == submission)
        else {
            return false;
        };
        let Some(receiver) = shadow.receiver_wire(epoch, submission) else {
            return false;
        };
        let projection = words::<8>(&receiver);
        let camera = active.frame.camera;
        shadow.volume_wire(epoch, submission) == Some(active.frame.volume)
            && camera.right == [1., 0., 0.]
            && camera.up == [0., 1., 0.]
            && camera.forward == [0., 0., 1.]
            && camera.tan_half_fov.map(f32::to_bits) == [projection[2], projection[3]]
    }
    pub(super) fn is_current(
        &self,
        owner: SessionTicket,
        epoch: GraphEpoch,
        submission: u64,
        history: bool,
    ) -> bool {
        self.volume_wire(epoch, submission).is_some()
            && self.current.get().is_some_and(|v| v.history == history)
            && (!history
                || self.committed.get().is_some_and(|p| {
                    p.owner == owner && p.frame.submission.checked_add(1) == Some(submission)
                }))
    }
    pub(super) fn clear_history(&self, owner: SessionTicket) {
        if self.committed.get().is_some_and(|p| p.owner == owner) {
            self.committed.set(None);
        }
        if self.jitter {
            self.current.set(None);
            drop(self.jitter_pins.replace(None));
        }
    }
    // Called only after the actual CPU frame is admitted and all native loans
    // were qualified. A single upload can drive exactly one logical session
    // attempt, even if a different graph has the same epoch and submission.
    // Clear the old prior immediately: admitted native failure, unwind or
    // incomplete logical finish must never expose an old/partially overwritten
    // pair. Pre-admission refusals do not call this method or mutate authority.
    pub(super) fn admit_current(
        &self,
        owner: SessionTicket,
        epoch: GraphEpoch,
        submission: u64,
        history: bool,
    ) -> Result<Admitted<'_>, GraphError> {
        if !self.is_current(owner, epoch, submission, history) {
            self.current.set(None);
            self.committed.set(None);
            drop(self.jitter_pins.replace(None));
            return Err(GraphError::Logical(ExecutionError::Incomplete));
        }
        let frame = self
            .current
            .take()
            .expect("admitted private controls")
            .frame;
        self.committed.set(None);
        drop(self.jitter_pins.replace(None));
        Ok(Admitted {
            controls: self,
            owner,
            frame,
        })
    }
}
// Non-copyable consumed native upload evidence. Drop without finishing leaves
// no prior camera/volume authority. Caller owns the serialized graph lease;
// commit only after both native passes, final health and CPU finish.
pub(super) struct Admitted<'a> {
    controls: &'a CloudTemporalConstants,
    owner: SessionTicket,
    frame: FrameEvidence,
}
impl Admitted<'_> {
    pub(super) fn commit(self) {
        self.controls.committed.set(Some(Committed {
            owner: self.owner,
            frame: self.frame,
        }));
    }
}
#[derive(Clone, Copy)]
pub struct CloudRecipe<'a> {
    pub plan: PlanId,
    pub pass: PassId,
    pub shader: &'a ID3D11ComputeShader,
    pub constants: &'a CloudTemporalConstants,
}
#[derive(Clone, Copy)]
pub(super) struct Registration<'a> {
    pub(super) plan: PlanId,
    pub(super) controls: &'a CloudTemporalConstants,
    pub(super) history: bool,
    source: ResourceId,
    rays: ResourceId,
}
impl Registration<'_> {
    pub(super) fn check_inputs(
        &self,
        epoch: GraphEpoch,
        submission: u64,
        resources: &[NativeBinding<'_>],
    ) -> Result<(), GraphError> {
        if !self.controls.jitter {
            return Ok(());
        }
        let error = GraphError::StaleCloudTemporalControls(self.plan);
        let current = self.controls.jitter_pins.borrow();
        let pins = current.as_ref().ok_or(error)?;
        if pins.submission != submission || self.controls.epoch != epoch {
            return Err(error);
        }
        for (resource, texture_pin, srv_pin) in [
            (self.source, &pins.source, &pins.source_srv),
            (self.rays, &pins.rays, &pins.rays_srv),
        ] {
            let Some(NativeBinding {
                source:
                    Source::Input {
                        texture,
                        srv,
                        producer_epoch,
                        producer_submission,
                    },
                ..
            }) = resources.iter().find(|r| r.id == resource)
            else {
                return Err(error);
            };
            if *producer_epoch != epoch
                || *producer_submission != submission
                || identity(*texture)? != *texture_pin
                || identity(*srv)? != *srv_pin
            {
                return Err(error);
            }
        }
        Ok(())
    }
}
pub(super) fn check_jitter_family(registered: &[PassRecipe<'_>]) -> Result<(), GraphError> {
    if registered.iter().any(|r| {
        matches!(
            r,
            PassRecipe::CloudJitterMarch(_) | PassRecipe::CloudJitterResolve(_)
        )
    }) && registered.iter().any(|r| {
        matches!(
            r,
            PassRecipe::CloudTemporalMarch(_)
                | PassRecipe::CloudTemporalResolve(_)
                | PassRecipe::CloudReducedMarch(_)
                | PassRecipe::CloudReducedCompose(_)
                | PassRecipe::CloudShadow(_)
                | PassRecipe::CloudSelfShadowBaseline(_)
                | PassRecipe::CloudSelfShadow(_)
                | PassRecipe::CloudMultipleScatterBaseline(_)
                | PassRecipe::CloudMultipleScatterSingle(_)
                | PassRecipe::CloudMultipleScatter(_)
        )
    }) {
        return Err(GraphError::RecipeCount);
    }
    Ok(())
}
pub(super) type Lineage<'a> = ([HistoryLink; 2], &'a CloudTemporalConstants);
#[allow(
    clippy::too_many_arguments,
    reason = "explicit actual native owner, checked plan, recipe and setup lineage"
)]
pub(super) fn check_recipe<'a>(
    context: &ID3D11DeviceContext,
    device: &ID3D11Device,
    epoch: GraphEpoch,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    selected: PassRecipe<'a>,
    r: CloudRecipe<'a>,
    registered: &[PassRecipe<'a>],
    lineages: &mut Vec<Lineage<'a>>,
) -> Result<(ComputeRecipe<'a>, [u32; 3], usize, Option<Registration<'a>>), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let p = pass.ports();
    let extent = [p[0].shape.width, p[0].shape.height];
    let jitter = matches!(
        selected,
        PassRecipe::CloudJitterMarch(_) | PassRecipe::CloudJitterResolve(_)
    );
    if jitter != r.constants.jitter {
        return Err(error);
    }
    if !extent_valid(extent)
        || p.iter().any(|p| {
            [p.shape.width, p.shape.height] != extent
                || p.shape.samples != 1
                || p.shape.format != Format::Rgba32Float
        })
        || r.constants.extent != extent
        || r.constants.epoch != epoch
        || identity(context)? != r.constants.context
        || identity(device)? != r.constants.device
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    let read = |p: &PlannedPort, domain| p.role == PortRole::Read && p.shape.domain == domain;
    let write = |p: &PlannedPort, domain| p.role == PortRole::Write && p.shape.domain == domain;
    let storage = |id| {
        plan.resources()
            .iter()
            .find(|r| r.resource.id == id)
            .map(|r| r.resource.storage)
    };
    let input = |id| matches!(storage(id), Some(Storage::Input { .. }));
    let scratch = |id| matches!(storage(id), Some(Storage::Retained | Storage::Transient));
    let next = |id| storage(id) == Some(Storage::NextHistory);
    let prior = |id| matches!(storage(id), Some(Storage::PreviousHistory { .. }));
    let writer = |id| {
        plan.passes().iter().find(|x| {
            x.ports()
                .iter()
                .any(|p| p.role == PortRole::Write && p.id == id)
        })
    };
    let registered_for = |id| {
        registered
            .iter()
            .find(|recipe| recipe.key() == (plan.id(), id))
            .copied()
    };
    let link = |id| {
        plan.history()
            .iter()
            .find(|h| h.link.next == id)
            .map(|h| h.link)
            .ok_or(error)
    };
    let (constant_bytes, constants, tail, registration) = match selected {
        PassRecipe::CloudTemporalMarch(_) | PassRecipe::CloudJitterMarch(_) => {
            let [base, ray, color, scatter, geometry] = p else {
                return Err(error);
            };
            if !read(base, Domain::SceneLinearRec709)
                || !read(ray, Domain::CloudRayDepth)
                || !write(color, Domain::CloudMarchColor)
                || !write(scatter, Domain::CloudScatterT)
                || !write(geometry, Domain::CloudGeometry)
                || !input(base.id)
                || !input(ray.id)
                || !scratch(color.id)
                || !scratch(scatter.id)
                || !next(geometry.id)
            {
                return Err(error);
            }
            (
                if jitter {
                    CLOUD_JITTER_BYTES
                } else {
                    CLOUD_VOLUME_BYTES
                },
                &r.constants.march,
                0,
                None,
            )
        }
        PassRecipe::CloudTemporalResolve(_) | PassRecipe::CloudJitterResolve(_) => {
            let (base, ray, scatter, geometry, previous, out, resolved, diag, tail) = match p {
                [b, r, s, g, o, n, d] => (b, r, s, g, None, o, n, d, 2),
                [b, r, s, g, ps, pg, o, n, d] => (b, r, s, g, Some([ps, pg]), o, n, d, 0),
                _ => return Err(error),
            };
            if !read(base, Domain::SceneLinearRec709)
                || !read(ray, Domain::CloudRayDepth)
                || !read(scatter, Domain::CloudScatterT)
                || !read(geometry, Domain::CloudGeometry)
                || !write(out, Domain::SceneLinearRec709)
                || !write(resolved, Domain::CloudScatterT)
                || !write(diag, Domain::CloudTemporalDiagnostic)
                || !input(base.id)
                || !input(ray.id)
                || !scratch(scatter.id)
                || !next(geometry.id)
                || !scratch(out.id)
                || !next(resolved.id)
                || !scratch(diag.id)
            {
                return Err(error);
            }
            let march = writer(scatter.id).ok_or(error)?;
            if writer(geometry.id).map(|x| x.id()) != Some(march.id()) {
                return Err(error);
            }
            let mr = match registered_for(march.id()) {
                Some(PassRecipe::CloudTemporalMarch(mr)) if !jitter => mr,
                Some(PassRecipe::CloudJitterMarch(mr)) if jitter => mr,
                _ => return Err(error),
            };
            if !std::ptr::eq(mr.constants, r.constants) {
                return Err(error);
            }
            let [mb, mr, _, _, _] = march.ports() else {
                return Err(error);
            };
            if [mb.id, mr.id] != [base.id, ray.id] {
                return Err(error);
            }
            let lineage = [link(resolved.id)?, link(geometry.id)?];
            if let Some((old, controls)) = lineages
                .iter()
                .find(|(old, _)| old[0].key == lineage[0].key || old[1].key == lineage[1].key)
            {
                if *old != lineage || !std::ptr::eq(*controls, r.constants) {
                    return Err(error);
                }
            } else {
                lineages.push((lineage, r.constants));
            }
            if let Some(old) = previous {
                for ((p, domain), pair) in old
                    .into_iter()
                    .zip([Domain::CloudScatterT, Domain::CloudGeometry])
                    .zip(lineage)
                {
                    if !read(p, domain) || !prior(p.id) || pair.previous != p.id {
                        return Err(error);
                    }
                }
            }
            (
                CLOUD_RESOLVE_BYTES,
                &r.constants.resolve,
                tail,
                Some(Registration {
                    plan: plan.id(),
                    controls: r.constants,
                    history: previous.is_some(),
                    source: base.id,
                    rays: ray.id,
                }),
            )
        }
        _ => return Err(error),
    };
    let cb = constants[0].as_ref().ok_or(error)?;
    let mut desc = D3D11_BUFFER_DESC::default();
    unsafe {
        cb.GetDesc(&mut desc);
    }
    if desc.ByteWidth != constant_bytes as u32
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
            constants,
            samplers: &[],
            threads: [8, 8],
        },
        [extent[0].div_ceil(8), extent[1].div_ceil(8), 1],
        tail,
        registration,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn camera(x: f32) -> CloudCamera {
        CloudCamera {
            origin: [x, 0., 0.],
            right: [1., 0., 0.],
            up: [0., 1., 0.],
            forward: [0., 0., 1.],
            tan_half_fov: [0.5, 0.5],
        }
    }
    fn frame(submission: u64, x: f32, time: f32) -> FrameEvidence {
        let values = [
            x, 0., 0., time, -10., -5., 5., 0.1, 10., 5., 15., 0., 2., 0., -1., 0.1, 0., 1., 0.,
            0., 1., 1., 1., 0., 0.2, 0.2, 0.2, 0.,
        ];
        let mut bytes = [0u8; 144];
        for (dst, value) in bytes[..112].as_chunks_mut::<4>().0.iter_mut().zip(values) {
            *dst = f32::to_le_bytes(value);
        }
        for (dst, value) in bytes[112..128]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip([16u32, 16, 32, 7])
        {
            *dst = value.to_le_bytes();
        }
        for (dst, value) in bytes[128..]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip([1f32, 1., 0.125, 0.125])
        {
            *dst = value.to_le_bytes();
        }
        FrameEvidence {
            submission,
            volume: bytes,
            camera: camera(x),
        }
    }
    fn history_wire(c: FrameEvidence, p: FrameEvidence, history: bool) -> [u8; 112] {
        let prior = if history { p } else { c };
        let dt = words::<36>(&c.volume).map(f32::from_bits)[3]
            - words::<36>(&prior.volume).map(f32::from_bits)[3];
        let a = [
            c.camera.origin[0],
            0.,
            0.,
            0.,
            prior.camera.origin[0],
            0.,
            0.,
            0.5,
            1.,
            0.,
            0.,
            0.5,
            0.,
            1.,
            0.,
            if history { 0.75 } else { 0. },
            0.,
            0.,
            1.,
            0.,
            2. * dt,
            0.,
            -dt,
            0.,
        ];
        let mut bytes = [0; 112];
        for (dst, v) in bytes[..96].as_chunks_mut::<4>().0.iter_mut().zip(a) {
            *dst = f32::to_le_bytes(v);
        }
        for (dst, v) in
            bytes[96..]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip([16u32, 16, u32::from(history), 0])
        {
            *dst = v.to_le_bytes();
        }
        bytes
    }
    #[test]
    fn packed_cloud_controls_refuse_precision_empty_and_false_camera_or_volume_history() {
        let p = frame(1, 0., 0.);
        let c = frame(2, 1., 0.125);
        assert!(volume_valid(&p.volume, [16, 16]));
        assert!(volume_valid(&c.volume, [16, 16]));
        let cold = history_wire(p, p, false);
        assert_eq!(resolve_valid(p, &cold, [16, 16], None), Ok(false));
        let warm = history_wire(c, p, true);
        assert_eq!(
            resolve_valid(c, &warm, [16, 16], None),
            Err(CloudControlError::HistoryMismatch)
        );
        let f = words::<28>(&warm).map(f32::from_bits);
        assert!(history_valid(c, p, &f));
        let mut bad = f;
        bad[4] += 1.;
        assert!(!history_valid(c, p, &bad));
        let mut bad = f;
        bad[20] += 0.01;
        assert!(!history_valid(c, p, &bad));
        let mut bad = f;
        bad[15] = 0.5;
        assert!(!history_valid(c, p, &bad));
        let mut gap = c;
        gap.submission = 3;
        assert!(!history_valid(gap, p, &f));
        let mut changed = c;
        changed.volume[120..124].copy_from_slice(&64u32.to_le_bytes());
        assert!(volume_valid(&changed.volume, [16, 16]));
        assert!(!history_valid(changed, p, &f));
        let mut changed = c;
        changed.volume[124..128].copy_from_slice(&8u32.to_le_bytes());
        assert!(!history_valid(changed, p, &f));
        let mut changed = c;
        changed.volume[128..132].copy_from_slice(&0.9f32.to_le_bytes());
        assert!(!history_valid(changed, p, &f));
        let mut tiny = c.volume;
        tiny[128..132].copy_from_slice(&f32::MIN_POSITIVE.to_le_bytes());
        assert!(!volume_valid(&tiny, [16, 16]));
        let mut invalid = c.volume;
        invalid[132..136].copy_from_slice(&0x80000001u32.to_le_bytes());
        assert!(!volume_valid(&invalid, [16, 16]));
        let mut invalid_cold = cold;
        invalid_cold[80..84].copy_from_slice(&0.1f32.to_le_bytes());
        assert_eq!(
            resolve_valid(p, &invalid_cold, [16, 16], None),
            Err(CloudControlError::InvalidControls)
        );
    }
}
