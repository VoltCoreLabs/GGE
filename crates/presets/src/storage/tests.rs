use super::*;
use std::fs;
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use tempfile::tempdir;
fn preset(name: &str) -> Preset {
    let raw = format!(
        r#"{{"schema_version":1,"preset_name":"{name}","look":"natural","master_enabled":true,"quality":{{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}}}"#
    );
    Preset::from_json(raw.as_bytes()).unwrap()
}
fn wait_for(p: &Path) {
    let start = Instant::now();
    while !p.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "fixture barrier timed out"
        );
        std::thread::sleep(Duration::from_millis(12));
    }
}
fn child(root: &Path, s: &Store, job: &str) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "storage::tests::writer_child", "--nocapture"])
        .env("GGE_FIXTURE_ROOT", root)
        .env("GGE_FIXTURE_ID", s.identity().0.to_string())
        .env("GGE_FIXTURE_JOB", job)
        .spawn()
        .unwrap()
}

#[test]
fn writer_child() {
    // No action during normal unit-test execution. Only a parent test supplies its temp fixture.
    let Some(job) = std::env::var_os("GGE_FIXTURE_JOB") else {
        return;
    };
    let job = job.to_str().unwrap();
    let root = std::env::var_os("GGE_FIXTURE_ROOT").unwrap();
    let root = Path::new(&root);
    let id = Uuid::parse_str(&std::env::var("GGE_FIXTURE_ID").unwrap()).unwrap();
    let s = Store::open(root, Identity(id)).unwrap();
    let v = s.current().unwrap().version;
    let result = s.save_inner(v, &preset("New"), |phase| {
        let name = match phase {
            Phase::Reserved => "reserve",
            Phase::Written => "write",
            Phase::Flushed => "flush",
            Phase::Verified => "verify",
            Phase::Published => "publish",
        };
        if job == name {
            std::process::exit(29);
        }
        if phase == Phase::Verified && matches!(job, "racer-a" | "racer-b") {
            fs::write(root.join(job), b"ready").unwrap();
            wait_for(&root.join("release"));
        }
    });
    if job.starts_with("racer-") {
        std::process::exit(match result {
            Ok(_) => 0,
            Err(Error::Conflict) => 42,
            other => {
                eprintln!("race outcome {:?}", other.err());
                13
            }
        });
    }
    panic!("expected cut point was not reached: {job}");
}

#[test]
fn exclusive_creation_store_identity_and_revision_visibility() {
    let t = tempdir().unwrap();
    let s = Store::create(t.path()).unwrap();
    assert!(matches!(Store::create(t.path()), Err(Error::AlreadyExists)));
    assert!(matches!(
        Store::open(t.path(), Identity::from_bytes([0; 16])),
        Err(Error::WrongStore)
    ));
    let v = s.current().unwrap().version;
    let r = s.save(v, &preset("One")).unwrap();
    assert_eq!(r.version.revision(), 1);
    #[cfg(windows)]
    assert_eq!(r.durability, Durability::FileSyncedAndVisible);
    #[cfg(target_os = "linux")]
    assert_eq!(r.durability, Durability::FileAndDirectorySynced);
    let fresh = Store::open(t.path(), s.identity()).unwrap();
    let now = fresh.current().unwrap();
    assert_eq!(now.preset.unwrap().name(), "One");
    assert_eq!(now.version, r.version);
    assert!(matches!(s.save(v, &preset("Stale")), Err(Error::Conflict)));

    let t2 = tempdir().unwrap();
    let s2 = Store::create(t2.path()).unwrap();
    assert!(matches!(
        s2.save(r.version, &preset("Other")),
        Err(Error::WrongStore)
    ));
}

#[test]
fn interrupted_real_processes_leave_complete_previous_or_new_revision() {
    for cut in ["reserve", "write", "flush", "verify", "publish"] {
        let t = tempdir().unwrap();
        let s = Store::create(t.path()).unwrap();
        s.save(s.current().unwrap().version, &preset("Old"))
            .unwrap();
        assert_eq!(child(t.path(), &s, cut).wait().unwrap().code(), Some(29));
        let reopened = Store::open(t.path(), s.identity()).unwrap();
        let now = reopened.current().unwrap();
        assert_eq!(
            now.version.revision(),
            if cut == "publish" { 2 } else { 1 },
            "{cut}"
        );
        assert_eq!(
            now.preset.unwrap().name(),
            if cut == "publish" { "New" } else { "Old" }
        );
        assert_eq!(reopened.at_revision(1).unwrap().unwrap().name(), "Old");
    }
}
#[test]
fn two_independent_processes_cannot_commit_the_same_expected_revision() {
    let t = tempdir().unwrap();
    let s = Store::create(t.path()).unwrap();
    let mut a = child(t.path(), &s, "racer-a");
    let mut b = child(t.path(), &s, "racer-b");
    wait_for(&t.path().join("racer-a"));
    wait_for(&t.path().join("racer-b"));
    fs::write(t.path().join("release"), b"publish").unwrap();
    let mut codes = [
        a.wait().unwrap().code().unwrap(),
        b.wait().unwrap().code().unwrap(),
    ];
    codes.sort();
    assert_eq!(codes, [0, 42]);
    assert_eq!(s.current().unwrap().version.revision(), 1);
}
#[test]
fn foreign_files_and_corrupt_publications_remain_untouched() {
    let t = tempdir().unwrap();
    let sub = t.path().join(CHILD);
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join(ID), b"other product").unwrap();
    assert!(matches!(Store::create(t.path()), Err(Error::AlreadyExists)));
    assert!(matches!(
        Store::open(t.path(), Identity::from_bytes([42; 16])),
        Err(Error::WrongStore)
    ));
    assert_eq!(fs::read(sub.join(ID)).unwrap(), b"other product");
    let t = tempdir().unwrap();
    let s = Store::create(t.path()).unwrap();
    let dir = t.path().join(CHILD);
    fs::write(dir.join("stage-001.gge"), b"foreign stage").unwrap();
    s.save(s.current().unwrap().version, &preset("Old"))
        .unwrap();
    let before = s.current().unwrap().version;
    let bad = dir.join(leaf(2));
    fs::write(&bad, b"foreign file").unwrap();
    assert!(matches!(
        s.save(before, &preset("New")),
        Err(Error::Corrupt)
    ));
    assert_eq!(fs::read(&bad).unwrap(), b"foreign file");
    assert_eq!(
        fs::read(dir.join("stage-001.gge")).unwrap(),
        b"foreign stage"
    );
    assert_eq!(s.at_revision(1).unwrap().unwrap().name(), "Old");
}
#[test]
fn staged_readback_is_required_before_publication() {
    let t = tempdir().unwrap();
    let s = Store::create(t.path()).unwrap();
    let before = s.current().unwrap().version;
    let result = s.save_inner(before, &preset("New"), |phase| {
        if phase == Phase::Flushed {
            fs::write(t.path().join(CHILD).join("stage-001.gge"), b"changed").unwrap();
        }
    });
    assert!(matches!(result, Err(Error::Corrupt)));
    assert!(s.current().unwrap().preset.is_none());
}
#[test]
fn exhausted_stage_space_refuses_safely() {
    let t = tempdir().unwrap();
    let s = Store::create(t.path()).unwrap();
    for i in 1..=MAX_STAGE_SLOTS {
        fs::write(t.path().join(CHILD).join(format!("stage-{i:03}.gge")), b"x").unwrap();
    }
    assert!(matches!(
        s.save(s.current().unwrap().version, &preset("New")),
        Err(Error::Capacity)
    ));
    assert_eq!(s.current().unwrap().version.revision(), 0);
}

#[test]
fn linked_directory_is_not_an_app_owned_parent() {
    let t = tempdir().unwrap();
    let actual = t.path().join("other");
    fs::create_dir(&actual).unwrap();
    let shortcut = t.path().join("shortcut");
    #[cfg(target_os = "linux")]
    std::os::unix::fs::symlink(&actual, &shortcut).unwrap();
    #[cfg(windows)]
    {
        let c = Command::new("cmd")
            .current_dir(t.path())
            .args(["/d", "/c", "mklink", "/J", "shortcut", "other"])
            .output()
            .unwrap();
        assert!(c.status.success(), "junction fixture unavailable");
    }
    assert!(matches!(Store::create(&shortcut), Err(Error::Io)));
    assert!(!actual.join(CHILD).exists());
    // Unlink only the fixture link before the temporary tree is dropped.
    #[cfg(windows)]
    fs::remove_dir(&shortcut).unwrap();
    #[cfg(target_os = "linux")]
    fs::remove_file(&shortcut).unwrap();
}

#[test]
fn gap_in_real_history_refuses_to_branch_over_later_revision() {
    let t = tempdir().unwrap();
    let s = Store::create(t.path()).unwrap();
    let v0 = s.current().unwrap().version;
    let v1 = s.save(v0, &preset("First")).unwrap().version;
    s.save(v1, &preset("Second")).unwrap();
    fs::remove_file(t.path().join(CHILD).join(leaf(1))).unwrap();
    assert!(matches!(s.current(), Err(Error::Corrupt)));
    assert!(matches!(
        s.save(v0, &preset("Overwrite")),
        Err(Error::Corrupt)
    ));
    assert_eq!(s.at_revision(2).unwrap().unwrap().name(), "Second");
}
