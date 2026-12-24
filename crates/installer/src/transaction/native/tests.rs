//! Native owned temporary directory tests. All externally placed objects are fixture-owned;
//! raw filesystem writes are adversarial fixtures, never the transaction implementation.
use super::*;
use crate::native::tests::fixture_tempdir;
use std::fs;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn live(path: &str) -> TxPath {
    TxPath::live(path).unwrap()
}
fn state(path: &str) -> TxPath {
    TxPath::control(path).unwrap()
}
fn root(path: &Path) -> NativeFs {
    let identity = NativeRoot::open(path).unwrap().identity().scope_id();
    NativeFs::open(path, identity).unwrap()
}
fn put_stage(lock: &LockedFs<'_>, path: &TxPath, bytes: &[u8]) -> FileSeal {
    lock.write_new(
        path,
        bytes.len() as u64,
        Sha256::digest(bytes).into(),
        |writer| writer.write_all(bytes).map_err(NativeError::io),
    )
    .unwrap()
}
fn prepare(lock: &LockedFs<'_>) {
    lock.create_dir(&state("t0001")).unwrap();
    lock.write_record(&state("t0001/intent.json"), b"fixture durable intent")
        .unwrap();
    lock.create_dir(&state("t0001/stage")).unwrap();
    lock.create_dir(&state("t0001/stage/gge")).unwrap();
    lock.create_dir(&state("t0001/dirs")).unwrap();
    lock.create_dir(&state("t0001/attempts")).unwrap();
    for (index, destination) in ["gge", "gge/generations", "gge/generations/g0001"]
        .iter()
        .enumerate()
    {
        let source = state(&format!("t0001/dirs/d{index:04}"));
        let id = lock.create_dir(&source).unwrap();
        lock.move_empty_dir(&source, &live(destination), id)
            .unwrap();
    }
}
fn staged() -> TxPath {
    state("t0001/stage/gge/asset.bin")
}
fn installed() -> TxPath {
    live("gge/generations/g0001/asset.bin")
}
fn physical(root: &NativeFs, path: &TxPath) -> PathBuf {
    root.path().join(path.as_str().replace('/', "\\"))
}
fn hash(path: &Path) -> [u8; 32] {
    Sha256::digest(fs::read(path).unwrap()).into()
}

#[test]
fn closed_scope_refuses_invalid_paths_and_unapproved_root() {
    for path in [
        "",
        "gge/asset.bin",
        "gge/generations/g0000/a.bin",
        "gge/generations/g0033/a.bin",
        "GGE/generations/g0001/a.bin",
        "gge/generations/g0001/a~1.bin",
        "gge/generations/g0001/../a.bin",
        "gge/generations/g0001/a.bin:extra",
        "gge/generations/g0001/COM0.txt",
        "gge/generations/g0001/NUL",
        "gge/generations/g0001/a.",
        "gge/generations/g0001/a ",
        "gge/generations/g0001/a\\b",
        "C:/Windows/a",
        "//server/share/a",
    ] {
        assert!(TxPath::live(path).is_err(), "{path}");
    }
    for path in [
        "../gge",
        "t0001/stage/gge/../../../game.exe",
        "r0000.json:extra",
        "identity.pending.json",
        "t0001/debug.json",
        "t0001/stage/gge/a~1",
        "t0000/stage/gge/a.bin",
        "t0033/stage/gge/a.bin",
        "t0001/backup/gge/a.bin",
    ] {
        assert!(TxPath::control(path).is_err(), "{path}");
    }
    let tmp = fixture_tempdir();
    let p = tmp.path();
    assert!(matches!(
        NativeFs::open(p, RootId([0; 16])),
        Err(NativeError::Conflict)
    ));
    let fs = root(p);
    assert!(fs.free_space().unwrap() > 0);
    assert_eq!(
        fs.identity(),
        NativeRoot::open(p).unwrap().identity().scope_id().0
    );
    assert!(fs::rename(p, p.with_file_name("must-not-move-root")).is_err());
    // System/drive/remote paths are never used as writable fixtures. Lexical root refusal
    // and wrong authority checks precede any mutation.
    assert!(NativeFs::open(Path::new(r"\\server\share\x"), RootId([0; 16])).is_err());
    assert!(fs::read_dir(p).unwrap().next().is_none());
}

#[test]
fn destination_namespace_pins_allow_native_cross_directory_publication_without_delete_sharing() {
    let tmp = fixture_tempdir();
    let fs = root(tmp.path());
    // Independent read-only root and transaction pins coexist through the first
    // native directory publication into this exact root.
    let outer = NativeRoot::open(tmp.path()).unwrap();
    let lock = fs.bootstrap_state().unwrap();
    lock.create_dir(&state("t0001")).unwrap();
    lock.write_record(&state("t0001/intent.json"), b"fixture durable intent")
        .unwrap();
    lock.create_dir(&state("t0001/dirs")).unwrap();
    lock.create_dir(&state("t0001/stage")).unwrap();
    lock.create_dir(&state("t0001/stage/gge")).unwrap();
    let pool = fs
        .find(&state("t0001/dirs"), true, Access::Directory)
        .unwrap()
        .unwrap();
    let stage_parent = fs
        .find(&state("t0001/stage/gge"), true, Access::Directory)
        .unwrap()
        .unwrap();
    let mut live_pins = Vec::new();
    for (index, destination) in ["gge", "gge/generations", "gge/generations/g0001"]
        .iter()
        .enumerate()
    {
        let source = state(&format!("t0001/dirs/d{index:04}"));
        let destination = live(destination);
        let identity = lock.create_dir(&source).unwrap();
        assert_eq!(
            lock.move_empty_dir(&source, &destination, identity),
            Ok(identity)
        );
        assert_eq!(fs.observe_dir(&source).unwrap(), None);
        let pin = fs
            .find(&destination, true, Access::Directory)
            .unwrap()
            .unwrap();
        assert_eq!(pin.id(), identity);
        // DELETE is still denied on the retained exact empty destination directory;
        // this must not be a metadata-only observation or a share-delete fallback.
        assert!(fs::rename(&pin.path, pin.path.with_file_name("moved-dir")).is_err());
        assert!(fs::remove_dir(&pin.path).is_err());
        pin.verify().unwrap();
        live_pins.push(pin);
    }
    let stage = put_stage(&lock, &staged(), b"exact cross-directory fixture bytes");
    assert_eq!(lock.move_leaf(&staged(), &installed(), &stage), Ok(stage));
    assert_eq!(fs.observe(&staged()), Ok(None));
    assert_eq!(fs.observe(&installed()), Ok(Some(stage)));
    pool.verify().unwrap();
    stage_parent.verify().unwrap();
    for pin in &live_pins {
        pin.verify().unwrap();
    }
    assert_eq!(outer.identity().scope_id().0, fs.identity());

    let guard = lock.pin_live_inventory().unwrap();
    let file = physical(&fs, &installed());
    assert!(fs::write(&file, b"refuse alteration").is_err());
    assert!(fs::remove_file(&file).is_err());
    guard.verify().unwrap();
    // A named directory stream is an actual write-sharing change; re-observation
    // must detect it rather than claim directory metadata was frozen. Preserve it.
    let ads = live_pins.last().unwrap().path.with_file_name("g0001:extra");
    fs::write(&ads, b"foreign directory stream").unwrap();
    assert!(guard.verify().is_err());
    assert_eq!(fs::read(&ads).unwrap(), b"foreign directory stream");
    assert_eq!(hash(&file), stage.digest);
    drop(guard);
    // All protection and retained foreign-stream assertions have completed.
    // Release the fixture-only duplicate directory pins before removing its ADS.
    drop(live_pins);
    fs::remove_file(ads).unwrap();
    lock.pin_live_inventory().unwrap().verify().unwrap();
}

#[test]
fn real_pinned_bytes_sync_readback_atomic_move_and_exact_cleanup() {
    let temp = fixture_tempdir();
    let path = temp.path().join("Тест GGE");
    let source_path = temp.path().join("Source Folder");
    fs::create_dir(&path).unwrap();
    fs::create_dir(&source_path).unwrap();
    let source_bytes = b"actual default stream fixture bytes";
    fs::write(source_path.join("signed.bin"), source_bytes).unwrap();
    fs::write(path.join("GTA5.exe"), b"foreign inert placeholder").unwrap();
    fs::create_dir(path.join("other-mod")).unwrap();
    fs::write(path.join("other-mod/foreign.bin"), b"keep me").unwrap();
    let before_game = hash(&path.join("GTA5.exe"));
    let before_foreign = hash(&path.join("other-mod/foreign.bin"));
    let fs = root(&path);
    let lock = fs.bootstrap_state().unwrap();
    assert!(matches!(fs.bootstrap_state(), Err(NativeError::Conflict)));
    let marker = state("identity.json");
    let receipt = lock.write_record(&marker, b"fixture marker").unwrap();
    assert_eq!(
        fs.read_record(&marker, 256).unwrap(),
        Some((receipt, b"fixture marker".to_vec()))
    );
    assert!(matches!(
        lock.write_record(&marker, b"overwrite"),
        Err(NativeError::Conflict)
    ));
    assert_eq!(
        fs.read_record(&marker, 256).unwrap().unwrap().1,
        b"fixture marker"
    );
    prepare(&lock);
    let source = NativeRoot::open(&source_path).unwrap();
    let mut input = source.open_file("signed.bin").unwrap().unwrap();
    let seal = lock
        .write_new(
            &staged(),
            source_bytes.len() as u64,
            Sha256::digest(source_bytes).into(),
            |writer| {
                std::io::copy(&mut input, writer).map_err(NativeError::io)?;
                input.verify_stable().map_err(NativeError::from)
            },
        )
        .unwrap();
    assert_eq!(fs.observe(&staged()).unwrap(), Some(seal));
    assert_eq!(fs::read(physical(&fs, &staged())).unwrap(), source_bytes);
    assert!(matches!(
        lock.write_new(&staged(), 0, Sha256::digest([]).into(), |_| Ok(())),
        Err(NativeError::Conflict)
    ));
    let target = physical(&fs, &installed());
    fs::write(&target, b"foreign newer file").unwrap();
    let foreign = hash(&target);
    assert!(matches!(
        lock.move_leaf(&staged(), &installed(), &seal),
        Err(NativeError::Conflict)
    ));
    assert_eq!(hash(&target), foreign);
    assert_eq!(fs.observe(&staged()).unwrap(), Some(seal));
    // Fixture owns the intentionally created collision; the native adapter did not remove it.
    fs::remove_file(&target).unwrap();
    assert!(matches!(
        lock.move_leaf(&staged(), &live("gge/generations/g0001/other.bin"), &seal),
        Err(NativeError::InvalidPath)
    ));
    assert_eq!(
        lock.move_leaf(&staged(), &installed(), &seal).unwrap(),
        seal
    );
    assert_eq!(fs.observe(&staged()).unwrap(), None);
    assert_eq!(fs.observe(&installed()).unwrap(), Some(seal));
    assert_eq!(hash(&target), seal.digest);
    let tree = lock.inventory(&live("gge")).unwrap().unwrap();
    assert_eq!(tree.files, BTreeMap::from([(installed().0, seal)]));
    assert_eq!(tree.dirs.len(), 3);
    let control = lock.inventory(&TxPath::control_root()).unwrap().unwrap();
    assert_eq!(control.files.get(LOCK), Some(&lock.lock_seal()));
    let directory = live("gge/generations/g0001");
    let directory_id = tree.dirs[directory.as_str()];
    assert!(matches!(
        lock.remove_empty_dir(&directory, directory_id),
        Err(NativeError::Conflict)
    ));
    let mut wrong = seal;
    wrong.identity[0] ^= 1;
    assert!(matches!(
        lock.remove_leaf(&installed(), &wrong),
        Err(NativeError::Conflict)
    ));
    assert!(matches!(
        lock.remove_leaf(&marker, &receipt),
        Err(NativeError::InvalidPath)
    ));
    lock.remove_leaf(&installed(), &seal).unwrap();
    lock.remove_empty_dir(&directory, directory_id).unwrap();
    assert!(fs.observe_dir(&directory).unwrap().is_none());
    assert_eq!(hash(&path.join("GTA5.exe")), before_game);
    assert_eq!(hash(&path.join("other-mod/foreign.bin")), before_foreign);
    assert_eq!(hash(&source_path.join("signed.bin")), seal.digest);
    assert!(path.join("gge/generations").is_dir());
    assert_eq!(fs.read_record(&marker, 256).unwrap().unwrap().0, receipt);
}

#[test]
fn foreign_control_case_alias_hardlink_ads_junction_and_parent_swap_refuse() {
    let temp = fixture_tempdir();
    let p = temp.path();
    let selected = p.join("Selected");
    let outside = p.join("Outside");
    fs::create_dir(&selected).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("sentinel.bin"), b"outside immutable bytes").unwrap();
    fs::write(
        outside.join("sentinel.bin:extra"),
        b"outside named sentinel",
    )
    .unwrap();
    let original = hash(&outside.join("sentinel.bin"));
    let original_stream = hash(&outside.join("sentinel.bin:extra"));
    let fs = root(&selected);
    fs::create_dir(selected.join("GgE")).unwrap();
    assert!(matches!(
        fs.bootstrap_state(),
        Err(NativeError::LinkOrAlias)
    ));
    fs::remove_dir(selected.join("GgE")).unwrap();
    fs::create_dir(selected.join(STATE)).unwrap();
    fs::write(
        selected.join(STATE).join("foreign.txt"),
        b"foreign reserved namespace",
    )
    .unwrap();
    assert!(matches!(fs.bootstrap_state(), Err(NativeError::Conflict)));
    assert_eq!(
        fs::read(selected.join(STATE).join("foreign.txt")).unwrap(),
        b"foreign reserved namespace"
    );
    fs::remove_file(selected.join(STATE).join("foreign.txt")).unwrap();
    fs::remove_dir(selected.join(STATE)).unwrap();

    let lock = fs.bootstrap_state().unwrap();
    prepare(&lock);
    let source = physical(&fs, &staged());
    let t = physical(&fs, &installed());
    let seal = put_stage(&lock, &staged(), b"verified staged bytes");

    fs::write(
        source.with_file_name("asset.bin:extra"),
        b"hidden foreign bytes",
    )
    .unwrap();
    assert!(matches!(
        lock.move_leaf(&staged(), &installed(), &seal),
        Err(NativeError::LinkOrAlias)
    ));
    assert_eq!(hash(&source), seal.digest);
    assert_eq!(
        fs::read(source.with_file_name("asset.bin:extra")).unwrap(),
        b"hidden foreign bytes"
    );
    assert!(!t.exists());
    fs::remove_file(source.with_file_name("asset.bin:extra")).unwrap();

    fs::hard_link(&source, outside.join("outside-link.bin")).unwrap();
    assert!(matches!(
        lock.move_leaf(&staged(), &installed(), &seal),
        Err(NativeError::LinkOrAlias)
    ));
    assert_eq!(hash(&outside.join("outside-link.bin")), seal.digest);
    fs::remove_file(outside.join("outside-link.bin")).unwrap();
    let held = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&source)
        .unwrap();
    assert!(matches!(
        lock.move_leaf(&staged(), &installed(), &seal),
        Err(NativeError::Locked)
    ));
    drop(held);

    fs::write(t.with_file_name("ASSET.bin"), b"case collision").unwrap();
    assert!(matches!(
        lock.move_leaf(&staged(), &installed(), &seal),
        Err(NativeError::LinkOrAlias)
    ));
    assert_eq!(
        fs::read(t.with_file_name("ASSET.bin")).unwrap(),
        b"case collision"
    );
    fs::remove_file(t.with_file_name("ASSET.bin")).unwrap();

    // Real directory ADS, invisible to ordinary read_dir, blocks mutation before the leaf.
    let generation = selected.join("gge/generations/g0001");
    let gen_ads = generation.with_file_name("g0001:extra");
    fs::write(&gen_ads, b"directory stream sentinel").unwrap();
    assert!(matches!(
        lock.move_leaf(&staged(), &installed(), &seal),
        Err(NativeError::LinkOrAlias)
    ));
    assert_eq!(fs::read(&gen_ads).unwrap(), b"directory stream sentinel");
    fs::remove_file(&gen_ads).unwrap();

    // Replace a previously admitted directory between planning and mutation. The exact
    // admitted identifier is checked under its current parent handle, not just at admission.
    fs::rename(&generation, generation.with_file_name("saved-original")).unwrap();
    fs::create_dir(&generation).unwrap();
    fs::write(generation.join("intruder.bin"), b"unrelated foreign").unwrap();
    assert!(matches!(
        lock.move_leaf(&staged(), &installed(), &seal),
        Err(NativeError::Conflict)
    ));
    assert_eq!(
        fs::read(generation.join("intruder.bin")).unwrap(),
        b"unrelated foreign"
    );
    fs::remove_file(generation.join("intruder.bin")).unwrap();
    fs::remove_dir(&generation).unwrap();
    // Junction under the expected parent must never redirect a native move to outside.
    let output = Command::new("cmd")
        .current_dir(p)
        .args([
            "/d",
            "/c",
            "mklink",
            "/J",
            "Selected\\gge\\generations\\g0001",
            "Outside",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "junction fixture creation failed: {:?}",
        output
    );
    assert!(lock.move_leaf(&staged(), &installed(), &seal).is_err());
    assert!(!outside.join("asset.bin").exists());
    assert_eq!(hash(&outside.join("sentinel.bin")), original);
    assert_eq!(hash(&outside.join("sentinel.bin:extra")), original_stream);
    fs::remove_dir(&generation).unwrap();
    fs::rename(generation.with_file_name("saved-original"), &generation).unwrap();

    assert_eq!(fs.observe(&staged()).unwrap(), Some(seal));
    lock.move_leaf(&staged(), &installed(), &seal).unwrap();
    // Actual read-only file attribute makes native deletion fail rather than clear flags.
    let original_permissions = fs::metadata(&t).unwrap().permissions();
    let mut permissions = original_permissions.clone();
    permissions.set_readonly(true);
    fs::set_permissions(&t, permissions).unwrap();
    assert!(lock.remove_leaf(&installed(), &seal).is_err());
    assert_eq!(hash(&t), seal.digest);
    fs::set_permissions(&t, original_permissions).unwrap();
    lock.remove_leaf(&installed(), &seal).unwrap();
    assert_eq!(hash(&outside.join("sentinel.bin")), original);
}

#[test]
fn stage_fault_boundaries_never_publish_and_duplicate_creation_never_replaces() {
    for point in [
        FaultPoint::BeforeCreate,
        FaultPoint::AfterCreate,
        FaultPoint::BeforeWrite,
        FaultPoint::AfterWrite,
        FaultPoint::BeforeFlush,
        FaultPoint::AfterFlush,
        FaultPoint::BeforeVerify,
        FaultPoint::AfterVerify,
    ] {
        let temp = fixture_tempdir();
        let fs = root(temp.path());
        let lock = fs.bootstrap_state().unwrap();
        prepare(&lock);
        let source = b"bounded stage fault fixture";
        let digest = Sha256::digest(source).into();
        fs.fail_next(point);
        assert!(matches!(
            lock.write_new(&staged(), source.len() as u64, digest, |writer| writer
                .write_all(source)
                .map_err(NativeError::io)),
            Err(NativeError::Interrupted)
        ));
        assert_eq!(fs.observe(&installed()).unwrap(), None);
        let before = fs::read(physical(&fs, &staged())).ok();
        if point == FaultPoint::BeforeCreate {
            assert!(before.is_none());
            put_stage(&lock, &staged(), source);
        } else {
            assert!(before.is_some());
            assert!(matches!(
                lock.write_new(&staged(), 0, Sha256::digest([]).into(), |_| Ok(())),
                Err(NativeError::Conflict)
            ));
            assert_eq!(fs::read(physical(&fs, &staged())).ok(), before);
        }
    }
}

#[test]
fn native_move_and_delete_faults_leave_only_exact_observable_sides() {
    let temp = fixture_tempdir();
    let fs = root(temp.path());
    let lock = fs.bootstrap_state().unwrap();
    prepare(&lock);
    let seal = put_stage(&lock, &staged(), b"fault recovery");
    let generation = live("gge/generations/g0001");
    let gen_id = fs.observe_dir(&generation).unwrap().unwrap();
    fs.fail_next(FaultPoint::BeforeMove);
    assert!(matches!(
        lock.move_leaf(&staged(), &installed(), &seal),
        Err(NativeError::Interrupted)
    ));
    assert_eq!(fs.observe(&staged()).unwrap(), Some(seal));
    assert_eq!(fs.observe(&installed()).unwrap(), None);
    // Second interruption during replay: actual kernel move completed, no prefix/overwrite.
    fs.fail_next(FaultPoint::AfterMove);
    assert!(matches!(
        lock.move_leaf(&staged(), &installed(), &seal),
        Err(NativeError::Interrupted)
    ));
    assert_eq!(fs.observe(&staged()).unwrap(), None);
    assert_eq!(fs.observe(&installed()).unwrap(), Some(seal));
    assert!(matches!(
        lock.move_leaf(&staged(), &installed(), &seal),
        Err(NativeError::Conflict)
    ));
    fs.fail_next(FaultPoint::BeforeDelete);
    assert!(matches!(
        lock.remove_leaf(&installed(), &seal),
        Err(NativeError::Interrupted)
    ));
    assert_eq!(fs.observe(&installed()).unwrap(), Some(seal));
    fs.fail_next(FaultPoint::AfterDelete);
    assert!(matches!(
        lock.remove_leaf(&installed(), &seal),
        Err(NativeError::Interrupted)
    ));
    assert_eq!(fs.observe(&installed()).unwrap(), None);
    fs.fail_next(FaultPoint::BeforeDelete);
    assert!(matches!(
        lock.remove_empty_dir(&generation, gen_id),
        Err(NativeError::Interrupted)
    ));
    assert_eq!(fs.observe_dir(&generation).unwrap(), Some(gen_id));
    fs.fail_next(FaultPoint::AfterDelete);
    assert!(matches!(
        lock.remove_empty_dir(&generation, gen_id),
        Err(NativeError::Interrupted)
    ));
    assert_eq!(fs.observe_dir(&generation).unwrap(), None);
}

#[test]
fn complete_record_publication_is_atomic_no_clobber_and_partial_record_refuses() {
    // Fault before namespace publication leaves a private pending record, not an apparently
    // valid receipt; unknown pending is not adopted by the native inventory/parent.
    let temp = fixture_tempdir();
    let fs = root(temp.path());
    let lock = fs.bootstrap_state().unwrap();
    let receipt = state("r0000.json");
    fs.fail_next(FaultPoint::BeforeMove);
    assert!(matches!(
        lock.write_record(&receipt, b"complete pending bytes"),
        Err(NativeError::Interrupted)
    ));
    assert_eq!(fs.read_record(&receipt, 256).unwrap(), None);
    assert_eq!(
        fs::read(temp.path().join(STATE).join("r0000.pending.json")).unwrap(),
        b"complete pending bytes"
    );
    let view = lock.inventory(&TxPath::control_root()).unwrap().unwrap();
    assert!(view.files.contains_key(&receipt.pending_name(0).unwrap()));
    assert!(matches!(
        lock.write_record(&receipt, b"would overwrite"),
        Err(NativeError::Conflict)
    ));
    assert_eq!(
        fs::read(temp.path().join(STATE).join("r0000.pending.json")).unwrap(),
        b"complete pending bytes"
    );
    drop(lock);

    // Independent root: once the no-clobber rename completed, after-fault recovery
    // reads the exact complete record and cannot append another object at the same name.
    let second = fixture_tempdir();
    let fs2 = root(second.path());
    let lock2 = fs2.bootstrap_state().unwrap();
    fs2.fail_next(FaultPoint::AfterMove);
    assert!(matches!(
        lock2.write_record(&receipt, b"published receipt"),
        Err(NativeError::Interrupted)
    ));
    let (_, bytes) = fs2.read_record(&receipt, 256).unwrap().unwrap();
    assert_eq!(bytes, b"published receipt");
    assert!(matches!(
        lock2.write_record(&receipt, b"wrong"),
        Err(NativeError::Conflict)
    ));
    assert_eq!(
        fs2.read_record(&receipt, 256).unwrap().unwrap().1,
        b"published receipt"
    );
}

#[test]
fn separate_process_lock_child() {
    // This test also appears in the normal test list but acts only in the unique spawned
    // fixture process. No production endpoint, arbitrary launch or externally supplied root.
    let Ok(path) = std::env::var("GGE_TX_NATIVE_FIXTURE_ROOT") else {
        return;
    };
    let expected: (DiskId, FileSeal) =
        serde_json::from_str(&std::env::var("GGE_TX_NATIVE_FIXTURE_LOCK").unwrap()).unwrap();
    let fs = root(Path::new(&path));
    assert!(matches!(
        fs.reopen_control(expected.0, expected.1),
        Err(NativeError::Locked)
    ));
}

#[test]
fn actual_separate_process_lock_refusal_and_independent_root() {
    let a = fixture_tempdir();
    let b = fixture_tempdir();
    let ra = root(a.path());
    let rb = root(b.path());
    let lock = ra.bootstrap_state().unwrap();
    assert_ne!(ra.identity(), rb.identity());
    let expected = (lock.state_id(), lock.lock_seal());
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "transaction::native::tests::separate_process_lock_child",
            "--nocapture",
        ])
        .env("GGE_TX_NATIVE_FIXTURE_ROOT", a.path())
        .env(
            "GGE_TX_NATIVE_FIXTURE_LOCK",
            serde_json::to_string(&expected).unwrap(),
        )
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("native lock refusal child timed out");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let process = child.wait_with_output().unwrap();
    assert!(
        process.status.success(),
        "child refusal fixture: {:?}",
        process
    );
    let stdout = String::from_utf8_lossy(&process.stdout);
    assert!(
        stdout.contains("1 passed"),
        "child actually ran its test: {stdout}"
    );
    let other = rb.bootstrap_state().unwrap();
    assert_ne!(other.state_id(), expected.0);
    assert!(matches!(
        rb.reopen_control(expected.0, expected.1),
        Err(NativeError::Conflict)
    ));
    drop(other);
    drop(lock);
    let recovered = ra.reopen_control(expected.0, expected.1).unwrap();
    assert_eq!(recovered.state_id(), expected.0);
    assert_eq!(recovered.lock_seal(), expected.1);
}

#[test]
fn kernel_create_refuses_final_dangling_junction_even_after_name_check_window() {
    // Deliberately bypass the preceding exact-name lookup inside this private native
    // test, emulating a final junction appearing at the last moment. The actual
    // directory and file FILE_CREATE calls must refuse before creating its target.
    let temp = fixture_tempdir();
    let p = temp.path();
    fs::create_dir(p.join("Selected")).unwrap();
    fs::create_dir(p.join("Outside")).unwrap();
    let output = Command::new("cmd")
        .current_dir(p)
        .args(["/d", "/c", "mklink", "/J", "Selected\\Race", "Outside"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "native race junction fixture: {:?}",
        output
    );
    fs::remove_dir(p.join("Outside")).unwrap();
    let fs = root(&p.join("Selected"));
    assert!(win::child(&fs.root.file, "Race", Access::NewDirectory).is_err());
    assert!(!p.join("Outside").exists());
    assert!(win::child(&fs.root.file, "Race", Access::NewFile).is_err());
    assert!(!p.join("Outside").exists());
    fs::remove_dir(p.join("Selected/Race")).unwrap();
}

#[test]
fn empty_dirs_published_in_order_with_exact_crash_sides_and_no_clobber() {
    let temp = fixture_tempdir();
    let fs = root(temp.path());
    let lock = fs.bootstrap_state().unwrap();
    let ids = (lock.state_id(), lock.lock_seal());
    let operation = state("t0001");
    let operation_id = lock.create_dir(&operation).unwrap();
    let pool = state("t0001/dirs");
    let pool_id = lock.create_dir(&pool).unwrap();
    let sources = [
        state("t0001/dirs/d0000"),
        state("t0001/dirs/d0001"),
        state("t0001/dirs/d0002"),
    ];
    let dirs = sources.each_ref().map(|p| lock.create_dir(p).unwrap());
    assert!(matches!(
        lock.create_dir(&live("gge")),
        Err(NativeError::InvalidPath)
    ));
    let target = live("gge");
    fs.fail_next_at(FaultPoint::BeforeMove, &target);
    assert!(matches!(
        lock.move_empty_dir(&sources[0], &target, dirs[0]),
        Err(NativeError::Interrupted)
    ));
    assert_eq!(fs.observe_dir(&sources[0]).unwrap(), Some(dirs[0]));
    assert_eq!(fs.observe_dir(&target).unwrap(), None);
    fs.fail_next_at(FaultPoint::AfterMove, &target);
    assert!(matches!(
        lock.move_empty_dir(&sources[0], &target, dirs[0]),
        Err(NativeError::Interrupted)
    ));
    assert_eq!(fs.observe_dir(&sources[0]).unwrap(), None);
    assert_eq!(fs.observe_dir(&target).unwrap(), Some(dirs[0]));
    // Reopen after actual native mutation interrupted before the caller received its ID.
    drop(lock);
    let lock = fs.reopen_control(ids.0, ids.1).unwrap();
    lock.admit_dir(&operation, operation_id).unwrap();
    lock.admit_dir(&pool, pool_id).unwrap();
    lock.admit_dir(&target, dirs[0]).unwrap();
    lock.admit_dir(&sources[1], dirs[1]).unwrap();
    lock.admit_dir(&sources[2], dirs[2]).unwrap();
    let generations = live("gge/generations");
    fs::create_dir(physical(&fs, &generations)).unwrap();
    let sentinel = physical(&fs, &generations).join("unowned");
    fs::write(&sentinel, b"foreign destination").unwrap();
    assert!(matches!(
        lock.move_empty_dir(&sources[1], &generations, dirs[1]),
        Err(NativeError::Conflict)
    ));
    assert_eq!(fs::read(&sentinel).unwrap(), b"foreign destination");
    fs::remove_file(sentinel).unwrap();
    fs::remove_dir(physical(&fs, &generations)).unwrap();
    assert_eq!(
        lock.move_empty_dir(&sources[1], &generations, dirs[1])
            .unwrap(),
        dirs[1]
    );
    let leaf = live("gge/generations/g0001");
    let foreign = physical(&fs, &sources[2]).join("foreign");
    fs::write(&foreign, b"not empty").unwrap();
    assert!(matches!(
        lock.move_empty_dir(&sources[2], &leaf, dirs[2]),
        Err(NativeError::Conflict)
    ));
    assert_eq!(fs::read(&foreign).unwrap(), b"not empty");
    fs::remove_file(foreign).unwrap();
    assert_eq!(
        lock.move_empty_dir(&sources[2], &leaf, dirs[2]).unwrap(),
        dirs[2]
    );
    assert_eq!(fs.observe_dir(&leaf).unwrap(), Some(dirs[2]));
    assert_eq!(fs.observe_dir(&sources[2]).unwrap(), None);
}

#[test]
fn exact_record_resume_promotes_complete_and_preserves_partial_across_second_cut() {
    let temp = fixture_tempdir();
    let fs = root(temp.path());
    let lock = fs.bootstrap_state().unwrap();
    let receipt = state("r0000.json");
    let expected = b"deterministic record from durable intent";
    let pending0 = receipt.pending_record(0).unwrap();
    let pending1 = receipt.pending_record(1).unwrap();
    fs.fail_next_at(FaultPoint::DuringWrite, &pending0);
    assert!(matches!(
        lock.resume_record(&receipt, expected),
        Err(NativeError::Interrupted)
    ));
    let (partial_seal, partial) = fs.read_pending(&receipt, 0, 256).unwrap().unwrap();
    assert!(
        !partial.is_empty() && partial.len() < expected.len() && expected.starts_with(&partial)
    );
    assert!(fs.read_record(&receipt, 256).unwrap().is_none());
    fs.fail_next_at(FaultPoint::AfterFlush, &pending1);
    assert!(matches!(
        lock.resume_record(&receipt, expected),
        Err(NativeError::Interrupted)
    ));
    let (complete_seal, complete) = fs.read_pending(&receipt, 1, 256).unwrap().unwrap();
    assert_eq!(complete, expected);
    let published = lock.resume_record(&receipt, expected).unwrap();
    assert_eq!(published, complete_seal);
    assert_eq!(
        fs.read_record(&receipt, 256).unwrap(),
        Some((published, expected.to_vec()))
    );
    assert_eq!(
        fs.read_pending(&receipt, 0, 256).unwrap(),
        Some((partial_seal, partial.clone()))
    );
    assert!(fs.read_pending(&receipt, 1, 256).unwrap().is_none());
    assert_eq!(lock.resume_record(&receipt, expected).unwrap(), published);
    assert!(lock.resume_record(&receipt, b"different intent").is_err());
    let (origin, slot) = TxPath::pending_origin(&receipt.pending_name(0).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(origin, receipt);
    assert_eq!(slot, 0);

    let other = state("r0001.json");
    let unknown = other.pending_record(0).unwrap();
    fs::write(physical(&fs, &unknown), b"foreign").unwrap();
    assert!(matches!(
        lock.resume_record(&other, expected),
        Err(NativeError::Integrity)
    ));
    assert_eq!(fs::read(physical(&fs, &unknown)).unwrap(), b"foreign");
    assert_eq!(fs.read_record(&other, 256).unwrap(), None);
}

fn attempt_name(index: u16, slot: u16) -> TxPath {
    state(&format!("t0001/attempts/a{index:04}-p{slot:04}.bin"))
}
#[test]
fn claimed_partial_stage_recovers_with_actual_source_and_refuses_same_byte_replacement() {
    let t = fixture_tempdir();
    let fs = root(t.path());
    let lock = fs.bootstrap_state().unwrap();
    prepare(&lock);
    let bytes = b"signed payload from pinned source fixture";
    let digest = Sha256::digest(bytes).into();
    let attempt = attempt_name(0, 0);
    fs.fail_next_at(FaultPoint::DuringWrite, &attempt);
    assert!(matches!(
        lock.resume_stage(&staged(), 0, bytes.len() as u64, digest, Some(bytes)),
        Err(NativeError::Interrupted)
    ));
    let partial = fs::read(physical(&fs, &attempt)).unwrap();
    assert!(!partial.is_empty() && partial.len() < bytes.len() && bytes.starts_with(&partial));
    assert!(
        fs.read_record(&state("t0001/attempts/a0000-p0000.claim.json"), 4096)
            .unwrap()
            .is_some()
    );
    assert_eq!(fs.observe(&staged()).unwrap(), None);
    assert!(matches!(
        lock.resume_stage(&staged(), 0, bytes.len() as u64, digest, None),
        Err(NativeError::Source)
    ));
    assert_eq!(fs::read(physical(&fs, &attempt)).unwrap(), partial);
    let expected = lock
        .resume_stage(&staged(), 0, bytes.len() as u64, digest, Some(bytes))
        .unwrap();
    assert_eq!(fs.observe(&staged()).unwrap(), Some(expected));
    assert!(fs.observe(&attempt).unwrap().is_none());
    let metadata = lock
        .validate_stage_attempts(&staged(), 0, bytes.len() as u64, digest, Some(expected))
        .unwrap();
    assert!(metadata.contains("gge-install-state/t0001/attempts/a0000-p0000.claim.json"));
    assert!(metadata.contains("gge-install-state/t0001/attempts/a0000-p0001.claim.json"));
    assert_eq!(
        lock.resume_stage(&staged(), 0, bytes.len() as u64, digest, None)
            .unwrap(),
        expected
    );

    let physical_stage = physical(&fs, &staged());
    // Same exact content but another native identity is not a claimed attempt. Retain the
    // old object under a fixture-only sibling so NTFS cannot reuse its live identity.
    let saved = physical_stage.with_file_name("preserved-original.bin");
    fs::rename(&physical_stage, &saved).unwrap();
    fs::write(&physical_stage, bytes).unwrap();
    assert!(matches!(
        lock.resume_stage(&staged(), 0, bytes.len() as u64, digest, Some(bytes)),
        Err(NativeError::Integrity)
    ));
    assert_eq!(hash(&physical_stage), expected.digest);
    assert_eq!(hash(&saved), expected.digest);
}

#[test]
fn unclaimed_empty_gap_is_preserved_and_tampered_prefix_refuses() {
    let t = fixture_tempdir();
    let fs = root(t.path());
    let lock = fs.bootstrap_state().unwrap();
    prepare(&lock);
    let bytes = b"verified reference for partial bytes";
    let digest = Sha256::digest(bytes).into();
    let attempt = attempt_name(0, 0);
    fs.fail_next_at(FaultPoint::AfterCreate, &attempt);
    assert!(matches!(
        lock.resume_stage(&staged(), 0, bytes.len() as u64, digest, Some(bytes)),
        Err(NativeError::Interrupted)
    ));
    let empty = fs.observe(&attempt).unwrap().unwrap();
    assert_eq!(empty.bytes, 0);
    assert_eq!(
        fs.read_record(&state("t0001/attempts/a0000-p0000.claim.json"), 4096)
            .unwrap(),
        None
    );
    let final_seal = lock
        .resume_stage(&staged(), 0, bytes.len() as u64, digest, Some(bytes))
        .unwrap();
    assert_ne!(final_seal.identity, empty.identity);
    assert_eq!(fs.observe(&attempt).unwrap(), Some(empty));
    assert!(
        fs.read_record(&state("t0001/attempts/a0000-p0000.abandoned.json"), 4096)
            .unwrap()
            .is_some()
    );
    lock.validate_stage_attempts(&staged(), 0, bytes.len() as u64, digest, Some(final_seal))
        .unwrap();

    let second_stage = state("t0001/stage/gge/second.bin");
    let second_attempt = attempt_name(1, 0);
    fs.fail_next_at(FaultPoint::DuringWrite, &second_attempt);
    assert!(matches!(
        lock.resume_stage(&second_stage, 1, bytes.len() as u64, digest, Some(bytes)),
        Err(NativeError::Interrupted)
    ));
    fs::write(physical(&fs, &second_attempt), b"not a prefix").unwrap();
    let foreign = hash(&physical(&fs, &second_attempt));
    assert!(matches!(
        lock.resume_stage(&second_stage, 1, bytes.len() as u64, digest, Some(bytes)),
        Err(NativeError::Integrity)
    ));
    assert_eq!(hash(&physical(&fs, &second_attempt)), foreign);
    assert_eq!(fs.observe(&attempt_name(1, 1)).unwrap(), None);
    assert_eq!(fs.observe(&second_stage).unwrap(), None);
}

#[test]
fn final_live_pins_block_ordinary_mutations_detect_additions_and_preserve_user_siblings() {
    let t = fixture_tempdir();
    let fs = root(t.path());
    let lock = fs.bootstrap_state().unwrap();
    prepare(&lock);
    let stage = put_stage(&lock, &staged(), b"active immutable bytes");
    lock.move_leaf(&staged(), &installed(), &stage).unwrap();
    let file = physical(&fs, &installed());
    let user = t.path().join("gge/profiles");
    fs::create_dir(&user).unwrap();
    fs::write(user.join("private.json"), b"unrelated user data").unwrap();
    let guard = lock.pin_live_inventory().unwrap();
    let inv = guard.inventory().unwrap();
    assert_eq!(inv.files.get(installed().as_str()), Some(&stage));
    assert_eq!(inv.files.len(), 1);
    assert!(fs::write(&file, b"not permitted").is_err());
    assert!(fs::rename(&file, file.with_file_name("moved.bin")).is_err());
    guard.verify().unwrap();
    // Child additions are not excluded by directory sharing; post-publication scan must
    // notice this and prevent truthful success, while never touching the new foreign file.
    let foreign = file.with_file_name("unexpected.bin");
    fs::write(&foreign, b"foreign addition").unwrap();
    assert!(guard.verify().is_err());
    assert_eq!(fs::read(&foreign).unwrap(), b"foreign addition");
    assert_eq!(
        fs::read(user.join("private.json")).unwrap(),
        b"unrelated user data"
    );
    assert_eq!(hash(&file), stage.digest);
    drop(guard);
    fs::remove_file(foreign).unwrap();
    lock.pin_live_inventory().unwrap().verify().unwrap();
}

#[test]
fn record_rename_cwd_child() {
    let Ok(path) = std::env::var("GGE_TX_NATIVE_RECORD_FIXTURE_ROOT") else {
        return;
    };
    let fs = root(Path::new(&path));
    let lock = fs.bootstrap_state().unwrap();
    let receipt = state("r0000.json");
    lock.resume_record(&receipt, b"record bound to source parent")
        .unwrap();
    assert_eq!(
        fs.read_record(&receipt, 256).unwrap().unwrap().1,
        b"record bound to source parent"
    );
}

#[test]
fn record_rename_stays_under_pinned_parent_with_independent_child_cwd() {
    let root_dir = fixture_tempdir();
    let cwd = fixture_tempdir();
    let sentinel = cwd.path().join("sentinel.bin");
    fs::write(&sentinel, b"unrelated cwd bytes").unwrap();
    let original = hash(&sentinel);
    let mut child = Command::new(std::env::current_exe().unwrap())
        .current_dir(cwd.path())
        .args([
            "--exact",
            "transaction::native::tests::record_rename_cwd_child",
            "--nocapture",
        ])
        .env("GGE_TX_NATIVE_RECORD_FIXTURE_ROOT", root_dir.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("native record publication child timed out");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "native record publication child: {:?}",
        output
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    assert_eq!(
        fs::read(root_dir.path().join(STATE).join("r0000.json")).unwrap(),
        b"record bound to source parent"
    );
    assert_eq!(fs::read_dir(cwd.path()).unwrap().count(), 1);
    assert_eq!(hash(&sentinel), original);
}

#[test]
fn empty_dir_rechecks_after_before_move_hook_and_never_moves_observed_foreign_child() {
    use std::sync::{Arc, Mutex};
    let temp = fixture_tempdir();
    let fs = root(temp.path());
    let lock = fs.bootstrap_state().unwrap();
    lock.create_dir(&state("t0001")).unwrap();
    lock.create_dir(&state("t0001/dirs")).unwrap();
    let staged = state("t0001/dirs/d0000");
    let target = live("gge");
    let id = lock.create_dir(&staged).unwrap();
    let staged_child = physical(&fs, &staged).join("foreign.bin");
    let target_child = physical(&fs, &target).join("foreign.bin");
    let installed_child = staged_child.clone();
    let outcome = Arc::new(Mutex::new(None));
    let observed = Arc::clone(&outcome);
    fs.set_fault_hook(Box::new(move |point, path| {
        if point == FaultPoint::BeforeMove && path.as_str() == "gge" {
            *observed.lock().unwrap() = Some(
                fs::write(&installed_child, b"external private-state child")
                    .map_err(|e| e.raw_os_error()),
            );
        }
    }));
    let result = lock.move_empty_dir(&staged, &target, id);
    match outcome
        .lock()
        .unwrap()
        .take()
        .expect("native hook actually ran")
    {
        Ok(()) => {
            // The common case: an ordinary child creation is permitted despite the directory
            // pin. The post-hook emptiness check must prevent even the kernel rename call.
            assert_eq!(result, Err(NativeError::Conflict));
            assert_eq!(fs.observe_dir(&staged).unwrap(), Some(id));
            assert!(fs.observe_dir(&target).unwrap().is_none());
            assert_eq!(
                fs::read(&staged_child).unwrap(),
                b"external private-state child"
            );
            assert!(!target_child.exists());
        }
        Err(code) => {
            // If a Windows filesystem/driver prevents the child write at the held directory
            // itself, that is a genuine stronger native refusal, not a skipped fixture.
            assert!(
                matches!(code, Some(5 | 32 | 33)),
                "unexpected child-create status {code:?}"
            );
            assert_eq!(result, Ok(id));
            assert!(fs.observe_dir(&staged).unwrap().is_none());
            assert_eq!(fs.observe_dir(&target).unwrap(), Some(id));
            assert!(!staged_child.exists() && !target_child.exists());
        }
    }
}
