use super::*;
use std::fs;
use tempfile::tempdir;

fn request(current: &LocalSnapshot, operation: Operation) -> EditRequest {
    EditRequest(EditRequestFields {
        schema_version: 1,
        store_id: current.store_id.clone(),
        expected_revision: current.revision,
        operation,
    })
}
fn active(current: &LocalSnapshot) -> String {
    current.active_profile.clone().unwrap()
}
const V1: &str = r#"{"schema_version":1,"preset_name":"Imported","look":"natural","master_enabled":true,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}"#;

#[test]
fn actual_local_adapter_defaults_only_once_and_reopens() {
    let t = tempdir().unwrap();
    let first = open_local(t.path()).unwrap();
    assert_eq!(first.mode, "catalog");
    assert_eq!(first.persistence, "saved");
    assert_eq!(first.revision, 1);
    assert_eq!(active(&first), "builtin:natural");
    assert_eq!(first.durability, Some("file_synced_and_visible"));
    assert_eq!(first.runtime_link, "not_connected");
    assert!(!first.applied);
    assert_eq!(first.profiles.len(), 3);
    assert_eq!(first.gates.len(), 11);
    assert!(
        first
            .gates
            .iter()
            .all(|g| !g.applied && !g.requested && g.disposition == "off")
    );
    let second = open_local(t.path()).unwrap();
    assert_eq!(second.persistence, "loaded");
    assert_eq!(
        (second.revision, second.store_id.as_str()),
        (first.revision, first.store_id.as_str())
    );
    assert_eq!(second.current_json, first.current_json);
}

#[test]
fn actual_local_operations_preserve_profile_identity_and_revision_receipts() {
    let t = tempdir().unwrap();
    let p = t.path();
    let first = open_local(p).unwrap();
    let built_in = active(&first);
    let immutable = edit_local(
        p,
        request(
            &first,
            Operation::Rename {
                profile: built_in.clone(),
                name: "No".into(),
            },
        ),
    );
    assert_eq!(immutable.unwrap_err(), LocalError::ImmutableBuiltin);
    let created = edit_local(
        p,
        request(
            &first,
            Operation::Create {
                name: "Custom A".into(),
            },
        ),
    )
    .unwrap();
    assert_eq!(created.revision, 2);
    assert_eq!(active(&created), built_in);
    assert_eq!(created.profiles.len(), 4);
    let custom = created
        .profiles
        .iter()
        .find(|row| row.name == "Custom A")
        .unwrap()
        .id
        .clone();
    let selected = edit_local(
        p,
        request(
            &created,
            Operation::Select {
                profile: custom.clone(),
            },
        ),
    )
    .unwrap();
    assert_eq!(active(&selected), custom);
    let renamed = edit_local(
        p,
        request(
            &selected,
            Operation::Rename {
                profile: custom.clone(),
                name: "Renamed".into(),
            },
        ),
    )
    .unwrap();
    assert_eq!(active(&renamed), custom);
    assert_eq!(
        renamed
            .profiles
            .iter()
            .find(|row| row.id == custom)
            .unwrap()
            .name,
        "Renamed"
    );
    let edited = renamed
        .current_json
        .as_ref()
        .unwrap()
        .replace("\"intensity\":0.0", "\"intensity\":0.5");
    let saved = edit_local(
        p,
        request(
            &renamed,
            Operation::Save {
                profile: custom.clone(),
                json: edited,
            },
        ),
    )
    .unwrap();
    assert!(
        saved
            .current_json
            .as_ref()
            .unwrap()
            .contains("\"intensity\":0.5")
    );
    assert!(
        saved
            .original_json
            .as_ref()
            .unwrap()
            .contains("\"intensity\":0.0")
    );
    let reset = edit_local(
        p,
        request(
            &saved,
            Operation::ResetEffect {
                profile: custom.clone(),
                effect: "G02".into(),
            },
        ),
    )
    .unwrap();
    assert_eq!(reset.revision, saved.revision + 1);
    assert!(
        reset
            .current_json
            .as_ref()
            .unwrap()
            .contains("\"intensity\":0.0")
    );
    let duplicate = edit_local(
        p,
        request(
            &reset,
            Operation::Duplicate {
                profile: custom.clone(),
                name: "Copy".into(),
            },
        ),
    )
    .unwrap();
    assert_eq!(duplicate.profiles.len(), 5);
    assert_eq!(active(&duplicate), custom);
    // The existing import revision now witnesses the actual bounded selected
    // file path, separate candidate, and old native CAS; no extra revision.
    use crate::{
        advanced_diagnostics::ReportStatus,
        diagnostic_export::write_preset_new,
        preset_compare::ImportComparison,
        preset_files::{self, PresetFile, PresetFiles, Status},
        state::ManagerState,
    };
    let canonical = p.canonicalize().unwrap();
    let folder = std::path::PathBuf::from(
        canonical
            .to_str()
            .unwrap()
            .strip_prefix(r"\\?\")
            .unwrap_or(canonical.to_str().unwrap()),
    );
    let documents = folder.join("fixture-documents");
    fs::create_dir(&documents).unwrap();
    let input = documents.join("incoming.json");
    let source = format!(" \n{V1}\n");
    fs::write(&input, source.as_bytes()).unwrap();
    let invalid = documents.join("invalid.json");
    fs::write(&invalid, b"{").unwrap();
    assert!(preset_files::read_selected(&invalid).is_err());
    let oversized = documents.join("large.json");
    let mut large = V1.as_bytes().to_vec();
    large.resize(MAX_DOCUMENT_BYTES + 1, b' ');
    fs::write(&oversized, &large).unwrap();
    assert!(preset_files::read_selected(&oversized).is_err());

    let mut manager = ManagerState::default();
    let local = manager.begin_local().unwrap();
    manager.finish_local(local, Ok(duplicate.clone()), false);
    let binding = manager.preset_file_binding().unwrap();
    let mut files = PresetFiles::default();
    let exported = PresetFile::from_saved(duplicate.current_json.as_deref().unwrap()).unwrap();
    let export = files.begin_export(binding.clone()).unwrap();
    assert!(files.admit_write(export, Some(&binding)));
    let output = documents.join("saved.json");
    let written = write_preset_new(&output, &documents, None, &exported);
    assert_eq!(written, ReportStatus::Saved);
    files.finish_export(export, Some(&binding), written);
    assert_eq!(files.status(), Status::Saved);
    assert_eq!(fs::read(&output).unwrap(), exported.bytes());
    assert_eq!(
        preset_files::read_selected(&output).unwrap().bytes(),
        exported.bytes()
    );
    // The real selected, guarded saved file compares exactly to the current
    // selected saved receipt. Same display name is informational, not identity.
    let same = files.begin_import(binding.clone()).unwrap();
    assert!(files.admit_read(same, Some(&binding)));
    files.finish_import(
        same,
        Some(&binding),
        Some(preset_files::read_selected(&output)),
    );
    let compare = ImportComparison::current(&manager, &files).unwrap();
    assert_eq!(compare.rows(true).count(), 0);
    assert!(
        compare
            .name_label(true)
            .starts_with("Exact display-name matches (case-sensitive): 1.")
    );
    assert!(compare.admission().is_some());
    let saved_binding = compare.admission().unwrap().clone();
    assert_eq!(
        files.candidate(Some(&binding)).unwrap().bytes(),
        exported.bytes()
    );
    assert_eq!(open_local(p).unwrap().revision, duplicate.revision);
    assert_eq!(
        manager.local_draft.text,
        duplicate.current_json.clone().unwrap()
    );
    assert_eq!(
        write_preset_new(&output, &documents, None, &exported),
        ReportStatus::Refused
    );
    let outside = folder.join("outside.json");
    assert_eq!(
        write_preset_new(&outside, &documents, None, &exported),
        ReportStatus::Refused
    );
    assert!(!outside.exists());
    let game = folder.join("fixture-game");
    let redirected = game.join("redirected-documents");
    fs::create_dir(&game).unwrap();
    fs::create_dir(&redirected).unwrap();
    // An explicitly selected inert root is denied by actual identity, even
    // before marker evidence. A descendant is denied by ancestor identity.
    let candidate = gge_installer::discovery::manual_candidate(&game).unwrap();
    for target in [&game, &redirected] {
        let path = target.join("refused.json");
        assert_eq!(
            write_preset_new(&path, target, Some(&candidate), &exported),
            ReportStatus::Refused
        );
        assert!(!path.exists());
    }
    // A redirected KnownFolder at or below an unselected game-shaped root
    // must also refuse before creating any file. Marker bytes stay untouched.
    fs::write(game.join("GTA5.exe"), b"owned inert marker").unwrap();
    for target in [&game, &redirected] {
        let path = target.join("marker-refused.json");
        assert_eq!(
            write_preset_new(&path, target, None, &exported),
            ReportStatus::Refused
        );
        assert!(!path.exists());
    }
    assert_eq!(
        fs::read(game.join("GTA5.exe")).unwrap(),
        b"owned inert marker"
    );
    let replaced = folder.join("selected-root");
    fs::create_dir(&replaced).unwrap();
    let old_candidate = gge_installer::discovery::manual_candidate(&replaced).unwrap();
    fs::rename(&replaced, folder.join("prior-selected-root")).unwrap();
    fs::create_dir(&replaced).unwrap();
    let uncertain = documents.join("changed-selection.json");
    assert_eq!(
        write_preset_new(&uncertain, &documents, Some(&old_candidate), &exported),
        ReportStatus::Refused
    );
    assert!(!uncertain.exists());

    let stale = files.begin_import(binding.clone()).unwrap();
    assert!(ImportComparison::current(&manager, &files).is_none());
    assert!(files.admit_read(stale, Some(&binding)));
    let read = preset_files::read_selected(&input).unwrap();
    let refresh = manager.begin_local().unwrap();
    files.retire_if_stale(manager.preset_file_binding().as_ref());
    assert!(files.busy() && files.begin_import(binding.clone()).is_none());
    manager.finish_local(refresh, Ok(open_local(p).unwrap()), false);
    let current = manager.preset_file_binding().unwrap();
    assert_ne!(current, binding);
    files.finish_import(stale, Some(&current), Some(Ok(read)));
    assert_eq!(files.status(), Status::Stale);
    assert!(ImportComparison::current(&manager, &files).is_none());
    assert!(files.take_import(Some(&current)).is_none());
    let canceled = files.begin_import(current.clone()).unwrap();
    files.finish_import(canceled, Some(&current), None);
    assert_eq!(files.status(), Status::Canceled);
    assert!(ImportComparison::current(&manager, &files).is_none());

    let preview = files.begin_import(current.clone()).unwrap();
    assert!(files.admit_read(preview, Some(&current)));
    files.finish_import(
        preview,
        Some(&current),
        Some(preset_files::read_selected(&input)),
    );
    assert_eq!(files.candidate(Some(&current)).unwrap().text(), V1);
    let compare = ImportComparison::current(&manager, &files).unwrap();
    assert!(
        compare
            .schema_label(true)
            .starts_with("File v1: absent fields")
    );
    assert!(
        compare
            .name_label(true)
            .starts_with("Exact display-name matches (case-sensitive): 0.")
    );
    assert!(compare.status(true).contains("Field presence changes: 18"));
    assert!(
        compare
            .rows(true)
            .any(|(id, label)| id == "preset-file-compare-G01-requested"
                && label.ends_with("Not present in v1"))
    );
    assert!(
        compare
            .admission()
            .is_some_and(|binding| !saved_binding.matches(binding))
    );

    // A retained failed observation can still furnish the old logical file
    // binding, but cannot authorize a comparison or consume a Ready file.
    let mut failed = ManagerState::default();
    let ticket = failed.begin_local().unwrap();
    failed.finish_local(ticket, Ok(duplicate.clone()), false);
    let ticket = failed.begin_local().unwrap();
    failed.finish_local(ticket, Err(LocalError::Invalid), false);
    let failed_binding = failed.preset_file_binding().unwrap();
    let mut failed_files = PresetFiles::default();
    let ticket = failed_files.begin_import(failed_binding.clone()).unwrap();
    assert!(failed_files.admit_read(ticket, Some(&failed_binding)));
    failed_files.finish_import(
        ticket,
        Some(&failed_binding),
        Some(preset_files::read_selected(&input)),
    );
    assert!(ImportComparison::current(&failed, &failed_files).is_none());
    assert_eq!(
        failed_files
            .candidate(Some(&failed_binding))
            .unwrap()
            .text(),
        V1
    );

    // Pure capacity-policy projections of the same selected source: these
    // are not actual full-store writes or a claim of native UIA.
    for full_profiles in [false, true] {
        let mut receipt = duplicate.clone();
        if full_profiles {
            let count = receipt.profiles.iter().filter(|row| !row.builtin).count();
            for index in count..gge_presets::catalog::MAX_CUSTOM_PROFILES {
                let id = format!("custom:00000000000040008000{index:012x}");
                assert!(receipt.profiles.iter().all(|row| row.id != id));
                receipt.profiles.push(ProfileRow {
                    id,
                    name: "Capacity fixture".to_owned(),
                    schema_version: 2,
                    builtin: false,
                });
            }
        } else {
            receipt.revision = gge_presets::storage::MAX_REVISIONS;
        }
        let mut full = ManagerState::default();
        let ticket = full.begin_local().unwrap();
        full.finish_local(ticket, Ok(receipt), false);
        let full_binding = full.preset_file_binding().unwrap();
        let mut full_files = PresetFiles::default();
        let ticket = full_files.begin_import(full_binding.clone()).unwrap();
        assert!(full_files.admit_read(ticket, Some(&full_binding)));
        full_files.finish_import(
            ticket,
            Some(&full_binding),
            Some(preset_files::read_selected(&input)),
        );
        let review = ImportComparison::current(&full, &full_files).unwrap();
        let capacity = review.capacity_label(true);
        assert!(if full_profiles {
            capacity.contains("Custom slots available: 0")
        } else {
            capacity.contains("Revisions remaining: 0")
        });
        assert!(review.admission().is_none());
        assert_eq!(
            full_files.candidate(Some(&full_binding)).unwrap().text(),
            V1
        );
    }
    assert_eq!(open_local(p).unwrap().revision, duplicate.revision);
    assert_eq!(
        manager.local_draft.text,
        duplicate.current_json.clone().unwrap()
    );
    assert_eq!(fs::read(&input).unwrap(), source.as_bytes());
    let json = files.take_import(Some(&current)).unwrap();
    assert_eq!(json, V1);
    assert!(files.take_import(Some(&current)).is_none());
    let imported = edit_local(p, request(&duplicate, Operation::Import { json })).unwrap();
    assert_eq!(active(&imported), custom);
    assert_eq!(imported.current_json, duplicate.current_json);
    assert_eq!(imported.revision, duplicate.revision + 1);
    let imported_id = imported
        .profiles
        .iter()
        .find(|row| row.name == "Imported")
        .unwrap()
        .id
        .clone();
    assert_eq!(
        imported
            .profiles
            .iter()
            .find(|row| row.id == imported_id)
            .unwrap()
            .schema_version,
        1
    );
    let migrated = edit_local(
        p,
        request(
            &imported,
            Operation::Migrate {
                profile: imported_id.clone(),
            },
        ),
    )
    .unwrap();
    assert_eq!(
        migrated
            .profiles
            .iter()
            .find(|row| row.id == imported_id)
            .unwrap()
            .schema_version,
        2
    );
    let selected_import = edit_local(
        p,
        request(
            &migrated,
            Operation::Select {
                profile: imported_id,
            },
        ),
    )
    .unwrap();
    assert!(
        selected_import
            .original_json
            .as_ref()
            .unwrap()
            .contains("\"schema_version\":1")
    );
    assert!(
        selected_import
            .current_json
            .as_ref()
            .unwrap()
            .contains("\"schema_version\":2")
    );
    assert!(
        selected_import
            .gates
            .iter()
            .all(|row| !row.applied && row.disposition == "off")
    );
    // Actual historical active profile/immutable original and whole
    // catalogue membership, without consuming the next revision.
    let preview = preview_local(p, &selected_import, selected.revision).unwrap();
    assert_eq!(preview.current_revision, selected_import.revision);
    assert_eq!(preview.historical.revision, selected.revision);
    assert_eq!(preview.historical.selected_profile, selected.active_profile);
    assert_eq!(preview.historical.current_json, selected.current_json);
    assert_eq!(preview.historical.original_json, selected.original_json);
    assert_eq!(preview.historical.profiles, selected.profiles);
    let absent: std::collections::BTreeSet<_> =
        preview.absent_profiles.iter().map(String::as_str).collect();
    assert_eq!(absent, ["Copy", "Imported"].into_iter().collect());
    assert!(matches!(
        preview_local(p, &saved, selected.revision),
        Err(LocalError::Conflict)
    ));
    assert!(matches!(
        preview_local(p, &selected_import, selected_import.revision),
        Err(LocalError::Invalid)
    ));
    assert_eq!(open_local(p).unwrap().revision, selected_import.revision);
    let mut manager = crate::state::ManagerState::default();
    let local = manager.begin_local().unwrap();
    manager.finish_local(local, Ok(selected_import.clone()), false);
    // Inactive Renamed is read from the actual current catalogue, not the
    // selected migrated Imported or dirty editor. Its original name differs.
    assert!(manager.edit_parameter(
        crate::parameter_controls::Scope::Local,
        gge_presets::parameter_edit::Setting::AoIntensity,
        Some(gge_presets::parameter_edit::Value::Fraction(0.25))
    ));
    let dirty = manager.local_draft.text.clone();
    let draft_origin = manager.local_draft.origin.clone();
    let row = selected_import
        .profiles
        .iter()
        .find(|r| r.id == custom)
        .unwrap()
        .clone();
    let review = preview_inactive_saved_local(p, &selected_import, &row).unwrap();
    let binding = preset_files::InactiveBinding {
        catalogue: manager.preset_file_binding().unwrap(),
        row: row.clone(),
        rows: selected_import.profiles.clone(),
        active_current: selected_import.current_json.clone().unwrap(),
        active_original: selected_import.original_json.clone().unwrap(),
    };
    assert!(review.matches_binding(&binding));
    assert_eq!(
        review.file(preset_files::SavedSource::Current).text(),
        reset.current_json.as_deref().unwrap()
    );
    assert_eq!(
        review.file(preset_files::SavedSource::Original).text(),
        reset.original_json.as_deref().unwrap()
    );
    assert_ne!(
        review.file(preset_files::SavedSource::Current).bytes(),
        review.file(preset_files::SavedSource::Original).bytes()
    );
    let mut wrong_row = row.clone();
    wrong_row.name.push('!');
    assert!(preview_inactive_saved_local(p, &selected_import, &wrong_row).is_err());
    let selected_row = selected_import
        .profiles
        .iter()
        .find(|r| Some(&r.id) == selected_import.active_profile.as_ref())
        .unwrap();
    assert!(preview_inactive_saved_local(p, &selected_import, selected_row).is_err());
    assert!(preview_inactive_saved_local(p, &reset, &row).is_err());

    // Pure same-version simulation of a changed unrelated canonical field:
    // do not tamper with the actual native store or rely on typed float Eq.
    let mut changed = preview_inactive_saved_local(p, &selected_import, &row).unwrap();
    let unrelated = changed
        .canonical
        .iter_mut()
        .find(|r| r.row.id == "builtin:natural")
        .unwrap();
    let preset = Preset::from_json(unrelated.current.as_bytes()).unwrap();
    let changed_zero = preset
        .with_setting(
            gge_presets::parameter_edit::Setting::AoIntensity,
            gge_presets::parameter_edit::Value::Fraction(-0.0),
        )
        .unwrap();
    let changed_raw = super::json(&changed_zero).unwrap();
    assert_ne!(unrelated.current, changed_raw);
    unrelated.current = changed_raw;
    assert!(!review.same_source(&changed));

    let mut files = PresetFiles::default();
    let ticket = files.begin_inactive(binding.clone()).unwrap();
    assert!(files.busy() && files.begin_import(binding.catalogue.clone()).is_none());
    let mut later = binding.clone();
    later.catalogue.request_sequence += 1;
    files.retire_inactive_if_stale(Some(&later));
    assert!(files.busy());
    files.finish_inactive(ticket, Some(&later), Ok(review));
    assert_eq!(files.status(), Status::Stale);
    assert!(files.inactive_candidate(Some(&binding)).is_none());
    let ticket = files.begin_inactive(binding.clone()).unwrap();
    assert!(files.cancel_inactive() && files.busy());
    files.finish_inactive(
        ticket,
        Some(&binding),
        preview_inactive_saved_local(p, &selected_import, &row),
    );
    assert_eq!(files.status(), Status::Canceled);
    assert!(!files.busy() && files.inactive_candidate(Some(&binding)).is_none());
    let ticket = files.begin_inactive(binding.clone()).unwrap();
    files.finish_inactive(
        ticket,
        Some(&binding),
        preview_inactive_saved_local(p, &selected_import, &row),
    );
    let reviewed = files.inactive_candidate(Some(&binding)).unwrap().clone();
    let export = files
        .begin_inactive_export(&binding, preset_files::SavedSource::Original, &reviewed)
        .unwrap();
    assert!(!files.admit_write(export, Some(&binding.catalogue)));
    assert!(!files.admit_inactive_write(
        export,
        Some(&binding),
        preset_files::SavedSource::Current,
        &reviewed
    ));
    assert!(files.admit_inactive_write(
        export,
        Some(&binding),
        preset_files::SavedSource::Original,
        &reviewed
    ));
    assert!(files.inactive_candidate(Some(&binding)).is_none());
    assert!(!files.admit_inactive_write(
        export,
        Some(&binding),
        preset_files::SavedSource::Original,
        &reviewed
    ));
    requalify_inactive_saved_local(p, &selected_import, &reviewed).unwrap();
    let inactive_output = documents.join("inactive-original.json");
    let file = reviewed.file(preset_files::SavedSource::Original);
    let outcome = write_preset_new(&inactive_output, &documents, None, file);
    assert_eq!(outcome, ReportStatus::Saved);
    files.finish_export(export, Some(&binding.catalogue), outcome);
    assert_eq!(files.status(), Status::Saved);
    assert_eq!(fs::read(&inactive_output).unwrap(), file.bytes());
    assert_eq!(
        write_preset_new(&inactive_output, &documents, None, file),
        ReportStatus::Refused
    );
    assert!(files.inactive_candidate(Some(&binding)).is_none());
    let after = open_local(p).unwrap();
    assert!(same_preview_receipt(&selected_import, &after));
    assert_eq!(manager.local_draft.text, dirty);
    assert_eq!(manager.local_draft.origin, draft_origin);
    assert!(manager.local_draft.dirty);
    manager.load_local_draft(); // resume the unchanged prior history fixture

    let bound = manager
        .history_preview_binding(selected.revision, [1; 5])
        .unwrap();
    let changed_input = manager
        .history_preview_binding(selected.revision, [1, 1, 2, 1, 1])
        .unwrap();
    let mut view = crate::history_preview::Preview::default();
    let old = view.begin(bound.clone()).unwrap();
    view.finish(old, Some(&changed_input), Ok(preview.clone()));
    assert!(view.receipt(Some(&changed_input)).is_none());
    let fresh = view.begin(bound.clone()).unwrap();
    view.finish(fresh, Some(&bound), Ok(preview.clone()));
    assert!(view.receipt(Some(&bound)).is_some());
    assert!(view.confirm(Some(&changed_input)).is_none());
    assert!(view.retire_if_stale(Some(&changed_input)));
    assert!(!view.retire_if_stale(Some(&changed_input)));
    assert!(view.confirm(Some(&bound)).is_none());
    let cancel = view.begin(bound.clone()).unwrap();
    view.finish(cancel, Some(&bound), Ok(preview.clone()));
    assert!(view.cancel(Some(&bound)));
    assert!(view.confirm(Some(&bound)).is_none());
    assert_eq!(open_local(p).unwrap().revision, selected_import.revision);
    let next = view.begin(bound.clone()).unwrap();
    view.finish(next, Some(&bound), Ok(preview));
    let admitted = view.confirm(Some(&bound)).unwrap();
    assert!(view.confirm(Some(&bound)).is_none());
    let rolled = restore_local(p, &selected_import, &admitted).unwrap();
    assert_eq!(rolled.revision, selected_import.revision + 1);
    assert_eq!(rolled.current_json, selected.current_json);
    assert_eq!(active(&rolled), custom);
    let restarted = open_local(p).unwrap();
    assert_eq!(restarted.revision, rolled.revision);
    assert_eq!(restarted.current_json, rolled.current_json);
    // Stale command and invalid oversized data do not publish another revision.
    let stale = edit_local(p, request(&first, Operation::Select { profile: built_in }));
    assert_eq!(stale.unwrap_err(), LocalError::Conflict);
    let mut wrong = request(
        &restarted,
        Operation::Import {
            json: "x".repeat(MAX_DOCUMENT_BYTES + 1),
        },
    );
    assert_eq!(
        edit_local(
            p,
            request(
                &restarted,
                Operation::Import {
                    json: "x".repeat(MAX_DOCUMENT_BYTES + 1)
                }
            )
        )
        .unwrap_err(),
        LocalError::Invalid
    );
    wrong.0.store_id = "0".repeat(32);
    assert_eq!(edit_local(p, wrong).unwrap_err(), LocalError::Conflict);
    assert_eq!(open_local(p).unwrap().revision, restarted.revision);

    // One actual native CAS creates AND selects a fresh local safety profile.
    // Read every previous profile's exact original/current canonical bytes
    // from the owned store before/after, not just its display label.
    let before = {
        let store = Store::reopen_managed_in_app_data(p).unwrap();
        let CatalogState::Catalog(catalog) = store.catalog_snapshot().unwrap().state else {
            panic!("catalogue fixture");
        };
        catalog
            .profiles()
            .into_iter()
            .map(|profile| {
                (
                    profile.id,
                    profile.original.to_json().unwrap(),
                    profile.current.to_json().unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let safety = edit_local(
        p,
        request(&restarted, Operation::CreateSafetyProfileAndSelect),
    )
    .unwrap();
    assert_eq!(safety.revision, restarted.revision + 1);
    assert_eq!(safety.store_id, restarted.store_id);
    assert_eq!(safety.profiles.len(), restarted.profiles.len() + 1);
    assert_eq!(safety.persistence, "saved");
    assert_eq!(safety.durability, Some("file_synced_and_visible"));
    let safety_id = profile_id(&active(&safety)).unwrap();
    assert!(matches!(safety_id, ProfileId::Custom(_)));
    assert!(before.iter().all(|(id, _, _)| *id != safety_id));
    let current = Preset::from_json(safety.current_json.as_deref().unwrap().as_bytes()).unwrap();
    assert_eq!(safety.current_json, safety.original_json);
    assert_eq!(current.name(), "GGE Local Safe Mode");
    assert_eq!(current.schema_version(), gge_presets::SCHEMA_VERSION);
    assert!(!current.master_requested());
    assert!(
        EffectId::ALL
            .into_iter()
            .all(|effect| !current.effect_intent(effect))
    );
    assert!(!safety.applied && safety.runtime_link == "not_connected");
    assert!(
        safety.gates.iter().all(|row| !row.requested
            && !row.effective
            && !row.applied
            && row.disposition == "off")
    );
    {
        let store = Store::reopen_managed_in_app_data(p).unwrap();
        let CatalogState::Catalog(catalog) = store.catalog_snapshot().unwrap().state else {
            panic!("catalogue fixture");
        };
        assert_eq!(catalog.active(), safety_id);
        for (id, original, saved) in &before {
            let profile = catalog.profile(*id).unwrap();
            assert_eq!(profile.original.to_json().unwrap(), *original);
            assert_eq!(profile.current.to_json().unwrap(), *saved);
        }
    }
    assert_eq!(
        edit_local(
            p,
            request(&restarted, Operation::CreateSafetyProfileAndSelect)
        )
        .unwrap_err(),
        LocalError::Conflict
    );
    assert_eq!(open_local(p).unwrap().revision, safety.revision);
    // Explicit ordinary selection restores the prior saved profile without
    // deleting the new safety profile or changing either original.
    let restored = edit_local(
        p,
        request(
            &safety,
            Operation::Select {
                profile: active(&restarted),
            },
        ),
    )
    .unwrap();
    assert_eq!(restored.revision, safety.revision + 1);
    assert_eq!(active(&restored), active(&restarted));
    assert_eq!(restored.current_json, restarted.current_json);
    assert_eq!(restored.original_json, restarted.original_json);
    assert_eq!(restored.profiles.len(), safety.profiles.len());

    // The safe profile is now an inactive custom. Review its actual native
    // owner/current record, never the active dirty draft, and consume once.
    let target = active(&safety);
    let name = "GGE Local Safe Mode";
    let mut manager = ManagerState::default();
    let local = manager.begin_local().unwrap();
    manager.finish_local(local, Ok(restored.clone()), false);
    manager.local_draft.text = "retained unsaved draft".into();
    manager.local_draft.dirty = true;
    let draft_origin = manager.local_draft.origin.clone();
    assert!(
        manager
            .removal_binding(&active(&restored), [1; 5])
            .is_none()
    );
    assert!(manager.removal_binding("builtin:natural", [1; 5]).is_none());
    let bound = manager.removal_binding(&target, [1; 5]).unwrap();
    let changed = manager.removal_binding(&target, [1, 1, 2, 1, 1]).unwrap();
    let review = || preview_removal_local(p, &restored, &target, name);
    let mut panel = crate::profile_removal::Panel::default();
    let old = panel.begin(bound.clone()).unwrap();
    panel.finish(old, Some(&changed), review());
    assert!(panel.confirm(Some(&bound)).is_none());
    let fresh = panel.begin(bound.clone()).unwrap();
    panel.finish(fresh, Some(&bound), review());
    let old_binding = panel.binding();
    assert!(panel.cancel(Some(&bound)));
    assert!(panel.confirm(Some(&bound)).is_none());
    let retry = panel.begin(bound.clone()).unwrap();
    panel.finish(retry, Some(&bound), review());
    assert_ne!(panel.binding(), old_binding);
    assert!(panel.retire_if_stale(Some(&changed)));
    assert!(panel.confirm(Some(&bound)).is_none());
    assert_eq!(open_local(p).unwrap().revision, restored.revision);
    let current = panel.begin(bound.clone()).unwrap();
    panel.finish(current, Some(&bound), review());
    let admitted = panel.confirm(Some(&bound)).unwrap();
    assert!(panel.confirm(Some(&bound)).is_none());
    let removed = confirm_removal_local(p, &restored, admitted).unwrap();
    assert_eq!(removed.revision, restored.revision + 1);
    assert_eq!(removed.active_profile, restored.active_profile);
    assert_eq!(removed.current_json, restored.current_json);
    assert_eq!(removed.original_json, restored.original_json);
    assert_eq!(removed.profiles.len(), restored.profiles.len() - 1);
    assert!(!removed.profiles.iter().any(|row| row.id == target));
    let local = manager.begin_local().unwrap();
    manager.finish_local(local, Ok(removed.clone()), false);
    assert!(manager.local_draft.dirty);
    assert_eq!(manager.local_draft.text, "retained unsaved draft");
    assert_eq!(manager.local_draft.origin, draft_origin);
    assert!(!manager.can_save_local());
    assert!(matches!(review(), Err(LocalError::Conflict)));
    assert_eq!(open_local(p).unwrap().revision, removed.revision);

    // Directly rename a different inactive saved custom after the complete
    // earlier fixture. The active dirty draft is not asked to supply intent.
    let inactive = edit_local(
        p,
        request(
            &removed,
            Operation::Create {
                name: "Inactive before".into(),
            },
        ),
    )
    .unwrap();
    assert_eq!(inactive.revision, removed.revision + 1);
    assert_eq!(inactive.active_profile, removed.active_profile);
    let target = inactive
        .profiles
        .iter()
        .find(|row| row.name == "Inactive before")
        .unwrap()
        .id
        .clone();
    assert_ne!(inactive.active_profile.as_deref(), Some(target.as_str()));
    let local = manager.begin_local().unwrap();
    manager.finish_local(local, Ok(inactive.clone()), false);
    let target_id = profile_id(&target).unwrap();
    let raw_profiles = || {
        let store = Store::reopen_managed_in_app_data(p).unwrap();
        let CatalogState::Catalog(catalog) = store.catalog_snapshot().unwrap().state else {
            panic!("catalogue fixture");
        };
        catalog
            .profiles()
            .into_iter()
            .map(|profile| {
                (
                    profile.id,
                    profile.original.to_json().unwrap(),
                    profile.current.to_json().unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let mut expected = raw_profiles();
    let (_, _, current) = expected
        .iter_mut()
        .find(|(id, _, _)| *id == target_id)
        .unwrap();
    *current = Preset::from_json(current)
        .unwrap()
        .with_name("Inactive after")
        .unwrap()
        .to_json()
        .unwrap();
    let rename = request(
        &inactive,
        Operation::Rename {
            profile: target.clone(),
            name: "Inactive after".into(),
        },
    );
    let renamed = edit_local(p, rename).unwrap();
    assert_eq!(renamed.revision, inactive.revision + 1);
    assert_eq!(renamed.active_profile, inactive.active_profile);
    assert_eq!(renamed.current_json, inactive.current_json);
    assert_eq!(renamed.original_json, inactive.original_json);
    assert_eq!(renamed.profiles.len(), inactive.profiles.len());
    assert_eq!(
        renamed
            .profiles
            .iter()
            .find(|row| row.id == target)
            .unwrap()
            .name,
        "Inactive after"
    );
    assert_eq!(raw_profiles(), expected);
    let local = manager.begin_local().unwrap();
    manager.finish_local(local, Ok(renamed.clone()), false);
    assert!(manager.local_draft.dirty);
    assert_eq!(manager.local_draft.text, "retained unsaved draft");
    assert_eq!(manager.local_draft.origin, draft_origin);
    assert!(!manager.can_save_local());
    assert_eq!(
        edit_local(
            p,
            request(
                &inactive,
                Operation::Rename {
                    profile: target,
                    name: "Stale name".into(),
                }
            )
        )
        .unwrap_err(),
        LocalError::Conflict
    );
    assert_eq!(open_local(p).unwrap().revision, renamed.revision);
}

#[test]
fn legacy_active_is_not_overwritten_with_default_or_migrated_without_request() {
    let t = tempdir().unwrap();
    let p = t.path();
    let store = Store::open_managed_in_app_data(p).unwrap();
    let legacy = Preset::from_json(V1.as_bytes()).unwrap();
    store
        .save(store.current().unwrap().version, &legacy)
        .unwrap();
    drop(store);
    let first = open_local(p).unwrap();
    assert_eq!(first.mode, "legacy");
    assert_eq!(first.revision, 1);
    assert_eq!(first.current_json.as_deref(), Some(V1));
    let migrated = edit_local(p, request(&first, Operation::InitializeCatalog)).unwrap();
    assert_eq!(migrated.mode, "catalog");
    assert_eq!(migrated.revision, 2);
    assert!(
        migrated
            .current_json
            .unwrap()
            .contains("\"schema_version\":2")
    );
    assert_eq!(migrated.original_json.as_deref(), Some(V1));
}

#[test]
fn recover_is_read_only_and_edit_never_recreates_missing_history() {
    let t = tempdir().unwrap();
    let p = t.path();
    let first = open_local(p).unwrap();
    let second = edit_local(
        p,
        request(
            &first,
            Operation::Create {
                name: "Backup".into(),
            },
        ),
    )
    .unwrap();
    let child = p
        .join("io.voltcorelabs.gge.manager")
        .join("gge-preset-history-v1");
    let bad = child.join("rev-002.gge");
    fs::write(&bad, b"corrupt").unwrap();
    assert!(open_local(p).is_err());
    let recovery = recover_local(p, None).unwrap();
    assert!(recovery.read_only);
    assert_eq!(recovery.revision, 1);
    assert_eq!(recovery.current_json, first.current_json);
    let another = recover_local(p, Some("builtin:cinematic")).unwrap();
    assert_eq!(
        another.selected_profile.as_deref(),
        Some("builtin:cinematic")
    );
    assert_eq!(another.profiles.len(), 3);
    assert_ne!(another.current_json, recovery.current_json);
    assert_eq!(fs::read(&bad).unwrap(), b"corrupt");
    let held = p.join("held-history");
    fs::rename(&child, &held).unwrap();
    assert!(
        edit_local(
            p,
            request(
                &second,
                Operation::Create {
                    name: "Do not recreate".into()
                }
            )
        )
        .is_err()
    );
    assert!(!child.exists());
    assert_eq!(fs::read(held.join("rev-002.gge")).unwrap(), b"corrupt");
}

#[test]
fn native_edit_command_accepts_only_closed_objects() {
    use serde_json::from_str;
    let valid = r#"{"schemaVersion":1,"storeId":"00000000000000000000000000000000","expectedRevision":1,"operation":{"op":"select","profile":"builtin:natural"}}"#;
    let decoded = from_str::<EditRequest>(valid).unwrap().0;
    assert_eq!(decoded.schema_version, 1);
    assert_eq!(decoded.expected_revision, 1);
    assert!(
        matches!(decoded.operation, Operation::Select { profile } if profile == "builtin:natural")
    );
    for malformed in [
        r#"[1,"00000000000000000000000000000000",1,{"op":"select","profile":"builtin:natural"}]"#,
        r#"{"schemaVersion":1,"storeId":"00000000000000000000000000000000","expectedRevision":1,"operation":["select","builtin:natural"]}"#,
        r#"{"schemaVersion":1,"schemaVersion":1,"storeId":"00000000000000000000000000000000","expectedRevision":1,"operation":{"op":"select","profile":"builtin:natural"}}"#,
        r#"{"schemaVersion":1,"storeId":"00000000000000000000000000000000","expectedRevision":1,"extra":false,"operation":{"op":"select","profile":"builtin:natural"}}"#,
        r#"{"schemaVersion":1,"storeId":"00000000000000000000000000000000","expectedRevision":1,"operation":{"op":"select","profile":"builtin:natural","profile":"builtin:performance"}}"#,
        r#"{"schemaVersion":1,"storeId":"00000000000000000000000000000000","expectedRevision":1,"operation":{"op":"select","profile":"builtin:natural","extra":false}}"#,
        r#"{"schemaVersion":1,"storeId":"00000000000000000000000000000000","expectedRevision":1,"operation":{"op":"remove_inactive_custom","profile":"builtin:natural","name":"Natural"}}"#,
        r#"{"schemaVersion":1,"storeId":"00000000000000000000000000000000","expectedRevision":1,"operation":{"op":"unknown"}}"#,
        r#"{"schemaVersion":1,"storeId":"00000000000000000000000000000000","expectedRevision":1,"operation":{"op":"create_safety_profile_and_select"}}"#,
    ] {
        assert!(
            from_str::<EditRequest>(malformed).is_err(),
            "accepted malformed command: {malformed}"
        );
    }
}
