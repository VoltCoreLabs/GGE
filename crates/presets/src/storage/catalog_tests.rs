use super::*;
use crate::catalog::ProfileId;
use crate::{BuiltinProfile, LEGACY_SCHEMA_VERSION, SCHEMA_VERSION};
use std::fs;
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use tempfile::tempdir;

fn legacy(name: &str) -> Preset {
    let raw = format!(
        r#"{{"schema_version":1,"preset_name":"{name}","look":"natural","master_enabled":true,"quality":{{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}}}"#
    );
    Preset::from_json(raw.as_bytes()).unwrap()
}
fn catalog(snapshot: CatalogSnapshot) -> Catalog {
    match snapshot.state {
        CatalogState::Catalog(value) => value,
        _ => panic!("expected whole catalogue"),
    }
}
fn directory(root: &Path) -> std::path::PathBuf {
    root.join(MANAGER_APP_ID).join(CHILD)
}
fn stored(root: &Path, seq: u16) -> Vec<u8> {
    fs::read(directory(root).join(leaf(seq))).unwrap()
}
fn without_header(raw: &[u8], id: Identity, seq: u16) -> &[u8] {
    raw.strip_prefix(header(id, seq).as_bytes()).unwrap()
}

#[test]
fn fixed_app_scope_existing_only_and_explicit_initialization() {
    let t = tempdir().unwrap();
    let root = t.path();
    assert!(matches!(
        Store::reopen_managed_in_app_data(root),
        Err(Error::WrongStore)
    ));
    assert!(matches!(
        RecoveryReader::open_managed_in_app_data(root),
        Err(Error::WrongStore)
    ));
    assert!(!root.join(MANAGER_APP_ID).exists());
    let s = Store::open_managed_in_app_data(root).unwrap();
    assert_eq!(s.catalog_snapshot().unwrap().version.revision(), 0);
    assert!(matches!(
        s.catalog_snapshot().unwrap().state,
        CatalogState::Empty
    ));
    let default = Catalog::default_verified().unwrap();
    let v0 = s.catalog_snapshot().unwrap().version;
    assert!(matches!(
        s.save_catalog(v0, &default),
        Err(Error::WrongRecord)
    ));
    assert!(!directory(root).join("stage-001.gge").exists());
    let receipt = s.initialize_catalog(v0).unwrap();
    let reopened = Store::reopen_managed_in_app_data(root).unwrap();
    assert_eq!(reopened.identity(), s.identity());
    assert_eq!(
        reopened.catalog_snapshot().unwrap().version,
        receipt.version
    );
    assert!(catalog(reopened.catalog_snapshot().unwrap()) == default);
    assert!(matches!(
        s.initialize_catalog(receipt.version),
        Err(Error::WrongRecord)
    ));
    assert!(matches!(s.current(), Err(Error::WrongRecord)));
    assert!(matches!(
        s.save(receipt.version, &legacy("Loss")),
        Err(Error::WrongRecord)
    ));
    assert!(!directory(root).join("stage-002.gge").exists());
    let sibling = root.join("arbitrary-other-app");
    assert!(!sibling.exists());
    drop(reopened);
    drop(s);
    // Simulate loss without deleting anything; read/edit/recovery must not bootstrap.
    let original = root.join("held-app");
    fs::rename(root.join(MANAGER_APP_ID), &original).unwrap();
    let before = fs::read(original.join(CHILD).join(leaf(1))).unwrap();
    assert!(Store::reopen_managed_in_app_data(root).is_err());
    assert!(RecoveryReader::open_managed_in_app_data(root).is_err());
    assert!(!root.join(MANAGER_APP_ID).exists());
    assert_eq!(
        fs::read(original.join(CHILD).join(leaf(1))).unwrap(),
        before
    );
}

#[test]
fn explicit_migration_cas_catalog_operations_rollback_retain_exact_history() {
    let t = tempdir().unwrap();
    let root = t.path();
    let s = Store::open_managed_in_app_data(root).unwrap();
    let id = s.identity();
    let v0 = s.current().unwrap().version;
    let v1 = s.save(v0, &legacy("Legacy one")).unwrap().version;
    let one = stored(root, 1);
    let v2 = s.initialize_catalog(v1).unwrap().version;
    let two = stored(root, 2);
    let reopened = Store::reopen_managed_in_app_data(root).unwrap();
    let mut c = catalog(reopened.catalog_snapshot().unwrap());
    let imported_legacy = c.active();
    assert_eq!(c.active_preset().name(), "Legacy one");
    assert_eq!(
        c.compare(imported_legacy)
            .unwrap()
            .original
            .schema_version(),
        LEGACY_SCHEMA_VERSION
    );
    assert_eq!(c.active_preset().schema_version(), SCHEMA_VERSION);
    let other = c.create("Same name").unwrap();
    let duplicate = c.duplicate(other, "Same name").unwrap();
    let imported = c.import(&legacy("Third").to_json().unwrap()).unwrap();
    c.rename(other, "Updated").unwrap();
    c.select(other).unwrap();
    let changed = Preset::builtin(BuiltinProfile::Cinematic).unwrap();
    c.save(other, &changed).unwrap();
    assert_eq!(
        c.compare(other).unwrap().original.look(),
        crate::Look::Natural
    );
    let v3 = s.save_catalog(v2, &c).unwrap().version;
    let three = stored(root, 3);
    assert!(
        catalog(
            Store::reopen_managed_in_app_data(root)
                .unwrap()
                .catalog_snapshot()
                .unwrap()
        ) == c
    );
    assert_eq!(
        c.compare(imported).unwrap().current.schema_version(),
        LEGACY_SCHEMA_VERSION
    );
    assert_eq!(c.compare(duplicate).unwrap().current.name(), "Same name");
    assert!(matches!(s.save_catalog(v2, &c), Err(Error::Conflict)));
    assert!(matches!(
        s.save_catalog(v3, &Catalog::default_verified().unwrap()),
        Err(Error::WrongRecord)
    ));
    let foreign = tempdir().unwrap();
    let foreign_store = Store::open_managed_in_app_data(foreign.path()).unwrap();
    let other_token = foreign_store.catalog_snapshot().unwrap().version;
    assert!(matches!(
        s.save_catalog(other_token, &c),
        Err(Error::WrongStore)
    ));
    assert!(!directory(root).join("stage-004.gge").exists());
    c.reset(other).unwrap();
    c.select(duplicate).unwrap();
    let v4 = s.save_catalog(v3, &c).unwrap().version;
    let four = stored(root, 4);
    // Exact read-only earlier record, current CAS/owner bound, no new stage.
    assert!(
        matches!(s.preview_revision(v4,1).unwrap(),CatalogState::Legacy(preset) if preset==legacy("Legacy one"))
    );
    let CatalogState::Catalog(preview) = s.preview_revision(v4, 3).unwrap() else {
        panic!("actual historical catalogue required")
    };
    assert_eq!(preview.active(), other);
    assert_eq!(preview.active_preset().look(), changed.look());
    for (expected, seq, error) in [
        (v3, 2, Error::Conflict),
        (other_token, 2, Error::WrongStore),
        (v4, 0, Error::InvalidRevision),
        (v4, 4, Error::InvalidRevision),
    ] {
        assert!(matches!(s.preview_revision(expected,seq),Err(actual) if actual==error));
    }
    assert_eq!(s.catalog_snapshot().unwrap().version, v4);
    assert_eq!(stored(root, 3), three);
    assert_eq!(stored(root, 4), four);
    assert!(!directory(root).join("stage-005.gge").exists());
    assert!(matches!(s.rollback(v4, 0), Err(Error::InvalidRevision)));
    assert!(matches!(s.rollback(v4, 4), Err(Error::InvalidRevision)));
    assert!(matches!(s.rollback(v3, 2), Err(Error::Conflict)));
    let (_, review) = s.preview_revision_for_restore(v4, 3).unwrap();
    assert_eq!(Arc::strong_count(&s.directory), 2);
    // Identical logical owner and complete record bytes in another physical
    // directory cannot consume authority issued against the original anchor.
    let copied = tempdir().unwrap();
    let copied_child = copied.path().join(CHILD);
    fs::create_dir(&copied_child).unwrap();
    fs::copy(directory(root).join(ID), copied_child.join(ID)).unwrap();
    for seq in 1..=4 {
        fs::copy(
            directory(root).join(leaf(seq)),
            copied_child.join(leaf(seq)),
        )
        .unwrap();
    }
    let copied_store = Store::open(copied.path(), id).unwrap();
    assert!(matches!(
        copied_store.rollback_confirmed(&review),
        Err(Error::WrongStore)
    ));
    assert!(!copied_child.join("stage-005.gge").exists());
    // A valid but changed source payload after the review must neither
    // authorize a different restore nor consume a revision.
    let mut different = header(id, 3).into_bytes();
    different.extend_from_slice(without_header(&four, id, 4));
    fs::write(directory(root).join(leaf(3)), different).unwrap();
    assert!(matches!(
        s.rollback_confirmed(&review),
        Err(Error::Conflict)
    ));
    assert!(!directory(root).join("stage-005.gge").exists());
    fs::write(directory(root).join(leaf(3)), &three).unwrap();
    let v5 = s.rollback_confirmed(&review).unwrap().version;
    assert!(matches!(
        s.rollback_confirmed(&review),
        Err(Error::Conflict)
    ));
    drop(review);
    assert_eq!(Arc::strong_count(&s.directory), 1);
    let five = stored(root, 5);
    assert_eq!(without_header(&five, id, 5), without_header(&three, id, 3));
    let restored = catalog(s.catalog_snapshot().unwrap());
    assert_eq!(restored.active(), other);
    assert_eq!(restored.active_preset().look(), changed.look());
    assert_eq!(restored.active_preset().name(), "Updated");
    // Explicit rollback before catalogue migration restores the exact old record, without deletion.
    let v6 = s.rollback(v5, 1).unwrap().version;
    let six = stored(root, 6);
    assert_eq!(without_header(&six, id, 6), without_header(&one, id, 1));
    assert_eq!(s.current().unwrap().version, v6);
    assert_eq!(
        s.current().unwrap().preset.unwrap().schema_version(),
        LEGACY_SCHEMA_VERSION
    );
    for (seq, bytes) in [one, two, three, four, five].into_iter().enumerate() {
        assert_eq!(stored(root, seq as u16 + 1), bytes);
    }
    // Preserve all six prior exact receipts. Restore the earlier catalogue
    // and separately review one inactive custom against its actual native root.
    let v7 = s.rollback(v6, 5).unwrap().version;
    let before = stored(root, 7);
    let catalog_before = catalog(s.catalog_snapshot().unwrap());
    assert_eq!(catalog_before.active(), other);
    let expected = catalog_before.without_inactive_custom(duplicate).unwrap();
    assert!(matches!(
        s.save_catalog(v7, &expected),
        Err(Error::WrongRecord)
    ));
    assert!(matches!(
        s.preview_inactive_custom_removal(v7, other, "Updated"),
        Err(Error::WrongRecord)
    ));
    assert!(matches!(
        s.preview_inactive_custom_removal(
            v7,
            ProfileId::Builtin(BuiltinProfile::Natural),
            "Natural"
        ),
        Err(Error::WrongRecord)
    ));
    assert!(matches!(
        s.preview_inactive_custom_removal(v7, duplicate, "Wrong name"),
        Err(Error::Conflict)
    ));
    // Reuse the earlier physically different copied root, now with every
    // identical logical record through this exact current revision.
    for seq in 5..=7 {
        fs::copy(
            directory(root).join(leaf(seq)),
            copied_child.join(leaf(seq)),
        )
        .unwrap();
    }
    let (_, review) = s
        .preview_inactive_custom_removal(v7, duplicate, "Same name")
        .unwrap();
    assert_eq!(Arc::strong_count(&s.directory), 2);
    assert!(matches!(
        copied_store.remove_inactive_custom_confirmed(review),
        Err(Error::WrongStore)
    ));
    assert_eq!(Arc::strong_count(&s.directory), 1);
    assert!(!copied_child.join("stage-008.gge").exists());
    // A changed but valid same-revision record also refuses the retained proof.
    let (_, review) = s
        .preview_inactive_custom_removal(v7, duplicate, "Same name")
        .unwrap();
    let mut different = header(id, 7).into_bytes();
    different.extend_from_slice(without_header(&stored(root, 4), id, 4));
    fs::write(directory(root).join(leaf(7)), different).unwrap();
    assert!(matches!(
        s.remove_inactive_custom_confirmed(review),
        Err(Error::Conflict)
    ));
    fs::write(directory(root).join(leaf(7)), &before).unwrap();
    assert!(!directory(root).join("stage-008.gge").exists());
    let (_, stale) = s
        .preview_inactive_custom_removal(v7, duplicate, "Same name")
        .unwrap();
    let (_, review) = s
        .preview_inactive_custom_removal(v7, duplicate, "Same name")
        .unwrap();
    let v8 = s.remove_inactive_custom_confirmed(review).unwrap().version;
    assert_eq!(v8.revision(), 8);
    assert!(catalog(s.catalog_snapshot().unwrap()) == expected);
    assert_eq!(stored(root, 7), before);
    assert_eq!(stored(root, 6), six);
    assert!(matches!(
        s.remove_inactive_custom_confirmed(stale),
        Err(Error::Conflict)
    ));
    assert_eq!(Arc::strong_count(&s.directory), 1);
    assert!(matches!(
        s.preview_inactive_custom_removal(v8, duplicate, "Same name"),
        Err(Error::WrongRecord)
    ));
    assert!(!directory(root).join("stage-009.gge").exists());
}

fn wait_for(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "catalogue fixture barrier timed out"
        );
        std::thread::sleep(Duration::from_millis(12));
    }
}
fn child(root: &Path, job: &str) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "storage::catalog_tests::catalog_writer_child",
            "--nocapture",
        ])
        .env("GGE_CATALOG_FIXTURE_ROOT", root)
        .env("GGE_CATALOG_FIXTURE_JOB", job)
        .spawn()
        .unwrap()
}
#[test]
fn catalog_writer_child() {
    let Some(job) = std::env::var_os("GGE_CATALOG_FIXTURE_JOB") else {
        return;
    };
    let job = job.to_str().unwrap();
    let root = std::env::var_os("GGE_CATALOG_FIXTURE_ROOT").unwrap();
    let root = Path::new(&root);
    let store = Store::reopen_managed_in_app_data(root).unwrap();
    let snapshot = store.catalog_snapshot().unwrap();
    let expected = snapshot.version;
    let mut c = catalog(snapshot);
    let first = c.create("New one").unwrap();
    c.duplicate(first, "New two").unwrap();
    c.select(first).unwrap();
    let result = store.save_catalog_inner(expected, &c, |phase| {
        let cut = match phase {
            Phase::Reserved => "reserve",
            Phase::Written => "write",
            Phase::Flushed => "flush",
            Phase::Verified => "verify",
            Phase::Published => "publish",
        };
        if job == cut {
            std::process::exit(29);
        }
        if phase == Phase::Verified && job.starts_with("race-") {
            fs::write(root.join(job), b"ready").unwrap();
            wait_for(&root.join("release"));
        }
    });
    if job.starts_with("race-") {
        std::process::exit(match result {
            Ok(_) => 0,
            Err(Error::Conflict) => 42,
            other => {
                eprintln!("catalogue race outcome {:?}", other.err());
                13
            }
        });
    }
    panic!("expected cut point was not reached: {job}")
}

fn initialized(root: &Path) -> Store {
    let s = Store::open_managed_in_app_data(root).unwrap();
    let v0 = s.catalog_snapshot().unwrap().version;
    s.initialize_catalog(v0).unwrap();
    s
}
#[test]
fn catalog_process_interruptions_are_all_old_or_all_new() {
    for cut in ["reserve", "write", "flush", "verify", "publish"] {
        let t = tempdir().unwrap();
        let root = t.path();
        let s = initialized(root);
        let before = stored(root, 1);
        assert_eq!(child(root, cut).wait().unwrap().code(), Some(29));
        let reopened = Store::reopen_managed_in_app_data(root).unwrap();
        let snapshot = reopened.catalog_snapshot().unwrap();
        let committed = cut == "publish";
        assert_eq!(snapshot.version.revision(), if committed { 2 } else { 1 });
        let c = catalog(snapshot);
        assert_eq!(c.profiles().len(), if committed { 5 } else { 3 });
        assert_eq!(matches!(c.active(), ProfileId::Custom(_)), committed);
        if committed {
            assert_eq!(c.active_preset().name(), "New one");
        }
        assert_eq!(stored(root, 1), before);
        let recovery = RecoveryReader::open_managed_in_app_data(root).unwrap();
        assert!(catalog(recovery.last_good().unwrap()) == c);
        assert_eq!(s.identity(), reopened.identity());
    }
}
#[test]
fn catalog_two_independent_processes_cannot_lose_or_mix_snapshots() {
    let t = tempdir().unwrap();
    let root = t.path();
    let s = initialized(root);
    let before = stored(root, 1);
    let mut a = child(root, "race-a");
    let mut b = child(root, "race-b");
    wait_for(&root.join("race-a"));
    wait_for(&root.join("race-b"));
    fs::write(root.join("release"), b"go").unwrap();
    let mut codes = [a.wait().unwrap().code(), b.wait().unwrap().code()];
    codes.sort();
    assert_eq!(codes, [Some(0), Some(42)]);
    let snapshot = s.catalog_snapshot().unwrap();
    assert_eq!(snapshot.version.revision(), 2);
    let c = catalog(snapshot);
    assert_eq!(c.profiles().len(), 5);
    assert_eq!(c.active_preset().name(), "New one");
    // The full published record must equal exactly one candidate, not an interleaving.
    let committed = stored(root, 2);
    let stages =
        ["stage-002.gge", "stage-003.gge"].map(|n| fs::read(directory(root).join(n)).unwrap());
    assert_ne!(stages[0], stages[1]);
    assert!(stages.contains(&committed));
    assert_eq!(stored(root, 1), before);
}

#[test]
fn corrupt_or_gapped_catalog_recovers_only_contiguous_prefix_without_writes() {
    for gap in [false, true] {
        let t = tempdir().unwrap();
        let root = t.path();
        let s = initialized(root);
        let before = stored(root, 1);
        let snap = s.catalog_snapshot().unwrap();
        let v1 = snap.version;
        let mut c = catalog(snap);
        let a = c.create("First").unwrap();
        c.select(a).unwrap();
        let v2 = s.save_catalog(v1, &c).unwrap().version;
        c.rename(a, "Later").unwrap();
        let v3 = s.save_catalog(v2, &c).unwrap().version;
        let three = stored(root, 3);
        let second = directory(root).join(leaf(2));
        if gap {
            fs::rename(&second, directory(root).join("held-original")).unwrap();
        } else {
            fs::write(&second, b"corrupt catalogue record").unwrap();
        }
        assert!(matches!(
            Store::reopen_managed_in_app_data(root),
            Err(Error::Corrupt)
        ));
        assert!(matches!(
            Store::open_managed_in_app_data(root),
            Err(Error::Corrupt)
        ));
        assert!(matches!(s.save_catalog(v3, &c), Err(Error::Corrupt)));
        assert!(matches!(s.rollback(v3, 1), Err(Error::Corrupt)));
        assert!(!directory(root).join("stage-004.gge").exists());
        let reader = RecoveryReader::open_managed_in_app_data(root).unwrap();
        let last = reader.last_good().unwrap();
        assert_eq!(last.version, v1);
        assert_eq!(catalog(last).profiles().len(), 3);
        assert!(matches!(
            reader.at_revision(1).unwrap(),
            Some(CatalogState::Catalog(_))
        ));
        assert!(reader.at_revision(2).unwrap().is_none());
        assert!(reader.at_revision(3).unwrap().is_none());
        assert_eq!(stored(root, 1), before);
        assert_eq!(stored(root, 3), three);
        if gap {
            assert!(!second.exists());
        } else {
            assert_eq!(fs::read(second).unwrap(), b"corrupt catalogue record");
        }
    }
}

#[test]
fn no_valid_prefix_does_not_return_a_default_or_adopt_linked_app_scope() {
    let t = tempdir().unwrap();
    let root = t.path();
    let s = initialized(root);
    let snap = s.catalog_snapshot().unwrap();
    let v1 = snap.version;
    let mut c = catalog(snap);
    c.create("Later").unwrap();
    s.save_catalog(v1, &c).unwrap();
    let first = directory(root).join(leaf(1));
    fs::rename(first, directory(root).join("held-first")).unwrap();
    assert!(matches!(
        RecoveryReader::open_managed_in_app_data(root)
            .unwrap()
            .last_good(),
        Err(Error::Corrupt)
    ));
    let t = tempdir().unwrap();
    let root = t.path();
    let outside = root.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("sentinel"), b"untouched").unwrap();
    let link = root.join(MANAGER_APP_ID);
    #[cfg(target_os = "linux")]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    #[cfg(windows)]
    {
        assert!(
            Command::new("cmd")
                .current_dir(root)
                .args(["/d", "/c", "mklink", "/J", MANAGER_APP_ID, "outside"])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    assert!(Store::open_managed_in_app_data(root).is_err());
    assert!(Store::reopen_managed_in_app_data(root).is_err());
    assert!(RecoveryReader::open_managed_in_app_data(root).is_err());
    assert_eq!(fs::read(outside.join("sentinel")).unwrap(), b"untouched");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
    #[cfg(windows)]
    fs::remove_dir(&link).unwrap();
    #[cfg(target_os = "linux")]
    fs::remove_file(&link).unwrap();
}
