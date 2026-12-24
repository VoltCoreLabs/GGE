//! Real Windows temporary trees, signed synthetic packages and actual child-process
//! interruption. No fixture authority or fault callback is compiled in production.
use super::*;
use crate::discovery::{Candidate, manual_candidate};
use crate::inspect::tests::FIXTURE_LOCK;
use crate::native::tests::{fixture_pe, fixture_tempdir};
use crate::package::{MANIFEST_FILE, SIGNATURE_FILE, fixture::signed_manifest_version};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const N: &[(&str, &[u8])] = &[
    ("gge/bin/a.dll", b"one signed asset"),
    ("gge/config/base.json", b"{\"version\":1}"),
];
const N1: &[(&str, &[u8])] = &[
    ("gge/bin/a.dll", b"two signed assets"),
    ("gge/shaders/new.bin", b"new resource"),
];
fn put(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}
fn package(root: &Path, version: &str, files: &[(&str, &[u8])]) {
    let (manifest, signature) = signed_manifest_version(files, version);
    put(root, MANIFEST_FILE, &manifest);
    put(root, SIGNATURE_FILE, &signature);
    for (name, bytes) in files {
        put(root, name, bytes);
    }
}
fn game(root: &Path) {
    put(
        root,
        "GTA5.exe",
        &fixture_pe("GTA5.exe", "GGE P03.1 Fixture", [1, 2, 3, 4]),
    );
    put(root, "update/update.rpf", b"pristine synthetic game file");
    put(root, "x64a.rpf", b"other game file");
    put(root, "unrelated/third-party.dat", b"third-party sentinel");
}
// Names/types/hashes, never follow a reparse point in fixture snapshots.
fn inventory(root: &Path, exclude_managed: bool) -> BTreeMap<PathBuf, (u8, [u8; 32])> {
    fn walk(
        base: &Path,
        dir: &Path,
        out: &mut BTreeMap<PathBuf, (u8, [u8; 32])>,
        exclude_managed: bool,
    ) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path.strip_prefix(base).unwrap();
            if exclude_managed && (rel == Path::new("gge") || rel == Path::new("gge-install-state"))
            {
                continue;
            }
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.file_attributes() & 0x400 != 0 {
                out.insert(rel.to_owned(), (2, [0; 32]));
            } else if meta.is_dir() {
                out.insert(rel.to_owned(), (1, [0; 32]));
                walk(base, &path, out, exclude_managed);
            } else {
                out.insert(
                    rel.to_owned(),
                    (0, Sha256::digest(fs::read(&path).unwrap()).into()),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out, exclude_managed);
    out
}
struct Fixture {
    temp: tempfile::TempDir,
    game: PathBuf,
    n: PathBuf,
    n1: PathBuf,
    alternate: PathBuf,
    pristine: BTreeMap<PathBuf, (u8, [u8; 32])>,
    source_n: BTreeMap<PathBuf, (u8, [u8; 32])>,
    source_n1: BTreeMap<PathBuf, (u8, [u8; 32])>,
}
impl Fixture {
    fn new() -> Self {
        let temp = fixture_tempdir();
        let game_path = temp.path().join("Игра with spaces");
        let n = temp.path().join("Package N");
        let n1 = temp.path().join("Package N plus one");
        let alternate = temp.path().join("Different same version");
        game(&game_path);
        package(&n, "1.2.3", N);
        package(&n1, "1.2.4", N1);
        package(&alternate, "1.2.3", N1);
        put(
            temp.path(),
            "user-local/profiles/custom.json",
            b"user-owned profile",
        );
        put(temp.path(), "user-local/cache/item", b"user-owned cache");
        let pristine = inventory(&game_path, true);
        let source_n = inventory(&n, false);
        let source_n1 = inventory(&n1, false);
        Self {
            temp,
            game: game_path,
            n,
            n1,
            alternate,
            pristine,
            source_n,
            source_n1,
        }
    }
    fn candidate(&self) -> Candidate {
        manual_candidate(&self.game).unwrap()
    }
    fn check(&self) {
        assert_eq!(
            inventory(&self.game, true),
            self.pristine,
            "original game/third-party changed"
        );
        assert_eq!(inventory(&self.n, false), self.source_n, "source N changed");
        assert_eq!(
            inventory(&self.n1, false),
            self.source_n1,
            "source N+1 changed"
        );
        assert_eq!(
            fs::read(self.temp.path().join("user-local/profiles/custom.json")).unwrap(),
            b"user-owned profile"
        );
        assert_eq!(
            fs::read(self.temp.path().join("user-local/cache/item")).unwrap(),
            b"user-owned cache"
        );
    }
    fn run(&self, expected: Expected, action: Action<'_>) -> Result<Outcome, Error> {
        engine::run(
            &self.candidate(),
            expected,
            action,
            Policy::Fixture,
            &mut engine::Hooks::default(),
        )
    }
    fn status(&self) -> Result<Option<Status>, Error> {
        engine::status(&self.candidate(), Policy::Fixture)
    }
    fn install(&self) -> Status {
        committed(
            self.run(
                Expected::Uninitialized,
                Action::Install { package: &self.n },
            )
            .unwrap(),
        )
    }
    fn resolve(&self, status: &Status, logical: &str) -> Result<ResolvedAsset, Error> {
        engine::resolve(
            &self.candidate(),
            expect_status(status),
            logical,
            Policy::Fixture,
        )
    }
    fn assert_active(&self, status: &Status, version: &str, assets: &[(&str, &[u8])]) {
        assert_eq!(status.active_version.as_deref(), Some(version));
        let generation = status.active_generation.unwrap();
        for (logical, bytes) in assets {
            let resolved = self.resolve(status, logical).unwrap();
            assert_eq!(resolved.generation, generation);
            assert_eq!(resolved.bytes, bytes.len() as u64);
            assert_eq!(resolved.sha256, <[u8; 32]>::from(Sha256::digest(bytes)));
            assert_eq!(fs::read(&resolved.local_path).unwrap(), *bytes);
        }
        self.check();
    }
}
fn expect_status(status: &Status) -> Expected {
    Expected::Revision {
        install_id: status.install_id,
        revision: status.revision,
    }
}
fn committed(outcome: Outcome) -> Status {
    match outcome {
        Outcome::Committed(s) | Outcome::Recovered(s) => s,
        other => panic!("expected commit: {other:?}"),
    }
}
fn unchanged(outcome: Outcome) -> Status {
    match outcome {
        Outcome::Unchanged(s) => s,
        other => panic!("expected unchanged: {other:?}"),
    }
}
fn test_guard() -> std::sync::MutexGuard<'static, ()> {
    FIXTURE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}
fn assert_no_payload(fixture: &Fixture) {
    let path = fixture.game.join("gge/generations");
    if path.exists() {
        assert!(
            fs::read_dir(path).unwrap().next().is_none(),
            "inactive managed generations remain"
        );
    }
    let control = fixture.game.join("gge-install-state");
    if control.exists() {
        for entry in fs::read_dir(control).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                assert!(
                    !path.join("stage").exists(),
                    "staged runtime payload remains"
                );
                assert!(
                    !path.join("dirs").exists(),
                    "empty directory staging remains"
                );
                let attempts = path.join("attempts");
                if attempts.exists() {
                    for entry in fs::read_dir(attempts).unwrap() {
                        let item = entry.unwrap().path();
                        if item.extension().is_some_and(|x| x == "bin") {
                            assert_eq!(
                                fs::metadata(item).unwrap().len(),
                                0,
                                "nonempty staged attempt remains"
                            );
                        }
                    }
                }
            }
        }
    }
    fixture.check();
}

#[test]
fn full_native_lifecycle_idempotent_update_rollback_repair_uninstall_reinstall() {
    let _guard = test_guard();
    let f = Fixture::new();
    assert!(matches!(
        execute(
            &f.candidate(),
            Expected::Uninitialized,
            Action::Install { package: &f.n }
        ),
        Err(Error::AuthorizationRefused(_))
    ));
    assert_eq!(f.status().unwrap(), None);
    assert!(!f.game.join("gge-install-state").exists());
    let first = f.install();
    assert_eq!(first.revision, 1);
    f.assert_active(&first, "1.2.3", N);
    let baseline = inventory(&f.game, false);
    assert_eq!(
        unchanged(
            f.run(expect_status(&first), Action::Install { package: &f.n })
                .unwrap()
        ),
        first
    );
    assert_eq!(
        unchanged(
            f.run(expect_status(&first), Action::Update { package: &f.n })
                .unwrap()
        ),
        first
    );
    assert_eq!(
        f.run(
            expect_status(&first),
            Action::Update {
                package: &f.alternate
            }
        ),
        Err(Error::VersionConflict)
    );
    assert_eq!(
        inventory(&f.game, false),
        baseline,
        "same-version no-op/refusal changed tree"
    );
    let second = committed(
        f.run(expect_status(&first), Action::Update { package: &f.n1 })
            .unwrap(),
    );
    assert_eq!(
        (
            second.revision,
            second.active_generation,
            second.previous_generation
        ),
        (2, Some(2), Some(1))
    );
    f.assert_active(&second, "1.2.4", N1);
    assert!(f.resolve(&second, "gge/config/base.json").is_err());
    assert_eq!(
        fs::read(f.game.join("gge/generations/g0001/config/base.json")).unwrap(),
        N[1].1
    );
    assert_eq!(
        f.run(expect_status(&first), Action::Rollback),
        Err(Error::Conflict)
    );
    assert_eq!(
        f.run(expect_status(&second), Action::Update { package: &f.n }),
        Err(Error::VersionConflict)
    );
    let rolled = committed(f.run(expect_status(&second), Action::Rollback).unwrap());
    assert_eq!(
        (
            rolled.revision,
            rolled.active_generation,
            rolled.previous_generation
        ),
        (3, Some(1), Some(2))
    );
    f.assert_active(&rolled, "1.2.3", N);
    let again = committed(
        f.run(expect_status(&rolled), Action::Update { package: &f.n1 })
            .unwrap(),
    );
    assert_eq!((again.revision, again.active_generation), (4, Some(4)));
    f.assert_active(&again, "1.2.4", N1);
    // Explicit repair may rebuild an entirely missing owned subtree, never overwrite
    // a modified file. The impaired generation remains recorded as missing for uninstall.
    let missing = f.game.join("gge/generations/g0004/shaders");
    fs::remove_file(missing.join("new.bin")).unwrap();
    fs::remove_dir(&missing).unwrap();
    assert_eq!(
        f.run(expect_status(&again), Action::Install { package: &f.n1 }),
        Err(Error::MissingOwned)
    );
    assert_eq!(
        f.run(expect_status(&again), Action::Repair { package: &f.n }),
        Err(Error::VersionConflict)
    );
    let repaired = committed(
        f.run(expect_status(&again), Action::Repair { package: &f.n1 })
            .unwrap(),
    );
    assert_eq!(
        (repaired.revision, repaired.active_generation),
        (5, Some(5))
    );
    assert!(!missing.exists());
    f.assert_active(&repaired, "1.2.4", N1);
    assert_eq!(
        unchanged(
            f.run(expect_status(&repaired), Action::Repair { package: &f.n1 })
                .unwrap()
        ),
        repaired
    );
    // User content outside the managed generations is not inspected/removed.
    put(&f.game, "gge/profiles/kept.json", b"profile");
    put(&f.game, "gge/cache/keep.bin", b"cache");
    let removed = committed(f.run(expect_status(&repaired), Action::Uninstall).unwrap());
    assert_eq!(
        (
            removed.revision,
            removed.active_generation,
            removed.previous_generation,
            removed.retained_generations
        ),
        (6, None, None, 0)
    );
    assert_no_payload(&f);
    assert_eq!(
        fs::read(f.game.join("gge/profiles/kept.json")).unwrap(),
        b"profile"
    );
    assert_eq!(
        fs::read(f.game.join("gge/cache/keep.bin")).unwrap(),
        b"cache"
    );
    let snapshot = inventory(&f.game, false);
    assert_eq!(
        unchanged(f.run(expect_status(&removed), Action::Uninstall).unwrap()),
        removed
    );
    assert_eq!(inventory(&f.game, false), snapshot);
    let reinstalled = committed(
        f.run(expect_status(&removed), Action::Install { package: &f.n })
            .unwrap(),
    );
    assert_eq!(
        (
            reinstalled.revision,
            reinstalled.active_generation,
            reinstalled.install_id
        ),
        (7, Some(7), first.install_id)
    );
    f.assert_active(&reinstalled, "1.2.3", N);
    assert_eq!(
        fs::read(f.game.join("gge/profiles/kept.json")).unwrap(),
        b"profile"
    );
}

#[test]
fn signed_source_refusal_space_access_injection_and_foreign_namespace_are_nonmutating() {
    let _guard = test_guard();
    let f = Fixture::new();
    let bad = f.temp.path().join("Bad signature");
    package(&bad, "1.2.3", N);
    let mut sig = fs::read(bad.join(SIGNATURE_FILE)).unwrap();
    sig[0] ^= 1;
    fs::write(bad.join(SIGNATURE_FILE), sig).unwrap();
    let before = inventory(&f.game, false);
    assert_eq!(
        f.run(Expected::Uninitialized, Action::Install { package: &bad }),
        Err(Error::PackageRefused)
    );
    assert_eq!(inventory(&f.game, false), before);
    let bad_hash = f.temp.path().join("Bad hash");
    package(&bad_hash, "1.2.3", N);
    put(&bad_hash, "gge/bin/a.dll", b"wrong source bytes");
    assert_eq!(
        f.run(
            Expected::Uninitialized,
            Action::Install { package: &bad_hash }
        ),
        Err(Error::PackageRefused)
    );
    assert_eq!(inventory(&f.game, false), before);
    for mut hooks in [
        engine::Hooks {
            insufficient_space: true,
            ..Default::default()
        },
        engine::Hooks {
            deny_write: true,
            ..Default::default()
        },
    ] {
        let result = engine::run(
            &f.candidate(),
            Expected::Uninitialized,
            Action::Install { package: &f.n },
            Policy::Fixture,
            &mut hooks,
        );
        assert!(matches!(
            result,
            Err(Error::InsufficientSpace | Error::NativeUnavailable)
        ));
        assert_eq!(inventory(&f.game, false), before);
    }
    put(&f.game, "gge/foreign.txt", b"foreign existing namespace");
    let snapshot = inventory(&f.game, false);
    assert!(
        f.run(Expected::Uninitialized, Action::Install { package: &f.n })
            .is_err()
    );
    assert_eq!(inventory(&f.game, false), snapshot);
    fs::remove_dir_all(f.game.join("gge")).unwrap(); // test setup's own sentinel only
    put(&f.game, "dxgi.dll", b"known foreign proxy");
    let snapshot = inventory(&f.game, false);
    assert!(matches!(
        f.run(Expected::Uninitialized, Action::Install { package: &f.n }),
        Err(Error::AuthorizationRefused(_))
    ));
    assert_eq!(inventory(&f.game, false), snapshot);
    fs::remove_file(f.game.join("dxgi.dll")).unwrap();
    f.check();
}

#[test]
fn signed_large_tree_refuses_capacity_before_control_or_live_creation() {
    let _guard = test_guard();
    let f = Fixture::new();
    let tree = f.temp.path().join("Signed bounded large tree");
    let paths:Vec<_>=(0..32).map(|i|format!("gge/asset{i:02}/deep0/deep1/deep2/deep3/deep4/deep5/deep6/deep7/deep8/deep9/data.bin")).collect();
    let assets: Vec<_> = paths
        .iter()
        .map(|p| (p.as_str(), b"x".as_slice()))
        .collect();
    package(&tree, "1.2.3", &assets);
    // P03.1 signature/payload policy accepts the source. P03.2 deliberately has a
    // lower conservative directory/record budget and must fail before any layout.
    let root = NativeRoot::open(&tree).unwrap();
    assert!(crate::package::fixture::verify_release(&root).is_ok());
    drop(root);
    let baseline = inventory(&f.game, false);
    assert_eq!(
        f.run(Expected::Uninitialized, Action::Install { package: &tree }),
        Err(Error::Capacity)
    );
    assert_eq!(inventory(&f.game, false), baseline);
    assert!(!f.game.join("gge-install-state").exists());
    f.check();
}
#[test]
fn terminal_revision_reserved_for_safe_uninstall_and_aggregate_control_budget() {
    let _guard = test_guard();
    assert!(engine::control_entry_budget(16_000, 128, 256, false).is_ok());
    assert_eq!(
        engine::control_entry_budget(23_000, 128, 256, false),
        Err(Error::Capacity)
    );
    assert!(engine::control_entry_budget(23_000, 0, 0, true).is_ok());
    assert_eq!(
        engine::control_entry_budget(23_999, 0, 0, true),
        Err(Error::Capacity)
    );
    let f = Fixture::new();
    let first = f.install();
    let mut current = committed(
        f.run(expect_status(&first), Action::Update { package: &f.n1 })
            .unwrap(),
    );
    while current.revision < 31 {
        current = committed(f.run(expect_status(&current), Action::Rollback).unwrap());
    }
    assert_eq!(current.revision, 31);
    let before = inventory(&f.game, false);
    assert_eq!(
        f.run(expect_status(&current), Action::Rollback),
        Err(Error::Capacity)
    );
    assert_eq!(inventory(&f.game, false), before);
    let removed = committed(f.run(expect_status(&current), Action::Uninstall).unwrap());
    assert_eq!(
        (
            removed.revision,
            removed.active_generation,
            removed.retained_generations
        ),
        (32, None, 0)
    );
    assert_no_payload(&f);
    let tombstone = inventory(&f.game, false);
    assert_eq!(
        unchanged(f.run(expect_status(&removed), Action::Uninstall).unwrap()),
        removed
    );
    assert_eq!(
        f.run(expect_status(&removed), Action::Install { package: &f.n }),
        Err(Error::Capacity)
    );
    assert_eq!(inventory(&f.game, false), tombstone);
}
#[test]
fn modified_retained_foreign_link_lock_ads_and_corrupt_history_fail_closed() {
    let _guard = test_guard();
    let f = Fixture::new();
    let first = f.install();
    let second = committed(
        f.run(expect_status(&first), Action::Update { package: &f.n1 })
            .unwrap(),
    );
    let old = f.game.join("gge/generations/g0001/bin/a.dll");
    let intact = fs::read(&old).unwrap();
    fs::write(&old, b"modified same path").unwrap();
    let baseline = inventory(&f.game, false);
    assert_eq!(
        f.run(expect_status(&second), Action::Rollback),
        Err(Error::Integrity)
    );
    assert_eq!(
        f.run(expect_status(&second), Action::Uninstall),
        Err(Error::Integrity)
    );
    assert_eq!(inventory(&f.game, false), baseline);
    fs::write(&old, &intact).unwrap();
    let foreign = f.game.join("gge/generations/g0001/foreign.bin");
    fs::write(&foreign, b"foreign").unwrap();
    let baseline = inventory(&f.game, false);
    assert_eq!(
        f.run(expect_status(&second), Action::Uninstall),
        Err(Error::ForeignData)
    );
    assert_eq!(inventory(&f.game, false), baseline);
    fs::remove_file(foreign).unwrap();
    let alias = f.temp.path().join("hardlink.bin");
    fs::hard_link(&old, &alias).unwrap();
    let baseline = inventory(&f.game, false);
    assert!(f.run(expect_status(&second), Action::Uninstall).is_err());
    assert_eq!(inventory(&f.game, false), baseline);
    assert_eq!(fs::read(&alias).unwrap(), intact);
    fs::remove_file(alias).unwrap();
    let stream = PathBuf::from(format!("{}:fixture", old.display()));
    fs::write(&stream, b"unsigned stream").unwrap();
    let baseline = inventory(&f.game, false);
    assert!(f.run(expect_status(&second), Action::Uninstall).is_err());
    assert_eq!(inventory(&f.game, false), baseline);
    assert_eq!(fs::read(&stream).unwrap(), b"unsigned stream");
    fs::remove_file(stream).unwrap();
    let foreign_dir = f.temp.path().join("foreign target");
    fs::create_dir(&foreign_dir).unwrap();
    put(&foreign_dir, "sentinel", b"foreign directory");
    let linked = f.game.join("gge/generations/g0001/junction");
    assert!(
        Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&linked)
            .arg(&foreign_dir)
            .status()
            .unwrap()
            .success()
    );
    let baseline = inventory(&f.game, false);
    assert!(f.run(expect_status(&second), Action::Uninstall).is_err());
    assert_eq!(inventory(&f.game, false), baseline);
    assert_eq!(
        fs::read(foreign_dir.join("sentinel")).unwrap(),
        b"foreign directory"
    );
    fs::remove_dir(linked).unwrap();
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&old)
        .unwrap();
    assert!(f.run(expect_status(&second), Action::Uninstall).is_err());
    drop(locked);
    assert_eq!(fs::read(&old).unwrap(), intact);
    let lock_path = f.game.join("gge-install-state/lock.bin");
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&lock_path)
        .unwrap();
    assert!(f.run(expect_status(&second), Action::Uninstall).is_err());
    drop(locked);
    let receipt = f.game.join("gge-install-state/r0002.json");
    let bytes = fs::read(&receipt).unwrap();
    fs::write(&receipt, b"{} ").unwrap();
    let baseline = inventory(&f.game, false);
    assert!(f.run(expect_status(&second), Action::Uninstall).is_err());
    assert_eq!(inventory(&f.game, false), baseline);
    fs::write(receipt, bytes).unwrap();
    f.assert_active(&second, "1.2.4", N1);
    assert_no_payload_after_uninstall(&f, &second);
}
fn assert_no_payload_after_uninstall(f: &Fixture, status: &Status) {
    let removed = committed(f.run(expect_status(status), Action::Uninstall).unwrap());
    assert_eq!(removed.active_generation, None);
    assert_no_payload(f);
}

#[test]
fn independent_roots_cas_and_copied_receipt_refusal() {
    let _guard = test_guard();
    let a = Fixture::new();
    let b = Fixture::new();
    let sa = a.install();
    let sb = b.install();
    assert_ne!(sa.install_id, sb.install_id);
    let baseline = inventory(&b.game, false);
    assert_eq!(
        b.run(expect_status(&sa), Action::Uninstall),
        Err(Error::Conflict)
    );
    assert_eq!(inventory(&b.game, false), baseline);
    let marker = b.game.join("gge-install-state/identity.json");
    let old = fs::read(&marker).unwrap();
    fs::copy(a.game.join("gge-install-state/identity.json"), &marker).unwrap();
    let snapshot = inventory(&b.game, false);
    assert_eq!(
        b.run(expect_status(&sb), Action::Uninstall),
        Err(Error::Conflict)
    );
    assert_eq!(inventory(&b.game, false), snapshot);
    fs::write(marker, old).unwrap();
    a.assert_active(&sa, "1.2.3", N);
    b.assert_active(&sb, "1.2.3", N);
}

// A real child reaches the named boundary, leaves every native handle alive and
// blocks. The parent terminates that exact child, not a panic/unwind/Drop simulation.
const CHILD: &str = "GGE_P032_FAULT_CHILD";
fn block_child(signal: &Path, label: &str) -> ! {
    fs::write(signal, label.as_bytes()).unwrap();
    loop {
        std::thread::sleep(Duration::from_secs(30));
    }
}
fn hex_id(id: [u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}
fn decode_id(value: &str) -> [u8; 16] {
    assert_eq!(value.len(), 32);
    std::array::from_fn(|i| u8::from_str_radix(&value[2 * i..2 * i + 2], 16).unwrap())
}
#[test]
fn transaction_fault_child() {
    if std::env::var_os(CHILD).is_none() {
        return;
    }
    let candidate =
        manual_candidate(Path::new(&std::env::var_os("GGE_P032_GAME").unwrap())).unwrap();
    let package = std::env::var_os("GGE_P032_PACKAGE").map(PathBuf::from);
    let operation = std::env::var("GGE_P032_ACTION").unwrap();
    let target = std::env::var("GGE_P032_CUT").unwrap();
    let signal = PathBuf::from(std::env::var_os("GGE_P032_SIGNAL").unwrap());
    let revision = std::env::var("GGE_P032_REVISION").unwrap();
    let expected = if revision == "new" {
        Expected::Uninitialized
    } else {
        Expected::Revision {
            install_id: decode_id(&std::env::var("GGE_P032_ID").unwrap()),
            revision: revision.parse().unwrap(),
        }
    };
    let action = match operation.as_str() {
        "install" => Action::Install {
            package: package.as_deref().unwrap(),
        },
        "update" => Action::Update {
            package: package.as_deref().unwrap(),
        },
        "repair" => Action::Repair {
            package: package.as_deref().unwrap(),
        },
        "rollback" => Action::Rollback,
        "uninstall" => Action::Uninstall,
        "recover" => Action::Recover {
            package: package.as_deref(),
        },
        _ => panic!("fixture action"),
    };
    let mut cut = |label: &str| {
        if target == label {
            block_child(&signal, label)
        }
    };
    let native_target = target.clone();
    let native_signal = signal.clone();
    let mut hooks = engine::Hooks {
        cut: Some(&mut cut),
        native_cut: Some(Box::new(move |point, path| {
            let label = format!("native:{point:?}:{}", path.as_str());
            if native_target == label {
                block_child(&native_signal, &label)
            }
        })),
        ..Default::default()
    };
    let result = engine::run(&candidate, expected, action, Policy::Fixture, &mut hooks);
    panic!("fault boundary not reached: {target}: {result:?}");
}
struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn crash(f: &Fixture, expected: Expected, action: &str, package: Option<&Path>, cut: &str) {
    let signal = f
        .temp
        .path()
        .join(format!("child-cut-{}", uuid::Uuid::new_v4().simple()));
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "transaction::tests::transaction_fault_child",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .env("GGE_P032_GAME", &f.game)
        .env("GGE_P032_ACTION", action)
        .env("GGE_P032_CUT", cut)
        .env("GGE_P032_SIGNAL", &signal)
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    if let Some(package) = package {
        command.env("GGE_P032_PACKAGE", package);
    } else {
        command.env_remove("GGE_P032_PACKAGE");
    }
    match expected {
        Expected::Uninitialized => {
            command.env("GGE_P032_REVISION", "new");
        }
        Expected::Revision {
            install_id,
            revision,
        } => {
            command
                .env("GGE_P032_ID", hex_id(install_id))
                .env("GGE_P032_REVISION", revision.to_string());
        }
    }
    let mut child = ChildGuard(command.spawn().unwrap());
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            panic!("child exited before {cut}: {status}");
        }
        if signal.exists() && fs::read(&signal).is_ok_and(|bytes| bytes == cut.as_bytes()) {
            break;
        }
        assert!(Instant::now() < until, "child never reached boundary {cut}");
        std::thread::sleep(Duration::from_millis(25));
    }
    child.0.kill().unwrap();
    let status = child.0.wait().unwrap();
    assert!(
        !status.success(),
        "fault child unexpectedly committed/returned"
    );
    f.check();
}
fn recover(f: &Fixture, package: Option<&Path>) -> Result<Status, Error> {
    let before = f.status()?.ok_or(Error::IncompleteJournal)?;
    let outcome = f.run(expect_status(&before), Action::Recover { package })?;
    Ok(match outcome {
        Outcome::Recovered(s) | Outcome::Unchanged(s) => s,
        other => panic!("unexpected recovery: {other:?}"),
    })
}
fn assert_no_live_files(f: &Fixture) {
    let root = f.game.join("gge");
    if root.exists() {
        assert!(
            inventory(&root, false).values().all(|(kind, _)| *kind == 1),
            "unprepared operation published a live file"
        );
    }
    f.check();
}
#[test]
fn actual_kill_bootstrap_begin_and_claimed_stage_recovery() {
    let _guard = test_guard();
    // These cuts precede durable identity/intent. Unknown empty private items are
    // preserved, and no existing game or live payload is ever changed.
    for cut in [
        "bootstrap-control",
        "operation-dir",
        "private-stage-dir-0",
        "private-dir-slot-0",
        "native:DuringWrite:gge-install-state/t0001/intent.pending.json",
    ] {
        let f = Fixture::new();
        crash(&f, Expected::Uninitialized, "install", Some(&f.n), cut);
        let before = inventory(&f.game, false);
        assert!(
            f.status().is_err(),
            "ambiguous bootstrap/intent unexpectedly adopted: {cut}"
        );
        assert!(
            f.run(Expected::Uninitialized, Action::Install { package: &f.n })
                .is_err()
        );
        assert_eq!(inventory(&f.game, false), before);
        assert_no_live_files(&f);
    }
    for cut in [
        "owner",
        "native:DuringWrite:gge-install-state/r0000.pending.json",
        "native:AfterFlush:gge-install-state/r0000.pending.json",
        "genesis",
    ] {
        let f = Fixture::new();
        crash(&f, Expected::Uninitialized, "install", Some(&f.n), cut);
        let mut initial = f.status().unwrap().unwrap();
        assert_eq!(initial.revision, 0);
        assert_no_live_files(&f);
        if cut != "genesis" {
            assert_eq!(initial.pending_revision, Some(0));
            initial = recover(&f, None).unwrap();
            assert_eq!(initial.pending_revision, None);
        }
        let installed = committed(
            f.run(expect_status(&initial), Action::Install { package: &f.n })
                .unwrap(),
        );
        f.assert_active(&installed, "1.2.3", N);
    }
    for cut in [
        "intent",
        "native:AfterFlush:gge-install-state/t0001/intent.pending.json",
        "stage-file-0",
        "stage-file-1",
    ] {
        let f = Fixture::new();
        crash(&f, Expected::Uninitialized, "install", Some(&f.n), cut);
        let old = f.status().unwrap().unwrap();
        assert_eq!((old.revision, old.pending_revision), (0, Some(1)));
        assert_no_live_files(&f);
        assert_eq!(
            f.run(expect_status(&old), Action::Install { package: &f.n }),
            Err(Error::Pending)
        );
        if cut != "stage-file-1" {
            assert_eq!(recover(&f, None), Err(Error::PackageRequired));
        }
        let next = recover(
            &f,
            if cut == "stage-file-1" {
                None
            } else {
                Some(&f.n)
            },
        )
        .unwrap();
        assert_eq!(next.revision, 1);
        f.assert_active(&next, "1.2.3", N);
    }
    // Actual process cuts across empty create → ID claim → partial bytes → sync →
    // verified attempt → atomic stage. A preclaim zero-byte artifact is preserved
    // by native abandonment evidence, never adopted/deleted; claimed prefixes retry.
    let attempt = "gge-install-state/t0001/attempts/a0000-p0000.bin";
    for point in [
        "AfterCreate",
        "DuringWrite",
        "AfterWrite",
        "AfterFlush",
        "AfterVerify",
    ] {
        let f = Fixture::new();
        let cut = format!("native:{point}:{attempt}");
        crash(&f, Expected::Uninitialized, "install", Some(&f.n), &cut);
        assert_no_live_files(&f);
        let next = recover(&f, Some(&f.n)).unwrap();
        f.assert_active(&next, "1.2.3", N);
        if point == "AfterCreate" {
            assert_eq!(fs::metadata(f.game.join(attempt)).unwrap().len(), 0);
            assert!(
                f.game
                    .join("gge-install-state/t0001/attempts/a0000-p0000.abandoned.json")
                    .exists()
            );
        }
    }
    let f = Fixture::new();
    crash(
        &f,
        Expected::Uninitialized,
        "install",
        Some(&f.n),
        "native:DuringWrite:gge-install-state/t0001/attempts/a0000-p0000.bin",
    );
    let old = f.status().unwrap().unwrap();
    crash(
        &f,
        expect_status(&old),
        "recover",
        Some(&f.n),
        "native:DuringWrite:gge-install-state/t0001/attempts/a0000-p0001.bin",
    );
    let next = recover(&f, Some(&f.n)).unwrap();
    f.assert_active(&next, "1.2.3", N);
}
#[test]
fn complete_or_partial_native_claim_record_cut_preserves_unclaimed_identity_and_resumes() {
    let _guard = test_guard();
    for (point, name, unclaimed) in [
        ("DuringWrite", "a0000-p0000.claim.pending.json", true),
        ("AfterFlush", "a0000-p0000.claim.pending.json", true),
        ("AfterMove", "a0000-p0000.claim.json", false),
    ] {
        let f = Fixture::new();
        let cut = format!("native:{point}:gge-install-state/t0001/attempts/{name}");
        crash(&f, Expected::Uninitialized, "install", Some(&f.n), &cut);
        assert_no_live_files(&f);
        let next = recover(&f, Some(&f.n)).unwrap();
        f.assert_active(&next, "1.2.3", N);
        let pool = f.game.join("gge-install-state/t0001/attempts");
        if unclaimed {
            assert_eq!(fs::metadata(pool.join("a0000-p0000.bin")).unwrap().len(), 0);
            assert!(pool.join("a0000-p0000.abandoned.json").exists());
        } else {
            assert!(!pool.join("a0000-p0000.bin").exists());
            assert!(pool.join("a0000-p0000.claim.json").exists());
        }
    }
}
#[test]
fn finalized_pending_replay_and_nonterminal_complete_pending_refuse_unchanged() {
    let _guard = test_guard();
    let f = Fixture::new();
    let installed = f.install();
    for name in [
        "r0001",
        "t0001/intent",
        "t0001/prepared",
        "t0001/published",
        "t0001/verified",
        "t0001/cleaned",
    ] {
        let final_path = f.game.join(format!("gge-install-state/{name}.json"));
        let replay = f
            .game
            .join(format!("gge-install-state/{name}.pending.json"));
        fs::copy(final_path, &replay).unwrap();
        let before = inventory(&f.game, false);
        assert_eq!(f.status(), Err(Error::Integrity));
        assert_eq!(
            f.run(expect_status(&installed), Action::Uninstall),
            Err(Error::Integrity)
        );
        assert_eq!(inventory(&f.game, false), before);
        fs::remove_file(replay).unwrap();
    }
    f.assert_active(&installed, "1.2.3", N);
    let f = Fixture::new();
    crash(
        &f,
        Expected::Uninitialized,
        "install",
        Some(&f.n),
        "native:AfterFlush:gge-install-state/t0001/intent.pending.json",
    );
    let pool = f.game.join("gge-install-state/t0001");
    let full = fs::read(pool.join("intent.pending.json")).unwrap();
    let extra = pool.join("intent.pending-0001.json");
    fs::write(&extra, &full[..full.len() / 2]).unwrap();
    let before = inventory(&f.game, false);
    assert_eq!(f.status(), Err(Error::Integrity));
    assert_eq!(inventory(&f.game, false), before);
    fs::remove_file(extra).unwrap();
    let next = recover(&f, Some(&f.n)).unwrap();
    f.assert_active(&next, "1.2.3", N);
}
#[test]
fn actual_kill_all_prepared_publish_verify_cleanup_commit_boundaries_and_repeat_recovery() {
    let _guard = test_guard();
    for cut in [
        "prepared",
        "publish-dir-0",
        "publish-dir-1",
        "publish-dir-2",
        "publish-dir-3",
        "publish-dir-4",
        "publish-file-0",
        "publish-file-1",
        "published",
        "verified",
        "clean-stage-dir-0",
        "cleaned",
        "pre-commit",
        "receipt-committed",
        "post-commit",
    ] {
        let f = Fixture::new();
        crash(&f, Expected::Uninitialized, "install", Some(&f.n), cut);
        let old = f.status().unwrap().unwrap();
        if matches!(cut, "receipt-committed" | "post-commit") {
            assert_eq!((old.revision, old.pending_revision), (1, None));
        } else {
            assert_eq!((old.revision, old.pending_revision), (0, Some(1)));
            assert_eq!(f.resolve(&old, "gge/bin/a.dll"), Err(Error::Pending));
        }
        let next = recover(&f, None).unwrap();
        assert_eq!((next.revision, next.pending_revision), (1, None));
        f.assert_active(&next, "1.2.3", N);
        let before = inventory(&f.game, false);
        assert_eq!(recover(&f, None).unwrap(), next);
        assert_eq!(inventory(&f.game, false), before);
    }
    for (first, second) in [
        ("prepared", "publish-dir-0"),
        ("prepared", "publish-file-0"),
        ("verified", "clean-stage-dir-0"),
    ] {
        let f = Fixture::new();
        crash(&f, Expected::Uninitialized, "install", Some(&f.n), first);
        let old = f.status().unwrap().unwrap();
        crash(&f, expect_status(&old), "recover", None, second);
        let next = recover(&f, None).unwrap();
        f.assert_active(&next, "1.2.3", N);
    }
}
#[test]
fn actual_kill_pending_prepared_phases_receipt_and_empty_directory_publication() {
    let _guard = test_guard();
    for name in [
        "t0001/prepared",
        "t0001/published",
        "t0001/verified",
        "t0001/cleaned",
        "r0001",
    ] {
        for point in ["AfterCreate", "DuringWrite", "AfterFlush", "BeforeMove"] {
            let f = Fixture::new();
            let cut = if point == "BeforeMove" {
                format!("native:{point}:gge-install-state/{name}.json")
            } else {
                format!("native:{point}:gge-install-state/{name}.pending.json")
            };
            crash(&f, Expected::Uninitialized, "install", Some(&f.n), &cut);
            let old = f.status().unwrap().unwrap();
            assert_eq!((old.revision, old.pending_revision), (0, Some(1)));
            let next = recover(&f, None).unwrap();
            f.assert_active(&next, "1.2.3", N);
        }
    }
    // Two actual process deaths during the same final-record retry, no overwrite or
    // duplicate revision. Partial metadata remains as exact bounded known prefixes.
    let f = Fixture::new();
    crash(
        &f,
        Expected::Uninitialized,
        "install",
        Some(&f.n),
        "native:DuringWrite:gge-install-state/r0001.pending.json",
    );
    let old = f.status().unwrap().unwrap();
    crash(
        &f,
        expect_status(&old),
        "recover",
        None,
        "native:DuringWrite:gge-install-state/r0001.pending-0001.json",
    );
    let next = recover(&f, None).unwrap();
    assert_eq!(next.revision, 1);
    f.assert_active(&next, "1.2.3", N);
    for directory in [
        "gge",
        "gge/generations",
        "gge/generations/g0001",
        "gge/generations/g0001/bin",
        "gge/generations/g0001/config",
    ] {
        for point in ["BeforeMove", "AfterMove"] {
            let f = Fixture::new();
            let cut = format!("native:{point}:{directory}");
            crash(&f, Expected::Uninitialized, "install", Some(&f.n), &cut);
            let next = recover(&f, None).unwrap();
            f.assert_active(&next, "1.2.3", N);
        }
    }
}
#[test]
fn actual_kill_update_retains_old_receipt_and_uninstall_cleanup_restarts_twice() {
    let _guard = test_guard();
    let f = Fixture::new();
    let first = f.install();
    crash(
        &f,
        expect_status(&first),
        "update",
        Some(&f.n1),
        "publish-file-0",
    );
    let pending = f.status().unwrap().unwrap();
    assert_eq!(
        (
            pending.revision,
            pending.active_generation,
            pending.pending_revision
        ),
        (1, Some(1), Some(2))
    );
    assert_eq!(
        fs::read(f.game.join("gge/generations/g0001/bin/a.dll")).unwrap(),
        N[0].1
    );
    assert_eq!(f.resolve(&pending, "gge/bin/a.dll"), Err(Error::Pending));
    let next = recover(&f, None).unwrap();
    f.assert_active(&next, "1.2.4", N1);
    crash(&f, expect_status(&next), "rollback", None, "pre-commit");
    let prior = f.status().unwrap().unwrap();
    assert_eq!((prior.revision, prior.active_generation), (2, Some(2)));
    let rolled = recover(&f, None).unwrap();
    assert_eq!(rolled.active_generation, Some(1));
    f.assert_active(&rolled, "1.2.3", N);
    put(&f.game, "gge/profiles/kept.json", b"profile");
    crash(
        &f,
        expect_status(&rolled),
        "uninstall",
        None,
        "uninstall-file-0",
    );
    let pending = f.status().unwrap().unwrap();
    assert_eq!((pending.revision, pending.pending_revision), (3, Some(4)));
    assert_eq!(f.resolve(&pending, "gge/bin/a.dll"), Err(Error::Pending));
    crash(
        &f,
        expect_status(&pending),
        "recover",
        None,
        "uninstall-file-1",
    );
    let removed = recover(&f, None).unwrap();
    assert_eq!(
        (
            removed.revision,
            removed.active_generation,
            removed.retained_generations
        ),
        (4, None, 0)
    );
    assert_no_payload(&f);
    assert_eq!(
        fs::read(f.game.join("gge/profiles/kept.json")).unwrap(),
        b"profile"
    );
    for cut in [
        "uninstall-dir-0",
        "verified",
        "cleaned",
        "receipt-committed",
    ] {
        let f = Fixture::new();
        let installed = f.install();
        crash(&f, expect_status(&installed), "uninstall", None, cut);
        let next = recover(&f, None).unwrap();
        assert_eq!(
            (
                next.revision,
                next.active_generation,
                next.retained_generations
            ),
            (2, None, 0)
        );
        assert_no_payload(&f);
    }
}
#[test]
fn modified_or_foreign_stage_after_prepared_never_publishes() {
    let _guard = test_guard();
    let f = Fixture::new();
    crash(
        &f,
        Expected::Uninitialized,
        "install",
        Some(&f.n),
        "prepared",
    );
    let staged = f.game.join("gge-install-state/t0001/stage/gge/bin/a.dll");
    let good = fs::read(&staged).unwrap();
    fs::write(&staged, b"modified stage").unwrap();
    let baseline = inventory(&f.game, false);
    assert_eq!(recover(&f, None), Err(Error::Integrity));
    assert_eq!(inventory(&f.game, false), baseline);
    assert_no_live_files(&f);
    fs::write(&staged, good).unwrap();
    let extra = f.game.join("gge-install-state/t0001/stage/gge/foreign.bin");
    fs::write(&extra, b"foreign stage").unwrap();
    let baseline = inventory(&f.game, false);
    assert!(recover(&f, None).is_err());
    assert_eq!(inventory(&f.game, false), baseline);
    assert_no_live_files(&f);
    fs::remove_file(extra).unwrap();
    let new = recover(&f, None).unwrap();
    f.assert_active(&new, "1.2.3", N);
}

#[test]
fn same_bytes_replacement_of_claimed_stage_file_or_directory_refuses() {
    let _guard = test_guard();
    let f = Fixture::new();
    crash(
        &f,
        Expected::Uninitialized,
        "install",
        Some(&f.n),
        "stage-file-0",
    );
    let stage = f.game.join("gge-install-state/t0001/stage/gge/bin/a.dll");
    let actual = fs::read(&stage).unwrap();
    let saved = f.temp.path().join("original claimed file");
    fs::rename(&stage, &saved).unwrap();
    fs::write(&stage, &actual).unwrap();
    let baseline = inventory(&f.game, false);
    assert!(
        recover(&f, Some(&f.n)).is_err(),
        "same signed bytes with foreign file ID adopted"
    );
    assert_eq!(inventory(&f.game, false), baseline);
    assert_no_live_files(&f);
    fs::remove_file(&stage).unwrap();
    fs::rename(&saved, &stage).unwrap();
    let stage_dir = f.game.join("gge-install-state/t0001/stage/gge/config");
    let saved_dir = f.temp.path().join("original claimed dir");
    fs::rename(&stage_dir, &saved_dir).unwrap();
    fs::create_dir(&stage_dir).unwrap();
    let baseline = inventory(&f.game, false);
    assert!(
        recover(&f, Some(&f.n)).is_err(),
        "same-name empty directory with foreign ID adopted"
    );
    assert_eq!(inventory(&f.game, false), baseline);
    assert_no_live_files(&f);
    fs::remove_dir(&stage_dir).unwrap();
    fs::rename(&saved_dir, &stage_dir).unwrap();
    let next = recover(&f, Some(&f.n)).unwrap();
    f.assert_active(&next, "1.2.3", N);
}
#[test]
fn precommit_native_integrity_recheck_and_pinned_sharing_witness() {
    let _guard = test_guard();
    let f = Fixture::new();
    let path = f.game.join("gge/generations/g0001/bin/a.dll");
    let mut changed = false;
    let mut cut = |label: &str| {
        if label == "pre-commit" {
            fs::write(&path, b"external changed bytes").unwrap();
            changed = true;
        }
    };
    let result = engine::run(
        &f.candidate(),
        Expected::Uninitialized,
        Action::Install { package: &f.n },
        Policy::Fixture,
        &mut engine::Hooks {
            cut: Some(&mut cut),
            ..Default::default()
        },
    );
    assert!(changed);
    assert!(result.is_err());
    assert!(!f.game.join("gge-install-state/r0001.json").exists());
    assert_eq!(fs::read(&path).unwrap(), b"external changed bytes");
    let before = inventory(&f.game, false);
    assert!(recover(&f, None).is_err());
    assert_eq!(inventory(&f.game, false), before);
    // Restore only the fixture's own intentionally modified data, retaining identity,
    // then actual no-write handle sharing prevents an edit during receipt append.
    fs::write(&path, N[0].1).unwrap();
    let old = f.status().unwrap().unwrap();
    let mut attempted = false;
    let mut cut = |label: &str| {
        if label == "commit-pinned" {
            attempted = true;
            assert!(
                fs::OpenOptions::new().write(true).open(&path).is_err(),
                "held live file allowed competing write"
            );
        }
    };
    let next = committed(
        engine::run(
            &f.candidate(),
            expect_status(&old),
            Action::Recover { package: None },
            Policy::Fixture,
            &mut engine::Hooks {
                cut: Some(&mut cut),
                ..Default::default()
            },
        )
        .unwrap(),
    );
    assert!(attempted);
    f.assert_active(&next, "1.2.3", N);
}
#[test]
fn transaction_running_child() {
    if std::env::var_os("GGE_P032_RUNNING_CHILD").is_some() {
        loop {
            std::thread::sleep(Duration::from_secs(30));
        }
    }
}
#[test]
fn actual_running_name_snapshot_refuses_transaction_without_writes() {
    let _guard = test_guard();
    let f = Fixture::new();
    let dir = f.temp.path().join("owned named process");
    fs::create_dir(&dir).unwrap();
    let exe = dir.join("GTA5.exe");
    fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let mut child = ChildGuard(
        Command::new(&exe)
            .args([
                "--exact",
                "transaction::tests::transaction_running_child",
                "--nocapture",
            ])
            .env("GGE_P032_RUNNING_CHILD", "1")
            .spawn()
            .unwrap(),
    );
    let until = Instant::now() + Duration::from_secs(10);
    while game_process_state() != ProcessState::Running {
        assert!(child.0.try_wait().unwrap().is_none());
        assert!(Instant::now() < until, "actual running fixture absent");
        std::thread::sleep(Duration::from_millis(50));
    }
    let old = inventory(&f.game, false);
    let result = f.run(Expected::Uninitialized, Action::Install { package: &f.n });
    assert!(
        matches!(result,Err(Error::AuthorizationRefused(ref blockers)) if blockers.contains(&Blocker::RunningGame))
    );
    assert_eq!(inventory(&f.game, false), old);
    child.0.kill().unwrap();
    let _ = child.0.wait();
    f.check();
}

#[test]
fn actual_process_start_at_precommit_refuses_receipt_then_recovery() {
    let _guard = test_guard();
    let f = Fixture::new();
    let dir = f.temp.path().join("owned late named process");
    fs::create_dir(&dir).unwrap();
    let exe = dir.join("GTA5.exe");
    fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let mut child = None;
    let mut cut = |label: &str| {
        if label == "pre-commit" {
            let c = ChildGuard(
                Command::new(&exe)
                    .args([
                        "--exact",
                        "transaction::tests::transaction_running_child",
                        "--nocapture",
                    ])
                    .env("GGE_P032_RUNNING_CHILD", "1")
                    .spawn()
                    .unwrap(),
            );
            let until = Instant::now() + Duration::from_secs(10);
            while game_process_state() != ProcessState::Running {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(50));
            }
            child = Some(c);
        }
    };
    let outcome = engine::run(
        &f.candidate(),
        Expected::Uninitialized,
        Action::Install { package: &f.n },
        Policy::Fixture,
        &mut engine::Hooks {
            cut: Some(&mut cut),
            ..Default::default()
        },
    );
    assert_eq!(outcome, Err(Error::ProcessUnavailable));
    assert!(child.is_some());
    assert!(!f.game.join("gge-install-state/r0001.json").exists());
    drop(child);
    let until = Instant::now() + Duration::from_secs(10);
    while game_process_state() != ProcessState::ClearSnapshot {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(50));
    }
    let next = recover(&f, None).unwrap();
    f.assert_active(&next, "1.2.3", N);
}

#[test]
fn precommit_owner_edit_or_equal_byte_replacement_never_commits() {
    let _guard = test_guard();
    for equal_bytes in [false, true] {
        let f = Fixture::new();
        let path = f.game.join("gge-install-state/identity.json");
        let saved = f.temp.path().join("original identity");
        let mut original = Vec::new();
        let mut cut = |label: &str| {
            if label == "pre-commit" {
                original = fs::read(&path).unwrap();
                if equal_bytes {
                    fs::rename(&path, &saved).unwrap();
                    fs::write(&path, &original).unwrap();
                } else {
                    fs::write(&path, b"corrupt owner").unwrap();
                }
            }
        };
        let result = engine::run(
            &f.candidate(),
            Expected::Uninitialized,
            Action::Install { package: &f.n },
            Policy::Fixture,
            &mut engine::Hooks {
                cut: Some(&mut cut),
                ..Default::default()
            },
        );
        assert_eq!(result, Err(Error::Integrity));
        assert!(!f.game.join("gge-install-state/r0001.json").exists());
        if equal_bytes {
            assert_eq!(fs::read(&path).unwrap(), original);
            fs::remove_file(&path).unwrap();
            fs::rename(saved, &path).unwrap();
        } else {
            assert_eq!(fs::read(&path).unwrap(), b"corrupt owner");
            fs::write(&path, original).unwrap();
        }
        let next = recover(&f, None).unwrap();
        f.assert_active(&next, "1.2.3", N);
    }
}

#[test]
fn interrupted_repair_exact_signed_source_and_modified_active_refusal() {
    let _guard = test_guard();
    let f = Fixture::new();
    crash(
        &f,
        Expected::Uninitialized,
        "install",
        Some(&f.n),
        "stage-file-0",
    );
    let pending = f.status().unwrap().unwrap();
    let before = inventory(&f.game, false);
    assert_eq!(recover(&f, Some(&f.alternate)), Err(Error::VersionConflict));
    assert_eq!(f.status().unwrap().unwrap(), pending);
    assert_eq!(inventory(&f.game, false), before);
    let first = recover(&f, Some(&f.n)).unwrap();
    let second = committed(
        f.run(expect_status(&first), Action::Update { package: &f.n1 })
            .unwrap(),
    );
    let file = f.game.join("gge/generations/g0002/bin/a.dll");
    let original = fs::read(&file).unwrap();
    fs::write(&file, b"modified active").unwrap();
    let before = inventory(&f.game, false);
    assert_eq!(
        f.run(expect_status(&second), Action::Repair { package: &f.n1 }),
        Err(Error::Integrity)
    );
    assert_eq!(inventory(&f.game, false), before);
    fs::write(&file, original).unwrap();
    let missing = f.game.join("gge/generations/g0002/shaders");
    fs::remove_file(missing.join("new.bin")).unwrap();
    fs::remove_dir(&missing).unwrap();
    crash(
        &f,
        expect_status(&second),
        "repair",
        Some(&f.n1),
        "prepared",
    );
    let old = f.status().unwrap().unwrap();
    assert_eq!(
        (old.revision, old.active_generation, old.pending_revision),
        (2, Some(2), Some(3))
    );
    let repaired = recover(&f, None).unwrap();
    assert_eq!(
        (repaired.revision, repaired.active_generation),
        (3, Some(3))
    );
    assert!(!missing.exists());
    f.assert_active(&repaired, "1.2.4", N1);
    assert_no_payload_after_uninstall(&f, &repaired);
}
