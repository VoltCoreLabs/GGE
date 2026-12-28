#![cfg(all(windows, target_arch = "x86_64"))]
//! Actual owned overlay presented action -> fixed same-user pipe -> separate
//! actual native G01 RuntimeOwner. No production integration or game claims.
#[path = "owned_overlay_runtime/host.rs"]
mod host;
// Reuse exactly the prior independent checked G01 fixture, not a second fake
// runtime/shader. The other test's failure-only helpers are intentionally unused.
#[allow(
    dead_code,
    reason = "Shared actual G01 native fixture; independent tests use different failure paths"
)]
#[path = "owned_runtime_g01/native.rs"]
mod native;
#[path = "owned_overlay_runtime/peer.rs"]
mod peer;
use gge_core::overlay::*;
use gge_ipc::{
    protocol::{
        self, Availability, Command, ConfigDocument, ErrorCode, Reply, Request, Response,
        RuntimeScope, SessionId,
    },
    transport::{self, TransportError},
};
use gge_presets::{EffectId, ToneMapping};
use host::Host;
use native::{Observation, Route as NativeRoute};
use peer::Peer;
use std::{
    io::Write,
    num::NonZeroU64,
    time::{Duration, Instant},
};

fn n(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}
struct Requests(u64);
impl Requests {
    fn next(&mut self) -> NonZeroU64 {
        self.0 = self.0.checked_add(1).unwrap();
        n(self.0)
    }
    fn read(
        &mut self,
        peer: &mut Peer,
        session: Option<SessionId>,
        command: Command,
    ) -> (Response, Vec<Observation>) {
        let id = self.next();
        let req = Request::new(id.get(), session, command).unwrap();
        let result = peer.exchange(req);
        assert_eq!(result.0.request_id(), id.get());
        assert_eq!(result.0.session(), peer.session);
        result
    }
}
#[derive(Clone)]
struct Observed {
    snapshot: RuntimeSnapshot,
    config: ConfigDocument,
}
fn runtime_epoch(session: SessionId) -> RuntimeEpoch {
    RuntimeEpoch::new(session.as_bytes()).unwrap()
}
fn typed_status(response: &Response, frames: &[Observation]) -> RuntimeSnapshot {
    let Reply::Status {
        scope: RuntimeScope::OwnedHarness,
        frame_id: Some(frame),
        master_requested,
        applied: false,
    } = response.reply()
    else {
        panic!("real owned status {:?}", response.reply());
    };
    assert!(frames.iter().any(|f| f.frame == *frame
        && f.revision == response.runtime_revision()
        && f.master == *master_requested
        && f.session == response.session()));
    RuntimeSnapshot {
        epoch: runtime_epoch(response.session()),
        revision: response.runtime_revision(),
        frame: Some(n(*frame)),
        master_requested: *master_requested,
    }
}
fn observe(requests: &mut Requests, peer: &mut Peer) -> Observed {
    let sid = Some(peer.session);
    let (status, frames) = requests.read(peer, sid, Command::GetStatus);
    let snapshot = typed_status(&status, &frames);
    let (config, _) = requests.read(peer, sid, Command::GetConfig);
    let (caps, _) = requests.read(peer, sid, Command::GetCapabilities);
    assert_eq!(config.runtime_revision(), snapshot.revision);
    assert_eq!(caps.runtime_revision(), snapshot.revision);
    let Reply::Config { config } = config.reply() else {
        panic!("actual config receipt");
    };
    let Reply::Capabilities { effects } = caps.reply() else {
        panic!("actual capability receipt");
    };
    assert_eq!(
        config.preset().master_requested(),
        snapshot.master_requested
    );
    assert_eq!(*effects, protocol::capability_rows(config.preset()));
    assert_eq!(effects.len(), 11);
    assert!(
        effects
            .iter()
            .all(|e| e.availability == Availability::Unavailable && !e.applied)
    );
    let g01 = effects.iter().find(|e| e.effect == EffectId::G01).unwrap();
    assert!(
        g01.requested,
        "post explicitly requested in controlled source profile"
    );
    assert_eq!(
        g01.effective, snapshot.master_requested,
        "actual lab request/effective intent, not applied"
    );
    Observed {
        snapshot,
        config: config.clone(),
    }
}
fn refresh(
    policy: &mut Overlay,
    token: CaptureToken,
    requests: &mut Requests,
    peer: &mut Peer,
) -> Observed {
    let ticket = policy.begin_observation(token).unwrap();
    assert_eq!(ticket.link().epoch(), runtime_epoch(peer.session));
    let observed = observe(requests, peer);
    assert_eq!(
        policy.settle_observation(ticket, Some(observed.snapshot)),
        ObservationResult::Adopted
    );
    observed
}
fn with_master(config: &ConfigDocument, master: bool) -> ConfigDocument {
    let mut json: serde_json::Value = serde_json::from_str(config.as_json()).unwrap();
    json["master_enabled"] = serde_json::json!(master);
    ConfigDocument::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
}
fn seed_auto_off(config: &ConfigDocument) -> ConfigDocument {
    let mut json: serde_json::Value = serde_json::from_str(config.as_json()).unwrap();
    json["master_enabled"] = serde_json::json!(false);
    json["effects"]["post"]["enabled"] = serde_json::json!(true);
    json["effects"]["post"]["tone_mapping"] = serde_json::json!(ToneMapping::Auto);
    ConfigDocument::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
}
fn apply(expected_revision: u64, config: &ConfigDocument) -> Command {
    Command::ApplyConfig {
        expected_revision,
        config: config.clone(),
    }
}
// No disk, network authority, generic command, or optimistic mutation. A
// displayed binding must relate to the exact full coherent typed observed
// configuration. The pure state then admits only the current Presented view.
fn admit_toggle(
    policy: &mut Overlay,
    binding: ActionBinding,
    observed: &Observed,
    id: NonZeroU64,
) -> Result<(RequestTicket, Request, ConfigDocument), RequestError> {
    if binding.snapshot() != observed.snapshot
        || observed.config.preset().master_requested() != observed.snapshot.master_requested
    {
        return Err(RequestError::StaleView);
    }
    if binding.focus() != Focus::Master {
        return Err(RequestError::ControlMismatch);
    }
    let candidate = with_master(&observed.config, !observed.snapshot.master_requested);
    let ticket = policy.begin_request(binding, id, IntentControl::Master)?;
    let session = SessionId::from_bytes(ticket.epoch().as_bytes()).unwrap();
    let request = Request::new(
        id.get(),
        Some(session),
        apply(ticket.expected_revision(), &candidate),
    )
    .unwrap();
    Ok((ticket, request, candidate))
}
fn native_ack(
    response: &Response,
    frames: &[Observation],
    expected_config: &ConfigDocument,
    revision: u64,
    route: NativeRoute,
) -> Observation {
    let Reply::AppliedConfig { frame_id, config } = response.reply() else {
        panic!("actual owned boundary expected: {:?}", response.reply());
    };
    assert_eq!(config, expected_config);
    assert_eq!(response.runtime_revision(), revision);
    let actual = frames
        .iter()
        .find(|f| f.frame == *frame_id && f.revision == revision)
        .copied()
        .expect("returned ACK must name an actual independent native owner boundary");
    assert_eq!(actual.session, response.session());
    assert_eq!(actual.route, route);
    assert_eq!(actual.master, config.preset().master_requested());
    assert_eq!(
        (actual.dispatches, actual.draws),
        if route == NativeRoute::Off {
            (0, 0)
        } else {
            (2, 2)
        }
    );
    actual
}
fn ack(
    ticket: RequestTicket,
    response: &Response,
    frames: &[Observation],
    config: &ConfigDocument,
    route: NativeRoute,
) -> Ack {
    assert_eq!(response.request_id(), ticket.request_id().get());
    assert_eq!(runtime_epoch(response.session()), ticket.epoch());
    let actual = native_ack(
        response,
        frames,
        config,
        ticket.expected_revision() + 1,
        route,
    );
    Ack {
        epoch: ticket.epoch(),
        request_id: ticket.request_id(),
        revision: actual.revision,
        frame: n(actual.frame),
        control: ticket.control(),
        master_requested: actual.master,
    }
}
fn presented_binding(plan: Option<RenderPlan>, snapshot: RuntimeSnapshot) -> ActionBinding {
    let plan = plan.expect("actual presented owned overlay");
    assert_eq!(plan.runtime, RuntimeView::Observed(snapshot));
    assert!(!plan.pending);
    let binding = plan
        .action_binding
        .expect("actual presented current observation");
    assert_eq!(
        (binding.focus(), binding.snapshot()),
        (Focus::Master, snapshot)
    );
    binding
}
fn actual_activation(host: &Host, policy: &mut Overlay, binding: ActionBinding) -> ActionBinding {
    let activation = host.activate(policy);
    assert_eq!(activation.focus, Focus::Master);
    assert_eq!(activation.binding, Some(binding));
    binding
}

#[test]
fn actual_owned_overlay_presented_master_intent_to_g01_native_boundary() {
    let start = Instant::now();
    let mut requests = Requests(0);
    let mut peer = Peer::start();
    let sid = Some(peer.session);
    // Seed explicit validated v2 Auto+post while master stays OFF. Independent
    // exact runtime control, not a fabricated overlay observation.
    let (hello, frames) = requests.read(&mut peer, None, Command::GetStatus);
    let initial = typed_status(&hello, &frames);
    assert_eq!((initial.revision, initial.master_requested), (0, false));
    let (base, _) = requests.read(&mut peer, sid, Command::GetConfig);
    let Reply::Config { config } = base.reply() else {
        panic!("actual initial config");
    };
    let source = seed_auto_off(config);
    let (response, frames) = requests.read(&mut peer, sid, apply(0, &source));
    native_ack(&response, &frames, &source, 1, NativeRoute::Off);

    let (mut host, mut policy) = Host::new();
    let epoch = host.epoch();
    assert!(host.draw(&mut policy, 1).0.is_none());
    let token = host.acquire(&mut policy);
    let (unknown, unknown_label) = host.draw(&mut policy, 2);
    let unknown = unknown.unwrap();
    assert_eq!(unknown.runtime, RuntimeView::Unavailable);
    assert_eq!(unknown.focus, Focus::Master);
    host.assert_master_label(&unknown_label, b"N/A");
    assert!(unknown.action_binding.is_none());
    assert!(host.activate(&mut policy).binding.is_none());
    let link = RuntimeLink::new(1, runtime_epoch(peer.session)).unwrap();
    assert_eq!(
        policy.runtime_connected(epoch, link),
        Some(LifecycleActions::default())
    );
    let old = refresh(&mut policy, token, &mut requests, &mut peer);
    assert_eq!(old.config, source);
    let (plan, off_label) = host.draw(&mut policy, 3);
    let old_plan = plan.unwrap();
    let binding = presented_binding(Some(old_plan), old.snapshot);
    host.assert_master_label(&off_label, b"OFF");
    assert_ne!(
        off_label, unknown_label,
        "actual requested OFF glyphs differ from unavailable"
    );
    let binding = actual_activation(&host, &mut policy, binding);
    // Coherent newer real observation retires the old presented binding even
    // when the configuration revision did not change. No IPC mutation issued.
    let current = refresh(&mut policy, token, &mut requests, &mut peer);
    assert_eq!(current.config, source);
    assert!(current.snapshot.frame > old.snapshot.frame);
    let before = peer.last;
    assert!(matches!(
        admit_toggle(&mut policy, binding, &old, requests.next()),
        Err(RequestError::StaleView)
    ));
    assert_eq!(peer.last, before);
    // Actual locally posted primary event against stale native Presented
    // coordinates cannot retarget the now newer authoritative view.
    let stale_click = host.pointer_click(&mut policy, &old_plan, [20, 70]);
    assert!(stale_click.activation.is_none() && stale_click.actions.capture.is_none());
    let (plan, _) = host.draw(&mut policy, 4);
    let plan = plan.unwrap();
    // Native row edge/gap, signed outside coordinate, drag out and back,
    // duplicate down, and a real local leave cannot issue a mutation.
    for point in [[20, 84], [-1, 70], [348, 70]] {
        let refused = host.pointer_click(&mut policy, &plan, point);
        assert!(refused.activation.is_none() && refused.actions.capture.is_none());
    }
    assert_eq!(
        host.pointer_primary(&mut policy, &plan, [20, 70], true)
            .route,
        Route::Overlay
    );
    assert_eq!(
        host.pointer_motion(&mut policy, &plan, [20, 84]),
        Route::Overlay
    );
    assert_eq!(
        host.pointer_motion(&mut policy, &plan, [20, 70]),
        Route::Overlay
    );
    assert!(
        host.pointer_primary(&mut policy, &plan, [20, 70], false)
            .activation
            .is_none()
    );
    host.pointer_primary(&mut policy, &plan, [20, 70], true);
    host.pointer_primary(&mut policy, &plan, [20, 70], true);
    assert!(
        host.pointer_primary(&mut policy, &plan, [20, 70], false)
            .activation
            .is_none()
    );
    host.pointer_primary(&mut policy, &plan, [20, 70], true);
    host.pointer_leave(&mut policy);
    assert!(
        host.pointer_primary(&mut policy, &plan, [20, 70], false)
            .activation
            .is_none()
    );
    // Actual local focus navigation away/back restores the same visible
    // control fields but not the old semantic press.
    host.pointer_primary(&mut policy, &plan, [20, 70], true);
    host.focus_aba(&mut policy);
    assert!(
        host.pointer_primary(&mut policy, &plan, [20, 70], false)
            .activation
            .is_none()
    );
    assert_eq!(peer.last, before);
    let (plan, _) = host.draw(&mut policy, 5);
    let plan = plan.unwrap();
    let binding = presented_binding(Some(plan), current.snapshot);
    // Genuine locally posted mouse click now uses the same exact action
    // binding as keyboard activation, without a new runtime protocol.
    let decision = host.pointer_click(&mut policy, &plan, [20, 70]);
    assert_eq!(
        decision.activation,
        Some(Activation {
            focus: Focus::Master,
            binding: Some(binding)
        })
    );
    assert_eq!(decision.actions, LifecycleActions::default());
    let (ticket, request, on) =
        admit_toggle(&mut policy, binding, &current, requests.next()).unwrap();
    let (pending, _) = host.draw(&mut policy, 6);
    let pending = pending.unwrap();
    assert!(pending.pending);
    let pending_click = host.pointer_click(&mut policy, &pending, [20, 70]);
    assert!(pending_click.activation.is_none() && pending_click.actions.capture.is_none());
    // Pending may preserve the displayed source binding; it is not permission
    // for a second request. Execute a real second local activation and prove
    // policy refuses Busy before transport, while the first is still pending.
    let pending_binding = pending
        .action_binding
        .expect("displayed source while pending");
    assert_eq!(pending_binding, binding);
    assert_eq!(pending.runtime, RuntimeView::Observed(current.snapshot));
    let pending_binding = actual_activation(&host, &mut policy, pending_binding);
    assert!(matches!(
        admit_toggle(&mut policy, pending_binding, &current, requests.next()),
        Err(RequestError::Busy)
    ));
    let (response, frames) = peer.exchange(request);
    let accepted = ack(ticket, &response, &frames, &on, NativeRoute::Cold);
    assert_eq!(
        policy.settle_request(ticket, Settlement::Acknowledged(accepted)),
        SettlementResult::Adopted
    );
    let active = refresh(&mut policy, token, &mut requests, &mut peer);
    assert_eq!(active.config, on);
    assert_eq!(active.snapshot.revision, 2);
    assert!(active.snapshot.master_requested);
    assert_eq!(peer.last.route, NativeRoute::Warm);
    let (plan, on_label) = host.draw(&mut policy, 7);
    host.assert_master_label(&on_label, b"ON ");
    assert_ne!(on_label, unknown_label);
    assert_ne!(
        on_label, off_label,
        "actual requested ON glyphs differ from OFF"
    );
    assert_eq!(plan.as_ref().unwrap().last_ack, Some(accepted));
    let binding = presented_binding(plan, active.snapshot);

    // Actual competing owner revision while the prior view is still visible.
    let off = with_master(&active.config, false);
    let (response, frames) = requests.read(&mut peer, sid, apply(2, &off));
    native_ack(&response, &frames, &off, 3, NativeRoute::Off);
    let binding = actual_activation(&host, &mut policy, binding);
    let (stale, request, _) = admit_toggle(&mut policy, binding, &active, requests.next()).unwrap();
    let (conflict, frames) = peer.exchange(request);
    assert_eq!(
        (conflict.request_id(), conflict.runtime_revision()),
        (stale.request_id().get(), 3)
    );
    assert_eq!(
        conflict.reply(),
        &Reply::Error {
            code: ErrorCode::Conflict
        }
    );
    assert!(
        frames
            .iter()
            .all(|f| f.revision == 3 && f.route == NativeRoute::Off)
    );
    assert_eq!(
        policy.settle_request(stale, Settlement::Conflict),
        SettlementResult::Reconcile
    );
    let (unknown, _) = host.draw(&mut policy, 8);
    assert_eq!(unknown.unwrap().runtime, RuntimeView::Unavailable);
    let current = refresh(&mut policy, token, &mut requests, &mut peer);
    assert_eq!((current.snapshot.revision, &current.config), (3, &off));
    let (plan, _) = host.draw(&mut policy, 9);
    let binding = actual_activation(
        &host,
        &mut policy,
        presented_binding(plan, current.snapshot),
    );

    // Real IPC deadline with the live separate owner paused: no fabricated
    // result and no asynchronous optimistic commit in overlay. After it has
    // settled, resume actual owner submissions and reconcile authoritative CAS.
    let (timed, request, _) =
        admit_toggle(&mut policy, binding, &current, requests.next()).unwrap();
    let before = peer.last;
    let timeout = peer.paused(request);
    match timeout {
        Ok(reply) => {
            assert_eq!(reply.request_id(), timed.request_id().get());
            assert_eq!(reply.runtime_revision(), 3);
            assert!(matches!(
                reply.reply(),
                Reply::Error {
                    code: ErrorCode::Timeout | ErrorCode::Uncertain
                }
            ));
        }
        Err(TransportError::Uncertain) => {}
        other => panic!("actual paused mutation settlement {other:?}"),
    }
    assert_eq!(peer.last, before);
    assert_eq!(
        policy.settle_request(timed, Settlement::Uncertain),
        SettlementResult::Reconcile
    );
    let (unknown, _) = host.draw(&mut policy, 10);
    assert_eq!(unknown.unwrap().runtime, RuntimeView::Unavailable);
    let current = refresh(&mut policy, token, &mut requests, &mut peer);
    assert_eq!((current.snapshot.revision, &current.config), (3, &off));
    let (plan, _) = host.draw(&mut policy, 11);
    let binding = actual_activation(
        &host,
        &mut policy,
        presented_binding(plan, current.snapshot),
    );

    // A real late ACK has arrived from a genuine native boundary. Disconnect
    // and release the actual owned capture before delivering it to policy.
    let (late, request, on) =
        admit_toggle(&mut policy, binding, &current, requests.next()).unwrap();
    let (response, frames) = peer.exchange(request);
    let actual = ack(late, &response, &frames, &on, NativeRoute::Cold);
    assert_eq!(actual.revision, 4);
    peer.stop();
    let disconnected = Request::new(requests.next().get(), sid, Command::GetStatus).unwrap();
    let result = std::thread::spawn(move || transport::request(&disconnected))
        .join()
        .unwrap();
    assert!(matches!(
        result,
        Err(TransportError::Unavailable | TransportError::Timeout)
    ));
    let actions = policy.runtime_disconnected(epoch, link).unwrap();
    host.released(actions, token);
    assert_eq!(
        policy.settle_request(late, Settlement::Acknowledged(actual)),
        SettlementResult::Stale
    );
    assert!(host.draw(&mut policy, 12).0.is_none());
    let retry = host.acquire(&mut policy);
    assert_ne!(retry, token);
    let (unknown, _) = host.draw(&mut policy, 13);
    let unknown = unknown.unwrap();
    assert_eq!(unknown.runtime, RuntimeView::Unavailable);
    assert!(unknown.action_binding.is_none() && unknown.last_ack.is_none());
    assert!(host.activate(&mut policy).binding.is_none());
    // Unfocused Close click first selects only; no fabricated release,
    // then a new real Presented view enables exact focused Close even
    // while runtime stays unavailable.
    // The existing unavailable keyboard activation was an input edge;
    // take a fresh actual Presented view before a new pointer gesture.
    let (choice_plan, _) = host.draw(&mut policy, 14);
    let choice_plan = choice_plan.unwrap();
    assert_eq!(choice_plan.runtime, RuntimeView::Unavailable);
    let selected = host.pointer_click(&mut policy, &choice_plan, [20, 150]);
    assert!(selected.activation.is_none() && selected.actions.capture.is_none());
    let (close_plan, _) = host.draw(&mut policy, 15);
    let close_plan = close_plan.unwrap();
    assert_eq!(close_plan.focus, Focus::Close);
    let closed = host.pointer_click(&mut policy, &close_plan, [20, 150]);
    assert!(closed.activation.is_none());
    host.released(closed.actions, retry);
    assert!(host.draw(&mut policy, 16).0.is_none());
    assert!(
        start.elapsed() < Duration::from_secs(120),
        "cooperative bound, not a native API latency promise"
    );
    let mut output = std::io::stdout().lock();
    output.write_all(b"OWNED_OVERLAY_RUNTIME_OK actual_present+same_user+separate_WARP_G01 exact_ACK=1 conflict=1 timeout=1 late_disconnect=1 applied=false scope=owned_lab\n").unwrap();
    output.write_all(b"OWNED_OVERLAY_POINTER_OK local_host_messages=true actual_mouse_master_ack=1 stale_gap_drag_repeat_leave_aba_pending_refused=true actual_close_focus_restore=1 applied=false scope=owned_lab\n").unwrap();
    output.flush().unwrap();
}
