//! Explicit single-worker local endpoint adapter; no discovery, polling,
//! optimistic intent, unbounded requests or game/publisher identity claims.
use gge_core::overlay::{
    Ack, Activation, CaptureToken, Focus, HostEpoch, IntentControl, LifecycleActions,
    ObservationResult, ObservationTicket, Overlay, RequestSequence, RequestTicket, RuntimeEpoch,
    RuntimeLink, RuntimeSnapshot, Settlement, SettlementResult,
};
use gge_ipc::{
    protocol::{self, Command, ConfigDocument, Reply, Request, Response, RuntimeScope, SessionId},
    transport,
};
use gge_presets::parameter_edit::{Setting, Value};
use std::{
    collections::hash_map::RandomState,
    hash::BuildHasher,
    num::NonZeroU64,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::{self, JoinHandle},
};

#[derive(Clone)]
struct Observed {
    snapshot: RuntimeSnapshot,
    config: ConfigDocument,
}

fn epoch(session: SessionId) -> Option<RuntimeEpoch> {
    RuntimeEpoch::new(session.as_bytes())
}
fn status(response: &Response) -> Option<RuntimeSnapshot> {
    let Reply::Status {
        scope: RuntimeScope::OwnedHarness,
        frame_id: Some(frame),
        master_requested,
        applied: false,
    } = response.reply()
    else {
        return None;
    };
    let frame = NonZeroU64::new(*frame)?;
    (response.runtime_revision() <= frame.get()).then_some(RuntimeSnapshot {
        epoch: epoch(response.session())?,
        revision: response.runtime_revision(),
        frame: Some(frame),
        master_requested: *master_requested,
    })
}

fn exchange(stop: &AtomicBool, request: &Request) -> Option<Response> {
    if stop.load(Ordering::Acquire) {
        return None;
    }
    let response = transport::request(request).ok()?;
    protocol::validate_response(request, &response).ok()?;
    Some(response)
}
fn observe(stop: &AtomicBool, requests: &[Request; 3]) -> Option<Observed> {
    let response = exchange(stop, &requests[0])?;
    let snapshot = status(&response)?;
    let config_response = exchange(stop, &requests[1])?;
    let capabilities = exchange(stop, &requests[2])?;
    if config_response.session() != response.session()
        || capabilities.session() != response.session()
        || config_response.runtime_revision() != snapshot.revision
        || capabilities.runtime_revision() != snapshot.revision
    {
        return None;
    }
    let Reply::Config { config } = config_response.reply() else {
        return None;
    };
    let Reply::Capabilities { effects } = capabilities.reply() else {
        return None;
    };
    if config.preset().master_requested() != snapshot.master_requested
        || *effects != protocol::capability_rows(config.preset())
    {
        return None;
    }
    Some(Observed {
        snapshot,
        config: config.clone(),
    })
}

enum Work {
    Hello(Request),
    Read(Box<[Request; 3]>),
    Apply(Request),
}
enum Done {
    Hello(Option<SessionId>),
    Read(Option<Observed>),
    Apply(Option<Response>),
}
struct Worker {
    tx: Option<SyncSender<Work>>,
    rx: Receiver<Done>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}
impl Worker {
    fn new() -> Result<Self, String> {
        let (tx, requests) = mpsc::sync_channel::<Work>(1);
        let (results, rx) = mpsc::sync_channel::<Done>(1);
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let join = thread::Builder::new()
            .name("gge-owned-overlay-ipc".into())
            .spawn(move || {
                while let Ok(work) = requests.recv() {
                    if stopping.load(Ordering::Acquire) {
                        break;
                    }
                    let done = match work {
                        Work::Hello(request) => {
                            Done::Hello(exchange(&stopping, &request).and_then(|response| {
                                status(&response)?;
                                Some(response.session())
                            }))
                        }
                        Work::Read(requests) => Done::Read(observe(&stopping, &requests)),
                        Work::Apply(request) => Done::Apply(exchange(&stopping, &request)),
                    };
                    if results.try_send(done).is_err() {
                        break;
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            tx: Some(tx),
            rx,
            stop,
            join: Some(join),
        })
    }

    fn send(&self, work: Work) -> Result<(), String> {
        self.tx
            .as_ref()
            .ok_or("worker stopped")?
            .try_send(work)
            .map_err(|_| "owned endpoint worker unavailable".to_owned())
    }
    fn receive(&self) -> Result<Option<Done>, String> {
        match self.rx.try_recv() {
            Ok(done) => Ok(Some(done)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err("owned endpoint worker stopped".into()),
        }
    }
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        drop(self.tx.take());
        // Existing transport owns finite transaction/cancel deadlines.
        // Stop refuses future admission checks; an already admitted call can
        // settle. Join before native teardown; never adopt its retired result.
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
    }
}

enum Pending {
    Hello(CaptureToken),
    Read(ObservationTicket),
    Apply {
        ticket: RequestTicket,
        candidate: Box<ConfigDocument>,
    },
}

pub(super) struct Bridge {
    worker: Worker,
    pending: Option<Pending>,
    link: Option<RuntimeLink>,
    link_generation: u64,
    request_ids: RequestSequence,
    observed: Option<Observed>,
    refused: bool,
}
impl Bridge {
    pub(super) fn new() -> Result<Self, String> {
        Ok(Self {
            worker: Worker::new()?,
            pending: None,
            link: None,
            link_generation: 0,
            // The same peer can outlive this preview process. Start at a
            // randomized half-range seed instead of replaying IDs from 1.
            // RandomState is not authentication; collisions remain refused.
            request_ids: RequestSequence::from_seed(
                RandomState::new().hash_one("gge-owned-overlay-preview"),
            ),
            observed: None,
            refused: false,
        })
    }

    fn next_id(&mut self) -> Result<NonZeroU64, String> {
        self.request_ids
            .advance()
            .ok_or("request IDs exhausted".into())
    }
    fn request(&mut self, session: Option<SessionId>, command: Command) -> Result<Request, String> {
        Request::new(self.next_id()?.get(), session, command)
            .map_err(|_| "closed request refused".into())
    }
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn caption(&self) -> &'static str {
        if self.busy() {
            "Local endpoint request pending"
        } else if self.refused {
            "Local endpoint request not confirmed; open and read explicitly"
        } else if self.observed.is_some() {
            "Local owned intent observed"
        } else {
            "No current local intent; F9 reads the explicit peer"
        }
    }
    pub(super) fn retire_view(&mut self) {
        self.observed = None;
    }

    /// Called only on an explicit F9 edge of this actual current capture.
    /// The initial hello does not adopt anything until its native result
    /// returns to the same still-current capture.
    pub(super) fn read(&mut self, policy: &mut Overlay, token: CaptureToken) -> Result<(), String> {
        if self.busy() {
            return Ok(());
        }
        self.refused = false;
        self.retire_view();
        if let Some(link) = self.link {
            self.begin_read(policy, token, link)?;
        } else {
            let req = self.request(None, Command::GetStatus)?;
            self.worker.send(Work::Hello(req))?;
            self.pending = Some(Pending::Hello(token));
        }
        Ok(())
    }
    fn begin_read(
        &mut self,
        policy: &mut Overlay,
        token: CaptureToken,
        link: RuntimeLink,
    ) -> Result<(), String> {
        let session =
            SessionId::from_bytes(link.epoch().as_bytes()).map_err(|_| "invalid endpoint epoch")?;
        let requests = [
            self.request(Some(session), Command::GetStatus)?,
            self.request(Some(session), Command::GetConfig)?,
            self.request(Some(session), Command::GetCapabilities)?,
        ];
        let ticket = policy
            .begin_observation(token)
            .map_err(|_| "current captured read refused")?;
        if ticket.link() != link {
            return Err("wrong local observation link".into());
        }
        self.worker.send(Work::Read(Box::new(requests)))?;
        self.pending = Some(Pending::Read(ticket));
        Ok(())
    }

    /// No generic command entry point. Master is the only mutable control.
    pub(super) fn activate(
        &mut self,
        policy: &mut Overlay,
        activation: Activation,
    ) -> Result<(), String> {
        if self.busy() || activation.focus != Focus::Master {
            return Ok(());
        }
        let Some(binding) = activation.binding else {
            return Ok(());
        };
        let Some(observed) = self.observed.as_ref() else {
            return Ok(());
        };
        if binding.snapshot() != observed.snapshot
            || observed.config.preset().master_requested() != observed.snapshot.master_requested
        {
            return Ok(());
        }
        let preset = observed
            .config
            .preset()
            .with_setting(
                Setting::Master,
                Value::Bool(!observed.snapshot.master_requested),
            )
            .map_err(|_| "Master intent refused")?;
        let candidate =
            ConfigDocument::from_preset(&preset).map_err(|_| "Master config refused")?;
        let id = self.next_id()?;
        let Ok(ticket) = policy.begin_request(binding, id, IntentControl::Master) else {
            return Ok(());
        };
        let session = SessionId::from_bytes(ticket.epoch().as_bytes())
            .map_err(|_| "invalid endpoint epoch")?;
        let request = Request::new(
            id.get(),
            Some(session),
            Command::ApplyConfig {
                expected_revision: ticket.expected_revision(),
                config: candidate.clone(),
            },
        )
        .map_err(|_| "Master request refused")?;
        self.worker.send(Work::Apply(request))?;
        self.pending = Some(Pending::Apply {
            ticket,
            candidate: Box::new(candidate),
        });
        Ok(())
    }

    fn disconnect(&mut self, policy: &mut Overlay, host: HostEpoch) -> Option<LifecycleActions> {
        self.refused = true;
        self.retire_view();
        self.link
            .take()
            .and_then(|link| policy.runtime_disconnected(host, link))
    }

    /// Consume actual worker completion once. Old capture tickets stay
    /// outstanding until settlement; they cannot adopt a new capture.
    pub(super) fn poll(
        &mut self,
        policy: &mut Overlay,
        host: HostEpoch,
        capture: Option<CaptureToken>,
    ) -> Result<(bool, Option<LifecycleActions>), String> {
        let Some(done) = self.worker.receive()? else {
            return Ok((false, None));
        };
        let pending = self.pending.take().ok_or("unbound endpoint completion")?;
        let actions = match (pending, done) {
            (Pending::Hello(token), Done::Hello(session)) => {
                if capture != Some(token) {
                    None
                } else if let Some(session) = session {
                    self.link_generation = self
                        .link_generation
                        .checked_add(1)
                        .ok_or("link generation exhausted")?;
                    let observed_epoch = epoch(session).ok_or("invalid endpoint epoch")?;
                    let link = RuntimeLink::new(self.link_generation, observed_epoch)
                        .ok_or("invalid endpoint link")?;
                    let lifecycle = policy
                        .runtime_connected(host, link)
                        .ok_or("endpoint link refused")?;
                    if lifecycle.capture.is_some() || lifecycle.reset_owned_input.is_some() {
                        return Err("unexpected new-link lifecycle".into());
                    }
                    self.link = Some(link);
                    self.begin_read(policy, token, link)?;
                    None
                } else {
                    self.refused = true;
                    None
                }
            }
            (Pending::Read(ticket), Done::Read(observed)) => {
                let result = policy
                    .settle_observation(ticket, observed.as_ref().map(|value| value.snapshot));
                match result {
                    ObservationResult::Adopted => {
                        self.observed = observed;
                        None
                    }
                    ObservationResult::Reconcile => self.disconnect(policy, host),
                    ObservationResult::Stale => {
                        self.retire_view();
                        None
                    }
                }
            }
            (Pending::Apply { ticket, candidate }, Done::Apply(response)) => {
                let accepted = response.as_ref().and_then(|response| {
                    let Reply::AppliedConfig { frame_id, config } = response.reply() else {
                        return None;
                    };
                    let frame = NonZeroU64::new(*frame_id)?;
                    let revision = ticket.expected_revision().checked_add(1)?;
                    if response.request_id() != ticket.request_id().get()
                        || epoch(response.session()) != Some(ticket.epoch())
                        || response.runtime_revision() != revision
                        || config.as_json() != candidate.as_json()
                    {
                        return None;
                    }
                    Some(Ack {
                        epoch: ticket.epoch(),
                        request_id: ticket.request_id(),
                        revision,
                        frame,
                        control: IntentControl::Master,
                        master_requested: candidate.preset().master_requested(),
                    })
                });
                let result = policy.settle_request(
                    ticket,
                    accepted.map_or(Settlement::Uncertain, Settlement::Acknowledged),
                );
                match (result, accepted) {
                    (SettlementResult::Adopted, Some(ack)) => {
                        self.observed = Some(Observed {
                            snapshot: RuntimeSnapshot {
                                epoch: ack.epoch,
                                revision: ack.revision,
                                frame: Some(ack.frame),
                                master_requested: ack.master_requested,
                            },
                            config: *candidate,
                        });
                        None
                    }
                    (SettlementResult::Reconcile, _) => self.disconnect(policy, host),
                    _ => {
                        self.retire_view();
                        None
                    }
                }
            }
            _ => return Err("wrong endpoint completion kind".into()),
        };
        Ok((true, actions))
    }
    pub(super) fn stop(&mut self) {
        self.worker.stop();
    }
}
