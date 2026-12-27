//! Windows-only real temporary-file/registry fixtures. This module is never compiled
//! into the production library. The synthetic PE has resource data, not game code.
use super::*;
use crate::discovery::{self, manual_candidate};
use crate::native::tests::{fixture_pe, fixture_tempdir};
use crate::package::fixture as signed;
use sha2::{Digest, Sha256 as Hash};
use std::collections::BTreeMap;
use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, REG_CREATED_NEW_KEY};

pub(crate) static FIXTURE_LOCK: Mutex<()> = Mutex::new(());
const FILES: [(&str, &[u8]); 2] = [
    ("gge/config/base.json", b"{}"),
    ("gge/shaders/a.bin", b"fixture payload"),
];

// Only the unique temp HKCU fixture key is created/deleted. The actual shared discovery
// reader performs bounded REG_SZ reads, identical to the fixed product registry sources.
struct RegistryFixture {
    key: String,
    handle: RegKey,
}
impl RegistryFixture {
    fn new(temp: &Path) -> Self {
        let key = format!(
            "Software\\GGE_P031Fixture_{}_{}",
            std::process::id(),
            temp.file_name().unwrap().to_string_lossy()
        );
        let (handle, disposition) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(&key)
            .unwrap();
        assert_eq!(disposition, REG_CREATED_NEW_KEY);
        Self { key, handle }
    }
    fn set_path(&self, name: &str, path: &Path) {
        self.handle
            .set_value(name, &path.to_str().unwrap())
            .unwrap();
    }
}
impl Drop for RegistryFixture {
    fn drop(&mut self) {
        // Unique owned leaf only; no parent/product registry mutation.
        RegKey::predef(HKEY_CURRENT_USER)
            .delete_subkey_all(&self.key)
            .expect("remove isolated fixture key");
    }
}
fn put(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}
fn game(root: &Path) {
    put(
        root,
        LEGACY_EXE,
        &fixture_pe(LEGACY_EXE, "GGE P03.1 Fixture", [1, 2, 3, 4]),
    );
    for &path in EXPECTED {
        put(root, path, b"synthetic data presence");
    }
}
fn package(root: &Path) {
    let (manifest, sig) = signed::signed_manifest(&FILES);
    put(root, package::MANIFEST_FILE, &manifest);
    put(root, package::SIGNATURE_FILE, &sig);
    for &(path, bytes) in &FILES {
        put(root, path, bytes);
    }
}
// Check the complete fixture content/tree, including unrelated markers. Do not follow
// a junction/symlink during the snapshot; separate foreign target trees are hashed too.
fn inventory(root: &Path) -> BTreeMap<PathBuf, (u8, [u8; 32])> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, (u8, [u8; 32])>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            use std::os::windows::fs::MetadataExt;
            let meta = fs::symlink_metadata(&path).unwrap();
            let rel = path.strip_prefix(base).unwrap().to_owned();
            if meta.file_attributes() & 0x400 != 0 {
                out.insert(rel, (2, [0; 32]));
            } else if meta.is_dir() {
                out.insert(rel, (1, [0; 32]));
                walk(base, &path, out);
            } else {
                out.insert(rel, (0, Hash::digest(fs::read(&path).unwrap()).into()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

// Exact shared production orchestration, with the separate compile-time fixture policy.
fn fixture_preflight(candidate: &Candidate, package_path: &Path, reserve: u64) -> Inspection {
    inspect_with(
        candidate,
        Some(package_path),
        InspectPolicy::Fixture { reserve },
    )
}

fn assert_unchanged(root: &Path, before: &BTreeMap<PathBuf, (u8, [u8; 32])>) {
    assert_eq!(&inventory(root), before);
}
fn fixture_candidate(root: &Path, game_dir: &Path) -> Candidate {
    let registry = RegistryFixture::new(root);
    registry.set_path("InstallFolder", game_dir);
    let report = discovery::fixture::discover(&registry.key, &root.join("unused-epic"));
    assert_eq!(report.candidates().len(), 1);
    // Candidate owns its identity/path, not the manifest/registry handle; rediscover
    // is explicit. No operation can alter the registry or game root.
    let mut candidates = report.into_candidates();
    candidates.pop().unwrap()
}

#[test]
fn actual_three_sources_signed_package_and_manual_fallback() {
    let _guard = FIXTURE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = fixture_tempdir();
    let root = temp.path();
    let steam = root.join("Steam root");
    let lib = root.join("Steam library");
    let steam_game = lib.join(r"steamapps\common\Fixture Game");
    let epic_game = root.join("Epic fixture");
    let rock_game = root.join("Rockstar fixture");
    for g in [&steam_game, &epic_game, &rock_game] {
        game(g);
    }
    let lib_vdf = format!(
        r#""libraryfolders" {{ "1" {{ "path" "{}" "apps" {{ "900001" "1" }} }} }}"#,
        root.join("steam LIBRARY")
            .to_str()
            .unwrap()
            .replace('\\', "\\\\")
    );
    put(&steam, "steamapps/libraryfolders.vdf", lib_vdf.as_bytes());
    put(
        &lib,
        "steamapps/appmanifest_900001.acf",
        br#""AppState" { "appid" "900001" "StateFlags" "4" "installdir" "fixture GAME" }"#,
    );
    let epic = root.join("Manifests");
    put(&epic,"fixture.item",serde_json::to_string(&serde_json::json!({"InstallLocation":root.join("epic FIXTURE").to_str().unwrap(),"bIsIncompleteInstall":false,"CatalogNamespace":"gge.fixture","CatalogItemId":"legacy","AppName":"fixture_app","LaunchExecutable":"no command used"})).unwrap().as_bytes());
    put(&epic,"unrelated.item",serde_json::to_string(&serde_json::json!({"InstallLocation":root.join("do not read").to_str().unwrap(),"bIsIncompleteInstall":false,"CatalogNamespace":"unrelated","CatalogItemId":"other","AppName":"else","LaunchExecutable":"cmd.exe"})).unwrap().as_bytes());
    let pack = root.join("package");
    package(&pack);
    let registry = RegistryFixture::new(root);
    registry.set_path("SteamPath", &root.join("steam ROOT"));
    registry.set_path("InstallFolder", &root.join("rockstar FIXTURE"));
    // Ordinary source casing can be resolved only by the discovery hint API;
    // the actual selected root and all payload/target paths remain strict.
    assert!(NativeRoot::open(&root.join("steam ROOT")).is_err());
    let enhanced_meta = root.join("Enhanced hints");
    put(&enhanced_meta,"hint.item",serde_json::to_string(&serde_json::json!({"InstallLocation":root.join("epic FIXTURE").to_str().unwrap(),"bIsIncompleteInstall":false,"CatalogNamespace":"unverified","CatalogItemId":"unknown","AppName":"unknown_app","LaunchExecutable":"GTA5_Enhanced.exe"})).unwrap().as_bytes());
    let before = inventory(root);
    let discovered = discovery::fixture::discover(&registry.key, &epic);
    assert!(discovered.issues().is_empty(), "{:?}", discovered.issues());
    assert_eq!(discovered.candidates().len(), 3);
    for (source, path) in [
        (CandidateSource::FixtureSteam, &steam_game),
        (CandidateSource::FixtureEpic, &epic_game),
        (CandidateSource::FixtureRockstar, &rock_game),
    ] {
        let candidate = discovered
            .candidates()
            .iter()
            .find(|c| c.sources() == [source])
            .unwrap();
        assert_eq!(candidate.local_path(), path);
        let actual = fixture_preflight(candidate, &pack, MIN_FREE_RESERVE);
        assert!(!actual.refused(), "{actual:?}");
        assert_eq!(actual.build, Some(GameBuild([1, 2, 3, 4])));
        assert_eq!(actual.package, PackageStatus::Verified);
        assert_eq!(actual.source_hints, [source]);
        assert_eq!(
            actual.fixture_plan().unwrap().decisions(),
            [preflight::Decision::New, preflight::Decision::New]
        );
        let production = preflight_selected(candidate, Some(&pack));
        assert!(production.refused());
        assert_eq!(production.source_hints, [source]);
        assert!(production.fixture_plan().is_none());
        assert!(production.blockers.contains(&Blocker::NoReviewedAdapter));
        assert!(production.blockers.contains(&Blocker::OwnershipUnavailable));
        assert_eq!(
            production.package,
            PackageStatus::Refused(PackageError::NoTrustedKey)
        );
    }
    // A name hint for possible Enhanced remains a separate refusal even when
    // the selected native binary is Legacy-shaped. No commercial ID or edition proof.
    let enhanced = discovery::fixture::discover_epic_hint(&enhanced_meta);
    assert!(enhanced.issues().is_empty());
    assert_eq!(enhanced.candidates().len(), 1);
    let hinted = &enhanced.candidates()[0];
    assert_eq!(hinted.local_path(), &epic_game);
    let contradiction = preflight_selected(hinted, Some(&pack));
    assert_eq!(
        contradiction.source_hints,
        [CandidateSource::EpicEnhancedExecutableNameHint]
    );
    assert_eq!(
        contradiction.edition_hint,
        EditionHint::EnhancedSourceOrFile
    );
    assert!(
        contradiction
            .blockers
            .contains(&Blocker::EnhancedUnsupported)
    );
    assert!(
        contradiction
            .files
            .iter()
            .any(|f| f.fixed_name == LEGACY_EXE && f.state == ObservedState::Present)
    );
    assert!(contradiction.refused());
    let manual = manual_candidate(&steam_game).unwrap();
    assert_eq!(manual.sources(), [CandidateSource::Manual]);
    let refused = fixture_preflight(&manual, &pack, MIN_FREE_RESERVE);
    assert!(refused.blockers.contains(&Blocker::StorefrontUnverified));
    assert!(refused.fixture_plan().is_none());
    assert_unchanged(root, &before);
}

#[test]
fn selected_real_file_refusals_never_modify_foreign_or_package_data() {
    let _guard = FIXTURE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = fixture_tempdir();
    let root = temp.path();
    let g = root.join("game");
    game(&g);
    let pack = root.join("package");
    package(&pack);
    let c = fixture_candidate(root, &g);
    let verify = |why| {
        let before = inventory(root);
        let r = fixture_preflight(&c, &pack, MIN_FREE_RESERVE);
        assert!(r.refused() && r.fixture_plan().is_none());
        assert!(r.blockers.contains(&why), "{why:?}: {r:?}");
        assert_unchanged(root, &before);
        r
    };
    put(
        &g,
        LEGACY_EXE,
        &fixture_pe(LEGACY_EXE, "Different Product", [9, 9, 9, 9]),
    );
    verify(Blocker::EditionUnverified);
    verify(Blocker::BuildUnverified);
    put(
        &g,
        LEGACY_EXE,
        &fixture_pe(LEGACY_EXE, "GGE P03.1 Fixture", [1, 2, 3, 4]),
    );
    put(
        &g,
        ENHANCED_EXE,
        &fixture_pe(ENHANCED_EXE, "Enhanced Fixture", [1, 2, 3, 4]),
    );
    assert_eq!(
        verify(Blocker::EnhancedUnsupported)
            .graphics_conflicts()
            .state,
        ConflictState::Unknown
    );
    fs::remove_file(g.join(ENHANCED_EXE)).unwrap();
    fs::remove_file(g.join(EXPECTED[0])).unwrap();
    assert_eq!(
        verify(Blocker::ExpectedFileMissing)
            .graphics_conflicts()
            .state,
        ConflictState::Unknown
    );
    put(&g, EXPECTED[0], b"synthetic data presence");
    // Selected production observation uses exactly the same fixed-name
    // catalogue, but never claims game compatibility/transaction authority.
    let clean_before = inventory(root);
    let clean_report = preflight_selected(&c, None);
    assert!(clean_report.refused());
    let clean = clean_report.graphics_conflicts();
    assert_eq!(clean.state, ConflictState::NoKnownMarkersObserved);
    assert_eq!(
        clean.counts,
        ConflictCounts {
            present: 0,
            missing: 11,
            unknown: 0
        }
    );
    assert!(clean.legacy_shape_complete);
    assert_unchanged(root, &clean_before);
    for (name, bytes) in [
        ("dxgi.dll", b"foreign proxy".as_slice()),
        ("enblocal.ini", b"foreign name"),
        ("ScriptHookV.dll", b"other loader"),
    ] {
        put(&g, name, bytes);
    }
    fs::create_dir(g.join("reshade-shaders")).unwrap();
    let marked = verify(Blocker::ForeignGraphicsMarker).graphics_conflicts();
    assert_eq!(marked.state, ConflictState::MarkersObserved);
    assert_eq!(
        marked.counts,
        ConflictCounts {
            present: 4,
            missing: 7,
            unknown: 0
        }
    );
    assert!(
        marked
            .groups
            .iter()
            .all(|group| group.counts.present == 1 && group.counts.unknown == 0)
    );
    for name in ["dxgi.dll", "enblocal.ini", "ScriptHookV.dll"] {
        fs::remove_file(g.join(name)).unwrap();
    }
    fs::remove_dir(g.join("reshade-shaders")).unwrap();
    // The exact case alias, actual empty file and actual locked file are
    // all unknown evidence, not absent or positive vendor attribution.
    put(&g, "DXGI.dll", b"case alias marker");
    put(&g, "ReShade.ini", b"");
    put(&g, "enbseries.ini", b"locked fixture");
    let before = inventory(root);
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(g.join("enbseries.ini"))
        .unwrap();
    let r = fixture_preflight(&c, &pack, MIN_FREE_RESERVE);
    for blocker in [
        Blocker::ForeignGraphicsMarker,
        Blocker::UnsafePath,
        Blocker::InvalidFile,
        Blocker::Locked,
    ] {
        assert!(r.blockers.contains(&blocker));
    }
    let uncertain = r.graphics_conflicts();
    assert_eq!(uncertain.state, ConflictState::Unknown);
    assert_eq!(
        uncertain.counts,
        ConflictCounts {
            present: 0,
            missing: 8,
            unknown: 3
        }
    );
    for (name, state) in [
        ("dxgi.dll", ObservedState::LinkOrAlias),
        ("ReShade.ini", ObservedState::Invalid),
        ("enbseries.ini", ObservedState::Locked),
    ] {
        assert_eq!(
            uncertain
                .rows
                .iter()
                .find(|row| row.fixed_name == name)
                .unwrap()
                .state,
            state
        );
    }
    drop(lock);
    assert_unchanged(root, &before);
    for name in ["DXGI.dll", "ReShade.ini", "enbseries.ini"] {
        fs::remove_file(g.join(name)).unwrap();
    }
    put(&g, "gge/foreign.bin", b"unowned sibling");
    let unowned = verify(Blocker::TargetCollision).graphics_conflicts();
    assert_eq!(unowned.state, ConflictState::Unknown);
    assert_eq!(unowned.gge_namespace, ObservedState::Present);
    assert_eq!(
        unowned.counts,
        ConflictCounts {
            present: 0,
            missing: 11,
            unknown: 0
        }
    );
    fs::remove_dir_all(g.join("gge")).unwrap();
    // Case alias on a real ordinary case-insensitive directory is a refusal.
    fs::rename(g.join(LEGACY_EXE), g.join("rename-temp.exe")).unwrap();
    fs::rename(g.join("rename-temp.exe"), g.join("gta5.exe")).unwrap();
    verify(Blocker::UnsafePath);
    fs::rename(g.join("gta5.exe"), g.join("rename-temp.exe")).unwrap();
    fs::rename(g.join("rename-temp.exe"), g.join(LEGACY_EXE)).unwrap();
    let foreign = root.join("foreign.bin");
    fs::write(&foreign, b"foreign unchanged").unwrap();
    fs::remove_file(g.join(EXPECTED[1])).unwrap();
    fs::hard_link(&foreign, g.join(EXPECTED[1])).unwrap();
    verify(Blocker::UnsafePath);
    fs::remove_file(g.join(EXPECTED[1])).unwrap();
    put(&g, EXPECTED[1], b"synthetic data presence");
    // A real junction in an expected parent must be rejected before following its
    // foreign target. The junction is made only in this test-owned temporary tree.
    let outside = root.join("Outside");
    put(&outside, "update.rpf", b"foreign update sentinel");
    fs::remove_dir_all(g.join("update")).unwrap();
    let linked = Command::new("cmd")
        .current_dir(root)
        .args(["/d", "/c", "mklink", "/J", "game\\update", "Outside"])
        .output()
        .unwrap();
    assert!(linked.status.success(), "junction fixture creation failed");
    verify(Blocker::UnsafePath);
    fs::remove_dir(g.join("update")).unwrap();
    put(&g, EXPECTED[0], b"synthetic data presence");
    let before = inventory(root);
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(g.join(EXPECTED[0]))
        .unwrap();
    let r = fixture_preflight(&c, &pack, MIN_FREE_RESERVE);
    assert!(r.blockers.contains(&Blocker::Locked), "{r:?}");
    drop(lock);
    assert_unchanged(root, &before);
    let before = inventory(root);
    let r = fixture_preflight(&c, &pack, u64::MAX);
    assert!(r.blockers.contains(&Blocker::InsufficientSpace), "{r:?}");
    assert_unchanged(root, &before);
    // Actual package signature and payload hash failures independently refuse.
    let mut signature = fs::read(pack.join(package::SIGNATURE_FILE)).unwrap();
    signature[0] ^= 1;
    put(&pack, package::SIGNATURE_FILE, &signature);
    let before = inventory(root);
    let r = fixture_preflight(&c, &pack, MIN_FREE_RESERVE);
    assert_eq!(
        r.package,
        PackageStatus::Refused(PackageError::InvalidSignature)
    );
    assert!(r.refused());
    assert_unchanged(root, &before);
    package(&pack);
    put(&pack, FILES[1].0, b"damaged payload");
    let before = inventory(root);
    let r = fixture_preflight(&c, &pack, MIN_FREE_RESERVE);
    assert_eq!(
        r.package,
        PackageStatus::Refused(PackageError::PayloadDigestMismatch)
    );
    assert!(r.refused());
    assert_unchanged(root, &before);
    // The discover-time root identity cannot be retargeted to a new directory at
    // the same name between user selection and preflight.
    fs::rename(&g, root.join("Held game")).unwrap();
    game(&g);
    let before = inventory(root);
    let r = fixture_preflight(&c, &pack, MIN_FREE_RESERVE);
    assert!(r.blockers.contains(&Blocker::RootUnavailable));
    assert!(r.fixture_plan().is_none());
    let replaced = r.graphics_conflicts();
    assert_eq!(replaced.state, ConflictState::Unknown);
    assert_eq!(
        replaced.counts,
        ConflictCounts {
            present: 0,
            missing: 0,
            unknown: 11
        }
    );
    assert!(
        replaced
            .rows
            .iter()
            .all(|row| row.state == ObservedState::Unavailable)
    );
    assert_unchanged(root, &before);
}

struct ProcessGuard(Child);
impl Drop for ProcessGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[test]
fn running_fixture_child() {
    if std::env::var_os("GGE_P031_RUNNING_CHILD").is_some() {
        std::thread::sleep(Duration::from_secs(30));
    }
}
#[test]
fn actual_name_snapshot_refuses_running_fixture_process() {
    let _guard = FIXTURE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = fixture_tempdir();
    let root = temp.path();
    let g = root.join("game");
    game(&g);
    let pack = root.join("package");
    package(&pack);
    let c = fixture_candidate(root, &g);
    let child_path = root.join("process").join(LEGACY_EXE);
    fs::create_dir_all(child_path.parent().unwrap()).unwrap();
    fs::copy(std::env::current_exe().unwrap(), &child_path).unwrap();
    let before = inventory(root);
    let child = ProcessGuard(
        Command::new(&child_path)
            .args(["--exact", "inspect::tests::running_fixture_child"])
            .env("GGE_P031_RUNNING_CHILD", "1")
            .spawn()
            .unwrap(),
    );
    let start = Instant::now();
    while game_process_state() != ProcessState::Running && start.elapsed() < Duration::from_secs(5)
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    let r = fixture_preflight(&c, &pack, MIN_FREE_RESERVE);
    assert!(r.blockers.contains(&Blocker::RunningGame), "{r:?}");
    assert!(r.fixture_plan().is_none());
    drop(child);
    assert_unchanged(root, &before);
}
