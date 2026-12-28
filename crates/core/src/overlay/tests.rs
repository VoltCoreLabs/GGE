use super::*;

fn key(code: u8) -> KeyCode {
    KeyCode::new(code).unwrap()
}
fn host(value: u64) -> HostEpoch {
    HostEpoch::new(value).unwrap()
}
fn id(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}
fn session(value: u8) -> RuntimeEpoch {
    RuntimeEpoch::new([value; 16]).unwrap()
}
fn link(generation: u64, epoch: RuntimeEpoch) -> RuntimeLink {
    RuntimeLink::new(generation, epoch).unwrap()
}
fn metrics(dpi: u16) -> Layout {
    Layout::new(1920, 1080, dpi).unwrap()
}
fn model() -> Overlay {
    // Deliberately test-only explicit binding, no shipped platform default.
    Overlay::new(Binding::new(key(1), key(2), key(3), key(4), key(5)).unwrap())
}
fn bind(overlay: &mut Overlay, epoch: HostEpoch) {
    assert_eq!(
        overlay.bind_host(epoch, metrics(96), true),
        Some(LifecycleActions::default())
    );
}
fn down(overlay: &mut Overlay, epoch: HostEpoch, code: u8) -> InputDecision {
    overlay.key(epoch, key(code), KeyEvent::Down { repeated: false })
}
fn repeat(overlay: &mut Overlay, epoch: HostEpoch, code: u8) -> InputDecision {
    overlay.key(epoch, key(code), KeyEvent::Down { repeated: true })
}
fn up(overlay: &mut Overlay, epoch: HostEpoch, code: u8) -> Route {
    overlay.key(epoch, key(code), KeyEvent::Up).route
}
fn tap(overlay: &mut Overlay, epoch: HostEpoch, code: u8) -> InputDecision {
    let decision = down(overlay, epoch, code);
    assert_eq!(up(overlay, epoch, code), decision.route);
    decision
}
fn acquire(overlay: &mut Overlay, epoch: HostEpoch) -> CaptureToken {
    let decision = tap(overlay, epoch, 1);
    assert_eq!(decision.route, Route::Overlay);
    let Some(CaptureAction::Acquire(token)) = decision.actions.capture else {
        panic!("expected acquisition request, not a confirmed capture")
    };
    assert_eq!(token.host(), epoch);
    token
}
fn open(overlay: &mut Overlay, epoch: HostEpoch) -> CaptureToken {
    let token = acquire(overlay, epoch);
    assert_eq!(
        overlay.capture_confirmed(token, true),
        LifecycleActions::default()
    );
    token
}
fn release(token: CaptureToken, restore_focus: bool) -> CaptureAction {
    CaptureAction::Release {
        token,
        restore_focus,
    }
}
fn snapshot(
    epoch: RuntimeEpoch,
    revision: u64,
    frame: Option<u64>,
    master_requested: bool,
) -> RuntimeSnapshot {
    RuntimeSnapshot {
        epoch,
        revision,
        frame: frame.map(id),
        master_requested,
    }
}
fn read(
    overlay: &mut Overlay,
    token: CaptureToken,
    snapshot: RuntimeSnapshot,
) -> ObservationResult {
    let ticket = overlay.begin_observation(token).unwrap();
    overlay.settle_observation(ticket, Some(snapshot))
}
fn connect(overlay: &mut Overlay, token: CaptureToken, runtime: RuntimeEpoch, rev: u64) {
    assert_eq!(
        overlay.runtime_connected(token.host(), link(1, runtime)),
        Some(LifecycleActions::default())
    );
    assert_eq!(
        read(
            overlay,
            token,
            snapshot(runtime, rev, Some(10.max(rev)), true)
        ),
        ObservationResult::Adopted
    );
}
fn next_plan(overlay: &mut Overlay, epoch: HostEpoch) -> RenderPlan {
    let frame = overlay.last_frame.map_or(1, |last| last.get() + 1);
    overlay.plan_frame(epoch, id(frame)).unwrap()
}
fn present(overlay: &mut Overlay, epoch: HostEpoch, control: IntentControl) -> ActionBinding {
    let focus = match control {
        IntentControl::Master => Focus::Master,
        IntentControl::Preset => Focus::Preset,
        IntentControl::Effect => Focus::Effects,
    };
    while overlay.focus != focus {
        tap(overlay, epoch, 3);
    }
    let view = next_plan(overlay, epoch);
    let binding = view.action_binding.unwrap();
    assert!(overlay.finish_frame(
        view.ticket,
        FrameCompletion::Presented {
            cpu_duration_ns: None
        }
    ));
    binding
}
fn ack(ticket: RequestTicket, frame: u64, master_requested: bool) -> Ack {
    Ack {
        epoch: ticket.epoch(),
        request_id: ticket.request_id(),
        revision: ticket.expected_revision() + 1,
        frame: id(frame),
        control: ticket.control(),
        master_requested,
    }
}

#[test]
fn explicit_binding_current_owned_host_and_actual_capture_confirmation() {
    assert!(KeyCode::new(0).is_none());
    assert!(HostEpoch::new(0).is_none());
    assert!(RuntimeEpoch::new([0; 16]).is_none());
    assert!(Binding::new(key(1), key(2), key(1), key(4), key(5)).is_none());
    assert!(Layout::new(0, 1080, 96).is_none());
    assert!(Layout::new(1920, 1080, 0).is_none());
    let mut m = model();
    let h = host(1);
    assert_eq!(down(&mut m, h, 1).route, Route::Unowned);
    assert!(m.plan_frame(h, id(1)).is_none());
    assert_eq!(
        m.bind_host(h, metrics(96), false),
        Some(LifecycleActions::default())
    );
    assert_eq!(down(&mut m, h, 1).route, Route::Unowned);
    assert_eq!(m.focus_changed(h, true), Some(LifecycleActions::default()));
    assert!(m.plan_frame(h, id(1)).is_none());
    let decision = down(&mut m, h, 1);
    let Some(CaptureAction::Acquire(token)) = decision.actions.capture else {
        panic!("no lease")
    };
    assert!(m.plan_frame(h, id(1)).is_none());
    assert_eq!(repeat(&mut m, h, 1), InputDecision::route(Route::Overlay));
    assert_eq!(down(&mut m, host(2), 1).route, Route::Unowned);
    assert_eq!(up(&mut m, h, 1), Route::Overlay);
    assert_eq!(
        m.capture_confirmed(token, true),
        LifecycleActions::default()
    );
    assert_eq!(
        m.capture_confirmed(token, true),
        LifecycleActions::default()
    );
    let plan = m.plan_frame(h, id(1)).unwrap();
    assert_eq!(plan.ticket.capture(), token);
    assert_eq!(plan.focus, Focus::Master);
    assert_eq!(plan.runtime, RuntimeView::Unavailable);
    assert!(plan.owned_overlay_cpu.is_none());
    assert!(m.plan_frame(host(2), id(2)).is_none());
    assert!(m.bind_host(h, metrics(120), true).is_none());
}

#[test]
fn capture_failure_canceled_open_and_late_success_release_only_old_token() {
    let mut m = model();
    let h = host(1);
    bind(&mut m, h);
    let first = acquire(&mut m, h);
    assert_eq!(
        m.capture_confirmed(first, false).capture,
        Some(release(first, true))
    );
    assert!(m.plan_frame(h, id(1)).is_none());
    let second = acquire(&mut m, h);
    assert_ne!(second, first);
    assert!(second.serial() > first.serial());
    assert_eq!(
        tap(&mut m, h, 1).actions.capture,
        Some(release(second, true))
    );
    let third = open(&mut m, h);
    assert!(third.serial() > second.serial());
    assert_eq!(
        m.capture_confirmed(second, true).capture,
        Some(release(second, false))
    );
    assert_eq!(
        m.capture_confirmed(first, false),
        LifecycleActions::default()
    );
    assert_eq!(m.plan_frame(h, id(1)).unwrap().ticket.capture(), third);
    assert!(m.close(second).is_none());
    assert!(m.capture_lost(second).is_none());
    assert_eq!(m.close(third).unwrap().capture, Some(release(third, true)));
    assert!(m.plan_frame(h, id(2)).is_none());
}

#[test]
fn held_key_routes_preserve_host_release_and_overlay_release_across_close() {
    let mut m = model();
    let h = host(1);
    bind(&mut m, h);
    assert_eq!(down(&mut m, h, 2).route, Route::Host);
    assert_eq!(down(&mut m, h, 90).route, Route::Host);
    let token = open(&mut m, h);
    // A held host key keeps its route even if its key means close in the overlay.
    assert_eq!(repeat(&mut m, h, 2), InputDecision::route(Route::Host));
    assert_eq!(up(&mut m, h, 2), Route::Host);
    assert_eq!(repeat(&mut m, h, 90).route, Route::Host);
    assert_eq!(up(&mut m, h, 90), Route::Host);
    assert_eq!(down(&mut m, h, 91).route, Route::Overlay);
    let closed = down(&mut m, h, 2);
    assert_eq!(closed.actions.capture, Some(release(token, true)));
    assert_eq!(closed.route, Route::Overlay);
    assert_eq!(repeat(&mut m, h, 91).route, Route::Overlay);
    assert_eq!(up(&mut m, h, 91), Route::Overlay);
    assert_eq!(up(&mut m, h, 2), Route::Overlay);
    assert_eq!(down(&mut m, h, 91).route, Route::Host);
    assert_eq!(up(&mut m, h, 91), Route::Host);
    // Unknown repeat with no first-down must not open/toggle or activate.
    assert_eq!(repeat(&mut m, h, 1), InputDecision::route(Route::Host));
    assert_eq!(up(&mut m, h, 1), Route::Host);
    assert!(m.plan_frame(h, id(1)).is_none());
    let token2 = open(&mut m, h);
    assert_eq!(
        tap(&mut m, h, 1).actions.capture,
        Some(release(token2, true))
    );
}

#[test]
fn held_pointer_routes_and_drag_are_paired_even_across_capture_changes() {
    let mut m = model();
    let h = host(1);
    bind(&mut m, h);
    let first_down = KeyEvent::Down { repeated: false };
    assert_eq!(
        m.pointer_button(h, PointerButton::Primary, first_down),
        Route::Host
    );
    let token = open(&mut m, h);
    assert_eq!(m.pointer_motion(h), Route::Host);
    assert_eq!(
        m.pointer_button(h, PointerButton::Secondary, first_down),
        Route::Overlay
    );
    assert_eq!(
        m.pointer_button(h, PointerButton::Primary, KeyEvent::Up),
        Route::Host
    );
    assert_eq!(m.pointer_motion(h), Route::Overlay);
    assert_eq!(m.close(token).unwrap().capture, Some(release(token, true)));
    assert_eq!(m.pointer_motion(h), Route::Overlay);
    assert_eq!(
        m.pointer_button(h, PointerButton::Secondary, KeyEvent::Up),
        Route::Overlay
    );
    assert_eq!(m.pointer_motion(h), Route::Host);
    assert_eq!(
        m.pointer_button(host(2), PointerButton::Middle, first_down),
        Route::Unowned
    );
    assert_eq!(m.pointer_motion(host(2)), Route::Unowned);
    assert_eq!(
        m.pointer_button(h, PointerButton::Middle, KeyEvent::Up),
        Route::Host
    );

    // Coordinate-aware policy only. The real panel/native hit witness is
    // separate; these typed hits exercise the existing paired-route policy.
    assert_eq!(
        m.pointer_button(h, PointerButton::Secondary, first_down),
        Route::Host
    );
    let token = open(&mut m, h);
    let runtime = session(1);
    connect(&mut m, token, runtime, 1);
    let presented = |m: &mut Overlay| {
        let plan = next_plan(m, h);
        assert!(m.finish_frame(
            plan.ticket,
            FrameCompletion::Presented {
                cpu_duration_ns: None
            }
        ));
        plan
    };
    let hit = |plan: RenderPlan, focus| Some(PointerHit::owned_presented(plan.ticket, focus));
    let mut plan = presented(&mut m);
    let master = hit(plan, Focus::Master);
    // Host-started secondary drag/chord remains Host even after opening.
    assert_eq!(
        m.pointer_primary(h, first_down, master).route,
        Route::Overlay
    );
    assert!(
        m.pointer_primary(h, KeyEvent::Up, master)
            .activation
            .is_none()
    );
    assert_eq!(
        m.pointer_button(h, PointerButton::Secondary, KeyEvent::Up),
        Route::Host
    );
    assert_eq!(
        m.pointer_primary(h, first_down, master).route,
        Route::Overlay
    );
    assert_eq!(m.pointer_motion_at(h, None), Route::Overlay);
    assert_eq!(m.pointer_motion_at(h, master), Route::Overlay);
    assert!(
        m.pointer_primary(h, KeyEvent::Up, master)
            .activation
            .is_none()
    );

    // Duplicate/coordinate-free edges and a host-owned chord cannot arm
    // an action, even though routing and release remain paired.
    assert!(
        m.pointer_primary(h, first_down, master)
            .activation
            .is_none()
    );
    assert!(
        m.pointer_primary(h, first_down, master)
            .activation
            .is_none()
    );
    assert!(
        m.pointer_primary(h, KeyEvent::Up, master)
            .activation
            .is_none()
    );
    m.pointer_primary(h, first_down, master);
    assert_eq!(
        m.pointer_button(h, PointerButton::Primary, KeyEvent::Up),
        Route::Overlay
    );
    assert!(
        m.pointer_primary(h, KeyEvent::Up, master)
            .activation
            .is_none()
    );
    assert_eq!(
        m.pointer_button(h, PointerButton::Secondary, first_down),
        Route::Overlay
    );
    m.pointer_primary(h, first_down, master);
    assert!(
        m.pointer_primary(h, KeyEvent::Up, master)
            .activation
            .is_none()
    );
    assert_eq!(
        m.pointer_button(h, PointerButton::Secondary, KeyEvent::Up),
        Route::Overlay
    );

    // Semantic/navigation ABA is not restored by same focus/layout/data.
    m.pointer_primary(h, first_down, master);
    tap(&mut m, h, 3);
    tap(&mut m, h, 4);
    plan = presented(&mut m);
    assert!(
        m.pointer_primary(h, KeyEvent::Up, hit(plan, Focus::Master))
            .activation
            .is_none()
    );
    m.pointer_primary(h, first_down, hit(plan, Focus::Master));
    assert!(m.layout_changed(h, metrics(192)));
    assert!(m.layout_changed(h, metrics(96)));
    plan = presented(&mut m);
    assert!(
        m.pointer_primary(h, KeyEvent::Up, hit(plan, Focus::Master))
            .activation
            .is_none()
    );
    m.pointer_primary(h, first_down, hit(plan, Focus::Master));
    assert_eq!(
        read(&mut m, token, snapshot(runtime, 1, Some(10), true)),
        ObservationResult::Adopted
    );
    plan = presented(&mut m);
    assert!(
        m.pointer_primary(h, KeyEvent::Up, hit(plan, Focus::Master))
            .activation
            .is_none()
    );

    // A skipped or superseded/unsubmitted newer view permanently retires
    // the press, even if a later real completion has identical data.
    m.pointer_primary(h, first_down, hit(plan, Focus::Master));
    let skipped = next_plan(&mut m, h);
    assert!(!m.is_current_presented_pointer_plan(&plan));
    assert!(m.finish_frame(skipped.ticket, FrameCompletion::Skipped));
    plan = presented(&mut m);
    assert!(
        m.pointer_primary(h, KeyEvent::Up, hit(plan, Focus::Master))
            .activation
            .is_none()
    );
    m.pointer_primary(h, first_down, hit(plan, Focus::Master));
    let unsubmitted = next_plan(&mut m, h);
    plan = presented(&mut m);
    assert!(!m.finish_frame(
        unsubmitted.ticket,
        FrameCompletion::Presented {
            cpu_duration_ns: None
        }
    ));
    assert!(
        m.pointer_primary(h, KeyEvent::Up, hit(plan, Focus::Master))
            .activation
            .is_none()
    );
    m.pointer_primary(h, first_down, hit(plan, Focus::Master));
    m.pointer_cancel(h);
    assert!(
        m.pointer_primary(h, KeyEvent::Up, hit(plan, Focus::Master))
            .activation
            .is_none()
    );

    // Unfocused row only selects. The old view cannot be retargeted.
    m.pointer_primary(h, first_down, hit(plan, Focus::Preset));
    assert!(
        m.pointer_primary(h, KeyEvent::Up, hit(plan, Focus::Preset))
            .activation
            .is_none()
    );
    assert_eq!(m.focus, Focus::Preset);
    assert!(!m.is_current_presented_pointer_plan(&plan));
    plan = presented(&mut m);
    m.pointer_primary(h, first_down, hit(plan, Focus::Preset));
    assert!(
        m.pointer_primary(h, KeyEvent::Up, hit(plan, Focus::Preset))
            .activation
            .is_none()
    );
    m.pointer_primary(h, first_down, hit(plan, Focus::Master));
    assert!(
        m.pointer_primary(h, KeyEvent::Up, hit(plan, Focus::Master))
            .activation
            .is_none()
    );
    plan = presented(&mut m);

    // Newer actual Presented frame with unchanged semantics can finish
    // a real click across frames; it is not retargeted to a new view.
    let binding = plan.action_binding.unwrap();
    m.pointer_primary(h, first_down, hit(plan, Focus::Master));
    let next = presented(&mut m);
    assert_eq!(next.action_binding, Some(binding));
    let activated = m.pointer_primary(h, KeyEvent::Up, hit(next, Focus::Master));
    assert_eq!(
        activated.activation,
        Some(Activation {
            focus: Focus::Master,
            binding: Some(binding)
        })
    );
    assert!(
        m.pointer_primary(h, KeyEvent::Up, hit(next, Focus::Master))
            .activation
            .is_none()
    );
    let request = m
        .begin_request(binding, id(1), IntentControl::Master)
        .unwrap();
    let pending = presented(&mut m);
    assert!(!m.is_current_presented_pointer_plan(&pending));
    m.pointer_primary(h, first_down, hit(pending, Focus::Close));
    assert!(
        m.pointer_primary(h, KeyEvent::Up, hit(pending, Focus::Close))
            .actions
            .capture
            .is_none()
    );
    assert_eq!(
        m.settle_request(request, Settlement::Refused),
        SettlementResult::Reconcile
    );
    plan = presented(&mut m);
    assert_eq!(plan.runtime, RuntimeView::Unavailable);
    m.pointer_primary(h, first_down, hit(plan, Focus::Close));
    assert!(
        m.pointer_primary(h, KeyEvent::Up, hit(plan, Focus::Close))
            .actions
            .capture
            .is_none()
    );
    plan = presented(&mut m);
    assert_eq!(plan.focus, Focus::Close);
    m.pointer_primary(h, first_down, hit(plan, Focus::Close));
    assert_eq!(
        m.pointer_primary(h, KeyEvent::Up, hit(plan, Focus::Close))
            .actions
            .capture,
        Some(release(token, true))
    );
}

#[test]
fn focus_traversal_is_deterministic_and_activation_is_not_application() {
    let mut m = model();
    let h = host(1);
    bind(&mut m, h);
    let token = open(&mut m, h);
    assert_eq!(
        tap(&mut m, h, 5)
            .activation
            .map(|activation| activation.focus),
        Some(Focus::Master)
    );
    assert_eq!(tap(&mut m, h, 3).activation, None);
    assert_eq!(m.plan_frame(h, id(1)).unwrap().focus, Focus::Preset);
    assert_eq!(
        down(&mut m, h, 5)
            .activation
            .map(|activation| activation.focus),
        Some(Focus::Preset)
    );
    assert!(repeat(&mut m, h, 5).activation.is_none());
    assert_eq!(up(&mut m, h, 5), Route::Overlay);
    assert_eq!(tap(&mut m, h, 3).activation, None);
    assert_eq!(
        tap(&mut m, h, 5)
            .activation
            .map(|activation| activation.focus),
        Some(Focus::Effects)
    );
    assert_eq!(tap(&mut m, h, 3).activation, None);
    assert_eq!(
        tap(&mut m, h, 5)
            .activation
            .map(|activation| activation.focus),
        Some(Focus::Comparison)
    );
    assert_eq!(tap(&mut m, h, 3).activation, None);
    assert_eq!(m.plan_frame(h, id(2)).unwrap().focus, Focus::Close);
    assert_eq!(tap(&mut m, h, 3).activation, None);
    assert_eq!(m.plan_frame(h, id(3)).unwrap().focus, Focus::Master);
    assert_eq!(tap(&mut m, h, 4).activation, None);
    assert_eq!(m.plan_frame(h, id(4)).unwrap().focus, Focus::Close);
    let close = tap(&mut m, h, 5);
    assert!(close.activation.is_none());
    assert_eq!(close.actions.capture, Some(release(token, true)));
    assert!(m.plan_frame(h, id(5)).is_none());
}

#[test]
fn focus_loss_capture_loss_and_device_replacement_reset_only_exact_old_host() {
    let mut m = model();
    let old = host(1);
    let new = host(2);
    bind(&mut m, old);
    let token = open(&mut m, old);
    assert_eq!(down(&mut m, old, 77).route, Route::Overlay);
    let actions = m.focus_changed(old, false).unwrap();
    assert_eq!(actions.capture, Some(release(token, false)));
    assert_eq!(actions.reset_owned_input, Some(old));
    assert_eq!(up(&mut m, old, 77), Route::Unowned);
    assert!(m.plan_frame(old, id(1)).is_none());
    assert_eq!(
        m.focus_changed(old, true),
        Some(LifecycleActions::default())
    );
    assert!(m.plan_frame(old, id(1)).is_none());
    assert_eq!(up(&mut m, old, 77), Route::Host);
    let token2 = open(&mut m, old);
    let actions = m.capture_lost(token2).unwrap();
    assert_eq!(actions.capture, Some(release(token2, false)));
    assert_eq!(actions.reset_owned_input, Some(old));
    assert!(m.capture_lost(token2).is_none());
    let token3 = open(&mut m, old);
    let actions = m.bind_host(new, metrics(144), true).unwrap();
    assert_eq!(actions.capture, Some(release(token3, false)));
    assert_eq!(actions.reset_owned_input, Some(old));
    assert!(m.focus_changed(old, true).is_none());
    assert_eq!(down(&mut m, old, 1).route, Route::Unowned);
    assert!(m.bind_host(old, metrics(96), true).is_none());
    assert!(m.plan_frame(new, id(1)).is_none());
    let t4 = open(&mut m, new);
    let removed = m.remove_host(new).unwrap();
    assert_eq!(removed.capture, Some(release(t4, false)));
    assert_eq!(removed.reset_owned_input, Some(new));
    assert!(m.remove_host(new).is_none());
    assert!(m.bind_host(new, metrics(144), true).is_none());
    assert_eq!(down(&mut m, new, 1).route, Route::Unowned);
}

#[test]
fn layout_and_actual_owned_cpu_sample_require_exact_frame_and_capture() {
    let mut m = model();
    let h = host(1);
    bind(&mut m, h);
    let token = open(&mut m, h);
    let one = m.plan_frame(h, id(1)).unwrap();
    assert_eq!(one.layout, metrics(96));
    assert!(one.owned_overlay_cpu.is_none());
    assert!(m.plan_frame(h, id(1)).is_none());
    assert!(m.finish_frame(
        one.ticket,
        FrameCompletion::Presented {
            cpu_duration_ns: Some(id(300))
        }
    ));
    assert!(!m.finish_frame(
        one.ticket,
        FrameCompletion::Presented {
            cpu_duration_ns: Some(id(999))
        }
    ));
    let two = m.plan_frame(h, id(2)).unwrap();
    assert_eq!(
        two.owned_overlay_cpu,
        Some(CpuTiming {
            frame: id(1),
            duration_ns: id(300)
        })
    );
    assert!(m.layout_changed(h, metrics(192)));
    assert!(!m.finish_frame(
        two.ticket,
        FrameCompletion::Presented {
            cpu_duration_ns: Some(id(777))
        }
    ));
    let three = m.plan_frame(h, id(3)).unwrap();
    assert_eq!(three.layout, metrics(192));
    assert!(three.owned_overlay_cpu.is_none());
    let four = m.plan_frame(h, id(4)).unwrap();
    assert!(four.owned_overlay_cpu.is_none());
    assert!(!m.finish_frame(
        three.ticket,
        FrameCompletion::Presented {
            cpu_duration_ns: Some(id(123))
        }
    ));
    assert!(m.finish_frame(
        four.ticket,
        FrameCompletion::Presented {
            cpu_duration_ns: None
        }
    ));
    let five = m.plan_frame(h, id(5)).unwrap();
    assert!(five.owned_overlay_cpu.is_none());
    assert!(!m.layout_changed(host(2), metrics(120)));
    assert_eq!(m.close(token).unwrap().capture, Some(release(token, true)));
    assert!(!m.finish_frame(
        five.ticket,
        FrameCompletion::Presented {
            cpu_duration_ns: Some(id(42))
        }
    ));
    assert!(m.plan_frame(h, id(6)).is_none());
    open(&mut m, h);
    assert!(m.plan_frame(h, id(6)).unwrap().owned_overlay_cpu.is_none());
}

#[test]
fn offline_unknown_is_not_explicit_master_off_and_snapshot_cannot_regress() {
    let mut m = model();
    let h = host(1);
    let e = session(10);
    bind(&mut m, h);
    let token = open(&mut m, h);
    let offline = next_plan(&mut m, h);
    assert_eq!(offline.runtime, RuntimeView::Unavailable);
    assert!(offline.action_binding.is_none());
    assert_eq!(
        m.begin_observation(token),
        Err(ObservationError::Unavailable)
    );
    assert_eq!(
        m.runtime_connected(h, link(1, e)),
        Some(LifecycleActions::default())
    );
    let off = snapshot(e, 0, Some(1), false);
    assert_eq!(read(&mut m, token, off), ObservationResult::Adopted);
    assert_eq!(next_plan(&mut m, h).runtime, RuntimeView::Observed(off));
    assert_eq!(
        read(&mut m, token, snapshot(e, 0, Some(2), true)),
        ObservationResult::Reconcile
    );
    assert_eq!(next_plan(&mut m, h).runtime, RuntimeView::Unavailable);
    assert_eq!(
        read(&mut m, token, snapshot(session(11), 9, Some(10), true)),
        ObservationResult::Reconcile
    );
    let newer = snapshot(e, 1, Some(2), true);
    assert_eq!(read(&mut m, token, newer), ObservationResult::Adopted);
    assert_eq!(read(&mut m, token, off), ObservationResult::Reconcile);
    assert_eq!(
        read(&mut m, token, snapshot(e, 2, Some(1), true)),
        ObservationResult::Reconcile
    );
    assert_eq!(read(&mut m, token, newer), ObservationResult::Adopted);
    assert_eq!(next_plan(&mut m, h).runtime, RuntimeView::Observed(newer));
    assert!(m.runtime_disconnected(h, link(1, session(11))).is_none());
    assert_eq!(
        m.runtime_disconnected(h, link(1, e)).unwrap().capture,
        Some(release(token, true))
    );
    assert!(m.plan_frame(h, id(100)).is_none());
    open(&mut m, h);
    assert_eq!(next_plan(&mut m, h).runtime, RuntimeView::Unavailable);
}

#[test]
fn exact_frame_boundary_ack_and_pending_are_separate_from_observed_requested_state() {
    let mut m = model();
    let h = host(1);
    let e = session(8);
    bind(&mut m, h);
    let token = open(&mut m, h);
    connect(&mut m, token, e, 2);
    let binding = present(&mut m, h, IntentControl::Master);
    let ticket = m
        .begin_request(binding, id(100), IntentControl::Master)
        .unwrap();
    assert_eq!(ticket.epoch().as_bytes(), [8; 16]);
    assert_eq!(ticket.expected_revision(), 2);
    assert_eq!(ticket.request_id(), id(100));
    let during = next_plan(&mut m, h);
    assert!(during.pending);
    assert!(during.last_ack.is_none());
    assert_eq!(
        during.runtime,
        RuntimeView::Observed(snapshot(e, 2, Some(10), true))
    );
    assert_eq!(
        m.begin_request(binding, id(101), IntentControl::Effect),
        Err(RequestError::Busy)
    );
    let mut wrong_ticket = ticket;
    wrong_ticket.request_id = id(101);
    assert_eq!(
        m.settle_request(wrong_ticket, Settlement::Uncertain),
        SettlementResult::Stale
    );
    assert_eq!(
        m.begin_request(binding, id(101), IntentControl::Effect),
        Err(RequestError::Busy)
    );
    let actual = ack(ticket, 11, false);
    assert_eq!(
        m.settle_request(ticket, Settlement::Acknowledged(actual)),
        SettlementResult::Adopted
    );
    let after = next_plan(&mut m, h);
    assert!(!after.pending);
    assert_eq!(
        after.runtime,
        RuntimeView::Observed(snapshot(e, 3, Some(11), false))
    );
    assert_eq!(after.last_ack, Some(actual));
    let current = present(&mut m, h, IntentControl::Master);
    assert_eq!(
        m.begin_request(current, id(100), IntentControl::Master),
        Err(RequestError::Replay)
    );
    assert_eq!(
        m.settle_request(ticket, Settlement::Acknowledged(actual)),
        SettlementResult::Stale
    );
    assert_eq!(
        read(&mut m, token, snapshot(e, 4, Some(12), true)),
        ObservationResult::Adopted
    );
    assert_eq!(next_plan(&mut m, h).last_ack, None);
}

#[test]
fn wrong_ack_epoch_id_revision_frame_control_and_conflict_reconcile_without_adoption() {
    for variant in 0..8 {
        let mut m = model();
        let h = host(1);
        let e = session(8);
        bind(&mut m, h);
        let token = open(&mut m, h);
        connect(&mut m, token, e, 2);
        let binding = present(&mut m, h, IntentControl::Effect);
        let ticket = m
            .begin_request(binding, id(1), IntentControl::Effect)
            .unwrap();
        let mut wrong = ack(ticket, 11, false);
        let settlement = match variant {
            0 => {
                wrong.epoch = session(9);
                Settlement::Acknowledged(wrong)
            }
            1 => {
                wrong.request_id = id(2);
                Settlement::Acknowledged(wrong)
            }
            2 => {
                wrong.revision = 2;
                Settlement::Acknowledged(wrong)
            }
            3 => {
                wrong.frame = id(10);
                Settlement::Acknowledged(wrong)
            }
            4 => {
                wrong.control = IntentControl::Preset;
                Settlement::Acknowledged(wrong)
            }
            5 => Settlement::Conflict,
            6 => Settlement::Uncertain,
            7 => Settlement::Refused,
            _ => unreachable!(),
        };
        assert_eq!(
            m.settle_request(ticket, settlement),
            SettlementResult::Reconcile
        );
        let frame = next_plan(&mut m, h);
        assert_eq!(frame.runtime, RuntimeView::Unavailable);
        assert!(!frame.pending);
        assert!(frame.last_ack.is_none());
        assert!(frame.action_binding.is_none());
        assert_eq!(
            m.begin_request(binding, id(2), IntentControl::Effect),
            Err(RequestError::Unavailable)
        );
        assert_eq!(
            read(&mut m, token, snapshot(e, 3, Some(12), true)),
            ObservationResult::Adopted
        );
        let new_binding = present(&mut m, h, IntentControl::Effect);
        assert!(
            m.begin_request(new_binding, id(2), IntentControl::Effect)
                .is_ok()
        );
    }
    let mut m = model();
    let h = host(1);
    let e = session(8);
    bind(&mut m, h);
    let token = open(&mut m, h);
    connect(&mut m, token, e, u64::MAX);
    let binding = present(&mut m, h, IntentControl::Master);
    assert_eq!(
        m.begin_request(binding, id(1), IntentControl::Master),
        Err(RequestError::Exhausted)
    );
}

#[test]
fn close_reopen_while_request_pending_never_retargets_or_unlocks_until_actual_settlement() {
    let mut m = model();
    let h = host(1);
    let e = session(6);
    bind(&mut m, h);
    let first = open(&mut m, h);
    connect(&mut m, first, e, 1);
    let old_binding = present(&mut m, h, IntentControl::Preset);
    let pending = m
        .begin_request(old_binding, id(1), IntentControl::Preset)
        .unwrap();
    assert_eq!(m.close(first).unwrap().capture, Some(release(first, true)));
    let second = open(&mut m, h);
    assert_eq!(
        read(&mut m, second, snapshot(e, 1, Some(10), true)),
        ObservationResult::Adopted
    );
    let new_binding = present(&mut m, h, IntentControl::Master);
    assert_eq!(
        m.begin_request(new_binding, id(2), IntentControl::Master),
        Err(RequestError::Busy)
    );
    let late = ack(pending, 12, false);
    assert_eq!(
        m.settle_request(pending, Settlement::Acknowledged(late)),
        SettlementResult::Stale
    );
    let frame = next_plan(&mut m, h);
    assert!(!frame.pending);
    assert!(frame.last_ack.is_none());
    assert_eq!(frame.runtime, RuntimeView::Unavailable);
    assert_eq!(
        m.begin_request(new_binding, id(2), IntentControl::Master),
        Err(RequestError::Unavailable)
    );
    assert_eq!(
        read(&mut m, second, snapshot(e, 2, Some(12), false)),
        ObservationResult::Adopted
    );
    let fresh = present(&mut m, h, IntentControl::Master);
    let next = m
        .begin_request(fresh, id(2), IntentControl::Master)
        .unwrap();
    assert_eq!(next.expected_revision(), 2);
    assert_eq!(
        m.settle_request(pending, Settlement::Uncertain),
        SettlementResult::Stale
    );
    assert_eq!(
        m.begin_request(fresh, id(3), IntentControl::Master),
        Err(RequestError::Busy)
    );
    assert_eq!(
        m.settle_request(next, Settlement::Acknowledged(ack(next, 13, true))),
        SettlementResult::Adopted
    );
}

#[test]
fn runtime_epoch_replacement_closes_and_old_worker_cannot_adopt_into_new_host_or_session() {
    let mut m = model();
    let h = host(1);
    let e = session(6);
    bind(&mut m, h);
    let token = open(&mut m, h);
    connect(&mut m, token, e, 1);
    let binding = present(&mut m, h, IntentControl::Master);
    let pending = m
        .begin_request(binding, id(10), IntentControl::Master)
        .unwrap();
    let replacement = session(7);
    assert_eq!(
        m.runtime_connected(h, link(2, replacement))
            .unwrap()
            .capture,
        Some(release(token, true))
    );
    assert!(m.plan_frame(h, id(100)).is_none());
    let new_host = host(2);
    assert_eq!(
        m.bind_host(new_host, metrics(144), true)
            .unwrap()
            .reset_owned_input,
        Some(h)
    );
    let new_token = open(&mut m, new_host);
    assert_eq!(
        m.runtime_connected(new_host, link(3, replacement)),
        Some(LifecycleActions::default())
    );
    assert_eq!(
        read(&mut m, new_token, snapshot(replacement, 0, Some(10), true)),
        ObservationResult::Adopted
    );
    let new_binding = present(&mut m, new_host, IntentControl::Master);
    assert_eq!(
        m.begin_request(new_binding, id(11), IntentControl::Master),
        Err(RequestError::Busy)
    );
    assert_eq!(
        m.settle_request(pending, Settlement::Acknowledged(ack(pending, 11, false))),
        SettlementResult::Stale
    );
    let frame = next_plan(&mut m, new_host);
    assert_eq!(
        frame.runtime,
        RuntimeView::Observed(snapshot(replacement, 0, Some(10), true))
    );
    assert!(frame.last_ack.is_none());
    assert!(!frame.pending);
    assert!(m.runtime_disconnected(h, link(3, replacement)).is_none());
    let current = present(&mut m, new_host, IntentControl::Master);
    let new_pending = m
        .begin_request(current, id(11), IntentControl::Master)
        .unwrap();
    assert_eq!(new_pending.epoch(), replacement);
    assert_eq!(
        m.runtime_disconnected(new_host, link(3, replacement))
            .unwrap()
            .capture,
        Some(release(new_token, true))
    );
    open(&mut m, new_host);
    assert!(next_plan(&mut m, new_host).pending);
    assert_eq!(
        m.settle_request(new_pending, Settlement::Uncertain),
        SettlementResult::Stale
    );
    assert!(!next_plan(&mut m, new_host).pending);
    assert!(next_plan(&mut m, new_host).action_binding.is_none());
}

#[test]
fn capture_token_exhaustion_never_wraps_or_opens() {
    let mut m = model();
    let h = host(1);
    bind(&mut m, h);
    m.serial = u64::MAX;
    let decision = tap(&mut m, h, 1);
    assert_eq!(decision.route, Route::Overlay);
    assert!(decision.actions.capture.is_none());
    assert!(m.plan_frame(h, id(1)).is_none());
    assert_eq!(m.serial, u64::MAX);
}

#[test]
fn exact_runtime_link_generation_rejects_late_connect_disconnect_and_same_epoch_snapshot_regression()
 {
    let mut m = model();
    let h = host(1);
    let e = session(8);
    bind(&mut m, h);
    let t = open(&mut m, h);
    assert!(RuntimeLink::new(0, e).is_none());
    let first = link(1, e);
    assert_eq!(
        m.runtime_connected(h, first),
        Some(LifecycleActions::default())
    );
    assert_eq!(
        m.runtime_connected(h, first),
        Some(LifecycleActions::default())
    );
    let observed = snapshot(e, 8, Some(50), false);
    assert_eq!(read(&mut m, t, observed), ObservationResult::Adopted);
    let delayed = m.begin_observation(t).unwrap();
    assert_eq!(m.close(t).unwrap().capture, Some(release(t, true)));
    let t2 = open(&mut m, h);
    assert_eq!(next_plan(&mut m, h).runtime, RuntimeView::Unavailable);
    assert_eq!(m.begin_observation(t2), Err(ObservationError::Busy));
    assert_eq!(
        m.settle_observation(delayed, Some(observed)),
        ObservationResult::Stale
    );
    assert_eq!(
        read(&mut m, t2, snapshot(e, 7, Some(49), true)),
        ObservationResult::Reconcile
    );
    assert_eq!(
        read(&mut m, t2, snapshot(e, 8, Some(51), true)),
        ObservationResult::Reconcile
    );
    assert!(next_plan(&mut m, h).action_binding.is_none());
    assert_eq!(read(&mut m, t2, observed), ObservationResult::Adopted);
    assert_eq!(
        m.runtime_disconnected(h, first).unwrap().capture,
        Some(release(t2, true))
    );
    let t3 = open(&mut m, h);
    let second = link(2, e);
    assert_eq!(
        m.runtime_connected(h, second),
        Some(LifecycleActions::default())
    );
    assert!(m.runtime_connected(h, first).is_none());
    assert!(m.runtime_disconnected(h, first).is_none());
    assert_eq!(
        m.settle_observation(delayed, Some(snapshot(e, 999, Some(999), true))),
        ObservationResult::Stale
    );
    assert_eq!(
        read(&mut m, t3, snapshot(e, 7, Some(49), true)),
        ObservationResult::Reconcile
    );
    assert_eq!(
        read(&mut m, t3, snapshot(session(9), 9, Some(51), true)),
        ObservationResult::Reconcile
    );
    let fresh = snapshot(e, 9, Some(51), true);
    assert_eq!(read(&mut m, t3, fresh), ObservationResult::Adopted);
    let binding = present(&mut m, h, IntentControl::Master);
    let pending = m
        .begin_request(binding, id(1), IntentControl::Master)
        .unwrap();
    assert_eq!(pending.link(), second);
    let third = link(3, e);
    assert_eq!(
        m.runtime_connected(h, third).unwrap().capture,
        Some(release(t3, true))
    );
    let t4 = open(&mut m, h);
    assert_eq!(read(&mut m, t4, fresh), ObservationResult::Adopted);
    let same_epoch = present(&mut m, h, IntentControl::Effect);
    assert_eq!(
        m.begin_request(same_epoch, id(2), IntentControl::Effect),
        Err(RequestError::Busy)
    );
    assert_eq!(
        m.settle_request(pending, Settlement::Acknowledged(ack(pending, 52, false))),
        SettlementResult::Stale
    );
    assert_eq!(next_plan(&mut m, h).runtime, RuntimeView::Unavailable);
    assert_eq!(
        read(&mut m, t4, snapshot(e, 8, Some(50), false)),
        ObservationResult::Reconcile
    );
    assert_eq!(
        read(&mut m, t4, snapshot(e, 10, Some(52), false)),
        ObservationResult::Adopted
    );
    let now = present(&mut m, h, IntentControl::Effect);
    assert_eq!(
        m.begin_request(now, id(2), IntentControl::Effect)
            .unwrap()
            .expected_revision(),
        10
    );
}

#[test]
fn exact_observation_retired_on_reconcile_and_presentation_binding_prevents_retarget() {
    let mut m = model();
    let h = host(1);
    let e = session(9);
    bind(&mut m, h);
    let token = open(&mut m, h);
    connect(&mut m, token, e, 2);
    let issued_not_presented = next_plan(&mut m, h);
    let not_presented = issued_not_presented.action_binding.unwrap();
    assert_eq!(
        m.begin_request(not_presented, id(1), IntentControl::Master),
        Err(RequestError::StaleView)
    );
    assert!(m.finish_frame(issued_not_presented.ticket, FrameCompletion::Skipped));
    assert_eq!(
        m.begin_request(not_presented, id(1), IntentControl::Master),
        Err(RequestError::StaleView)
    );
    let before = present(&mut m, h, IntentControl::Master);
    let activation = tap(&mut m, h, 5).activation.unwrap();
    assert_eq!(activation.binding, Some(before));
    assert_eq!(
        read(&mut m, token, snapshot(e, 3, Some(11), true)),
        ObservationResult::Adopted
    );
    assert_eq!(
        m.begin_request(before, id(1), IntentControl::Master),
        Err(RequestError::StaleView)
    );
    // Keyboard activation never silently uses a hidden newer revision.
    let activation = tap(&mut m, h, 5).activation.unwrap();
    assert_eq!(activation.binding, Some(before));
    let confirmed = present(&mut m, h, IntentControl::Master);
    assert_eq!(
        m.begin_request(confirmed, id(1), IntentControl::Preset),
        Err(RequestError::ControlMismatch)
    );
    assert!(m.layout_changed(h, metrics(144)));
    assert_eq!(
        m.begin_request(confirmed, id(1), IntentControl::Master),
        Err(RequestError::StaleView)
    );
    let exact = present(&mut m, h, IntentControl::Master);
    tap(&mut m, h, 3);
    assert_eq!(
        m.begin_request(exact, id(1), IntentControl::Master),
        Err(RequestError::StaleView)
    );
    let exact = present(&mut m, h, IntentControl::Master);
    let pending = m
        .begin_request(exact, id(1), IntentControl::Master)
        .unwrap();
    let read_ticket = m.begin_observation(token).unwrap();
    assert_eq!(
        m.settle_request(pending, Settlement::Uncertain),
        SettlementResult::Reconcile
    );
    assert_eq!(m.begin_observation(token), Err(ObservationError::Busy));
    assert_eq!(
        m.settle_observation(read_ticket, Some(snapshot(e, 3, Some(11), true))),
        ObservationResult::Stale
    );
    assert_eq!(next_plan(&mut m, h).runtime, RuntimeView::Unavailable);
    assert_eq!(
        m.begin_request(exact, id(2), IntentControl::Master),
        Err(RequestError::Unavailable)
    );
    assert_eq!(
        read(&mut m, token, snapshot(e, 4, Some(12), false)),
        ObservationResult::Adopted
    );
    let reconciled = present(&mut m, h, IntentControl::Master);
    assert_eq!(
        m.begin_request(reconciled, id(2), IntentControl::Master)
            .unwrap()
            .expected_revision(),
        4
    );
}

#[test]
fn impossible_runtime_frame_revision_and_observed_newer_than_old_ack_refuse() {
    let mut m = model();
    let h = host(1);
    let e = session(7);
    bind(&mut m, h);
    let token = open(&mut m, h);
    assert_eq!(
        m.runtime_connected(h, link(1, e)),
        Some(LifecycleActions::default())
    );
    for invalid in [snapshot(e, 1, None, true), snapshot(e, 8, Some(7), true)] {
        assert_eq!(read(&mut m, token, invalid), ObservationResult::Reconcile);
    }
    assert_eq!(
        read(&mut m, token, snapshot(e, 2, Some(10), true)),
        ObservationResult::Adopted
    );
    for invalid in [
        snapshot(e, 3, Some(10), true),
        snapshot(e, 4, Some(11), true),
    ] {
        assert_eq!(read(&mut m, token, invalid), ObservationResult::Reconcile);
    }
    assert_eq!(
        read(&mut m, token, snapshot(e, 2, Some(10), true)),
        ObservationResult::Adopted
    );
    let binding = present(&mut m, h, IntentControl::Master);
    let pending = m
        .begin_request(binding, id(1), IntentControl::Master)
        .unwrap();
    let newer = snapshot(e, 4, Some(12), true);
    assert_eq!(read(&mut m, token, newer), ObservationResult::Adopted);
    assert_eq!(
        m.settle_request(pending, Settlement::Acknowledged(ack(pending, 11, false))),
        SettlementResult::Reconcile
    );
    assert_eq!(next_plan(&mut m, h).runtime, RuntimeView::Unavailable);
    assert_eq!(
        read(&mut m, token, snapshot(e, 3, Some(11), false)),
        ObservationResult::Reconcile
    );
    assert_eq!(
        read(&mut m, token, snapshot(e, 4, Some(13), false)),
        ObservationResult::Reconcile
    );
    assert_eq!(read(&mut m, token, newer), ObservationResult::Adopted);
    let current = present(&mut m, h, IntentControl::Master);
    let next = m
        .begin_request(current, id(2), IntentControl::Master)
        .unwrap();
    let outstanding_read = m.begin_observation(token).unwrap();
    assert_eq!(
        m.settle_request(next, Settlement::Acknowledged(ack(next, 13, false))),
        SettlementResult::Adopted
    );
    assert_eq!(
        m.settle_observation(outstanding_read, Some(newer)),
        ObservationResult::Stale
    );
    assert_eq!(
        next_plan(&mut m, h).runtime,
        RuntimeView::Observed(snapshot(e, 5, Some(13), false))
    );
}

#[test]
fn retired_runtime_epochs_refuse_and_bounded_history_never_wraps() {
    let mut m = model();
    let h = host(1);
    bind(&mut m, h);
    for i in 1..=MAX_RUNTIME_EPOCHS {
        assert!(
            m.runtime_connected(h, link(i as u64, session(i as u8)))
                .is_some()
        );
    }
    assert!(m.runtime_connected(h, link(100, session(1))).is_none());
    assert!(m.runtime_connected(h, link(101, session(65))).is_none());
    let current = link(102, session(MAX_RUNTIME_EPOCHS as u8));
    assert!(m.runtime_connected(h, current).is_some());
    let token = open(&mut m, h);
    assert_eq!(
        read(&mut m, token, snapshot(current.epoch(), 0, None, true)),
        ObservationResult::Adopted
    );
}

#[test]
fn focus_or_capture_loss_resets_held_pointer_latch_only_for_exact_old_host() {
    let mut m = model();
    let h = host(1);
    bind(&mut m, h);
    let token = open(&mut m, h);
    assert_eq!(
        m.pointer_button(
            h,
            PointerButton::Primary,
            KeyEvent::Down { repeated: false }
        ),
        Route::Overlay
    );
    let lost = m.focus_changed(h, false).unwrap();
    assert_eq!(lost.capture, Some(release(token, false)));
    assert_eq!(lost.reset_owned_input, Some(h));
    assert_eq!(
        m.pointer_button(h, PointerButton::Primary, KeyEvent::Up),
        Route::Unowned
    );
    assert!(m.focus_changed(h, true).is_some());
    assert_eq!(m.pointer_motion(h), Route::Host);
    assert_eq!(
        m.pointer_button(h, PointerButton::Primary, KeyEvent::Up),
        Route::Host
    );
    let token = open(&mut m, h);
    assert_eq!(
        m.pointer_button(
            h,
            PointerButton::Secondary,
            KeyEvent::Down { repeated: false }
        ),
        Route::Overlay
    );
    let lost = m.capture_lost(token).unwrap();
    assert_eq!(lost.capture, Some(release(token, false)));
    assert_eq!(lost.reset_owned_input, Some(h));
    assert_eq!(m.pointer_motion(h), Route::Host);
    assert_eq!(
        m.pointer_button(h, PointerButton::Secondary, KeyEvent::Up),
        Route::Host
    );
}

#[test]
fn stale_old_mutation_settling_before_delayed_reopen_read_retires_that_read() {
    let mut m = model();
    let h = host(1);
    let e = session(8);
    bind(&mut m, h);
    let old_capture = open(&mut m, h);
    assert_eq!(
        m.runtime_connected(h, link(1, e)),
        Some(LifecycleActions::default())
    );
    let old_snapshot = snapshot(e, 8, Some(50), true);
    assert_eq!(
        read(&mut m, old_capture, old_snapshot),
        ObservationResult::Adopted
    );
    let old_binding = present(&mut m, h, IntentControl::Master);
    let mutation = m
        .begin_request(old_binding, id(1), IntentControl::Master)
        .unwrap();
    assert_eq!(
        m.close(old_capture).unwrap().capture,
        Some(release(old_capture, true))
    );
    let capture = open(&mut m, h);
    let read_before_mutation_settled = m.begin_observation(capture).unwrap();
    assert_eq!(next_plan(&mut m, h).runtime, RuntimeView::Unavailable);
    // The old mutation really settles before this new capture's delayed read
    // returns. That read may have observed rev8 before the mutation produced 9.
    assert_eq!(
        m.settle_request(mutation, Settlement::Acknowledged(ack(mutation, 51, false))),
        SettlementResult::Stale
    );
    assert_eq!(m.begin_observation(capture), Err(ObservationError::Busy));
    assert_eq!(
        m.settle_observation(read_before_mutation_settled, Some(old_snapshot)),
        ObservationResult::Stale
    );
    let unavailable = next_plan(&mut m, h);
    assert_eq!(unavailable.runtime, RuntimeView::Unavailable);
    assert!(unavailable.action_binding.is_none());
    assert_eq!(
        read(&mut m, capture, snapshot(e, 9, Some(51), false)),
        ObservationResult::Adopted
    );
    let binding = present(&mut m, h, IntentControl::Master);
    assert_eq!(
        m.begin_request(binding, id(2), IntentControl::Master)
            .unwrap()
            .expected_revision(),
        9
    );
}

#[test]
fn native_admission_checks_exact_current_plan_before_any_draw() {
    let mut m = model();
    let h = host(1);
    let r = session(1);
    bind(&mut m, h);
    let cap = open(&mut m, h);
    connect(&mut m, cap, r, 1);
    let first = next_plan(&mut m, h);
    assert!(m.is_current_render_plan(&first));
    let variants = [
        RenderPlan {
            layout: metrics(144),
            ..first
        },
        RenderPlan {
            focus: Focus::Preset,
            ..first
        },
        RenderPlan {
            runtime: RuntimeView::Unavailable,
            ..first
        },
        RenderPlan {
            pending: true,
            ..first
        },
        RenderPlan {
            action_binding: None,
            ..first
        },
        RenderPlan {
            owned_overlay_cpu: Some(CpuTiming {
                frame: id(1),
                duration_ns: id(80),
            }),
            ..first
        },
    ];
    for edited in variants {
        assert!(!m.is_current_render_plan(&edited));
    }
    let second = next_plan(&mut m, h);
    assert_eq!(second.ticket.capture(), first.ticket.capture());
    assert_eq!(second.layout, first.layout);
    assert!(!m.is_current_render_plan(&first));
    assert!(m.is_current_render_plan(&second));
    tap(&mut m, h, 3);
    assert!(!m.is_current_render_plan(&second));
    let focused = next_plan(&mut m, h);
    assert!(m.is_current_render_plan(&focused));
    assert_eq!(
        read(&mut m, cap, snapshot(r, 2, Some(11), false)),
        ObservationResult::Adopted
    );
    assert!(!m.is_current_render_plan(&focused));
    let observed = next_plan(&mut m, h);
    assert!(m.is_current_render_plan(&observed));
    assert!(m.finish_frame(
        observed.ticket,
        FrameCompletion::Presented {
            cpu_duration_ns: Some(id(10))
        }
    ));
    assert!(!m.is_current_render_plan(&observed));
    let fresh = next_plan(&mut m, h);
    assert!(m.is_current_render_plan(&fresh));
    assert!(fresh.owned_overlay_cpu.is_some());
    tap(&mut m, h, 2);
    assert!(!m.is_current_render_plan(&fresh));

    // A restart gets an independent half-range random seed from its adapter;
    // the actual allocator preserves nonzero/strictly checked monotonic IDs.
    let mut low = RequestSequence::from_seed(0);
    assert_eq!(low.advance(), Some(id(2)));
    let mut high = RequestSequence::from_seed(u64::MAX);
    assert_eq!(high.advance(), Some(id(1u64 << 63)));
    let mut exhausted = RequestSequence(id(u64::MAX));
    assert!(exhausted.advance().is_none());

    // The explicit real-control mode cannot arm illustrative rows, accept
    // edited mode/reading fields, or reuse a pre-read Presented authority.
    let mut m =
        Overlay::new_master_only(Binding::new(key(1), key(2), key(3), key(4), key(5)).unwrap());
    bind(&mut m, h);
    let cap = open(&mut m, h);
    connect(&mut m, cap, r, 1);
    let plan = next_plan(&mut m, h);
    assert_eq!(plan.controls, OverlayControls::MasterOnly);
    assert!(!m.is_current_render_plan(&RenderPlan {
        controls: OverlayControls::Prototype,
        ..plan
    }));
    assert!(!m.is_current_render_plan(&RenderPlan {
        reading: true,
        ..plan
    }));
    assert!(m.finish_frame(
        plan.ticket,
        FrameCompletion::Presented {
            cpu_duration_ns: None
        }
    ));
    let hit = Some(PointerHit::owned_presented(plan.ticket, Focus::Effects));
    assert!(
        m.pointer_primary(h, KeyEvent::Down { repeated: false }, hit)
            .activation
            .is_none()
    );
    assert!(m.pointer_primary(h, KeyEvent::Up, hit).activation.is_none());
    assert_eq!(m.focus, Focus::Master);
    tap(&mut m, h, 3);
    let close_plan = next_plan(&mut m, h);
    assert_eq!(close_plan.focus, Focus::Close);
    assert!(close_plan.action_binding.is_none());
    tap(&mut m, h, 4);
    let bound = present(&mut m, h, IntentControl::Master);
    assert_eq!(
        m.begin_request(bound, id(1), IntentControl::Effect),
        Err(RequestError::ControlMismatch)
    );
    let observation = m.begin_observation(cap).unwrap();
    let reading = next_plan(&mut m, h);
    assert!(reading.reading && reading.action_binding.is_none());
    assert_eq!(reading.runtime, RuntimeView::Unavailable);
    assert_eq!(
        m.begin_request(bound, id(1), IntentControl::Master),
        Err(RequestError::Busy)
    );
    assert_eq!(
        m.settle_observation(observation, Some(snapshot(r, 1, Some(11), true))),
        ObservationResult::Adopted
    );
    let current = present(&mut m, h, IntentControl::Master);
    let mutation = m
        .begin_request(current, id(1), IntentControl::Master)
        .unwrap();
    assert_eq!(m.begin_observation(cap), Err(ObservationError::Busy));
    assert_eq!(
        m.settle_request(mutation, Settlement::Acknowledged(ack(mutation, 12, false))),
        SettlementResult::Adopted
    );
    let cancel = m.cancel_master_input(cap).unwrap();
    assert_eq!(cancel.capture, Some(release(cap, true)));
    assert_eq!(cancel.reset_owned_input, Some(h));
    assert!(m.plan_frame(h, id(100)).is_none());
}
