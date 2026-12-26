//! Read-only hosted UIA fixture observer. Never initializes or changes a store.
//! The caller first proves the fixed application root absent and launches only
//! the owned Manager; the expected owner ID is read from that fixture's receipt.
#[cfg(windows)]
#[path = "preset_ui_inspect_support/native.rs"]
mod native;
#[cfg(any(windows, test))]
use gge_presets::catalog::Catalog;
#[cfg(any(windows, test))]
use serde::Serialize;

#[cfg(any(windows, test))]
#[derive(Debug, Serialize)]
struct ProfileView {
    id: String,
    name: String,
    builtin: bool,
    schema_version: u32,
    original_json: String,
    current_json: String,
}

#[cfg(any(windows, test))]
#[derive(Debug, Serialize)]
struct View {
    schema_version: u32,
    store_id: String,
    revision: u16,
    active_profile: String,
    profiles: Vec<ProfileView>,
    #[cfg(windows)]
    files: Vec<native::FileObservation>,
}

#[cfg(any(windows, test))]
const MAX_FIXTURE_REVISION: u16 = 16;
#[cfg(any(windows, test))]
const MAX_FIXTURE_PROFILES: usize = 7;

#[cfg(any(windows, test))]
fn projection(catalog: &Catalog, store_id: String, revision: u16) -> Result<View, &'static str> {
    if revision == 0 || revision > MAX_FIXTURE_REVISION {
        return Err("not a bounded UIA fixture revision");
    }
    let profiles = catalog.profiles();
    if profiles.len() > MAX_FIXTURE_PROFILES {
        return Err("not a bounded UIA fixture catalogue");
    }
    let canonical = |preset: &gge_presets::Preset| {
        String::from_utf8(preset.to_json().map_err(|_| "invalid preset bytes")?)
            .map_err(|_| "invalid UTF-8")
    };
    let profiles = profiles
        .into_iter()
        .map(|p| {
            Ok(ProfileView {
                id: p.id.as_token(),
                name: p.current.name().into(),
                builtin: matches!(p.id, gge_presets::catalog::ProfileId::Builtin(_)),
                schema_version: p.current.schema_version(),
                original_json: canonical(p.original)?,
                current_json: canonical(p.current)?,
            })
        })
        .collect::<Result<Vec<_>, &'static str>>()?;
    Ok(View {
        schema_version: 1,
        store_id,
        revision,
        active_profile: catalog.active().as_token(),
        profiles,
        #[cfg(windows)]
        files: Vec::new(),
    })
}

#[cfg(windows)]
fn inspect_existing(root: &std::path::Path, expected: &str) -> Result<View, &'static str> {
    use gge_presets::storage::{CatalogState, Store};
    use std::fmt::Write as _;
    if expected.len() != 32
        || !expected
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || !root.is_absolute()
    {
        return Err("invalid absolute fixture location or identity");
    }
    // Existing-only reopen validates owner and contiguous canonical record history.
    // No create, save, rollback, recovery write, export destination or runtime API.
    let store = Store::reopen_managed_in_app_data(root).map_err(|_| "existing fixture refused")?;
    let mut id = String::with_capacity(32);
    for b in store.identity().as_bytes() {
        write!(id, "{b:02x}").map_err(|_| "identity formatting failed")?;
    }
    if id != expected {
        return Err("fixture owner changed");
    }
    let snapshot = store
        .catalog_snapshot()
        .map_err(|_| "fixture history refused")?;
    let CatalogState::Catalog(catalog) = snapshot.state else {
        return Err("expected exact catalogue record");
    };
    let revision = snapshot.version.revision();
    let mut view = projection(&catalog, id, revision)?;
    view.files = native::observe_files(&root.join(gge_presets::storage::MANAGER_APP_ID), revision)?;
    if store
        .catalog_snapshot()
        .map_err(|_| "fixture history changed")?
        .version
        != snapshot.version
    {
        return Err("fixture history changed during native observation");
    }
    Ok(view)
}

#[cfg(windows)]
fn run() -> Result<(), &'static str> {
    use std::io::Write as _;
    if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
        || std::env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
    {
        return Err("hosted-only fixture observer");
    }
    let mut args = std::env::args().skip(1);
    let expected = args.next().ok_or("expected exact fixture store ID")?;
    if args.next().is_some() {
        return Err("unexpected arguments");
    }
    let root = std::path::PathBuf::from(
        std::env::var_os("LOCALAPPDATA").ok_or("missing hosted local app data")?,
    );
    let view = inspect_existing(&root, &expected)?;
    let bytes = serde_json::to_vec(&view).map_err(|_| "fixture observation encoding failed")?;
    if bytes.len() > 256 * 1024 {
        return Err("fixture observation exceeds bound");
    }
    let mut output = std::io::stdout().lock();
    output
        .write_all(&bytes)
        .and_then(|_| output.write_all(b"\n"))
        .and_then(|_| output.flush())
        .map_err(|_| "fixture observation output failed")
}

#[cfg(not(windows))]
fn run() -> Result<(), &'static str> {
    Err("Windows hosted fixture observer only")
}

fn main() {
    if let Err(message) = run() {
        eprintln!("{message}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gge_presets::{BuiltinProfile, Preset};
    #[test]
    fn exact_current_original_and_identity_are_distinct() {
        let mut catalog = Catalog::default_verified().unwrap();
        let id = catalog.create("UIA Alpha").unwrap();
        catalog.select(id).unwrap();
        catalog.rename(id, "UIA Renamed").unwrap();
        let view = projection(&catalog, "fixture-owner".into(), 4).unwrap();
        assert_eq!(view.revision, 4);
        assert_eq!(view.store_id, "fixture-owner");
        assert_eq!(view.active_profile, id.as_token());
        assert_eq!(view.profiles.len(), 4);
        let row = view.profiles.last().unwrap();
        assert!(!row.builtin);
        assert_eq!(row.name, "UIA Renamed");
        assert_eq!(row.schema_version, 2);
        let expected = Preset::builtin(BuiltinProfile::Natural).unwrap();
        assert_eq!(
            row.original_json.as_bytes(),
            expected.with_name("UIA Alpha").unwrap().to_json().unwrap()
        );
        assert_eq!(
            row.current_json.as_bytes(),
            expected
                .with_name("UIA Renamed")
                .unwrap()
                .to_json()
                .unwrap()
        );
        assert!(projection(&catalog, "fixture-owner".into(), 0).is_err());
        assert!(projection(&catalog, "fixture-owner".into(), MAX_FIXTURE_REVISION + 1).is_err());
        for i in 0..4 {
            catalog.create(&format!("extra-{i}")).unwrap();
        }
        assert!(projection(&catalog, "fixture-owner".into(), 5).is_err());
    }
    #[test]
    fn exact_script_intent_sequence_matches_catalogue_semantics() {
        let mut catalog = Catalog::default_verified().unwrap();
        let natural = String::from_utf8(catalog.active_preset().to_json().unwrap()).unwrap();
        let alpha = catalog.create("UIA Alpha").unwrap();
        assert_eq!(
            catalog.active(),
            gge_presets::catalog::ProfileId::Builtin(BuiltinProfile::Natural)
        );
        catalog.select(alpha).unwrap();
        catalog.rename(alpha, "UIA Renamed").unwrap();
        let original = natural.replace(
            "\"preset_name\":\"Natural\"",
            "\"preset_name\":\"UIA Alpha\"",
        );
        let renamed = original.replace(
            "\"preset_name\":\"UIA Alpha\"",
            "\"preset_name\":\"UIA Renamed\"",
        );
        let changed = renamed
            .replace(
                "\"target_extra_gpu_ms\":1.5",
                "\"target_extra_gpu_ms\":1.25",
            )
            .replace("\"intensity\":0.0", "\"intensity\":0.25");
        assert_ne!(changed, renamed);
        assert!(Preset::from_json(b"{").is_err());
        catalog
            .save(alpha, &Preset::from_json(changed.as_bytes()).unwrap())
            .unwrap();
        let row = projection(&catalog, "fixture-owner".into(), 5)
            .unwrap()
            .profiles
            .pop()
            .unwrap();
        assert_eq!(row.original_json, original);
        assert_eq!(row.current_json, changed);
        let saved = catalog.clone();
        catalog
            .reset_effect(alpha, gge_presets::EffectId::G02)
            .unwrap();
        assert_eq!(
            catalog.export(alpha).unwrap(),
            changed
                .replace("\"intensity\":0.25", "\"intensity\":0.0")
                .as_bytes()
        );
        catalog.reset(alpha).unwrap();
        assert_eq!(catalog.export(alpha).unwrap(), renamed.as_bytes());
        let dup = catalog.duplicate(alpha, "UIA Duplicate").unwrap();
        assert_ne!(dup, alpha);
        assert_eq!(catalog.active(), alpha);
        catalog.select(dup).unwrap();
        let legacy = br#"{"schema_version":1,"preset_name":"UIA Imported","look":"natural","master_enabled":false,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}"#;
        let imported = catalog.import(legacy).unwrap();
        assert_eq!(catalog.active(), dup);
        assert_eq!(catalog.export(imported).unwrap(), legacy);
        catalog.select(imported).unwrap();
        catalog.migrate(imported).unwrap();
        let migrated = catalog.profile(imported).unwrap();
        assert_eq!(migrated.original.to_json().unwrap(), legacy);
        assert_eq!(
            migrated.current.to_json().unwrap(),
            natural
                .replace(
                    "\"preset_name\":\"Natural\"",
                    "\"preset_name\":\"UIA Imported\""
                )
                .as_bytes()
        );
        assert_eq!(saved.active(), alpha);
        assert_eq!(saved.profiles().len(), 4);
        assert_eq!(saved.export(alpha).unwrap(), changed.as_bytes());
    }
    #[cfg(windows)]
    #[test]
    fn native_existing_only_observer_preserves_actual_owned_bytes() {
        use gge_presets::storage::{MANAGER_APP_ID, Store};
        use std::{collections::BTreeMap, fmt::Write as _, fs, path::Path};
        fn inventory(root: &Path) -> BTreeMap<String, Vec<u8>> {
            fn walk(base: &Path, current: &Path, entries: &mut BTreeMap<String, Vec<u8>>) {
                for entry in fs::read_dir(current).unwrap() {
                    let entry = entry.unwrap();
                    let path = entry.path();
                    let kind = entry.file_type().unwrap();
                    assert!(!kind.is_symlink());
                    let relative = path
                        .strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned();
                    let bytes = if kind.is_dir() {
                        walk(base, &path, entries);
                        Vec::new()
                    } else {
                        assert!(kind.is_file());
                        fs::read(&path).unwrap()
                    };
                    assert!(entries.insert(relative, bytes).is_none());
                }
            }
            let mut entries = BTreeMap::new();
            walk(root, root, &mut entries);
            entries
        }
        let root = tempfile::tempdir().unwrap();
        let wrong = "22222222222242228222222222222222";
        let pristine = inventory(root.path());
        assert!(inspect_existing(root.path(), wrong).is_err());
        assert!(!root.path().join(MANAGER_APP_ID).exists());
        assert_eq!(inventory(root.path()), pristine);
        // Only this test builds a disposable owned data fixture; the observer never writes.
        let store = Store::open_managed_in_app_data(root.path()).unwrap();
        let empty = store.catalog_snapshot().unwrap();
        let receipt = store.initialize_catalog(empty.version).unwrap();
        assert_eq!(receipt.version.revision(), 1);
        let mut id = String::new();
        for b in store.identity().as_bytes() {
            write!(id, "{b:02x}").unwrap();
        }
        assert_ne!(id, wrong);
        drop(store);
        let before = inventory(root.path());
        let view = inspect_existing(root.path(), &id).unwrap();
        assert_eq!(view.store_id, id);
        assert_eq!(view.revision, 1);
        assert_eq!(view.active_profile, "builtin:natural");
        assert_eq!(view.profiles.len(), 3);
        assert_eq!(view.files.len(), 5);
        let observed = |name: &str| view.files.iter().find(|f| f.relative == name).unwrap();
        let marker = observed("gge-preset-history-v1/owner");
        let owner = observed("gge-preset-owner-v1");
        let owner_stage = observed("gge-preset-owner-stage-001.gge");
        let rev = observed("gge-preset-history-v1/rev-001.gge");
        let stage = observed("gge-preset-history-v1/stage-001.gge");
        assert_eq!(marker.links, 1);
        assert_eq!(owner.links, 2);
        assert_eq!(owner.native_id, owner_stage.native_id);
        assert_eq!(rev.links, 2);
        assert_eq!(rev.native_id, stage.native_id);
        assert_ne!(marker.native_id, owner.native_id);
        assert_ne!(owner.native_id, rev.native_id);
        assert_eq!(inventory(root.path()), before);
        assert_eq!(
            inspect_existing(root.path(), wrong).unwrap_err(),
            "fixture owner changed"
        );
        assert!(inspect_existing(root.path(), "wrong-shape").is_err());
        assert!(inspect_existing(&root.path().join("missing"), &id).is_err());
        assert!(!root.path().join("missing").exists());
        assert_eq!(inventory(root.path()), before);
        let app = root.path().join(MANAGER_APP_ID);
        let stage = app.join("gge-preset-history-v1/stage-001.gge");
        let rev = app.join("gge-preset-history-v1/rev-001.gge");
        // Exact additional named stream on our fixture is refused and preserved.
        let alternate = std::path::PathBuf::from(format!("{}:foreign-ci", rev.display()));
        fs::write(&alternate, b"owned alternate stream").unwrap();
        assert!(inspect_existing(root.path(), &id).is_err());
        assert_eq!(fs::read(&alternate).unwrap(), b"owned alternate stream");
        assert_eq!(inventory(root.path()), before);
        fs::remove_file(&alternate).unwrap();
        assert!(inspect_existing(root.path(), &id).is_ok());
        let alias = root.path().join("owned-extra-link");
        fs::hard_link(&rev, &alias).unwrap();
        let aliased = inventory(root.path());
        assert!(inspect_existing(root.path(), &id).is_err());
        assert_eq!(inventory(root.path()), aliased);
        fs::remove_file(&alias).unwrap();
        assert_eq!(inventory(root.path()), before);
        assert!(inspect_existing(root.path(), &id).is_ok());
        // Equal bytes on a different native file ID are not a stage/final pair.
        let original = fs::read(&stage).unwrap();
        fs::remove_file(&stage).unwrap();
        fs::write(&stage, &original).unwrap();
        let replaced = inventory(root.path());
        assert_eq!(fs::read(&rev).unwrap(), original);
        assert!(inspect_existing(root.path(), &id).is_err());
        assert_eq!(inventory(root.path()), replaced);
        // If both names are replaced by a new consistent equal-byte pair, the
        // new observation has a different native identity: the UIA receipt
        // chain comparing prior IDs will refuse it before any cleanup.
        fs::remove_file(&rev).unwrap();
        fs::hard_link(&stage, &rev).unwrap();
        let reread = inspect_existing(root.path(), &id).unwrap();
        let new_rev = reread
            .files
            .iter()
            .find(|f| f.relative == "gge-preset-history-v1/rev-001.gge")
            .unwrap();
        assert_eq!(new_rev.links, 2);
        assert_eq!(
            new_rev.sha256,
            observed("gge-preset-history-v1/rev-001.gge").sha256
        );
        assert_ne!(
            new_rev.native_id,
            observed("gge-preset-history-v1/rev-001.gge").native_id
        );
        assert_eq!(inventory(root.path()), before);
    }
}
