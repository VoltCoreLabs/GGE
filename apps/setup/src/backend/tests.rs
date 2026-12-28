//! Real Windows temp-root and unique HKCU fixture key, no game access or executing
//! data-only test payloads. Hosted release UIA separately launches the actual Manager.
use super::*;
use std::fs;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
pub(super) struct Fixture {
    pub(super) roots: Roots,
    pub(super) session: Session,
    nonce: uuid::Uuid,
    temp: tempfile::TempDir,
}
fn tempdir() -> tempfile::TempDir {
    let physical = fs::canonicalize(std::env::temp_dir()).unwrap();
    let raw = physical.to_str().unwrap();
    tempfile::tempdir_in(raw.strip_prefix(r"\\?\").unwrap_or(raw)).unwrap()
}
impl Fixture {
    pub(super) fn new() -> Self {
        let temp = tempdir();
        let local = temp.path().join("Локальная папка GGE");
        let programs = temp.path().join("Programs Fixture");
        fs::create_dir(&local).unwrap();
        fs::create_dir(&programs).unwrap();
        fs::create_dir(local.join("io.voltcorelabs.gge.manager")).unwrap();
        fs::write(
            local.join("io.voltcorelabs.gge.manager/presets.json"),
            b"preserve user settings",
        )
        .unwrap();
        fs::write(programs.join("Foreign Manager.lnk"), b"unrelated shortcut").unwrap();
        let source = temp.path().join("Setup fixture.exe");
        fs::write(&source, b"fixture maintenance executable data only").unwrap();
        let nonce = uuid::Uuid::new_v4();
        let roots = Roots::fixture(&local, &programs, nonce).unwrap();
        let session = Session::fixture(
            Bundle::fixture("0.1.0", b"fixture Manager version one data"),
            SelfSource::fixture(source).unwrap(),
        );
        Self {
            temp,
            roots,
            session,
            nonce,
        }
    }
    fn newer(&self) -> Session {
        let source = self.temp.path().join("Setup newer fixture.exe");
        fs::write(&source, b"fixture maintenance newer").unwrap();
        Session::fixture(
            Bundle::fixture("0.2.0", b"fixture Manager version two"),
            SelfSource::fixture(source).unwrap(),
        )
    }
    pub(super) fn inspect(&self) -> Status {
        self.session.inspect_with(&self.roots).unwrap()
    }
    fn install(&self) -> Status {
        let before = self.inspect();
        self.session
            .apply_with(&self.roots, Action::Install, before.token)
            .unwrap()
    }
    pub(super) fn preserve(&self) {
        assert_eq!(
            fs::read(
                self.roots
                    .local
                    .dir
                    .path()
                    .join("io.voltcorelabs.gge.manager/presets.json")
            )
            .unwrap(),
            b"preserve user settings"
        );
        assert_eq!(
            fs::read(self.roots.programs.dir.path().join("Foreign Manager.lnk")).unwrap(),
            b"unrelated shortcut"
        );
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.roots.registration.cleanup_fixture();
    }
}
#[test]
fn native_directory_namespace_pins_allow_cross_directory_publish_but_deny_delete_and_detect_ads() {
    let f = Fixture::new();
    let parent = &f.roots.local.dir;
    let source = parent.create_dir("Native Sharing Source").unwrap();
    let destination = parent.create_dir("Native Sharing Destination").unwrap();
    let second_parent = Root::open(parent.path()).unwrap();
    let source_pin = second_parent
        .dir
        .open_dir("Native Sharing Source")
        .unwrap()
        .unwrap();
    let destination_pin = second_parent
        .dir
        .open_dir("Native Sharing Destination")
        .unwrap()
        .unwrap();
    assert_eq!(source.id(), source_pin.id());
    assert_eq!(destination.id(), destination_pin.id());
    assert!(
        fs::rename(
            destination.path(),
            destination.path().with_file_name("Moved")
        )
        .is_err()
    );
    assert!(fs::remove_dir(destination.path()).is_err());
    let bytes = b"exact native Setup fixture bytes";
    let (pin, seal) = source.create_bytes("Staged.exe", bytes).unwrap();
    assert_eq!(
        destination.publish(&source, pin, "Owned.exe", seal),
        Ok(seal)
    );
    assert!(
        source
            .observe("Staged.exe", MAX_EXE_BYTES)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        destination_pin.observe("Owned.exe", MAX_EXE_BYTES),
        Ok(Some(seal))
    );
    let file = destination.path().join("Owned.exe");
    let pinned_file = destination.open_file("Owned.exe").unwrap().unwrap();
    assert!(fs::write(&file, b"refuse alteration").is_err());
    assert!(fs::remove_file(&file).is_err());
    let ads = destination
        .path()
        .with_file_name("Native Sharing Destination:extra");
    fs::write(&ads, b"foreign directory stream").unwrap();
    assert!(destination.verify().is_err());
    assert!(source_pin.verify().is_ok());
    assert_eq!(fs::read(&ads).unwrap(), b"foreign directory stream");
    assert_eq!(fs::read(&file).unwrap(), bytes);
    assert_eq!(pinned_file.seal(MAX_EXE_BYTES).unwrap(), seal);
    fs::remove_file(&ads).unwrap();
    destination_pin.verify().unwrap();
    drop(pinned_file);
    destination.remove_owned("Owned.exe", seal).unwrap();
    assert!(
        destination_pin
            .observe("Owned.exe", MAX_EXE_BYTES)
            .unwrap()
            .is_none()
    );
    f.preserve();
}
#[test]
fn actual_owned_install_repair_update_uninstall_and_reinstall_preserves_user_bytes() {
    let f = Fixture::new();
    let session = &f.session;
    let absent = f.inspect();
    assert!(absent.can_install && !absent.can_uninstall);
    assert_eq!(absent.update_readiness(), UpdateReadiness::NoActive);
    let installed = f.install();
    assert!(installed.can_launch && installed.can_uninstall && !installed.can_install);
    assert_eq!(installed.revision, Some(1));
    assert_eq!(installed.update_readiness(), UpdateReadiness::SamePayload);
    assert!(!installed.can_update);
    assert_eq!(installed.package_sha256, installed.installed_sha256);
    assert_eq!(
        fs::read(&installed.install_path).unwrap(),
        b"fixture Manager version one data"
    );
    assert_eq!(
        fs::read(&installed.maintenance_path).unwrap(),
        b"fixture maintenance executable data only"
    );
    assert!(f.roots.registration.observe().unwrap().is_some());
    let link = f
        .roots
        .programs
        .dir
        .open_file(SHORTCUT)
        .unwrap()
        .unwrap()
        .bytes(MAX_SHORTCUT)
        .unwrap()
        .1;
    shortcut::verify(&link, &installed.install_path).unwrap();
    assert!(matches!(
        session.apply_with(&f.roots, Action::Install, absent.token),
        Err(Error::Conflict)
    ));
    // Only the exact installed native item may reach the selection callback.
    // This fixture never calls Explorer, executes the data-only file or mutates it.
    assert!(matches!(
        session.reveal_manager_with(&f.roots, absent.token, |_, _, _, _| panic!("stale")),
        Err(Error::Conflict)
    ));
    let mut selected = false;
    session
        .reveal_manager_with(&f.roots, installed.token, |parent, pin, seal, recheck| {
            assert!(!selected);
            assert_eq!(pin.path(), installed.install_path);
            assert_eq!(parent.path(), installed.install_path.parent().unwrap());
            assert_eq!(pin.seal(MAX_EXE_BYTES).unwrap(), seal);
            let reopened = Root::open(parent.path()).unwrap();
            assert_eq!(reopened.dir.id(), parent.id());
            let again = reopened.dir.open_file(MANAGER_EXE).unwrap().unwrap();
            assert_eq!(again.id(), pin.id());
            recheck()?;
            selected = true;
            Ok(())
        })
        .unwrap();
    assert!(selected);
    assert_eq!(f.inspect().token, installed.token);
    // Simulate a noncooperating foreign control entry appearing during Shell
    // resolution while the Setup lock remains held. The real recheck must
    // refuse before the fake selector would dispatch anything.
    let extra = installed
        .install_path
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(CONTROL)
        .join("foreign-reveal.json");
    assert!(!extra.exists());
    let refused = session.reveal_manager_with(&f.roots, installed.token, |_, _, _, recheck| {
        fs::write(&extra, b"private fixture foreign entry").unwrap();
        recheck()?;
        panic!("foreign journal was admitted");
    });
    assert_eq!(refused, Err(Error::Incomplete));
    assert_eq!(fs::read(&extra).unwrap(), b"private fixture foreign entry");
    fs::remove_file(&extra).unwrap(); // Remove only this test's explicit injection.
    assert_eq!(f.inspect().token, installed.token);
    fs::remove_file(&installed.install_path).unwrap();
    let missing = f.inspect();
    assert!(missing.repair_needed && missing.can_repair && !missing.can_launch);
    assert_eq!(missing.update_readiness(), UpdateReadiness::RepairRequired);
    assert!(matches!(
        session.reveal_manager_with(&f.roots, missing.token, |_, _, _, _| panic!("missing")),
        Err(Error::Conflict)
    ));
    let repaired = session
        .apply_with(&f.roots, Action::Repair, missing.token)
        .unwrap();
    assert!(repaired.can_launch && !repaired.repair_needed);
    assert_eq!(repaired.revision, Some(2));
    assert_eq!(
        fs::read(&repaired.install_path).unwrap(),
        b"fixture Manager version one data"
    );
    let newer = f.newer();
    let candidate = newer.inspect_with(&f.roots).unwrap();
    assert!(candidate.can_update);
    assert_eq!(candidate.update_readiness(), UpdateReadiness::EligibleNewer);
    assert_eq!(candidate.revision, Some(2));
    assert_eq!(candidate.installed_version.as_deref(), Some("0.1.0"));
    assert_eq!(candidate.package_version.as_deref(), Some("0.2.0"));
    assert_ne!(candidate.package_sha256, candidate.installed_sha256);
    // Same-version/different digest retains the existing admission policy,
    // but must never be reported as a newer release. Observe only, no apply.
    let same_version = Session::fixture(
        Bundle::fixture("0.1.0", b"fixture Manager version two"),
        newer.source.clone(),
    );
    let same = same_version.inspect_with(&f.roots).unwrap();
    assert!(same.can_update);
    assert_eq!(
        same.update_readiness(),
        UpdateReadiness::EligibleSameVersion
    );
    assert_eq!(same.token, candidate.token);
    let updated = newer
        .apply_with(&f.roots, Action::Update, candidate.token)
        .unwrap();
    assert_eq!(updated.installed_version.as_deref(), Some("0.2.0"));
    assert_eq!(updated.update_readiness(), UpdateReadiness::SamePayload);
    let older = session.inspect_with(&f.roots).unwrap();
    assert!(!older.can_update);
    assert_eq!(older.update_readiness(), UpdateReadiness::OlderPackage);
    assert_eq!(
        fs::read(&updated.install_path).unwrap(),
        b"fixture Manager version two"
    );
    assert_eq!(
        fs::read(&updated.maintenance_path).unwrap(),
        b"fixture maintenance newer"
    );
    assert!(f.roots.registration.observe().unwrap().is_some());
    let removed = newer
        .apply_with(&f.roots, Action::Uninstall, updated.token)
        .unwrap();
    assert!(removed.maintenance_retained && removed.can_install && !removed.can_launch);
    assert!(removed.installed_version.is_none());
    assert!(!removed.install_path.exists());
    assert_eq!(
        fs::read(&removed.maintenance_path).unwrap(),
        b"fixture maintenance newer"
    );
    assert!(f.roots.registration.observe().unwrap().is_none());
    assert!(f.roots.programs.dir.open_file(SHORTCUT).unwrap().is_none());
    f.preserve();
    let again = newer
        .apply_with(&f.roots, Action::Install, removed.token)
        .unwrap();
    assert!(again.can_launch);
    let final_state = newer
        .apply_with(&f.roots, Action::Uninstall, again.token)
        .unwrap();
    assert!(!final_state.install_path.exists() && final_state.maintenance_retained);
    f.preserve();
}
#[test]
fn foreign_shortcut_legacy_and_foreign_key_refuse_before_root_creation() {
    let f = Fixture::new();
    let shortcut = f.roots.programs.dir.path().join(SHORTCUT);
    fs::write(&shortcut, b"foreign link").unwrap();
    assert!(matches!(
        f.session.inspect_with(&f.roots),
        Err(Error::Conflict)
    ));
    assert_eq!(fs::read(&shortcut).unwrap(), b"foreign link");
    assert!(!f.roots.local.dir.path().join(INSTALL_ROOT).exists());
    fs::remove_file(&shortcut).unwrap();
    let foreign = f.roots.registration.fixture_foreign().unwrap();
    assert!(matches!(
        f.session.inspect_with(&f.roots),
        Err(Error::Conflict)
    ));
    assert!(f.roots.registration.observe().unwrap().as_ref() == Some(&foreign));
    assert!(!f.roots.local.dir.path().join(INSTALL_ROOT).exists());
    f.roots.registration.apply(Some(&foreign), None).unwrap();
    let old = f.roots.local.dir.path().join("GGE Manager");
    fs::create_dir(&old).unwrap();
    fs::write(old.join("foreign.exe"), b"legacy untouched").unwrap();
    assert!(matches!(
        f.session.inspect_with(&f.roots),
        Err(Error::Legacy)
    ));
    assert_eq!(
        fs::read(old.join("foreign.exe")).unwrap(),
        b"legacy untouched"
    );
    assert!(!f.roots.local.dir.path().join(INSTALL_ROOT).exists());
    f.preserve();
}
#[test]
fn modified_or_same_bytes_different_identity_and_hardlink_refuse() {
    let f = Fixture::new();
    let installed = f.install();
    // Deliberately retain original identity outside the managed directory; test exact
    // same-byte replacement, not simply detection of an extra sibling.
    let saved = f.temp.path().join("foreign-saved.exe");
    fs::rename(&installed.install_path, &saved).unwrap();
    fs::copy(&saved, &installed.install_path).unwrap();
    let raw = fs::read(&installed.install_path).unwrap();
    assert!(matches!(
        f.session
            .reveal_manager_with(&f.roots, installed.token, |_, _, _, _| panic!(
                "foreign identity"
            )),
        Err(Error::Modified)
    ));
    assert!(matches!(
        f.session
            .apply_with(&f.roots, Action::Uninstall, installed.token),
        Err(Error::Modified)
    ));
    assert_eq!(fs::read(&installed.install_path).unwrap(), raw);
    fs::remove_file(&installed.install_path).unwrap();
    fs::rename(&saved, &installed.install_path).unwrap();
    let alias = f.roots.local.dir.path().join("outside-alias.exe");
    fs::hard_link(&installed.install_path, &alias).unwrap();
    assert!(
        f.session
            .apply_with(&f.roots, Action::Uninstall, installed.token)
            .is_err()
    );
    assert_eq!(fs::read(&alias).unwrap(), raw);
    fs::remove_file(&alias).unwrap();
    fs::write(&installed.install_path, b"modified bytes").unwrap();
    assert!(matches!(
        f.session
            .apply_with(&f.roots, Action::Uninstall, installed.token),
        Err(Error::Modified)
    ));
    assert_eq!(
        fs::read(&installed.install_path).unwrap(),
        b"modified bytes"
    );
    assert!(f.roots.registration.observe().unwrap().is_some());
    f.preserve();
}
#[test]
fn actual_owner_record_pin_and_genesis_identity_refuse_replacement_or_modified_authority() {
    let f = Fixture::new();
    let installed = f.install();
    let control = f.roots.local.dir.path().join(INSTALL_ROOT).join(CONTROL);
    let owner = control.join("owner.json");
    let original = fs::read(&owner).unwrap();
    let active = fs::read(&installed.install_path).unwrap();
    let saved = f.temp.path().join("owner-record-saved.json");
    let owned = f.roots.open().unwrap().unwrap();
    assert!(fs::write(&owner, b"changed authority").is_err());
    assert!(fs::rename(&owner, &saved).is_err());
    owned.verify(&f.roots).unwrap();
    drop(owned);

    // Replace at rest with exactly the same bytes but a different native file ID.
    // The genesis binds the original owner seal; a mere content match is not authority.
    fs::rename(&owner, &saved).unwrap();
    fs::copy(&saved, &owner).unwrap();
    assert!(matches!(
        f.session.inspect_with(&f.roots),
        Err(Error::Integrity)
    ));
    assert!(
        f.session
            .apply_with(&f.roots, Action::Uninstall, installed.token)
            .is_err()
    );
    assert_eq!(fs::read(&owner).unwrap(), original);
    assert_eq!(fs::read(&installed.install_path).unwrap(), active);
    assert!(!control.join(intent_name(2)).exists());
    assert!(!control.join(receipt_name(2)).exists());
    fs::remove_file(&owner).unwrap();
    fs::rename(&saved, &owner).unwrap();
    let mut modified = original.clone();
    modified.push(b' ');
    fs::write(&owner, &modified).unwrap();
    assert!(
        f.session
            .apply_with(&f.roots, Action::Uninstall, installed.token)
            .is_err()
    );
    assert_eq!(fs::read(&owner).unwrap(), modified);
    assert_eq!(fs::read(&installed.install_path).unwrap(), active);
    assert!(!control.join(intent_name(2)).exists());
    assert!(f.roots.registration.observe().unwrap().is_some());
    f.preserve();
    // Restore only the test-owned original record, then prove a valid existing authority.
    fs::write(&owner, original).unwrap();
    assert_eq!(f.inspect().token, installed.token);
}
#[test]
fn native_history_reserves_last_revision_for_uninstall_and_never_strands_active_payload() {
    let f = Fixture::new();
    let mut state = f.install();
    for expected in 2..MAX_REVISION {
        // Real missing-file repair, not fabricated receipt history.
        fs::remove_file(&state.install_path).unwrap();
        let missing = f.inspect();
        assert!(missing.can_repair);
        state = f
            .session
            .apply_with(&f.roots, Action::Repair, missing.token)
            .unwrap();
        assert_eq!(state.revision, Some(expected));
        assert!(state.can_launch);
    }
    assert_eq!(state.revision, Some(MAX_REVISION - 1));
    assert!(state.can_uninstall && !state.can_repair && !state.can_update);
    let newer = f.newer();
    let candidate = newer.inspect_with(&f.roots).unwrap();
    assert!(!candidate.can_update && candidate.can_uninstall);
    assert_eq!(
        candidate.update_readiness(),
        UpdateReadiness::HistoryReserve
    );
    assert!(matches!(
        newer.apply_with(&f.roots, Action::Update, candidate.token),
        Err(Error::WrongAction)
    ));
    let control = f.roots.local.dir.path().join(INSTALL_ROOT).join(CONTROL);
    assert!(!control.join(intent_name(MAX_REVISION)).exists());
    // A missing active file at the reserved exit slot still allows truthful uninstall.
    fs::remove_file(&state.install_path).unwrap();
    let last = f.inspect();
    assert!(last.repair_needed && !last.can_repair && last.can_uninstall);
    assert!(matches!(
        f.session.apply_with(&f.roots, Action::Repair, last.token),
        Err(Error::WrongAction)
    ));
    assert!(!control.join(intent_name(MAX_REVISION)).exists());
    let removed = f
        .session
        .apply_with(&f.roots, Action::Uninstall, last.token)
        .unwrap();
    assert_eq!(removed.revision, Some(MAX_REVISION));
    assert!(!removed.can_install && !removed.can_launch && !removed.can_uninstall);
    assert!(!removed.install_path.exists() && removed.maintenance_retained);
    assert!(f.roots.registration.observe().unwrap().is_none());
    assert!(matches!(
        f.session
            .apply_with(&f.roots, Action::Install, removed.token),
        Err(Error::WrongAction)
    ));
    assert!(!control.join(intent_name(MAX_REVISION + 1)).exists());
    f.preserve();
}
#[test]
fn redirected_programs_cannot_target_managed_or_profile_namespace() {
    let t = tempdir();
    let local = t.path().join("Local Fixture");
    fs::create_dir(&local).unwrap();
    let profile = local.join("io.voltcorelabs.gge.manager");
    let install = local.join(INSTALL_ROOT);
    for (protected, bytes) in [
        (&profile, b"user profile".as_slice()),
        (&install, b"foreign setup root".as_slice()),
    ] {
        fs::create_dir(protected).unwrap();
        let programs = protected.join("Redirected Programs");
        fs::create_dir(&programs).unwrap();
        let sentinel = programs.join("foreign.bin");
        fs::write(&sentinel, bytes).unwrap();
        assert!(matches!(
            Roots::fixture(&local, &programs, uuid::Uuid::new_v4()),
            Err(Error::Conflict)
        ));
        assert_eq!(fs::read(&sentinel).unwrap(), bytes);
        assert!(!programs.join(SHORTCUT).exists());
        assert!(!protected.join(CONTROL).exists());
    }
    assert!(matches!(
        Roots::fixture(&local, t.path(), uuid::Uuid::new_v4()),
        Err(Error::Conflict)
    ));
}
#[test]
fn actual_control_drift_after_prepared_refuses_before_live_and_reports_interrupted() {
    for tamper_history in [false, true] {
        let f = Fixture::new();
        let installed = f.install();
        let old = fs::read(&installed.install_path).unwrap();
        let maintenance = fs::read(&installed.maintenance_path).unwrap();
        let control = f.roots.local.dir.path().join(INSTALL_ROOT).join(CONTROL);
        let target = if tamper_history {
            control.join(receipt_name(1))
        } else {
            control.join("foreign.bin")
        };
        let foreign = target.clone();
        f.roots.hook.replace(Some(Box::new(move |phase| {
            if phase == "prepared" {
                fs::write(&foreign, b"foreign control bytes").unwrap();
            }
        })));
        let newer = f.newer();
        let before = newer.inspect_with(&f.roots).unwrap();
        assert!(matches!(
            newer.apply_with(&f.roots, Action::Update, before.token),
            Err(Error::Interrupted)
        ));
        assert_eq!(fs::read(&target).unwrap(), b"foreign control bytes");
        assert_eq!(fs::read(&installed.install_path).unwrap(), old);
        assert_eq!(fs::read(&installed.maintenance_path).unwrap(), maintenance);
        assert!(control.join(intent_name(2)).is_file() && control.join(prepared_name(2)).is_file());
        assert!(!control.join(receipt_name(2)).exists());
        assert!(f.roots.registration.observe().unwrap().is_some());
        assert!(f.session.inspect_with(&f.roots).is_err());
        f.preserve();
    }
}
#[test]
fn actual_late_target_collision_after_backup_reports_interrupted_and_preserves_both_sides() {
    let f = Fixture::new();
    let installed = f.install();
    let old = fs::read(&installed.install_path).unwrap();
    let control = f.roots.local.dir.path().join(INSTALL_ROOT).join(CONTROL);
    let collision = installed.install_path.clone();
    f.roots.hook.replace(Some(Box::new(move |phase| {
        if phase == "old-manager-backed-up" {
            // Old exact Manager has moved to its own private backup. Inject a real
            // foreign destination before new publication; do not overwrite or retry.
            assert!(!collision.exists());
            fs::write(&collision, b"foreign target collision").unwrap();
        }
    })));
    let newer = f.newer();
    let before = newer.inspect_with(&f.roots).unwrap();
    assert!(matches!(
        newer.apply_with(&f.roots, Action::Update, before.token),
        Err(Error::Interrupted)
    ));
    assert_eq!(
        fs::read(&installed.install_path).unwrap(),
        b"foreign target collision"
    );
    assert_eq!(fs::read(control.join(backup('m', 2))).unwrap(), old);
    assert!(control.join(staging('m', 2)).is_file());
    assert!(!control.join(receipt_name(2)).exists());
    assert!(f.roots.registration.observe().unwrap().is_some());
    assert!(matches!(
        f.session.inspect_with(&f.roots),
        Err(Error::Incomplete)
    ));
    f.preserve();
}
#[test]
fn exact_commit_status_cannot_be_retargeted_before_operation_lock_and_payload_pins_release() {
    let f = Fixture::new();
    let local = f.roots.local.dir.path().to_owned();
    let programs = f.roots.programs.dir.path().to_owned();
    let nonce = f.nonce;
    let manager = f.roots.paths().0;
    f.roots.hook.replace(Some(Box::new(move |phase| {
        if phase == "receipt-committed" {
            let contender = Roots::fixture(&local, &programs, nonce).unwrap();
            assert!(matches!(contender.open(), Err(Error::Locked)));
            assert!(fs::remove_file(&manager).is_err());
        }
    })));
    let installed = f.install();
    assert_eq!(installed.revision, Some(1));
    assert!(installed.can_launch && !installed.repair_needed);
    assert_eq!(f.inspect().token, installed.token);
    assert_eq!(
        fs::read(&installed.install_path).unwrap(),
        b"fixture Manager version one data"
    );
    f.preserve();
}
#[test]
fn actual_locked_executable_and_exclusive_setup_lock_refuse() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let installed = f.install();
    let owned = f.roots.open().unwrap().unwrap();
    assert!(matches!(
        f.session.inspect_with(&f.roots),
        Err(Error::Locked)
    ));
    drop(owned);
    let handle = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&installed.install_path)
        .unwrap();
    assert!(matches!(
        f.session
            .apply_with(&f.roots, Action::Uninstall, installed.token),
        Err(Error::Locked)
    ));
    drop(handle);
    let after = f.inspect();
    assert_eq!(after.revision, installed.revision);
    assert_eq!(
        fs::read(&after.install_path).unwrap(),
        b"fixture Manager version one data"
    );
    f.session
        .apply_with(&f.roots, Action::Uninstall, after.token)
        .unwrap();
    f.preserve();
}
#[test]
fn interruption_child() {
    let Ok(root) = std::env::var("GGE_SETUP_TEST_ROOT") else {
        return;
    };
    let phase = std::env::var("GGE_SETUP_TEST_PHASE").unwrap();
    let nonce = uuid::Uuid::parse_str(&std::env::var("GGE_SETUP_TEST_NONCE").unwrap()).unwrap();
    let temp = Path::new(&root);
    let roots = Roots::fixture(
        &temp.join("Локальная папка GGE"),
        &temp.join("Programs Fixture"),
        nonce,
    )
    .unwrap();
    if matches!(
        phase.as_str(),
        "resume-manager-published" | "resume-manager-backup-removed"
    ) {
        roots.cut.set(Some(if phase == "resume-manager-published" {
            "resume-manager-published"
        } else {
            "resume-manager-backup-removed"
        }));
        let session = Session::fixture(
            Bundle::fixture("0.2.0", b"fixture Manager version two"),
            SelfSource::fixture(temp.join("Setup newer fixture.exe")).unwrap(),
        );
        let review = session.review_backup_resume_with(&roots).unwrap();
        let _ = session.resume_backup_update_with(&roots, review);
        panic!("expected actual child process exit during resumed Update");
    }
    let (session, action) = match phase.as_str() {
        "intent" => {
            roots.cut.set(Some("intent"));
            (
                Session::fixture(
                    Bundle::fixture("0.1.0", b"fixture Manager version one data"),
                    SelfSource::fixture(temp.join("Setup fixture.exe")).unwrap(),
                ),
                Action::Install,
            )
        }
        "old-manager-backed-up" | "applied-backups" | "final-ready" => {
            roots.cut.set(Some(match phase.as_str() {
                "final-ready" => "final-ready",
                "applied-backups" => "applied-backups",
                _ => "old-manager-backed-up",
            }));
            (
                Session::fixture(
                    Bundle::fixture("0.2.0", b"fixture Manager version two"),
                    SelfSource::fixture(temp.join("Setup newer fixture.exe")).unwrap(),
                ),
                Action::Update,
            )
        }
        _ => panic!("unknown test-only cut"),
    };
    let token = session.inspect_with(&roots).unwrap().token;
    let _ = session.apply_with(&roots, action, token);
    panic!("expected actual child process exit at native phase")
}
fn cut_process(f: &Fixture, phase: &str) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "backend::tests::interruption_child",
            "--nocapture",
        ])
        .env("GGE_SETUP_TEST_ROOT", f.temp.path())
        .env("GGE_SETUP_TEST_PHASE", phase)
        .env("GGE_SETUP_TEST_NONCE", f.nonce.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("Setup cut child did not exit")
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(77),
        "actual cut child: {:?}",
        output
    );
}
#[test]
fn actual_process_interruption_after_intent_preserves_zero_live_writes() {
    let f = Fixture::new();
    cut_process(&f, "intent");
    assert!(matches!(
        f.session.inspect_with(&f.roots),
        Err(Error::Incomplete)
    ));
    let failure = f.session.inspect_diagnostic(&f.roots).unwrap_err();
    assert_eq!(failure.stage(), StartupStage::OwnedJournal);
    assert_eq!(failure.error(), Error::Incomplete);
    assert_eq!(failure.code(), "incomplete");
    assert!(!f.roots.paths().0.exists());
    assert!(f.roots.registration.observe().unwrap().is_none());
    assert!(f.roots.programs.dir.open_file(SHORTCUT).unwrap().is_none());
    assert!(
        f.roots
            .local
            .dir
            .path()
            .join(INSTALL_ROOT)
            .join(CONTROL)
            .join("i0001.json")
            .is_file()
    );
    f.preserve();
}
#[test]
fn actual_process_interruption_after_native_old_payload_move_preserves_backup_and_metadata() {
    let f = Fixture::new();
    let installed = f.install();
    let old_link = fs::read(f.roots.programs.dir.path().join(SHORTCUT)).unwrap();
    let old_key = f.roots.registration.observe().unwrap().unwrap();
    let newer = f.newer();
    cut_process(&f, "old-manager-backed-up");
    assert!(newer.review_finalization_with(&f.roots).is_err());
    assert!(newer.review_applied_backups_with(&f.roots).is_err());
    assert!(matches!(
        f.session.inspect_with(&f.roots),
        Err(Error::Incomplete)
    ));
    let failure = f.session.inspect_diagnostic(&f.roots).unwrap_err();
    assert_eq!(failure.stage(), StartupStage::OwnedJournal);
    assert_eq!(failure.error(), Error::Incomplete);
    assert_eq!(failure.code(), "incomplete");
    assert!(!installed.install_path.exists());
    let control = f.roots.local.dir.path().join(INSTALL_ROOT).join(CONTROL);
    assert_eq!(
        fs::read(control.join("m0002.old")).unwrap(),
        b"fixture Manager version one data"
    );
    assert_eq!(
        fs::read(control.join("m0002.stage")).unwrap(),
        b"fixture Manager version two"
    );
    assert!(!control.join("r0002.json").exists());
    assert_eq!(
        fs::read(&installed.maintenance_path).unwrap(),
        b"fixture maintenance executable data only"
    );
    assert_eq!(
        fs::read(f.roots.programs.dir.path().join(SHORTCUT)).unwrap(),
        old_link
    );
    assert!(f.roots.registration.observe().unwrap().as_ref() == Some(&old_key));
    // The read-only review binds the original sealed stage files and old
    // ownership. A foreign object still refuses without touching anything.
    assert!(f.session.review_backup_resume_with(&f.roots).is_err());
    let root = f.roots.local.dir.open_dir(INSTALL_ROOT).unwrap().unwrap();
    let control_dir = root.open_dir(CONTROL).unwrap().unwrap();
    let manager = root.open_dir(MANAGER).unwrap().unwrap();
    let maintenance = root.open_dir(MAINTENANCE).unwrap().unwrap();
    let new_manager = control_dir
        .observe("m0002.stage", MAX_EXE_BYTES)
        .unwrap()
        .unwrap();
    let new_setup = control_dir
        .observe("s0002.stage", MAX_EXE_BYTES)
        .unwrap()
        .unwrap();
    let old_names = control_dir.names().unwrap();
    let wrong_kind = newer.review_backup_resume_with(&f.roots).unwrap();
    assert!(newer.finalize_update_with(&f.roots, wrong_kind).is_err());
    let refused = newer.review_backup_resume_with(&f.roots).unwrap();
    assert_eq!(refused.kind(), RecoveryKind::ManagerBackupCut);
    assert_eq!(refused.revision(), 2);
    assert_eq!(refused.old_version(), "0.1.0");
    assert_eq!(refused.new_version(), "0.2.0");
    assert_eq!(control_dir.names().unwrap(), old_names);
    let foreign = control.join("foreign-resume.bin");
    fs::write(&foreign, b"fixture foreign").unwrap();
    assert!(newer.resume_backup_update_with(&f.roots, refused).is_err());
    assert_eq!(fs::read(&foreign).unwrap(), b"fixture foreign");
    assert!(!installed.install_path.exists());
    assert!(!control.join("r0002.json").exists());
    fs::remove_file(&foreign).unwrap();
    let stale = newer.review_backup_resume_with(&f.roots).unwrap();
    let reviewed = newer.review_backup_resume_with(&f.roots).unwrap();
    let status = newer.resume_backup_update_with(&f.roots, reviewed).unwrap();
    assert_eq!(status.revision, Some(2));
    assert_eq!(status.installed_version.as_deref(), Some("0.2.0"));
    assert!(status.can_launch);
    assert!(newer.resume_backup_update_with(&f.roots, stale).is_err());
    let mut expected = old_names;
    for name in ["m0002.old", "m0002.stage", "s0002.stage"] {
        assert!(expected.remove(name));
    }
    expected.insert(receipt_name(2));
    assert_eq!(control_dir.names().unwrap(), expected);
    assert_eq!(
        manager.observe(MANAGER_EXE, MAX_EXE_BYTES).unwrap(),
        Some(new_manager)
    );
    assert_eq!(
        maintenance.observe(SETUP_EXE, MAX_EXE_BYTES).unwrap(),
        Some(new_setup)
    );
    assert_eq!(
        fs::read(f.roots.programs.dir.path().join(SHORTCUT)).unwrap(),
        old_link
    );
    assert_eq!(newer.inspect_with(&f.roots).unwrap().token, status.token);
    f.preserve();

    // A second interruption at either mixed cut must not masquerade as
    // the original backup cut or as fully applied receipt-only finalization.
    for phase in ["resume-manager-published", "resume-manager-backup-removed"] {
        let partial = Fixture::new();
        let installed = partial.install();
        let newer = partial.newer();
        cut_process(&partial, "old-manager-backed-up");
        cut_process(&partial, phase);
        let control = partial
            .roots
            .local
            .dir
            .open_dir(INSTALL_ROOT)
            .unwrap()
            .unwrap()
            .open_dir(CONTROL)
            .unwrap()
            .unwrap();
        let before = control.names().unwrap();
        assert!(!before.contains(&receipt_name(2)));
        assert_eq!(
            fs::read(&installed.install_path).unwrap(),
            b"fixture Manager version two"
        );
        if phase == "resume-manager-published" {
            assert!(before.contains("m0002.old"));
            assert!(before.contains("s0002.stage"));
        } else {
            assert!(!before.contains("m0002.old"));
            assert!(before.contains("s0002.old"));
        }
        assert!(newer.review_backup_resume_with(&partial.roots).is_err());
        assert!(newer.review_finalization_with(&partial.roots).is_err());
        assert!(newer.review_applied_backups_with(&partial.roots).is_err());
        assert!(matches!(
            newer.inspect_with(&partial.roots),
            Err(Error::Incomplete)
        ));
        assert_eq!(control.names().unwrap(), before);
        partial.preserve();
    }

    // Exact fully applied Update before either old-backup cleanup. The same
    // real process cut and canonical journal are retained; only the new kind
    // can admit the complete old roster, never the existing two kinds.
    let applied = Fixture::new();
    let installed = applied.install();
    let newer = applied.newer();
    cut_process(&applied, "applied-backups");
    assert!(matches!(
        newer.inspect_with(&applied.roots),
        Err(Error::Incomplete)
    ));
    assert!(newer.review_backup_resume_with(&applied.roots).is_err());
    assert!(newer.review_finalization_with(&applied.roots).is_err());
    assert!(
        applied
            .session
            .review_applied_backups_with(&applied.roots)
            .is_err()
    );
    let root = applied
        .roots
        .local
        .dir
        .open_dir(INSTALL_ROOT)
        .unwrap()
        .unwrap();
    let control = root.open_dir(CONTROL).unwrap().unwrap();
    let manager = root.open_dir(MANAGER).unwrap().unwrap();
    let maintenance = root.open_dir(MAINTENANCE).unwrap().unwrap();
    let before = control.names().unwrap();
    let manager_old = control
        .observe("m0002.old", MAX_EXE_BYTES)
        .unwrap()
        .unwrap();
    let setup_old = control
        .observe("s0002.old", MAX_EXE_BYTES)
        .unwrap()
        .unwrap();
    let manager_new = manager
        .observe(MANAGER_EXE, MAX_EXE_BYTES)
        .unwrap()
        .unwrap();
    let setup_new = maintenance
        .observe(SETUP_EXE, MAX_EXE_BYTES)
        .unwrap()
        .unwrap();
    let shortcut_new = applied
        .roots
        .programs
        .dir
        .observe(SHORTCUT, MAX_SHORTCUT as u64)
        .unwrap()
        .unwrap();
    let registry_new = applied.roots.registration.observe().unwrap().unwrap();
    assert_eq!(
        fs::read(&installed.install_path).unwrap(),
        b"fixture Manager version two"
    );
    assert!(!before.contains(&receipt_name(2)));
    let wrong = newer.review_applied_backups_with(&applied.roots).unwrap();
    assert_eq!(wrong.kind(), RecoveryKind::AppliedBackups);
    assert_eq!(wrong.revision(), 2);
    assert_eq!(wrong.old_version(), "0.1.0");
    assert_eq!(wrong.new_version(), "0.2.0");
    assert!(newer.finalize_update_with(&applied.roots, wrong).is_err());
    let refused = newer.review_applied_backups_with(&applied.roots).unwrap();
    let foreign = control.path().join("foreign-applied.bin");
    fs::write(&foreign, b"fixture foreign").unwrap();
    assert!(
        newer
            .finalize_applied_backups_with(&applied.roots, refused)
            .is_err()
    );
    assert_eq!(fs::read(&foreign).unwrap(), b"fixture foreign");
    fs::remove_file(&foreign).unwrap();
    // Missing second backup after review refuses before touching the first.
    // Move only within this disposable native fixture; restore the same ID.
    let refused = newer.review_applied_backups_with(&applied.roots).unwrap();
    let displaced = applied.temp.path().join("fixture-displaced-setup-old");
    fs::rename(control.path().join("s0002.old"), &displaced).unwrap();
    assert!(
        newer
            .finalize_applied_backups_with(&applied.roots, refused)
            .is_err()
    );
    assert_eq!(
        control.observe("m0002.old", MAX_EXE_BYTES).unwrap(),
        Some(manager_old)
    );
    assert!(!control.exact(&receipt_name(2)).unwrap());
    assert!(newer.review_applied_backups_with(&applied.roots).is_err());
    fs::rename(&displaced, control.path().join("s0002.old")).unwrap();
    assert_eq!(
        control.observe("s0002.old", MAX_EXE_BYTES).unwrap(),
        Some(setup_old)
    );
    // A held second old backup denies native deletion during preflight,
    // before deletion of the first one can start.
    let refused = newer.review_applied_backups_with(&applied.roots).unwrap();
    let held = control.open_file("s0002.old").unwrap().unwrap();
    assert!(
        newer
            .finalize_applied_backups_with(&applied.roots, refused)
            .is_err()
    );
    drop(held);
    assert_eq!(control.names().unwrap(), before);
    assert_eq!(
        control.observe("m0002.old", MAX_EXE_BYTES).unwrap(),
        Some(manager_old)
    );
    assert_eq!(
        control.observe("s0002.old", MAX_EXE_BYTES).unwrap(),
        Some(setup_old)
    );
    let stale = newer.review_applied_backups_with(&applied.roots).unwrap();
    let reviewed = newer.review_applied_backups_with(&applied.roots).unwrap();
    let status = newer
        .finalize_applied_backups_with(&applied.roots, reviewed)
        .unwrap();
    assert_eq!(status.revision, Some(2));
    assert_eq!(status.installed_version.as_deref(), Some("0.2.0"));
    assert!(status.can_launch);
    assert!(
        newer
            .finalize_applied_backups_with(&applied.roots, stale)
            .is_err()
    );
    let mut expected = before;
    assert!(expected.remove("m0002.old"));
    assert!(expected.remove("s0002.old"));
    expected.insert(receipt_name(2));
    assert_eq!(control.names().unwrap(), expected);
    assert_eq!(
        manager.observe(MANAGER_EXE, MAX_EXE_BYTES).unwrap(),
        Some(manager_new)
    );
    assert_eq!(
        maintenance.observe(SETUP_EXE, MAX_EXE_BYTES).unwrap(),
        Some(setup_new)
    );
    assert_eq!(
        applied
            .roots
            .programs
            .dir
            .observe(SHORTCUT, MAX_SHORTCUT as u64)
            .unwrap(),
        Some(shortcut_new)
    );
    assert!(applied.roots.registration.observe().unwrap().as_ref() == Some(&registry_new));
    assert_eq!(
        newer.inspect_with(&applied.roots).unwrap().token,
        status.token
    );
    applied.preserve();

    // A real process exit one step later leaves all new artifacts and the
    // exact journal applied, with only the final receipt missing.
    let ready = Fixture::new();
    let installed = ready.install();
    let newer = ready.newer();
    cut_process(&ready, "final-ready");
    assert!(newer.review_applied_backups_with(&ready.roots).is_err());
    assert!(matches!(
        newer.inspect_with(&ready.roots),
        Err(Error::Incomplete)
    ));
    assert!(
        ready
            .session
            .review_finalization_with(&ready.roots)
            .is_err()
    );
    let root = ready
        .roots
        .local
        .dir
        .open_dir(INSTALL_ROOT)
        .unwrap()
        .unwrap();
    let control = root.open_dir(CONTROL).unwrap().unwrap();
    let manager = root.open_dir(MANAGER).unwrap().unwrap();
    let maintenance = root.open_dir(MAINTENANCE).unwrap().unwrap();
    let manager_seal = manager
        .observe(MANAGER_EXE, MAX_EXE_BYTES)
        .unwrap()
        .unwrap();
    let maintenance_seal = maintenance
        .observe(SETUP_EXE, MAX_EXE_BYTES)
        .unwrap()
        .unwrap();
    let shortcut_seal = ready
        .roots
        .programs
        .dir
        .observe(SHORTCUT, MAX_SHORTCUT as u64)
        .unwrap()
        .unwrap();
    let registry = ready.roots.registration.observe().unwrap().unwrap();
    let old_names = control.names().unwrap();
    assert!(!old_names.contains(&receipt_name(2)));
    assert_eq!(
        fs::read(&installed.install_path).unwrap(),
        b"fixture Manager version two"
    );
    let wrong_kind = newer.review_finalization_with(&ready.roots).unwrap();
    assert!(
        newer
            .resume_backup_update_with(&ready.roots, wrong_kind)
            .is_err()
    );
    let refused = newer.review_finalization_with(&ready.roots).unwrap();
    assert_eq!(refused.revision(), 2);
    assert_eq!(refused.old_version(), "0.1.0");
    assert_eq!(refused.new_version(), "0.2.0");
    assert_eq!(control.names().unwrap(), old_names);
    // Changed exact review target refuses without touching the extra object.
    let foreign = control.path().join("foreign-recovery.bin");
    fs::write(&foreign, b"fixture foreign").unwrap();
    assert!(newer.finalize_update_with(&ready.roots, refused).is_err());
    assert_eq!(fs::read(&foreign).unwrap(), b"fixture foreign");
    assert!(!control.exact(&receipt_name(2)).unwrap());
    fs::remove_file(&foreign).unwrap();
    let stale = newer.review_finalization_with(&ready.roots).unwrap();
    let reviewed = newer.review_finalization_with(&ready.roots).unwrap();
    let final_status = newer.finalize_update_with(&ready.roots, reviewed).unwrap();
    assert_eq!(final_status.revision, Some(2));
    assert_eq!(final_status.installed_version.as_deref(), Some("0.2.0"));
    assert!(final_status.can_launch);
    assert!(newer.finalize_update_with(&ready.roots, stale).is_err());
    let mut expected = old_names;
    expected.insert(receipt_name(2));
    assert_eq!(control.names().unwrap(), expected);
    assert_eq!(
        manager.observe(MANAGER_EXE, MAX_EXE_BYTES).unwrap(),
        Some(manager_seal)
    );
    assert_eq!(
        maintenance.observe(SETUP_EXE, MAX_EXE_BYTES).unwrap(),
        Some(maintenance_seal)
    );
    assert_eq!(
        ready
            .roots
            .programs
            .dir
            .observe(SHORTCUT, MAX_SHORTCUT as u64)
            .unwrap(),
        Some(shortcut_seal)
    );
    assert!(ready.roots.registration.observe().unwrap().as_ref() == Some(&registry));
    assert_eq!(
        newer.inspect_with(&ready.roots).unwrap().token,
        final_status.token
    );
    ready.preserve();
}
