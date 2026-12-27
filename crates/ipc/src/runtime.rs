//! Authoritative configuration state for the explicitly owned frame-submission thread.
//! No game access, pipe, filesystem, waits, or claimed effect application on this thread.
use crate::protocol::{
    Command, ConfigDocument, ErrorCode, OwnedGpuObservation, OwnedGpuRoute, OwnedGpuSnapshot,
    OwnedGpuUnavailableReason, ProtocolError, Reply, Request, Response, RuntimeScope, SessionId,
    capability_rows,
};
use gge_presets::{BuiltinProfile, Preset};
use std::collections::HashSet;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::time::Instant;
use uuid::Uuid;

pub const QUEUE_CAPACITY: usize = 16;
/// Explicit session bound, not a sliding replay cache. Restarting the owned peer creates a
/// fresh epoch; old accepted IDs are never silently evicted/re-admitted within this epoch.
pub const MAX_REQUESTS_PER_SESSION: usize = 65_536;

struct Job {
    request: Request,
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
    reply: SyncSender<Response>,
}
impl Job {
    fn expired(&self) -> bool {
        self.cancelled.load(Ordering::Acquire) || Instant::now() >= self.deadline
    }
}

/// IPC worker-side bounded submission. It cannot adopt configuration or report applied effects.
#[derive(Clone)]
pub struct RuntimeHandle {
    epoch: SessionId,
    #[cfg_attr(not(any(windows, test)), allow(dead_code))] // local Windows worker or pure fixtures
    queue: SyncSender<Job>,
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    revision: Arc<AtomicU64>,
}
impl RuntimeHandle {
    pub fn session(&self) -> SessionId {
        self.epoch
    }
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    fn refusal(&self, id: u64, code: ErrorCode) -> Result<Response, ProtocolError> {
        Response::new(
            id,
            self.epoch,
            self.revision.load(Ordering::Acquire),
            Reply::Error { code },
        )
    }
    /// A transport worker may wait only until its already-bounded request deadline. A lost
    /// reply after admission is uncertain for mutating calls; never retry implicitly.
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    pub(crate) fn dispatch(
        &self,
        request: Request,
        deadline: Instant,
    ) -> Result<Response, ProtocolError> {
        let id = request.request_id();
        if request.session().is_some_and(|epoch| epoch != self.epoch) {
            return self.refusal(id, ErrorCode::SessionMismatch);
        }
        if Instant::now() >= deadline {
            return self.refusal(id, ErrorCode::Timeout);
        }
        let uncertain = matches!(
            request.command(),
            Command::ApplyConfig { .. } | Command::ResetEffect { .. }
        );
        let (reply, result) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let job = Job {
            request,
            deadline,
            cancelled: Arc::clone(&cancelled),
            reply,
        };
        match self.queue.try_send(job) {
            Ok(()) => (),
            Err(TrySendError::Full(_)) => return self.refusal(id, ErrorCode::Busy),
            Err(TrySendError::Disconnected(_)) => return self.refusal(id, ErrorCode::Unavailable),
        }
        match result.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(response) => Ok(response),
            Err(_) => {
                cancelled.store(true, Ordering::Release);
                self.refusal(
                    id,
                    if uncertain {
                        ErrorCode::Uncertain
                    } else {
                        ErrorCode::Timeout
                    },
                )
            }
        }
    }
}

#[derive(Debug)]
pub enum FrameError<E> {
    Submit(E),
    Capacity,
    Protocol(ProtocolError),
}
struct Prepared {
    job: Job,
    candidate: Option<ConfigDocument>,
    refusal: Option<ErrorCode>,
}

/// Local single-use stamp issued only by the explicit owned-exposure owner
/// submission entry point, after a real successful callback/commit. Not
/// serializable or accessible from a transport worker; the actual native
/// owner remains responsible for the GPU/source semantics.
pub struct OwnedExposureMetricStamp {
    session: SessionId,
    frame: u64,
    revision: u64,
    route: OwnedGpuRoute,
    _owner: PhantomData<Rc<()>>,
}

/// Owner-only state. Construct and use on the single actual render/submission owner thread
/// (non-Send/non-Sync). The only adoption entry point invokes the real submission callback
/// and commits an exact successful boundary; a timer or transport message is not a frame.
pub struct RuntimeOwner {
    epoch: SessionId,
    config: ConfigDocument,
    baseline: Preset,
    revision: u64,
    published_revision: Arc<AtomicU64>,
    submitted_frames: u64,
    cpu_submit_ns: Option<u64>,
    // Single owner-only prior successful settled diagnostic; never a queue
    // of native samples or an atomically published generic worker metric.
    owned_exposure_gpu: Option<OwnedGpuSnapshot>,
    queue: Receiver<Job>,
    seen: HashSet<u64>,
    _owner: PhantomData<Rc<()>>,
}
impl RuntimeOwner {
    pub fn new() -> Result<(Self, RuntimeHandle), ProtocolError> {
        let baseline =
            Preset::builtin(BuiltinProfile::Natural).map_err(|_| ProtocolError::InvalidConfig)?;
        let config = ConfigDocument::from_preset(&baseline)?;
        let epoch = SessionId::from_bytes(*Uuid::new_v4().as_bytes())?;
        let (sender, queue) = mpsc::sync_channel(QUEUE_CAPACITY);
        let revision = Arc::new(AtomicU64::new(0));
        Ok((
            Self {
                epoch,
                config,
                baseline,
                revision: 0,
                published_revision: Arc::clone(&revision),
                submitted_frames: 0,
                cpu_submit_ns: None,
                owned_exposure_gpu: None,
                queue,
                seen: HashSet::with_capacity(MAX_REQUESTS_PER_SESSION),
                _owner: PhantomData,
            },
            RuntimeHandle {
                epoch,
                queue: sender,
                revision,
            },
        ))
    }
    pub fn session(&self) -> SessionId {
        self.epoch
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn submitted_frames(&self) -> u64 {
        self.submitted_frames
    }
    /// Explicit local owned-exposure consumer route. The caller attests
    /// that this callback is its actual checked native owner submission,
    /// returning the actual accepted route; other runtime owners continue
    /// using submit_frame without a diagnostic publisher.
    pub fn submit_owned_exposure_frame<E>(
        &mut self,
        submit: impl FnOnce(&Preset) -> Result<OwnedGpuRoute, E>,
    ) -> Result<OwnedExposureMetricStamp, FrameError<E>> {
        let mut route = None;
        self.submit_frame(|preset| {
            route = Some(submit(preset)?);
            Ok::<_, E>(())
        })?;
        let route = route.ok_or(FrameError::Protocol(ProtocolError::InvalidResponse))?;
        Ok(OwnedExposureMetricStamp {
            session: self.epoch,
            frame: self.submitted_frames,
            revision: self.revision,
            route,
            _owner: PhantomData,
        })
    }

    /// After the native owner settles its actual calibrated query ledger,
    /// consume the one exact latest-frame stamp. Invalid publication clears
    /// this optional slot, never adopts config or affects actual frame state.
    pub fn publish_owned_exposure_gpu_metrics(
        &mut self,
        stamp: OwnedExposureMetricStamp,
        snapshot: OwnedGpuSnapshot,
    ) -> Result<(), ProtocolError> {
        self.owned_exposure_gpu = None;
        if stamp.session != self.epoch
            || stamp.frame != self.submitted_frames
            || stamp.revision != self.revision
            || snapshot.frame_id != stamp.frame
            || snapshot.revision != stamp.revision
            || snapshot.route != stamp.route
            || !snapshot.is_valid()
        {
            return Err(ProtocolError::InvalidResponse);
        }
        self.owned_exposure_gpu = Some(snapshot);
        Ok(())
    }

    /// Owner-side refusal/teardown only. No transport method mutates this slot.
    pub fn clear_owned_exposure_gpu_metrics(&mut self) {
        self.owned_exposure_gpu = None;
    }

    fn prior_owned_gpu(
        &self,
        snapshot: Option<OwnedGpuSnapshot>,
        read_frame: u64,
    ) -> OwnedGpuObservation {
        let unavailable = |reason| OwnedGpuObservation::Unavailable { reason };
        let Some(snapshot) = snapshot else {
            return unavailable(OwnedGpuUnavailableReason::NoSettledSnapshot);
        };
        if snapshot.frame_id.checked_add(1) != Some(read_frame) {
            return unavailable(OwnedGpuUnavailableReason::PriorFrameMismatch);
        }
        if snapshot.revision != self.revision {
            return unavailable(OwnedGpuUnavailableReason::RevisionChanged);
        }
        OwnedGpuObservation::Settled { snapshot }
    }

    fn prepare(&mut self, job: Job) -> Prepared {
        let mut prepared = Prepared {
            job,
            candidate: None,
            refusal: None,
        };
        let request = &prepared.job.request;
        if request.session().is_some_and(|epoch| epoch != self.epoch) {
            prepared.refusal = Some(ErrorCode::SessionMismatch);
            return prepared;
        }
        let id = request.request_id();
        if self.seen.contains(&id) {
            prepared.refusal = Some(ErrorCode::Replay);
            return prepared;
        }
        if self.seen.len() >= MAX_REQUESTS_PER_SESSION {
            prepared.refusal = Some(ErrorCode::Capacity);
            return prepared;
        }
        // Bound memory; track every admitted ID (reads too), even if later cancelled/conflicted.
        self.seen.insert(id);
        if prepared.job.expired() {
            prepared.refusal = Some(ErrorCode::Timeout);
            return prepared;
        }
        match request.command() {
            Command::ApplyConfig {
                expected_revision,
                config,
            } => {
                if *expected_revision != self.revision {
                    prepared.refusal = Some(ErrorCode::Conflict);
                } else if self.revision == u64::MAX {
                    prepared.refusal = Some(ErrorCode::Capacity);
                } else {
                    prepared.candidate = Some(config.clone());
                }
            }
            Command::ResetEffect {
                expected_revision,
                effect,
            } => {
                if *expected_revision != self.revision {
                    prepared.refusal = Some(ErrorCode::Conflict);
                } else if self.revision == u64::MAX {
                    prepared.refusal = Some(ErrorCode::Capacity);
                } else {
                    let reset = self
                        .config
                        .preset()
                        .reset_effect(*effect, &self.baseline)
                        .map_err(|_| ProtocolError::InvalidConfig)
                        .and_then(|preset| ConfigDocument::from_preset(&preset));
                    match reset {
                        Ok(config) => prepared.candidate = Some(config),
                        Err(_) => prepared.refusal = Some(ErrorCode::InvalidRequest),
                    }
                }
            }
            Command::SavePreset { expected_revision } if *expected_revision != self.revision => {
                prepared.refusal = Some(ErrorCode::Conflict);
            }
            _ => (),
        }
        prepared
    }
    fn answer(&self, prepared: Prepared, reply: Reply) -> Result<(), ProtocolError> {
        let response = Response::new(
            prepared.job.request.request_id(),
            self.epoch,
            self.revision,
            reply,
        )?;
        // Worker may have timed out or disconnected. Never wait for it on the owner thread.
        let _ = prepared.job.reply.try_send(response);
        Ok(())
    }
    /// Process at most one queued command; stage a validated mutation and invoke the actual
    /// owner-submission callback using the candidate or existing config. Only after a successful
    /// submission adopt and increment revision, and ACK its exact frame. All effects remain
    /// unavailable/unapplied in this lab regardless of requested preset intent.
    pub fn submit_frame<E>(
        &mut self,
        submit: impl FnOnce(&Preset) -> Result<(), E>,
    ) -> Result<(), FrameError<E>> {
        // Consume any prior settled diagnostic exactly once at the next
        // attempted owner boundary. Failure cannot preserve stale authority.
        let prior_gpu = self.owned_exposure_gpu.take();
        let frame_id = self
            .submitted_frames
            .checked_add(1)
            .ok_or(FrameError::Capacity)?;
        let mut prepared = self.queue.try_recv().ok().map(|job| self.prepare(job));
        if let Some(p) = &mut prepared
            && p.job.expired()
            && p.refusal.is_none()
        {
            p.refusal = Some(ErrorCode::Timeout);
            p.candidate = None;
        }
        let config = prepared
            .as_ref()
            .and_then(|p| p.candidate.as_ref())
            .unwrap_or(&self.config);
        let started = Instant::now();
        let result = submit(config.preset());
        let cpu_submit_ns = u64::try_from(started.elapsed().as_nanos()).ok();
        if let Err(error) = result {
            if let Some(p) = prepared {
                self.answer(
                    p,
                    Reply::Error {
                        code: ErrorCode::Unavailable,
                    },
                )
                .map_err(FrameError::Protocol)?;
            }
            return Err(FrameError::Submit(error));
        }
        self.submitted_frames = frame_id;
        self.cpu_submit_ns = cpu_submit_ns;
        if let Some(mut p) = prepared {
            if let Some(candidate) = p.candidate.take() {
                // Capacity checked at preparation. The actual owner callback succeeded.
                self.revision += 1;
                self.config = candidate;
                self.published_revision
                    .store(self.revision, Ordering::Release);
            }
            let reply = if let Some(code) = p.refusal {
                Reply::Error { code }
            } else {
                match p.job.request.command() {
                    Command::GetStatus => Reply::Status {
                        scope: RuntimeScope::OwnedHarness,
                        frame_id: Some(frame_id),
                        master_requested: self.config.preset().master_requested(),
                        applied: false,
                    },
                    Command::GetCapabilities => Reply::Capabilities {
                        effects: capability_rows(self.config.preset()),
                    },
                    Command::GetMetrics => Reply::Metrics {
                        frame_id: Some(frame_id),
                        submitted_frames: self.submitted_frames,
                        cpu_submit_ns: self.cpu_submit_ns,
                    },
                    Command::GetOwnedExposureGpuMetricsV1 => Reply::OwnedExposureGpuMetricsV1 {
                        read_frame: frame_id,
                        observation: self.prior_owned_gpu(prior_gpu, frame_id),
                    },
                    Command::GetConfig => Reply::Config {
                        config: self.config.clone(),
                    },
                    Command::ApplyConfig { .. } => Reply::AppliedConfig {
                        frame_id,
                        config: self.config.clone(),
                    },
                    Command::ResetEffect { effect, .. } => Reply::EffectReset {
                        frame_id,
                        effect: *effect,
                        config: self.config.clone(),
                    },
                    // Snapshot only. Manager separately performs a durable local catalogue CAS.
                    Command::SavePreset { .. } => Reply::PresetSnapshot {
                        frame_id,
                        config: self.config.clone(),
                    },
                }
            };
            self.answer(p, reply).map_err(FrameError::Protocol)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
