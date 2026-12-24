use super::*;
use crate::Preset;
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

fn wait_for(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "managed fixture barrier timed out"
        );
        std::thread::sleep(Duration::from_millis(12));
    }
}

fn child(root: &Path, job: &str) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "storage::managed::tests::managed_fixture_child",
            "--nocapture",
        ])
        .env("GGE_MANAGED_FIXTURE_ROOT", root)
        .env("GGE_MANAGED_FIXTURE_JOB", job)
        .spawn()
        .unwrap()
}

#[test]
fn managed_fixture_child() {
    // Normal test execution never performs child-process fixture work.
    let Some(job) = std::env::var_os("GGE_MANAGED_FIXTURE_JOB") else {
        return;
    };
    let job = job.to_str().unwrap();
    let root = std::env::var_os("GGE_MANAGED_FIXTURE_ROOT").unwrap();
    let root = Path::new(&root);
    let result = Store::open_managed_inner(root, |phase| {
        let cut = match phase {
            Phase::Reserved => "reserve",
            Phase::Written => "write",
            Phase::Flushed => "flush",
            Phase::Verified => "verify",
            Phase::Published => "publish",
            Phase::ChildCreated => "child",
            Phase::MarkerFlushed => "marker",
        };
        if job == cut {
            std::process::exit(29);
        }
        if job.starts_with("race-") {
            if phase == Phase::Verified {
                fs::write(root.join(format!("{job}.ready")), b"ready").unwrap();
                wait_for(&root.join("release"));
            }
            if phase == Phase::Published {
                fs::write(root.join(format!("{job}.won")), b"published").unwrap();
            }
        }
    });
    if job.starts_with("race-") {
        std::process::exit(match result {
            Ok(store) => {
                fs::write(
                    root.join(format!("{job}.identity")),
                    owner_record(store.identity()),
                )
                .unwrap();
                0
            }
            Err(Error::WrongStore) => 41,
            other => {
                eprintln!("unexpected managed race outcome {:?}", other.err());
                13
            }
        });
    }
    panic!("expected managed cut point was not reached: {job}");
}

#[test]
fn managed_reopen_retains_identity_history_and_compare_and_swap() {
    let root = tempdir().unwrap();
    let store = Store::open_managed(root.path()).unwrap();
    let id = store.identity();
    let rev0 = store.current().unwrap().version;
    let rev1 = store.save(rev0, &preset("First")).unwrap().version;
    let rev2 = store.save(rev1, &preset("Second")).unwrap().version;
    let receipt = root.path().join(RECEIPT);
    let bytes = fs::read(&receipt).unwrap();
    assert_eq!(parse_owner(&bytes).unwrap(), id);
    drop(store);

    let reopened = Store::open_managed(root.path()).unwrap();
    assert_eq!(reopened.identity(), id);
    let now = reopened.current().unwrap();
    assert_eq!(now.version, rev2);
    assert_eq!(now.preset.unwrap().name(), "Second");
    assert_eq!(reopened.at_revision(1).unwrap().unwrap().name(), "First");
    assert!(matches!(
        reopened.save(rev1, &preset("Stale")),
        Err(Error::Conflict)
    ));
    // Compatibility: the old explicit identity API opens the same history.
    let explicit = Store::open(root.path(), id).unwrap();
    assert_eq!(explicit.current().unwrap().version, rev2);
    assert!(matches!(
        Store::create(root.path()),
        Err(Error::AlreadyExists)
    ));
    assert_eq!(fs::read(&receipt).unwrap(), bytes);
    assert!(!root.path().join("gge-preset-owner-stage-002.gge").exists());
}

#[test]
fn real_process_interruption_does_not_recreate_missing_history() {
    for cut in [
        "reserve", "write", "flush", "verify", "publish", "child", "marker",
    ] {
        let root = tempdir().unwrap();
        let path = root.path();
        assert_eq!(child(path, cut).wait().unwrap().code(), Some(29), "{cut}");
        let stage = path.join("gge-preset-owner-stage-001.gge");
        let before = fs::read(&stage).unwrap();
        let receipt = path.join(RECEIPT);
        match cut {
            "reserve" | "write" | "flush" | "verify" => {
                assert!(!receipt.exists(), "{cut}");
                assert!(!path.join(CHILD).exists(), "{cut}");
                let store = Store::open_managed(path).unwrap();
                assert_eq!(store.current().unwrap().version.revision(), 0);
                assert!(path.join("gge-preset-owner-stage-002.gge").exists());
            }
            "publish" | "child" => {
                assert_eq!(fs::read(&receipt).unwrap(), before);
                assert!(matches!(Store::open_managed(path), Err(Error::WrongStore)));
                assert_eq!(path.join(CHILD).exists(), cut == "child");
                assert!(!path.join(CHILD).join(super::super::ID).exists());
                assert!(!path.join("gge-preset-owner-stage-002.gge").exists());
            }
            "marker" => {
                let store = Store::open_managed(path).unwrap();
                assert_eq!(store.identity(), parse_owner(&before).unwrap());
                assert_eq!(store.current().unwrap().version.revision(), 0);
            }
            _ => unreachable!(),
        }
        assert_eq!(fs::read(&stage).unwrap(), before, "{cut}");
    }
}

#[test]
fn concurrent_processes_publish_at_most_one_identity() {
    let root = tempdir().unwrap();
    let p = root.path();
    let mut a = child(p, "race-a");
    let mut b = child(p, "race-b");
    wait_for(&p.join("race-a.ready"));
    wait_for(&p.join("race-b.ready"));
    fs::write(p.join("release"), b"publish").unwrap();
    let outcomes = [a.wait().unwrap().code(), b.wait().unwrap().code()];
    assert_eq!(
        u8::from(p.join("race-a.won").exists()) + u8::from(p.join("race-b.won").exists()),
        1
    );
    assert!(outcomes.contains(&Some(0)));
    let final_receipt = fs::read(p.join(RECEIPT)).unwrap();
    for (job, result) in ["race-a", "race-b"].into_iter().zip(outcomes) {
        match result {
            Some(0) => assert_eq!(
                fs::read(p.join(format!("{job}.identity"))).unwrap(),
                final_receipt
            ),
            Some(41) => assert!(!p.join(format!("{job}.identity")).exists()),
            other => panic!("unexpected process result: {other:?}"),
        }
    }
    let opened = Store::open_managed(p).unwrap();
    assert_eq!(opened.identity(), parse_owner(&final_receipt).unwrap());
    assert_eq!(opened.current().unwrap().version.revision(), 0);
}

#[test]
fn missing_managed_child_after_save_is_not_recreated() {
    let root = tempdir().unwrap();
    let p = root.path();
    let store = Store::open_managed(p).unwrap();
    store
        .save(store.current().unwrap().version, &preset("Keep"))
        .unwrap();
    let receipt = fs::read(p.join(RECEIPT)).unwrap();
    drop(store);
    let saved = p.join("held-history");
    // Simulate missing history without deleting the user's data.
    fs::rename(p.join(CHILD), &saved).unwrap();
    let old = fs::read(saved.join("rev-001.gge")).unwrap();
    assert!(matches!(Store::open_managed(p), Err(Error::WrongStore)));
    assert!(!p.join(CHILD).exists());
    assert_eq!(fs::read(saved.join("rev-001.gge")).unwrap(), old);
    assert_eq!(fs::read(p.join(RECEIPT)).unwrap(), receipt);
}

#[test]
fn unmanaged_and_mismatched_store_are_never_adopted() {
    let root = tempdir().unwrap();
    let p = root.path();
    let old = Store::create(p).unwrap();
    old.save(old.current().unwrap().version, &preset("Foreign"))
        .unwrap();
    let original_marker = fs::read(p.join(CHILD).join(super::super::ID)).unwrap();
    let original_revision = fs::read(p.join(CHILD).join("rev-001.gge")).unwrap();
    assert!(matches!(Store::open_managed(p), Err(Error::AlreadyExists)));
    assert!(!p.join(RECEIPT).exists());
    assert!(!p.join("gge-preset-owner-stage-001.gge").exists());
    let other = owner_record(Identity(Uuid::new_v4()));
    fs::write(p.join(RECEIPT), &other).unwrap();
    assert!(matches!(Store::open_managed(p), Err(Error::WrongStore)));
    assert_eq!(fs::read(p.join(RECEIPT)).unwrap(), other.as_bytes());
    assert_eq!(
        fs::read(p.join(CHILD).join(super::super::ID)).unwrap(),
        original_marker
    );
    assert_eq!(
        fs::read(p.join(CHILD).join("rev-001.gge")).unwrap(),
        original_revision
    );
}

#[test]
fn malformed_receipts_and_damaged_history_fail_closed() {
    let valid = owner_record(Identity(Uuid::new_v4()));
    let mut invalid_utf8 = valid.as_bytes().to_vec();
    invalid_utf8[MAGIC.len()] = 0xff;
    let invalid = [
        vec![],
        valid.as_bytes()[..valid.len() - 1].to_vec(),
        format!("{valid}\n").into_bytes(),
        valid.replacen("owner 1", "owner 2", 1).into_bytes(),
        format!("{MAGIC}AAAAAAAAAAAA4AAA8AAAAAAAAAAAAAAA\n").into_bytes(),
        owner_record(Identity::from_bytes([0; 16])).into_bytes(),
        invalid_utf8,
        vec![b'x'; RECEIPT_LEN + 1],
    ];
    for bad in invalid {
        let root = tempdir().unwrap();
        let p = root.path();
        fs::write(p.join(RECEIPT), &bad).unwrap();
        assert!(matches!(Store::open_managed(p), Err(Error::Corrupt)));
        assert_eq!(fs::read(p.join(RECEIPT)).unwrap(), bad);
        assert!(!p.join(CHILD).exists());
        assert!(!p.join("gge-preset-owner-stage-001.gge").exists());
    }
    let root = tempdir().unwrap();
    let p = root.path();
    let store = Store::open_managed(p).unwrap();
    let rev1 = store
        .save(store.current().unwrap().version, &preset("One"))
        .unwrap()
        .version;
    store.save(rev1, &preset("Two")).unwrap();
    drop(store);
    let first = p.join(CHILD).join("rev-001.gge");
    fs::write(&first, b"corrupt").unwrap();
    let second = fs::read(p.join(CHILD).join("rev-002.gge")).unwrap();
    assert!(matches!(Store::open_managed(p), Err(Error::Corrupt)));
    assert_eq!(fs::read(first).unwrap(), b"corrupt");
    assert_eq!(fs::read(p.join(CHILD).join("rev-002.gge")).unwrap(), second);
}

#[test]
fn receipt_stage_readback_and_capacity_are_enforced() {
    let root = tempdir().unwrap();
    let p = root.path();
    let stage = p.join("gge-preset-owner-stage-001.gge");
    let result = Store::open_managed_inner(p, |phase| {
        if phase == Phase::Flushed {
            fs::write(&stage, b"foreign stage").unwrap();
        }
    });
    assert!(matches!(result, Err(Error::Corrupt)));
    assert!(!p.join(RECEIPT).exists());
    assert!(!p.join(CHILD).exists());
    assert_eq!(fs::read(&stage).unwrap(), b"foreign stage");
    for i in 2..=STAGE_SLOTS {
        fs::write(
            p.join(format!("gge-preset-owner-stage-{i:03}.gge")),
            b"spare",
        )
        .unwrap();
    }
    assert!(matches!(Store::open_managed(p), Err(Error::Capacity)));
    assert!(!p.join(RECEIPT).exists());
    assert!(!p.join(CHILD).exists());
    assert_eq!(fs::read(&stage).unwrap(), b"foreign stage");
}

#[test]
fn linked_parent_child_and_receipt_do_not_touch_foreign_target() {
    let root = tempdir().unwrap();
    let p = root.path();
    let external = p.join("other");
    fs::create_dir(&external).unwrap();
    fs::write(external.join("untouched"), b"external sentinel").unwrap();
    for name in ["shortcut", CHILD, RECEIPT] {
        let link = p.join(name);
        #[cfg(target_os = "linux")]
        std::os::unix::fs::symlink(&external, &link).unwrap();
        #[cfg(windows)]
        {
            let command = Command::new("cmd")
                .current_dir(p)
                .args(["/d", "/c", "mklink", "/J", name, "other"])
                .output()
                .unwrap();
            assert!(command.status.success(), "junction fixture unavailable");
        }
        let selected: &Path = if name == "shortcut" { &link } else { p };
        assert!(Store::open_managed(selected).is_err());
        assert_eq!(
            fs::read(external.join("untouched")).unwrap(),
            b"external sentinel"
        );
        assert_eq!(fs::read_dir(&external).unwrap().count(), 1);
        assert!(!p.join("gge-preset-owner-stage-001.gge").exists());
        #[cfg(windows)]
        fs::remove_dir(&link).unwrap();
        #[cfg(target_os = "linux")]
        fs::remove_file(&link).unwrap();
    }
}
