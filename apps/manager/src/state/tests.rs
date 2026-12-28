use super::*;
use crate::{
    preset_store::{GateRow, ProfileRow},
    runtime_live::{EffectRow, LocalPersist},
};
use gge_presets::{BuiltinProfile, Preset};
const SESSION: &str = "0123456789abcdef0123456789abcdef";
const OTHER: &str = "fedcba9876543210fedcba9876543210";
const STORE: &str = "11111111111111111111111111111111";
const CUSTOM: &str = "custom:22222222222242228222222222222222";
const OTHER_CUSTOM: &str = "custom:33333333333343338333333333333333";

fn doc(name: &str) -> Preset {
    Preset::builtin(BuiltinProfile::Natural)
        .unwrap()
        .with_name(name)
        .unwrap()
}
fn json(preset: &Preset) -> String {
    String::from_utf8(preset.to_json().unwrap()).unwrap()
}
fn snapshot(revision: &str, session: &str) -> RuntimeSnapshot {
    let preset = doc("Lab");
    RuntimeSnapshot {
        protocol_version: 1,
        scope: "owned_harness",
        session_id: session.to_owned(),
        runtime_revision: revision.to_owned(),
        status_frame_id: Some("1".into()),
        master_requested: false,
        applied: false,
        metrics_frame_id: Some("2".into()),
        submitted_frames: "2".into(),
        cpu_submit_ns: Some("500".into()),
        config_json: json(&preset),
        effects: EffectId::ALL
            .into_iter()
            .map(|e| EffectRow {
                id: e.as_str(),
                requested: false,
                effective: false,
                availability: "unavailable",
                applied: false,
            })
            .collect(),
    }
}
fn local(revision: u16, profile: &str, persistence: &'static str) -> LocalSnapshot {
    let preset = if profile == CUSTOM {
        doc("Custom")
    } else {
        Preset::builtin(BuiltinProfile::Natural).unwrap()
    };
    let mut profiles = BuiltinProfile::ALL
        .into_iter()
        .map(|profile| {
            let p = Preset::builtin(profile).unwrap();
            ProfileRow {
                id: format!("builtin:{}", profile.as_str()),
                name: p.name().to_owned(),
                schema_version: 2,
                builtin: true,
            }
        })
        .collect::<Vec<_>>();
    profiles.push(ProfileRow {
        id: CUSTOM.to_owned(),
        name: "Custom".into(),
        schema_version: 2,
        builtin: false,
    });
    LocalSnapshot {
        schema_version: 1,
        store_id: STORE.into(),
        revision,
        mode: "catalog",
        persistence,
        durability: (persistence == "saved").then_some("file_synced_and_visible"),
        runtime_link: "not_connected",
        applied: false,
        active_profile: Some(profile.to_owned()),
        profiles,
        current_json: Some(json(&preset)),
        original_json: Some(json(&preset)),
        gates: gge_presets::capability::production_gate(&preset)
            .into_iter()
            .map(|g| GateRow {
                id: g.effect.as_str(),
                requested: g.requested,
                effective: g.effective,
                availability: g.availability.as_str(),
                disposition: g.disposition.as_str(),
                evidence: g.evidence.as_str(),
                applied: g.applied,
            })
            .collect(),
    }
}
fn ack(operation: RuntimeAction) -> RuntimeAck {
    let (operation, effect, revision) = match operation {
        RuntimeAction::Reset(e) => ("reset_effect", Some(e.as_str()), "1"),
        RuntimeAction::Apply => ("apply_config", None, "1"),
        RuntimeAction::Capture => ("save_preset", None, "0"),
        _ => panic!("mutation required"),
    };
    RuntimeAck {
        protocol_version: 1,
        scope: "owned_harness",
        session_id: SESSION.into(),
        request_id: "18446744073709551615".into(),
        expected_revision: "0".into(),
        runtime_revision: revision.into(),
        frame_id: "5".into(),
        operation,
        effect,
        config_json: json(&doc("Lab")),
        applied: false,
    }
}
fn connected() -> ManagerState {
    let mut state = ManagerState::default();
    let ticket = state.begin_runtime(RuntimeAction::Connect).unwrap();
    state.finish_query(ticket, None, Ok(snapshot("0", SESSION)));
    assert!(state.runtime.current.is_some());
    state
}
fn with_local(mut state: ManagerState) -> ManagerState {
    let ticket = state.begin_local().unwrap();
    state.finish_local(ticket, Ok(local(7, CUSTOM, "loaded")), false);
    assert!(state.local_snapshot.is_some());
    state
}

#[test]
fn initial_manager_never_connects_or_opens_storage() {
    let s = ManagerState::default();
    assert!(
        s.local_snapshot.is_none()
            && s.runtime.current.is_none()
            && !s.local_busy()
            && !s.runtime_busy()
    );
    assert_eq!(s.runtime_status(false), "Нет соединения со стендом.");
    assert_eq!(s.runtime_status(true), "No lab connection.");
    assert!(s.runtime.session_receipt(true).is_empty() && s.runtime.ack_receipt(true).is_empty());
}
#[test]
fn native_closed_scope_and_unavailable_game_claim() {
    crate::release_preflight::assert_policy_fixture();
    let mut s = snapshot("0", SESSION);
    assert!(valid_runtime(&s));
    s.scope = "enhanced";
    assert!(!valid_runtime(&s));
    s.scope = "owned_harness";
    s.applied = true;
    assert!(!valid_runtime(&s));
    s.applied = false;
    s.protocol_version = 2;
    assert!(!valid_runtime(&s));
}
#[test]
fn no_speculative_status_success_for_malformed_or_absent_peer() {
    let mut state = ManagerState::default();
    let ticket = state.begin_runtime(RuntimeAction::Connect).unwrap();
    state.finish_query(ticket, None, Err(BridgeError::Disconnected));
    assert!(state.runtime.current.is_none());
    assert_eq!(state.runtime_status(true), "No lab connection.");
    let t = state.begin_runtime(RuntimeAction::Connect).unwrap();
    let mut bad = snapshot("0", SESSION);
    bad.session_id = "0".repeat(32);
    state.finish_query(t, None, Ok(bad));
    assert!(state.runtime.current.is_none());
    assert!(!state.runtime_status(true).contains("loaded"));
}
#[test]
fn valid_local_receipt_is_exact_bound_and_never_applied() {
    let s = local(7, CUSTOM, "loaded");
    assert!(valid_local(&s));
    let req = crate::preset_store::EditRequest::for_snapshot(
        &s,
        crate::preset_store::Operation::Save {
            profile: CUSTOM.into(),
            json: s.current_json.clone().unwrap(),
        },
    );
    // Native constructor is typed and takes no path or generic operation string.
    assert!(format!("{req:?}").contains("expected_revision: 7"));
    crate::preset_compare::assert_pair_fixture();
    let mut manager = with_local(ManagerState::default());
    let confirmed = crate::preset_compare::Comparison::current(&manager).unwrap();
    assert!(confirmed.rows(true).next().is_none());
    use crate::preset_compare::DraftComparison;
    let initial = DraftComparison::current(&manager, Scope::Local).unwrap();
    assert!(initial.rows(true).next().is_none());
    manager.local_draft.text = json(&doc("Proposed"));
    manager.local_draft.dirty = true;
    let preview = DraftComparison::current(&manager, Scope::Local).unwrap();
    assert_eq!(
        preview.rows(true).collect::<Vec<_>>(),
        vec![(
            "preset-draft-name".to_owned(),
            "Preset name: Custom → Proposed".to_owned()
        )]
    );
    assert!(preview.status(true).contains("Saved revision: 7"));
    assert_eq!(
        manager.local_snapshot.as_ref().unwrap().current_json,
        s.current_json
    );
    manager.local_draft.text = "{invalid unsaved draft".into();
    manager.local_draft.dirty = true;
    assert!(DraftComparison::current(&manager, Scope::Local).is_none());
    assert_eq!(
        crate::preset_compare::Comparison::current(&manager),
        Some(confirmed.clone())
    );
    let ticket = manager.begin_local().unwrap();
    assert!(crate::preset_compare::Comparison::current(&manager).is_none());
    assert!(DraftComparison::current(&manager, Scope::Local).is_none());
    manager.finish_local(ticket, Err(LocalError::Invalid), false);
    assert!(manager.local_snapshot.is_some());
    assert!(crate::preset_compare::Comparison::current(&manager).is_none());
    let ticket = manager.begin_local().unwrap();
    manager.finish_local(ticket, Ok(s.clone()), false);
    assert_eq!(
        crate::preset_compare::Comparison::current(&manager),
        Some(confirmed)
    );
    crate::offline_support::assert_policy_fixture(&s);
    let mut state = with_local(ManagerState::default());
    assert_eq!(state.offline_support_snapshot().unwrap().revision, 7);
    let ticket = state.begin_local().unwrap();
    assert!(state.offline_support_snapshot().is_none());
    state.finish_local(ticket, Ok(s.clone()), false);
    assert!(state.offline_support_snapshot().is_some());
    // These ordinary local errors intentionally preserve the previous UI
    // snapshot, but it is not the latest successful receipt for support.
    for error in [
        LocalError::Invalid,
        LocalError::Capacity,
        LocalError::ImmutableBuiltin,
    ] {
        let ticket = state.begin_local().unwrap();
        state.finish_local(ticket, Err(error), false);
        assert!(valid_local(state.local_snapshot.as_ref().unwrap()));
        assert!(state.offline_support_snapshot().is_none());
    }
    let ticket = state.begin_local().unwrap();
    state.finish_local(ticket, Ok(s), false);
    assert!(state.offline_support_snapshot().is_some());
    let connected = with_local(connected());
    assert!(connected.offline_support_snapshot().is_none());
}
#[test]
fn custom_profile_fixtures_require_canonical_v4_and_rfc_variant() {
    use gge_presets::catalog::ProfileId;

    for token in [CUSTOM, OTHER_CUSTOM] {
        assert_eq!(ProfileId::parse(token).unwrap().as_token(), token);
    }
    let valid = local(7, CUSTOM, "loaded");
    assert!(valid_local(&valid));
    // Keep every other field coherent so rejection specifically exercises the UUID.
    for token in [
        "custom:22222222222222222222222222222222",
        "custom:22222222222222228222222222222222", // wrong version only
        "custom:22222222222242222222222222222222", // wrong variant only
    ] {
        assert!(ProfileId::parse(token).is_none());
        let mut malformed = valid.clone();
        malformed.active_profile = Some(token.into());
        malformed.profiles.last_mut().unwrap().id = token.into();
        assert!(!valid_local(&malformed), "{token}");
    }
}
#[test]
fn duplicate_profiles_wrong_gate_and_false_application_refused() {
    assert!(valid_local(&local(7, CUSTOM, "loaded")));
    for mutate in [0, 1, 2, 3, 4, 5, 6] {
        let mut s = local(7, CUSTOM, "loaded");
        match mutate {
            0 => s.profiles.push(s.profiles[0].clone()),
            1 => s.applied = true,
            2 => s.gates[0].requested = true,
            3 => s.gates[1].evidence = "fabricated",
            4 => s.revision = 129,
            5 => s.active_profile = Some("custom:missing".into()),
            6 => s.durability = Some("file_synced_and_visible"),
            _ => unreachable!(),
        };
        assert!(!valid_local(&s), "mutation {mutate}");
    }
}
#[test]
fn recovery_is_read_only_exact_profile_and_has_no_local_cas_authority() {
    let mut state = with_local(ManagerState::default());
    let s = local(7, CUSTOM, "loaded");
    let r = RecoveryExport {
        schema_version: 1,
        revision: s.revision,
        selected_profile: s.active_profile,
        profiles: s.profiles,
        current_json: s.current_json,
        original_json: s.original_json,
        read_only: true,
    };
    assert!(valid_recovery(&r));
    let mut wrong = r.clone();
    wrong.read_only = false;
    assert!(!valid_recovery(&wrong));
    let t = state.begin_local().unwrap();
    state.finish_recovery(t, Ok(r));
    assert!(
        state.recovery.is_some()
            && state.local_snapshot.is_none()
            && state.capture_target().is_none()
    );
}
#[test]
fn dirty_local_draft_not_retargeted_across_revision_or_profile() {
    let dirty = || {
        let mut state = with_local(ManagerState::default());
        assert!(state.edit_parameter(
            Scope::Local,
            Setting::AoIntensity,
            Some(Value::Fraction(0.25))
        ));
        state
    };
    let mut state = dirty();
    assert!(state.can_save_local());
    let old = state.local_draft.origin.clone();
    let text = state.local_draft.text.clone();
    let generation = state.local_draft.generation;
    let t = state.begin_local().unwrap();
    assert!(state.keep_draft_revision().is_none());
    state.finish_local(t, Ok(local(8, CUSTOM, "saved")), false);
    assert_eq!(state.local_draft.origin, old);
    assert_eq!(state.local_draft.text, text);
    assert_eq!(state.local_draft.generation, generation);
    assert!(!state.can_save_local());
    let saved = state.local_snapshot.as_ref().unwrap().current_json.clone();
    assert_eq!(state.keep_draft_revision(), Some(8));
    assert!(state.keep_local_draft());
    assert_eq!(state.local_draft.origin.as_ref().unwrap().revision, 8);
    assert_eq!(state.local_draft.generation, generation + 1);
    assert_eq!(state.local_draft.text, text);
    assert!(state.local_draft.dirty && state.can_save_local());
    assert_eq!(state.local_snapshot.as_ref().unwrap().current_json, saved);
    assert!(state.keep_draft_revision().is_none() && !state.keep_local_draft());
    state.load_local_draft();
    assert!(state.can_save_local());
    state.local_draft.dirty = true;
    let t = state.begin_local().unwrap();
    state.finish_local(t, Ok(local(9, "builtin:natural", "saved")), false);
    assert!(!state.can_save_local());
    assert!(state.capture_target().is_none());
    assert!(state.keep_draft_revision().is_none());

    // Only the one accepted adjacent receipt and unchanged full selected
    // profile identity plus both canonical source documents admit the offer.
    let mut original_changed = local(8, CUSTOM, "saved");
    original_changed.original_json = Some(json(&doc("Different original")));
    let mut renamed = local(8, CUSTOM, "saved");
    renamed.current_json = Some(json(&doc("Renamed")));
    renamed
        .profiles
        .iter_mut()
        .find(|r| r.id == CUSTOM)
        .unwrap()
        .name = "Renamed".to_owned();
    let mut schema_changed = local(8, CUSTOM, "saved");
    let v1 = r#"{"schema_version":1,"preset_name":"Custom","look":"natural","master_enabled":false,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}"#;
    let v1_preset = Preset::from_json(v1.as_bytes()).unwrap();
    schema_changed.current_json = Some(v1.to_owned());
    schema_changed.original_json = Some(v1.to_owned());
    schema_changed
        .profiles
        .iter_mut()
        .find(|r| r.id == CUSTOM)
        .unwrap()
        .schema_version = 1;
    schema_changed.gates = gge_presets::capability::production_gate(&v1_preset)
        .into_iter()
        .map(|g| GateRow {
            id: g.effect.as_str(),
            requested: g.requested,
            effective: g.effective,
            availability: g.availability.as_str(),
            disposition: g.disposition.as_str(),
            evidence: g.evidence.as_str(),
            applied: g.applied,
        })
        .collect();
    let mut store_changed = local(8, CUSTOM, "saved");
    store_changed.store_id = "44444444444444444444444444444444".to_owned();
    for receipt in [
        local(7, CUSTOM, "loaded"),
        local(9, CUSTOM, "saved"),
        original_changed,
        renamed,
        schema_changed,
        store_changed,
    ] {
        assert!(valid_local(&receipt));
        let mut state = dirty();
        let t = state.begin_local().unwrap();
        state.finish_local(t, Ok(receipt), false);
        assert!(state.keep_draft_revision().is_none() && !state.keep_local_draft());
    }
    let mut state = dirty();
    let t = state.begin_local().unwrap();
    state.finish_local(t, Err(LocalError::Invalid), false);
    assert!(state.local_snapshot.is_some()); // retained but not confirmed
    let t = state.begin_local().unwrap();
    state.finish_local(t, Ok(local(8, CUSTOM, "saved")), false);
    assert!(state.keep_draft_revision().is_none());
    let mut state = dirty();
    let t = state.begin_local().unwrap();
    state.finish_local(t, Ok(local(8, CUSTOM, "saved")), true);
    assert!(!state.local_draft.dirty && state.keep_draft_revision().is_none());
    for edit_while_pending in [true, false] {
        let mut state = dirty();
        let text = state.local_draft.text.clone();
        let t = state.begin_local().unwrap();
        if !edit_while_pending {
            state.finish_local(t, Ok(local(8, CUSTOM, "saved")), false);
            assert_eq!(state.keep_draft_revision(), Some(8));
        }
        assert!(state.edit_local_text("{}"));
        assert!(state.edit_local_text(&text));
        if edit_while_pending {
            state.finish_local(t, Ok(local(8, CUSTOM, "saved")), false);
        }
        assert_eq!(state.local_draft.text, text);
        assert!(state.keep_draft_revision().is_none());
    }
    let mut state = dirty();
    let t = state.begin_local().unwrap();
    state.finish_local(t, Ok(local(8, CUSTOM, "saved")), false);
    assert_eq!(state.keep_draft_revision(), Some(8));
    let t = state.begin_local().unwrap();
    state.finish_local(t, Ok(local(9, CUSTOM, "saved")), false);
    assert!(state.keep_draft_revision().is_none());
    let mut state = with_local(connected());
    assert!(state.edit_parameter(
        Scope::Local,
        Setting::AoIntensity,
        Some(Value::Fraction(0.25))
    ));
    let t = state.begin_local().unwrap();
    state.finish_local(t, Ok(local(8, CUSTOM, "saved")), false);
    assert_eq!(state.keep_draft_revision(), Some(8));
    let _capture = state.begin_runtime(RuntimeAction::Capture).unwrap();
    assert!(state.keep_draft_offer.is_none() && state.keep_draft_pending.is_none());
}
#[test]
fn local_timeout_busy_until_actual_settlement_late_receipt_not_adopted() {
    let mut s = with_local(ManagerState::default());
    s.local_draft.dirty = true;
    let draft = s.local_draft.text.clone();
    let ticket = s.begin_local().unwrap();
    assert!(s.expire_local(ticket));
    assert!(s.keep_draft_pending.is_none() && s.keep_draft_offer.is_none());
    assert!(s.local_busy());
    assert!(s.begin_local().is_none());
    assert!(s.local_snapshot.is_none());
    s.finish_local(ticket, Ok(local(8, CUSTOM, "saved")), false);
    assert!(!s.local_busy());
    assert!(s.local_snapshot.is_none());
    assert_eq!(s.local_draft.text, draft);
    assert!(s.local_status(true).contains("Do not retry"));
}
#[test]
fn local_conflict_and_invalid_receipt_do_not_invent_saved_state() {
    let mut s = with_local(ManagerState::default());
    s.local_draft.dirty = true;
    let t = s.begin_local().unwrap();
    s.finish_local(t, Err(LocalError::Conflict), false);
    assert!(s.local_snapshot.is_none() && !s.can_save_local() && s.local_draft.dirty);
    let t = s.begin_local().unwrap();
    let mut bad = local(8, CUSTOM, "saved");
    bad.applied = true;
    s.finish_local(t, Ok(bad), true);
    assert!(s.local_snapshot.is_none());
    assert!(s.local_status(true).contains("unconfirmed"));
}
#[test]
fn runtime_u64_metrics_scope_and_effect_rows_are_exact() {
    let mut s = snapshot("18446744073709551615", SESSION);
    s.metrics_frame_id = Some("18446744073709551615".into());
    s.submitted_frames = "18446744073709551615".into();
    assert!(valid_runtime(&s));
    for v in ["18446744073709551616", "01", "-1", "1.5", " 2", ""] {
        let mut bad = s.clone();
        bad.submitted_frames = v.into();
        assert!(!valid_runtime(&bad));
    }
    let mut bad = s.clone();
    bad.effects[0].applied = true;
    assert!(!valid_runtime(&bad));
    bad = s.clone();
    bad.effects.swap(0, 1);
    assert!(!valid_runtime(&bad));
    bad = s.clone();
    bad.submitted_frames = "0".into();
    assert!(!valid_runtime(&bad));
    bad = s.clone();
    bad.status_frame_id = Some("0".into());
    assert!(!valid_runtime(&bad));
}
#[test]
fn exact_runtime_ack_positive_frame_request_and_revision_delta() {
    let s = connected();
    let target = s.runtime.target().unwrap();
    let valid = ack(RuntimeAction::Reset(EffectId::G01));
    assert!(matches_ack(
        &valid,
        &target,
        RuntimeAction::Reset(EffectId::G01)
    ));
    for mode in 0..8 {
        let mut bad = valid.clone();
        match mode {
            0 => bad.frame_id = "0".into(),
            1 => bad.request_id = "0".into(),
            2 => bad.expected_revision = "1".into(),
            3 => bad.runtime_revision = "2".into(),
            4 => bad.session_id = OTHER.into(),
            5 => bad.operation = "apply_config",
            6 => bad.effect = Some("G02"),
            7 => bad.applied = true,
            _ => unreachable!(),
        };
        assert!(!matches_ack(
            &bad,
            &target,
            RuntimeAction::Reset(EffectId::G01)
        ));
    }
}
#[test]
fn capture_partial_local_failure_keeps_actual_ack_and_clears_cas_target() {
    let mut s = with_local(connected());
    let target = s.runtime.target().unwrap();
    let destination = s.capture_target().unwrap();
    let t = s.begin_runtime(RuntimeAction::Capture).unwrap();
    s.finish_capture(
        t,
        &target,
        &destination,
        Ok(SaveOutcome {
            ack: ack(RuntimeAction::Capture),
            local: LocalPersist::Failed {
                code: LocalError::Conflict,
            },
        }),
    );
    assert!(s.runtime.last_ack.is_some() && s.local_snapshot.is_none() && !s.local_busy());
    assert!(crate::preset_compare::DraftComparison::current(&s, Scope::Runtime).is_none());
    assert!(
        s.runtime_status(true)
            .contains("local save was not confirmed")
    );
}
#[test]
fn capture_local_receipt_matches_exact_intent_except_local_name() {
    let mut s = with_local(connected());
    let target = s.runtime.target().unwrap();
    let destination = s.capture_target().unwrap();
    let t = s.begin_runtime(RuntimeAction::Capture).unwrap();
    let saved = local(8, CUSTOM, "saved");
    let a = ack(RuntimeAction::Capture);
    assert!(matches_local_receipt(&a, &saved, &destination));
    let mut wrong = saved.clone();
    wrong.revision = 9;
    assert!(!matches_local_receipt(&a, &wrong, &destination));
    wrong = saved.clone();
    wrong.store_id = "3".repeat(32);
    assert!(!matches_local_receipt(&a, &wrong, &destination));
    s.finish_capture(
        t,
        &target,
        &destination,
        Ok(SaveOutcome {
            ack: a,
            local: LocalPersist::Receipt {
                snapshot: Box::new(saved),
            },
        }),
    );
    assert_eq!(s.local_snapshot.as_ref().unwrap().revision, 8);
    assert!(!s.local_busy());
}
#[test]
fn connect_refresh_exact_session_no_retarget() {
    let mut s = connected();
    let t = s.begin_runtime(RuntimeAction::Refresh).unwrap();
    s.finish_query(t, Some(SESSION), Ok(snapshot("0", OTHER)));
    assert!(s.runtime.current.is_none() && s.runtime_status(true).contains("session changed"));
    let t = s.begin_runtime(RuntimeAction::Connect).unwrap();
    s.finish_query(t, None, Ok(snapshot("0", OTHER)));
    assert_eq!(s.runtime.target().unwrap().session, OTHER);
}
#[test]
fn apply_reset_capture_correlate_target_and_draft_without_fabricated_metrics() {
    let mut s = connected();
    let target = s.runtime.target().unwrap();
    assert!(s.runtime.can_apply());
    let t = s.begin_runtime(RuntimeAction::Apply).unwrap();
    assert!(crate::preset_compare::DraftComparison::current(&s, Scope::Runtime).is_none());
    s.finish_ack(t, &target, Ok(ack(RuntimeAction::Apply)));
    assert_eq!(s.runtime.current.as_ref().unwrap().revision, "1");
    assert!(s.runtime.snapshot.is_none() && s.runtime.last_ack.is_some());
    let preview = crate::preset_compare::DraftComparison::current(&s, Scope::Runtime).unwrap();
    assert!(preview.status(true).contains("Runtime ACK revision: 1"));
    assert!(preview.rows(true).next().is_none());
}
#[test]
fn mutation_timeout_and_conflict_reconcile_without_retry() {
    let mut s = connected();
    let target = s.runtime.target().unwrap();
    let t = s
        .begin_runtime(RuntimeAction::Reset(EffectId::G01))
        .unwrap();
    assert!(s.expire_runtime(t));
    assert!(s.runtime_busy() && s.runtime.current.is_none());
    assert!(s.begin_runtime(RuntimeAction::Connect).is_none());
    s.finish_ack(t, &target, Ok(ack(RuntimeAction::Reset(EffectId::G01))));
    assert!(!s.runtime_busy() && s.runtime.last_ack.is_none());
    assert!(s.runtime_status(true).contains("Do not retry"));
    let mut s = connected();
    let t = s
        .begin_runtime(RuntimeAction::Reset(EffectId::G01))
        .unwrap();
    s.finish_ack(t, &target, Err(BridgeError::Conflict));
    assert!(s.runtime.current.is_none() && s.runtime_status(true).contains("revision changed"));
}
#[test]
fn wrong_session_revision_operation_effect_or_local_rejected() {
    let mut s = connected();
    let target = s.runtime.target().unwrap();
    let t = s
        .begin_runtime(RuntimeAction::Reset(EffectId::G01))
        .unwrap();
    s.finish_ack(t, &target, Ok(ack(RuntimeAction::Reset(EffectId::G02))));
    assert!(s.runtime.current.is_none() && s.runtime.last_ack.is_none());
    let mut disconnected = connected();
    assert!(disconnected.begin_runtime(RuntimeAction::Capture).is_none());
}
#[test]
fn dirty_runtime_draft_and_metrics_remain_stale_after_ack_or_disconnect() {
    let mut s = connected();
    s.runtime.draft.dirty = true;
    let origin = s.runtime.draft.origin.clone();
    let target = s.runtime.target().unwrap();
    let t = s
        .begin_runtime(RuntimeAction::Reset(EffectId::G01))
        .unwrap();
    s.finish_ack(t, &target, Ok(ack(RuntimeAction::Reset(EffectId::G01))));
    assert_eq!(s.runtime.draft.origin, origin);
    assert!(!s.runtime.can_apply() && s.runtime.snapshot.is_none());
    assert!(crate::preset_compare::DraftComparison::current(&s, Scope::Runtime).is_none());
    let text = s.runtime.draft.text.clone();
    s.disconnect();
    assert_eq!(s.runtime.draft.text, text);
    assert!(s.runtime.current.is_none() && s.runtime.last_ack.is_none());
}
#[test]
fn late_reply_generation_and_capture_share_local_lease_until_native_settlement() {
    let mut s = with_local(connected());
    let target = s.runtime.target().unwrap();
    let local = s.capture_target().unwrap();
    let pending = s.begin_runtime(RuntimeAction::Capture).unwrap();
    assert!(s.local_busy() && s.begin_local().is_none());
    s.disconnect();
    assert!(s.local_busy() && s.runtime_busy() && s.local_snapshot.is_none());
    s.finish_capture(
        pending,
        &target,
        &local,
        Ok(SaveOutcome {
            ack: ack(RuntimeAction::Capture),
            local: LocalPersist::Receipt {
                snapshot: Box::new(super::tests::local(8, CUSTOM, "saved")),
            },
        }),
    );
    assert!(
        !s.local_busy()
            && !s.runtime_busy()
            && s.local_snapshot.is_none()
            && s.runtime.last_ack.is_none()
    );
    let next = s.begin_runtime(RuntimeAction::Connect).unwrap();
    s.finish_ack(
        pending,
        &target,
        Ok(ack(RuntimeAction::Reset(EffectId::G01))),
    );
    assert!(s.runtime_busy());
    s.finish_query(next, None, Ok(snapshot("0", OTHER)));
    assert_eq!(s.runtime.target().unwrap().session, OTHER);
}
#[test]
fn native_request_settlement_timeout_does_not_unlock_earlier() {
    let mut s = with_local(connected());
    let target = s.runtime.target().unwrap();
    let local = s.capture_target().unwrap();
    let pending = s.begin_runtime(RuntimeAction::Capture).unwrap();
    assert!(s.expire_runtime(pending));
    assert!(s.local_busy() && s.runtime_busy());
    assert!(s.begin_local().is_none() && s.begin_runtime(RuntimeAction::Connect).is_none());
    s.finish_capture(pending, &target, &local, Err(BridgeError::Uncertain));
    assert!(!s.local_busy() && !s.runtime_busy());
}
#[test]
fn bilingual_receipts_include_real_epoch_revision_and_no_effects() {
    let mut s = connected();
    let target = s.runtime.target().unwrap();
    let t = s
        .begin_runtime(RuntimeAction::Reset(EffectId::G01))
        .unwrap();
    s.finish_ack(t, &target, Ok(ack(RuntimeAction::Reset(EffectId::G01))));
    assert!(s.runtime.session_receipt(false).contains("Сессия стенда"));
    assert!(s.runtime.session_receipt(true).contains(SESSION));
    assert!(s.runtime.ack_receipt(false).contains("Сброс эффекта (G01)"));
    assert!(
        s.runtime
            .ack_receipt(true)
            .contains("Game effects applied: No")
            && s.runtime.ack_receipt(true).contains("ACK frame: 5")
    );
}

#[test]
fn old_render_binding_refuses_new_store_profile_revision_and_runtime_epoch() {
    let mut state = with_local(connected());
    let bound = state.action_binding();
    assert!(state.local_editor_enabled() && state.runtime_editor_enabled());
    let t = state.begin_local().unwrap();
    // Stale visible actions cannot proceed after acquisition before paint.
    assert_ne!(bound, state.action_binding());
    assert!(!state.local_editor_enabled());
    state.finish_local(t, Ok(local(8, CUSTOM, "saved")), false);
    assert_ne!(bound, state.action_binding());
    assert!(state.local_editor_enabled());
    let next = state.action_binding();
    let t = state.begin_runtime(RuntimeAction::Refresh).unwrap();
    state.finish_query(t, Some(SESSION), Ok(snapshot("1", SESSION)));
    assert_ne!(next, state.action_binding());
    let next = state.action_binding();
    state.disconnect();
    let t = state.begin_runtime(RuntimeAction::Connect).unwrap();
    state.finish_query(t, None, Ok(snapshot("1", SESSION)));
    // Even identical session/revision re-observation does not authorize an old
    // rendered mutation after explicit disconnect/reconnect.
    assert_ne!(next, state.action_binding());
}
#[test]
fn editor_writes_stay_locked_until_actual_capture_worker_settlement() {
    let mut state = with_local(connected());
    state.local_draft.dirty = true;
    state.runtime.draft.dirty = true;
    let local = state.local_draft.text.clone();
    let runtime = state.runtime.draft.text.clone();
    let target = state.runtime.target().unwrap();
    let destination = state.capture_target().unwrap();
    let pending = state.begin_runtime(RuntimeAction::Capture).unwrap();
    assert!(!state.local_editor_enabled() && !state.runtime_editor_enabled());
    assert!(state.expire_runtime(pending));
    assert!(!state.local_editor_enabled() && !state.runtime_editor_enabled());
    state.finish_capture(pending, &target, &destination, Err(BridgeError::Uncertain));
    // Both authorities invalidated at deadline; drafts remain readable, not
    // silently rebound to a late native receipt.
    assert!(!state.local_editor_enabled() && !state.runtime_editor_enabled());
    assert_eq!(state.local_draft.text, local);
    assert_eq!(state.runtime.draft.text, runtime);
    assert!(!state.local_busy() && !state.runtime_busy());
}

#[test]
fn metric_frame_gaps_are_valid_but_impossible_order_and_empty_witnesses_refuse() {
    let mut gap = snapshot("0", SESSION);
    gap.submitted_frames = "12".into();
    gap.metrics_frame_id = Some("14".into());
    gap.status_frame_id = Some("13".into());
    assert!(
        valid_runtime(&gap),
        "frame IDs may have gaps from submitted count"
    );
    let mut empty = gap.clone();
    empty.submitted_frames = "0".into();
    empty.metrics_frame_id = None;
    empty.status_frame_id = None;
    empty.cpu_submit_ns = None;
    assert!(
        valid_runtime(&empty),
        "before first frame all metrics may be absent"
    );
    for mode in 0..6 {
        let mut bad = if mode >= 3 {
            empty.clone()
        } else {
            gap.clone()
        };
        match mode {
            0 => bad.metrics_frame_id = Some("11".into()),
            1 => bad.metrics_frame_id = Some("12".into()),
            2 => bad.metrics_frame_id = None,
            3 => bad.metrics_frame_id = Some("1".into()),
            4 => bad.status_frame_id = Some("1".into()),
            5 => bad.cpu_submit_ns = Some("0".into()),
            _ => unreachable!(),
        }
        assert!(!valid_runtime(&bad), "invalid observation case {mode}");
    }
}

#[test]
fn capture_unchanged_receipt_requires_same_revision_exact_custom_profile_and_intent() {
    let mut state = with_local(connected());
    let target = state.runtime.target().unwrap();
    let destination = state.capture_target().unwrap();
    let result_ack = ack(RuntimeAction::Capture);
    let unchanged = local(7, CUSTOM, "unchanged");
    assert!(valid_local(&unchanged));
    assert!(matches_local_receipt(&result_ack, &unchanged, &destination));
    let wrong_revision = local(8, CUSTOM, "unchanged");
    assert!(!matches_local_receipt(
        &result_ack,
        &wrong_revision,
        &destination
    ));
    let wrong_builtin = local(7, "builtin:natural", "unchanged");
    assert!(valid_local(&wrong_builtin));
    assert!(!matches_local_receipt(
        &result_ack,
        &wrong_builtin,
        &destination
    ));
    let other = OTHER_CUSTOM;
    let mut wrong_profile = unchanged.clone();
    wrong_profile.active_profile = Some(other.to_owned());
    wrong_profile.profiles.last_mut().unwrap().id = other.to_owned();
    assert!(valid_local(&wrong_profile));
    assert!(!matches_local_receipt(
        &result_ack,
        &wrong_profile,
        &destination
    ));
    let different_preset = Preset::builtin(BuiltinProfile::Cinematic)
        .unwrap()
        .with_name("Custom")
        .unwrap();
    let mut wrong_intent = unchanged.clone();
    wrong_intent.current_json = Some(json(&different_preset));
    wrong_intent.gates = gge_presets::capability::production_gate(&different_preset)
        .into_iter()
        .map(|g| GateRow {
            id: g.effect.as_str(),
            requested: g.requested,
            effective: g.effective,
            availability: g.availability.as_str(),
            disposition: g.disposition.as_str(),
            evidence: g.evidence.as_str(),
            applied: g.applied,
        })
        .collect();
    assert!(valid_local(&wrong_intent));
    assert!(!matches_local_receipt(
        &result_ack,
        &wrong_intent,
        &destination
    ));
    let t = state.begin_runtime(RuntimeAction::Capture).unwrap();
    state.finish_capture(
        t,
        &target,
        &destination,
        Ok(SaveOutcome {
            ack: result_ack,
            local: LocalPersist::Receipt {
                snapshot: Box::new(unchanged),
            },
        }),
    );
    assert_eq!(state.local_snapshot.as_ref().unwrap().revision, 7);
    assert!(state.runtime_status(true).contains("already matches"));
}

#[test]
fn explicit_same_byte_local_rebind_increments_authority_but_dirty_retention_does_not() {
    let mut state = with_local(ManagerState::default());
    let old_origin = state.local_draft.origin.clone();
    let old_generation = state.local_draft.generation;
    let other = OTHER_CUSTOM;
    let same_bytes = json(&doc("Other"));
    state.local_draft.text = same_bytes.clone();
    state.local_draft.dirty = true;
    let mut selected = local(8, CUSTOM, "saved");
    selected.active_profile = Some(other.to_owned());
    selected.current_json = Some(same_bytes.clone());
    selected.profiles.push(ProfileRow {
        id: other.to_owned(),
        name: "Other".to_owned(),
        schema_version: 2,
        builtin: false,
    });
    assert!(valid_local(&selected));
    let t = state.begin_local().unwrap();
    state.finish_local(t, Ok(selected), false);
    assert_eq!(state.local_draft.origin, old_origin);
    assert_eq!(state.local_draft.generation, old_generation);
    assert_eq!(state.local_draft.text, same_bytes);
    assert!(!state.can_save_local());
    assert!(crate::preset_compare::DraftComparison::current(&state, Scope::Local).is_none());
    let old_binding = state.action_binding();
    let review = state
        .review_draft_replacement(DraftReplacementKind::LocalSaved, &same_bytes, 10)
        .unwrap();
    // An ABA editor edit, even to the same bytes, must retire the old review.
    assert!(!state.confirm_draft_replacement(review, &same_bytes, 12));
    assert_eq!(state.action_binding(), old_binding);
    assert!(state.local_draft.dirty && state.local_draft.text == same_bytes);
    let review = state
        .review_draft_replacement(DraftReplacementKind::LocalSaved, &same_bytes, 12)
        .unwrap();
    assert!(state.confirm_draft_replacement(review, &same_bytes, 12));
    assert_eq!(state.local_draft.text, same_bytes);
    assert!(!state.local_draft.dirty);
    assert!(state.local_draft.generation > old_generation);
    assert_eq!(state.local_draft.origin.as_ref().unwrap().profile, other);
    assert_ne!(state.action_binding(), old_binding);
    assert!(state.can_save_local());

    // Typed local editing preserves the authoritative receipt and uses only
    // the same bound draft. No persistence happens before explicit Save.
    let target = state.local_draft.origin.clone();
    let before = state.local_draft.generation;
    let saved = state.local_snapshot.as_ref().unwrap().current_json.clone();
    let setting = Setting::AoIntensity;
    assert!(state.edit_parameter(Scope::Local, setting, Some(Value::Fraction(0.25))));
    assert_eq!(state.local_draft.origin, target);
    assert_eq!(state.local_draft.generation, before + 1);
    assert!(state.local_draft.dirty && state.can_save_local());
    assert!(
        crate::preset_compare::DraftComparison::current(&state, Scope::Local)
            .unwrap()
            .rows(true)
            .any(|(id, label)| id == "preset-draft-G02-intensity" && label.ends_with("0 → 0.25"))
    );
    assert_eq!(state.local_snapshot.as_ref().unwrap().current_json, saved);
    assert_eq!(
        state
            .parameter_view(Scope::Local)
            .unwrap()
            .preset
            .setting(setting),
        Some(Value::Fraction(0.25))
    );
    assert!(state.edit_parameter(Scope::Local, setting, None));
    assert_eq!(
        state
            .parameter_view(Scope::Local)
            .unwrap()
            .preset
            .setting(setting),
        Some(Value::Fraction(0.0))
    );
    let t = state.begin_local().unwrap();
    assert!(!state.edit_parameter(Scope::Local, setting, Some(Value::Fraction(0.5))));
    state.finish_local(t, Ok(local(9, "builtin:natural", "loaded")), false);
    assert!(!state.parameter_view(Scope::Local).unwrap().writable());
    assert!(!state.edit_parameter(Scope::Local, setting, Some(Value::Fraction(0.5))));
}

#[test]
fn dirty_runtime_origin_survives_actual_new_epoch_then_same_byte_explicit_load_rebinds() {
    let mut state = connected();
    state.runtime.draft.dirty = true;
    let same_bytes = state.runtime.draft.text.clone();
    let origin = state.runtime.draft.origin.clone();
    let generation = state.runtime.draft.generation;
    let old_review = state
        .review_draft_replacement(DraftReplacementKind::RuntimeCurrent, &same_bytes, 1)
        .unwrap();
    let t = state.begin_runtime(RuntimeAction::Refresh).unwrap();
    assert!(!state.matches_draft_replacement(&old_review, &same_bytes, 1));
    state.finish_query(t, Some(SESSION), Ok(snapshot("0", OTHER)));
    assert!(state.runtime.current.is_none());
    let t = state.begin_runtime(RuntimeAction::Connect).unwrap();
    state.finish_query(t, None, Ok(snapshot("0", OTHER)));
    assert_eq!(state.runtime.target().as_ref().unwrap().session, OTHER);
    assert_eq!(state.runtime.draft.text, same_bytes);
    assert_eq!(state.runtime.draft.origin, origin);
    assert_eq!(state.runtime.draft.generation, generation);
    assert!(!state.runtime.can_apply());
    assert!(!state.edit_parameter(Scope::Runtime, Setting::Master, Some(Value::Bool(false))));
    assert_eq!(state.runtime.draft.generation, generation);
    let old_binding = state.action_binding();
    assert!(!state.confirm_draft_replacement(old_review, &same_bytes, 1));
    assert_eq!(state.action_binding(), old_binding);
    let review = state
        .review_draft_replacement(DraftReplacementKind::RuntimeCurrent, &same_bytes, 1)
        .unwrap();
    assert!(state.confirm_draft_replacement(review, &same_bytes, 1));
    assert_eq!(state.runtime.draft.text, same_bytes);
    assert_eq!(state.runtime.draft.origin.as_ref().unwrap().session, OTHER);
    assert!(state.runtime.draft.generation > generation);
    assert!(!state.runtime.draft.dirty);
    assert_ne!(state.action_binding(), old_binding);
    assert!(state.runtime.can_apply());

    // Actual typed runtime draft remains separate from observed peer state.
    let target = state.runtime.target();
    let current = state.runtime.current.as_ref().unwrap().config.clone();
    let setting = Setting::CloudCoverage;
    assert!(state.edit_parameter(Scope::Runtime, setting, Some(Value::Fraction(0.75))));
    assert!(state.runtime.draft.dirty && state.runtime.can_apply());
    assert_eq!(state.runtime.draft.origin, target);
    assert_eq!(state.runtime.current.as_ref().unwrap().config, current);
    assert!(state.runtime.last_ack.is_none() && !state.runtime_busy());
    let preview = crate::preset_compare::DraftComparison::current(&state, Scope::Runtime).unwrap();
    assert!(
        preview
            .status(true)
            .contains("Runtime snapshot revision: 0")
    );
    assert!(
        preview
            .rows(true)
            .any(|(id, label)| id == "runtime-draft-G08-coverage" && label.ends_with("0 → 0.75"))
    );
    assert!(state.runtime.last_ack.is_none());
    assert!(state.edit_parameter(Scope::Runtime, setting, None));
    assert_eq!(state.runtime.draft.text, current);
    state.runtime.draft.text = "{".to_owned();
    assert!(!state.edit_parameter(Scope::Runtime, setting, Some(Value::Fraction(0.5))));
    assert_eq!(state.runtime.draft.text, "{");
    assert!(crate::preset_compare::DraftComparison::current(&state, Scope::Runtime).is_none());

    let mut state = with_local(state);
    let choice = DraftReplacementKind::RuntimeLocalSaved;
    assert!(!state.can_review_draft_replacement(choice, "{", u64::MAX));
    let review = state.review_draft_replacement(choice, "{", 4).unwrap();
    let lease = state.begin_local().unwrap();
    assert!(!state.matches_draft_replacement(&review, "{", 4));
    state.finish_local(lease, Err(LocalError::Invalid), false);
    assert!(state.local_snapshot.is_some());
    assert!(!state.confirm_draft_replacement(review, "{", 4));
    assert!(state.review_draft_replacement(choice, "{", 4).is_none());
    assert!(state.runtime.draft.dirty && state.runtime.draft.text == "{");
    let lease = state.begin_local().unwrap();
    state.finish_local(lease, Ok(local(7, CUSTOM, "loaded")), false);
    let saved = state
        .local_snapshot
        .as_ref()
        .unwrap()
        .current_json
        .clone()
        .unwrap();
    let review = state.review_draft_replacement(choice, "{", 4).unwrap();
    assert!(state.confirm_draft_replacement(review, "{", 4));
    assert!(state.runtime.draft.dirty && state.runtime.draft.text == saved);
    assert_eq!(state.runtime.current.as_ref().unwrap().config, current);
    assert_eq!(state.runtime.draft.origin, target);
    assert!(state.runtime.last_ack.is_none() && !state.runtime_busy());
    assert_eq!(state.local_snapshot.as_ref().unwrap().revision, 7);
}

#[test]
fn apply_ack_rebinds_clean_draft_but_capture_ack_keeps_old_dirty_history_generation() {
    let mut apply = connected();
    apply.runtime.draft.dirty = true;
    let original = apply.runtime.draft.text.clone();
    let generation = apply.runtime.draft.generation;
    let t = apply.begin_runtime(RuntimeAction::Apply).unwrap();
    let target = apply.runtime.target().unwrap();
    apply.finish_ack(t, &target, Ok(ack(RuntimeAction::Apply)));
    assert_eq!(apply.runtime.draft.text, original);
    assert!(!apply.runtime.draft.dirty);
    assert_eq!(apply.runtime.draft.origin.as_ref().unwrap().revision, "1");
    assert!(apply.runtime.draft.generation > generation);
    assert!(apply.runtime.can_apply());

    let mut capture = with_local(connected());
    capture.runtime.draft.text = json(&doc("Unsaved Runtime"));
    capture.runtime.draft.dirty = true;
    let text = capture.runtime.draft.text.clone();
    let origin = capture.runtime.draft.origin.clone();
    let generation = capture.runtime.draft.generation;
    let target = capture.runtime.target().unwrap();
    let destination = capture.capture_target().unwrap();
    let t = capture.begin_runtime(RuntimeAction::Capture).unwrap();
    capture.finish_capture(
        t,
        &target,
        &destination,
        Ok(SaveOutcome {
            ack: ack(RuntimeAction::Capture),
            local: LocalPersist::Receipt {
                snapshot: Box::new(local(7, CUSTOM, "unchanged")),
            },
        }),
    );
    assert_eq!(capture.runtime.draft.text, text);
    assert_eq!(capture.runtime.draft.origin, origin);
    assert_eq!(capture.runtime.draft.generation, generation);
    assert!(capture.runtime.draft.dirty && capture.runtime.can_apply());
}

#[test]
fn advanced_report_requires_exact_target_and_real_worker_settlement() {
    use crate::advanced_diagnostics::{ReportStatus, fixture_report};
    let mut state = connected();
    let target = state.runtime.target().unwrap();
    let read = state.begin_runtime(RuntimeAction::Diagnostics).unwrap();
    assert!(state.runtime_busy() && !state.can_export_diagnostics());
    state.finish_diagnostics(read, &target, Ok(fixture_report(target.clone())));
    assert!(state.can_export_diagnostics());
    assert_eq!(state.advanced.status, ReportStatus::Ready);
    let bytes = state.copy_diagnostics().unwrap();
    assert!(!bytes.text().contains(&target.session));
    let export = state
        .begin_runtime(RuntimeAction::ExportDiagnostics)
        .unwrap();
    assert!(state.begin_diagnostic_write(export).is_some());
    assert!(state.begin_diagnostic_write(export).is_none());
    assert!(state.begin_runtime(RuntimeAction::Refresh).is_none());
    assert!(state.expire_runtime(export));
    assert!(state.runtime_busy() && !state.can_export_diagnostics());
    assert_eq!(state.advanced.status, ReportStatus::Uncertain);
    state.finish_diagnostic_export(export, ReportStatus::Saved);
    assert!(!state.runtime_busy());
    assert_eq!(state.advanced.status, ReportStatus::Uncertain);
    assert!(!state.can_export_diagnostics());
    let fresh = state.begin_runtime(RuntimeAction::Diagnostics).unwrap();
    state.finish_diagnostics(fresh, &target, Ok(fixture_report(target.clone())));
    assert!(state.can_export_diagnostics());
    let refresh = state.begin_runtime(RuntimeAction::Refresh).unwrap();
    assert!(state.advanced.report.is_none());
    state.finish_query(refresh, Some(&target.session), Ok(snapshot("0", SESSION)));
    assert!(!state.can_export_diagnostics());
}
#[test]
fn advanced_stale_read_or_file_choice_cannot_retarget_after_disconnect() {
    use crate::advanced_diagnostics::{ReportStatus, fixture_report};
    let mut state = connected();
    let target = state.runtime.target().unwrap();
    let read = state.begin_runtime(RuntimeAction::Diagnostics).unwrap();
    state.disconnect();
    assert!(state.runtime_busy());
    state.finish_diagnostics(read, &target, Ok(fixture_report(target.clone())));
    assert!(!state.runtime_busy() && !state.can_export_diagnostics());
    let connect = state.begin_runtime(RuntimeAction::Connect).unwrap();
    state.finish_query(connect, None, Ok(snapshot("0", OTHER)));
    let new_target = state.runtime.target().unwrap();
    let read = state.begin_runtime(RuntimeAction::Diagnostics).unwrap();
    state.finish_diagnostics(read, &new_target, Ok(fixture_report(target.clone())));
    assert!(state.runtime.current.is_none());
    assert_eq!(state.advanced.status, ReportStatus::Unavailable);
    let mut state = connected();
    let target = state.runtime.target().unwrap();
    let read = state.begin_runtime(RuntimeAction::Diagnostics).unwrap();
    state.finish_diagnostics(read, &target, Ok(fixture_report(target.clone())));
    let choose = state
        .begin_runtime(RuntimeAction::ExportDiagnostics)
        .unwrap();
    state.disconnect();
    assert!(state.begin_diagnostic_write(choose).is_none());
    assert!(state.runtime_busy());
    state.finish_diagnostic_export(choose, ReportStatus::Canceled);
    assert!(!state.runtime_busy() && !state.can_export_diagnostics());

    // Optional GPU read owns the same runtime lease. Only a correlated
    // unavailable observation retains the previous v1 target.
    let unavailable = |read_frame| Ok(OwnedGpuRead::Unavailable { read_frame });
    let mut gpu = connected();
    let target = gpu.runtime.target().unwrap();
    assert_eq!(gpu.runtime.known_gpu_frame_floor(&target), Some(2));
    gpu.runtime.last_ack = Some(ack(RuntimeAction::Capture));
    assert_eq!(gpu.runtime.known_gpu_frame_floor(&target), Some(5));
    gpu.runtime.last_ack = Some(ack(RuntimeAction::Apply));
    assert_eq!(gpu.runtime.known_gpu_frame_floor(&target), Some(2));
    let mut before_submission = snapshot("0", SESSION);
    before_submission.status_frame_id = None;
    before_submission.metrics_frame_id = None;
    before_submission.submitted_frames = "0".into();
    before_submission.cpu_submit_ns = None;
    assert!(valid_runtime(&before_submission));
    gpu.runtime.accept_snapshot(before_submission);
    assert_eq!(gpu.runtime.known_gpu_frame_floor(&target), None);
    let read = gpu.begin_runtime(RuntimeAction::ReadGpuMetrics).unwrap();
    assert!(matches!(
        gpu.gpu_observation(),
        Some(GpuObservation::Reading)
    ));
    assert!(gpu.begin_runtime(RuntimeAction::Refresh).is_none());
    gpu.finish_gpu_metrics(read, &target, unavailable(Some(3)));
    assert_eq!(gpu.runtime.target().as_ref(), Some(&target));
    assert_eq!(gpu.runtime.known_gpu_frame_floor(&target), Some(3));
    assert!(matches!(
        gpu.gpu_observation(),
        Some(GpuObservation::Unavailable)
    ));
    let repeated = gpu.begin_runtime(RuntimeAction::ReadGpuMetrics).unwrap();
    assert_eq!(gpu.runtime.known_gpu_frame_floor(&target), Some(3));
    gpu.finish_gpu_metrics(repeated, &target, unavailable(None));
    assert_eq!(gpu.runtime.known_gpu_frame_floor(&target), Some(3));
    let duplicate = gpu.begin_runtime(RuntimeAction::ReadGpuMetrics).unwrap();
    gpu.finish_gpu_metrics(duplicate, &target, unavailable(Some(3)));
    assert!(gpu.runtime.target().is_none() && gpu.gpu_observation().is_none());
    assert!(gpu.runtime.gpu_read_floor.is_none());

    let mut gpu = connected();
    let target = gpu.runtime.target().unwrap();
    let read = gpu.begin_runtime(RuntimeAction::ReadGpuMetrics).unwrap();
    gpu.finish_gpu_metrics(read, &target, unavailable(Some(3)));
    let reset = gpu
        .begin_runtime(RuntimeAction::Reset(EffectId::G01))
        .unwrap();
    gpu.finish_ack(reset, &target, Ok(ack(RuntimeAction::Reset(EffectId::G01))));
    let target = gpu.runtime.target().unwrap();
    assert!(gpu.runtime.gpu_read_floor.is_none());
    assert!(gpu.gpu_history().unwrap().reads().is_empty());
    assert_eq!(gpu.runtime.known_gpu_frame_floor(&target), Some(5));
    let read = gpu.begin_runtime(RuntimeAction::ReadGpuMetrics).unwrap();
    gpu.finish_gpu_metrics(read, &target, unavailable(Some(6)));
    let slow = gpu.begin_runtime(RuntimeAction::ReadGpuMetrics).unwrap();
    assert!(gpu.expire_runtime(slow) && gpu.runtime_busy());
    gpu.finish_gpu_metrics(slow, &target, unavailable(Some(7)));
    assert!(gpu.runtime.target().is_none() && gpu.gpu_observation().is_none());
    assert!(gpu.runtime.gpu_read_floor.is_none() && !gpu.runtime_busy());
    assert!(gpu.gpu_history().is_none() && gpu.runtime.gpu_history.reads().is_empty());

    // Local history is a projection of explicit, successful read receipts,
    // not of UI timer ticks, read-frame durations or imported standalone rows.
    use crate::owned_gpu_history::{FRAME_SPAN, ReadOutcome, TIMING_SPAN};
    use gge_ipc::protocol::{
        OwnedGpuAttempt, OwnedGpuAttemptOutcome, OwnedGpuBackend, OwnedGpuCaptureState,
        OwnedGpuFreshness, OwnedGpuReceipt, OwnedGpuRoute, OwnedGpuSample, OwnedGpuSnapshot,
    };
    let mut gpu = connected();
    let target = gpu.runtime.target().unwrap();
    let settled = |sample_frame, snapshot_frame, backend, route, ticks, freshness| {
        let sample = OwnedGpuSample {
            frame_id: sample_frame,
            revision: 0,
            route,
            start_tick: 0,
            end_tick: ticks,
            frequency_hz: 1,
            freshness,
        };
        let snapshot = OwnedGpuSnapshot {
            frame_id: snapshot_frame,
            revision: 0,
            route: if freshness == OwnedGpuFreshness::Historical {
                OwnedGpuRoute::Original
            } else {
                route
            },
            backend: Some(backend),
            capture_state: OwnedGpuCaptureState::Collecting,
            latest_attempt: Some(OwnedGpuAttempt {
                ordinal: 0,
                intended_frame: sample_frame,
                accepted: Some(OwnedGpuReceipt {
                    frame_id: sample_frame,
                    revision: 0,
                    route,
                }),
                outcome: OwnedGpuAttemptOutcome::Calibrated,
            }),
            latest_calibrated: Some(sample),
        };
        Ok(OwnedGpuRead::Settled(OwnedGpuReading::fixture(
            target.clone(),
            snapshot_frame + 1,
            snapshot,
        )))
    };
    let read = |state: &mut ManagerState, result| {
        let ticket = state.begin_runtime(RuntimeAction::ReadGpuMetrics).unwrap();
        state.finish_gpu_metrics(ticket, &target, result);
    };
    use OwnedGpuBackend::{Hardware, Warp};
    use OwnedGpuFreshness::{EarlierSameRevisionAndRoute, ExactAcceptedFrame, Historical};
    use OwnedGpuRoute::{Cold, Warm};
    read(&mut gpu, settled(3, 3, Warp, Cold, 0, ExactAcceptedFrame));
    read(
        &mut gpu,
        settled(3, 4, Warp, Cold, 0, EarlierSameRevisionAndRoute),
    );
    read(&mut gpu, settled(3, 5, Warp, Cold, 0, Historical));
    assert_eq!(gpu.gpu_history().unwrap().samples().len(), 1);
    read(&mut gpu, unavailable(Some(7)));
    read(&mut gpu, unavailable(None));
    let disabled = OwnedGpuSnapshot {
        frame_id: 7,
        revision: 0,
        route: OwnedGpuRoute::Original,
        backend: None,
        capture_state: OwnedGpuCaptureState::Disabled,
        latest_attempt: None,
        latest_calibrated: None,
    };
    read(
        &mut gpu,
        Ok(OwnedGpuRead::Settled(OwnedGpuReading::fixture(
            target.clone(),
            8,
            disabled,
        ))),
    );
    let pending = OwnedGpuSnapshot {
        frame_id: 9,
        revision: 0,
        route: Cold,
        backend: Some(Warp),
        capture_state: OwnedGpuCaptureState::Collecting,
        latest_attempt: Some(OwnedGpuAttempt {
            ordinal: 1,
            intended_frame: 9,
            accepted: Some(OwnedGpuReceipt {
                frame_id: 9,
                revision: 0,
                route: Cold,
            }),
            outcome: OwnedGpuAttemptOutcome::Pending,
        }),
        latest_calibrated: None,
    };
    read(
        &mut gpu,
        Ok(OwnedGpuRead::Settled(OwnedGpuReading::fixture(
            target.clone(),
            10,
            pending,
        ))),
    );
    read(
        &mut gpu,
        settled(10, 10, Warp, Cold, u64::MAX, ExactAcceptedFrame),
    );
    read(
        &mut gpu,
        settled(12, 12, Hardware, Warm, 1, ExactAcceptedFrame),
    );
    let history = gpu.gpu_history().unwrap();
    assert_eq!(history.samples().len(), 3);
    assert_eq!(history.reads().len(), 9);
    assert_eq!(history.reads()[3].outcome, ReadOutcome::Unavailable);
    assert_eq!(history.reads()[4].outcome, ReadOutcome::Refused);
    assert_eq!(history.reads()[4].read_frame, None);
    assert!(matches!(
        history.reads()[5].outcome,
        ReadOutcome::Settled {
            capture_state: OwnedGpuCaptureState::Disabled,
            ..
        }
    ));
    assert!(matches!(
        history.reads()[6].outcome,
        ReadOutcome::Settled {
            attempt: Some(OwnedGpuAttemptOutcome::Pending),
            ..
        }
    ));
    let plot = history.plot(Warp, Cold).unwrap();
    assert_eq!(
        (plot.first, plot.last, plot.max_ns),
        (3, 10, u128::from(u64::MAX) * 1_000_000_000)
    );
    assert_eq!((plot.points[0].x, plot.points[0].y), (0, TIMING_SPAN));
    assert_eq!((plot.points[1].x, plot.points[1].y), (FRAME_SPAN, 0));
    assert_eq!(history.plot(Hardware, Warm).unwrap().points.len(), 1);
    assert!(history.plot(Hardware, Cold).is_none());
    let refresh = gpu.begin_runtime(RuntimeAction::Refresh).unwrap();
    assert!(gpu.gpu_history().is_none());
    let mut same = snapshot("0", SESSION);
    same.status_frame_id = Some("14".into());
    same.metrics_frame_id = Some("15".into());
    same.submitted_frames = "15".into();
    gpu.finish_query(refresh, Some(SESSION), Ok(same));
    assert_eq!(gpu.gpu_history().unwrap().samples().len(), 3);
    for frame in (20..86).step_by(2) {
        read(
            &mut gpu,
            settled(frame, frame, Hardware, Warm, frame, ExactAcceptedFrame),
        );
    }
    let history = gpu.gpu_history().unwrap();
    assert_eq!((history.samples().len(), history.reads().len()), (32, 32));
    assert_eq!(history.samples().front().unwrap().sample.frame_id, 22);
    // A changed raw sample is contradictory even when now historical.
    read(&mut gpu, settled(84, 86, Hardware, Warm, 85, Historical));
    assert!(gpu.runtime.target().is_none() && gpu.gpu_history().is_none());
    assert!(gpu.runtime.gpu_history.samples().is_empty());

    let mut gpu = connected();
    let target = gpu.runtime.target().unwrap();
    let read = gpu.begin_runtime(RuntimeAction::ReadGpuMetrics).unwrap();
    gpu.finish_gpu_metrics(read, &target, Err(BridgeError::Unavailable));
    assert!(gpu.runtime.target().is_none() && gpu.gpu_observation().is_none());
}
