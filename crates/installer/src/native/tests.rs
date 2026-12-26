//! Windows-only real temporary filesystem fixtures. The version fixture is a data-only PE
//! resource container without executable code; no GTA installation or launch is performed.
use super::*;
use std::fs;
use std::process::Command;
include!("../../tests/support/fixture_pe.rs");

#[test]
fn lexical_paths_and_relative_names_are_strict_before_any_open() {
    for path in [
        r"C:drive",
        r"\\server\share",
        r"\\?\C:\device",
        r"\\.\C:\device",
        r"C:\a\..\b",
        r"C:\a\.\b",
        r"C:\a\\b",
        r"C:\a:stream",
        r"C:\AUX.txt",
        r"C:\COM¹.bin",
        r"C:\PROGRA~1",
        r"C:\end.\x",
        r"C:\end \x",
        r"C:\CONIN$",
        r"C:\\",
    ] {
        assert!(
            absolute_parts(Path::new(path)).is_err(),
            "accepted invalid lexical path"
        );
    }
    assert!(absolute_parts(Path::new(r"D:\")).is_ok());
    assert!(absolute_parts(Path::new(r"D:\Games\Имя с пробелами")).is_ok());
    for relative in [
        "",
        "/absolute",
        "../foreign",
        "a/../b",
        "a//b",
        "a:stream",
        "a\\b",
        "NUL.txt",
        "LPT²",
        "name~1",
        "trailing.",
    ] {
        assert!(relative_parts(relative, false).is_err());
    }
    assert!(relative_parts("steamapps/common/Grand Theft Auto V", false).is_ok());
    assert!(relative_parts("Имя/обычный файл.item", false).is_ok());
}

#[test]
fn actual_ordinary_missing_case_alias_hardlink_and_lock_observations_do_not_write() {
    let t = fixture_tempdir();
    let p = t.path();
    fs::create_dir(p.join("Game Folder")).unwrap();
    fs::write(p.join("Game Folder").join("Exact.bin"), b"observed").unwrap();
    fs::write(p.join("Lock.bin"), b"locked").unwrap();
    fs::write(p.join("Foreign.bin"), b"foreign").unwrap();
    let root = NativeRoot::open(p).unwrap();
    let directory = root.open_subdir("Game Folder").unwrap().unwrap();
    let same = NativeRoot::open(&p.join("Game Folder")).unwrap();
    assert_eq!(directory.identity(), same.identity());
    assert_ne!(root.identity(), directory.identity());
    assert!(directory.identity().scope_id().0 != [0; 16]);
    let read = root
        .read_relative("Game Folder/Exact.bin", 64)
        .unwrap()
        .unwrap();
    assert_eq!(read.bytes, b"observed");
    let hash = root
        .hash_relative("Game Folder/Exact.bin", 64)
        .unwrap()
        .unwrap();
    assert_eq!(hash.identity, read.identity);
    assert_eq!(hash.bytes, 8);
    assert!(hash.digest == Sha256(Hasher::digest(b"observed").into()));
    assert!(matches!(
        root.observe("New.bin"),
        Observation::VerifiedAbsent
    ));
    assert!(matches!(
        root.observe("Missing/sub/file"),
        Observation::VerifiedAbsent
    ));
    assert!(matches!(
        root.observe("Foreign.bin"),
        Observation::VerifiedRegular(_)
    ));
    assert!(matches!(
        root.observe("Game Folder"),
        Observation::NonRegular
    ));
    assert!(matches!(
        root.hash_relative("game folder/Exact.bin", 64),
        Err(NativeError::LinkOrAlias)
    ));
    assert!(matches!(
        root.hash_relative("Game Folder/exact.bin", 64),
        Err(NativeError::LinkOrAlias)
    ));
    assert!(matches!(
        root.hash_relative("Game Folder/Exact.bin", 2),
        Err(NativeError::Limit)
    ));
    assert!(matches!(
        root.read_relative("Game Folder/Exact.bin", 2),
        Err(NativeError::Limit)
    ));
    fs::hard_link(p.join("Foreign.bin"), p.join("Alias.bin")).unwrap();
    for name in ["Foreign.bin", "Alias.bin"] {
        assert!(matches!(root.observe(name), Observation::LinkOrAlias));
    }
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(p.join("Lock.bin"))
        .unwrap();
    assert!(matches!(
        root.open_file("Lock.bin"),
        Err(NativeError::Locked)
    ));
    assert!(matches!(root.observe("Lock.bin"), Observation::Unreadable));
    drop(lock);
    assert!(root.open_file("Lock.bin").unwrap().is_some());
    assert!(root.free_space().is_ok());
    // Holding the exact ordinary file/ancestor handles prevents rename/replacement and
    // write-sharing while the read observation is in progress, not after handles are dropped.
    let file = root.open_file("Game Folder/Exact.bin").unwrap().unwrap();
    assert!(fs::rename(p.join("Game Folder"), p.join("Moved")).is_err());
    assert!(fs::write(p.join("Game Folder/Exact.bin"), b"modified").is_err());
    file.verify_stable().unwrap();
    assert_eq!(
        fs::read(p.join("Game Folder/Exact.bin")).unwrap(),
        b"observed"
    );
    assert_eq!(fs::read(p.join("Foreign.bin")).unwrap(), b"foreign");
    assert!(!p.join("New.bin").exists());
}

#[test]
fn actual_junctions_and_selected_root_substitution_are_refused() {
    let t = fixture_tempdir();
    let p = t.path();
    fs::create_dir(p.join("Outside")).unwrap();
    fs::write(p.join("Outside").join("sentinel"), b"leave alone").unwrap();
    fs::create_dir(p.join("Selected")).unwrap();
    let status = Command::new("cmd")
        .current_dir(p)
        .args(["/d", "/c", "mklink", "/J", "Selected\\Link", "Outside"])
        .output()
        .unwrap();
    assert!(status.status.success(), "junction fixture unavailable");
    let selected = NativeRoot::open(&p.join("Selected")).unwrap();
    assert!(matches!(
        selected.open_subdir("Link"),
        Err(NativeError::LinkOrAlias)
    ));
    assert!(matches!(
        selected.open_file("Link/sentinel"),
        Err(NativeError::LinkOrAlias)
    ));
    assert!(matches!(
        NativeRoot::open(&p.join("Selected").join("Link")),
        Err(NativeError::LinkOrAlias)
    ));
    assert!(fs::rename(p.join("Selected"), p.join("Held")).is_err());
    assert_eq!(
        fs::read(p.join("Outside/sentinel")).unwrap(),
        b"leave alone"
    );
    drop(selected);
    fs::remove_dir(p.join("Selected/Link")).unwrap();
}

#[test]
fn complete_pinned_inventory_rejects_empty_extra_dirs_aliases_and_limits() {
    let t = fixture_tempdir();
    let p = t.path();
    fs::create_dir_all(p.join("gge").join("shaders")).unwrap();
    fs::write(p.join("release-manifest.json"), b"manifest").unwrap();
    fs::write(p.join("release-manifest.sig"), b"signature").unwrap();
    fs::write(p.join("gge/shaders/a.bin"), b"asset").unwrap();
    let root = NativeRoot::open(p).unwrap();
    let expected = vec![
        "gge/shaders/a.bin".to_owned(),
        "release-manifest.json".to_owned(),
        "release-manifest.sig".to_owned(),
    ];
    assert_eq!(root.walk_regular("", 3).unwrap().unwrap(), expected);
    assert!(matches!(root.walk_regular("", 2), Err(NativeError::Limit)));
    assert!(matches!(root.enumerate("", 2), Err(NativeError::Limit)));
    let mut inventory = root.open_inventory("", 3).unwrap().unwrap();
    assert_eq!(
        inventory
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>(),
        expected
    );
    let mut bytes = Vec::new();
    inventory[0].1.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"asset");
    assert!(fs::write(p.join("gge/shaders/a.bin"), b"no").is_err());
    assert_eq!(root.walk_regular("", 3).unwrap().unwrap(), expected);
    for (_, file) in &inventory {
        file.verify_stable().unwrap();
    }
    drop(inventory);
    fs::create_dir(p.join("Extra empty")).unwrap();
    assert!(root.walk_regular("", 4).is_err());
    fs::remove_dir(p.join("Extra empty")).unwrap();
    fs::write(p.join("Extra.bin"), b"extra").unwrap();
    assert_eq!(root.walk_regular("", 4).unwrap().unwrap().len(), 4);
    assert!(root.open_inventory("", 3).is_err());
}

#[test]
fn native_version_resource_is_observed_only_from_exact_x64_pe_handle() {
    let t = fixture_tempdir();
    let p = t.path();
    let binary = fixture_pe("GGEFixture.exe", "GGE P03.1 Fixture", [1, 2, 3, 4]);
    fs::write(p.join("Fixture.exe"), &binary).unwrap();
    let mut wrong_machine = binary.clone();
    u16_set(&mut wrong_machine, 0x84, 0x014c);
    fs::write(p.join("Wrong.exe"), wrong_machine).unwrap();
    let mut malformed = binary.clone();
    u32_set(&mut malformed, 0x98 + 128, 0xfffffff0);
    fs::write(p.join("Bad.exe"), malformed).unwrap();
    fs::write(p.join("NotPe.exe"), b"not an executable").unwrap();
    let root = NativeRoot::open(p).unwrap();
    let observed = root.pe_relative("Fixture.exe").unwrap().unwrap();
    assert_eq!(
        observed.build,
        gge_core::compatibility::GameBuild([1, 2, 3, 4])
    );
    assert_eq!(
        observed.original_filename.as_deref(),
        Some("GGEFixture.exe")
    );
    assert_eq!(observed.product_name.as_deref(), Some("GGE P03.1 Fixture"));
    assert_eq!(
        observed.file_description.as_deref(),
        Some("GGE P03.1 data-only fixture")
    );
    assert_eq!(
        observed.identity,
        root.open_file("Fixture.exe").unwrap().unwrap().identity()
    );
    for name in ["Wrong.exe", "Bad.exe", "NotPe.exe"] {
        assert!(matches!(
            root.pe_relative(name),
            Err(NativeError::MalformedPe)
        ));
    }
    assert!(root.pe_relative("Missing.exe").unwrap().is_none());
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(p.join("Fixture.exe"))
        .unwrap();
    assert!(matches!(
        root.pe_relative("Fixture.exe"),
        Err(NativeError::Locked)
    ));
    drop(lock);
    assert_eq!(fs::read(p.join("Fixture.exe")).unwrap(), binary);
}

#[test]
fn process_snapshot_observes_own_real_executable_without_opening_processes() {
    let exe = std::env::current_exe().unwrap();
    let name = exe.file_name().unwrap().to_str().unwrap();
    assert_eq!(win::process_state(&[name]), ProcessState::Running);
    // The production call is a bounded name-only snapshot and does not claim a game session.
    let _ = game_process_state();
}

#[test]
fn discovery_hint_accepts_only_unique_ordinary_case_and_retains_exact_identity() {
    let t = fixture_tempdir();
    let p = t.path();
    fs::create_dir_all(p.join("Launcher Library").join("Exact Game")).unwrap();
    fs::write(
        p.join("Launcher Library/Exact Game/Metadata.bin"),
        b"hint only",
    )
    .unwrap();
    let exact = p.join("Launcher Library").join("Exact Game");
    let differently_cased = p.join("launcher library").join("EXACT GAME");
    let strict = NativeRoot::open(&exact).unwrap();
    assert!(matches!(
        NativeRoot::open(&differently_cased),
        Err(NativeError::LinkOrAlias)
    ));
    let hint = NativeRoot::open_discovery_hint(&differently_cased).unwrap();
    assert_eq!(hint.path().to_str(), exact.to_str());
    assert_eq!(hint.identity(), strict.identity());
    assert_eq!(
        hint.read_relative("Metadata.bin", 32)
            .unwrap()
            .unwrap()
            .bytes,
        b"hint only"
    );
    // A discovery root does not give relative paths case-folding semantics or write authority.
    assert!(matches!(
        hint.read_relative("metadata.bin", 32),
        Err(NativeError::LinkOrAlias)
    ));
    assert!(NativeRoot::open_discovery_hint(&p.join("Missing")).is_err());
    assert!(matches!(
        NativeRoot::open_discovery_hint(&p.join("LAUNCH~1")),
        Err(NativeError::InvalidPath)
    ));
    assert_eq!(fs::read(exact.join("Metadata.bin")).unwrap(), b"hint only");
}

#[test]
fn discovery_hint_refuses_ambiguous_names_including_exact_match() {
    // Always exercise the same ordinal matching branch even on filesystems where enabling
    // per-directory case sensitivity is unavailable to the CI account.
    let mut found = None;
    consider_hint_name(&mut found, "Other", "Game").unwrap();
    assert!(found.is_none());
    consider_hint_name(&mut found, "Game", "Game").unwrap();
    assert_eq!(found.as_deref(), Some("Game"));
    assert_eq!(
        consider_hint_name(&mut found, "GAME", "Game"),
        Err(NativeError::LinkOrAlias)
    );

    let t = fixture_tempdir();
    let parent = t.path().join("Sensitive");
    fs::create_dir(&parent).unwrap();
    let capability = Command::new("fsutil")
        .args(["file", "setCaseSensitiveInfo"])
        .arg(&parent)
        .arg("enable")
        .output();
    if !capability.is_ok_and(|output| output.status.success()) {
        eprintln!(
            "case-sensitive directory capability unavailable; ordinal ambiguity branch tested"
        );
        return;
    }
    fs::create_dir(parent.join("Game")).unwrap();
    assert!(matches!(
        NativeRoot::open_discovery_hint(&parent.join("GAME")),
        Err(NativeError::LinkOrAlias)
    ));
    fs::create_dir(parent.join("GAME")).unwrap();
    // Both names are actual distinct dirs, so even requesting one exact spelling is ambiguous.
    assert!(matches!(
        NativeRoot::open_discovery_hint(&parent.join("Game")),
        Err(NativeError::LinkOrAlias)
    ));
    assert!(matches!(
        NativeRoot::open(&parent.join("GAME")),
        Err(NativeError::LinkOrAlias)
    ));
}

#[test]
fn discovery_hint_never_follows_a_differently_cased_junction() {
    let t = fixture_tempdir();
    let p = t.path();
    let target = p.join("Outside");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("sentinel"), b"untouched").unwrap();
    let status = Command::new("cmd")
        .current_dir(p)
        .args(["/d", "/c", "mklink", "/J", "PreservedLink"])
        .arg(&target)
        .output()
        .unwrap();
    assert!(status.status.success(), "junction fixture unavailable");
    assert_eq!(
        fs::read(p.join("PreservedLink/sentinel")).unwrap(),
        b"untouched"
    );
    assert!(matches!(
        NativeRoot::open_discovery_hint(&p.join("preservedlink")),
        Err(NativeError::LinkOrAlias)
    ));
    assert!(matches!(
        NativeRoot::open_discovery_hint(&p.join("PreservedLink")),
        Err(NativeError::LinkOrAlias)
    ));
    assert_eq!(fs::read(target.join("sentinel")).unwrap(), b"untouched");
    fs::remove_dir(p.join("PreservedLink")).unwrap();
}

fn fixture_ads(path: &Path) -> PathBuf {
    let mut stream = path.as_os_str().to_os_string();
    stream.push(":gge_fixture_hidden");
    PathBuf::from(stream)
}

#[test]
fn package_inventory_refuses_actual_attached_data_streams_without_touching_bytes() {
    let t = fixture_tempdir();
    let package = t.path().join("Package");
    let nested = package.join("gge").join("assets");
    fs::create_dir_all(&nested).unwrap();
    let payload = nested.join("asset.bin");
    fs::write(&payload, b"ordinary signed bytes").unwrap();
    let metadata = package.join("release-manifest.json");
    fs::write(&metadata, b"ordinary metadata").unwrap();
    let expected = vec![
        "gge/assets/asset.bin".to_owned(),
        "release-manifest.json".to_owned(),
    ];
    // An ADS on an ancestor OUTSIDE the selected package is not part of package inventory.
    let outside = fixture_ads(t.path());
    fs::write(&outside, b"outside package").unwrap();
    let root = NativeRoot::open(&package).unwrap();
    assert_eq!(root.walk_regular("", 2).unwrap().unwrap(), expected);
    assert_eq!(root.open_inventory("", 2).unwrap().unwrap().len(), 2);
    drop(root);
    for attached in [&payload, &metadata, &nested, &package] {
        let stream = fixture_ads(attached);
        // The fixture is on NTFS (Windows CI); create an actual distinct stream, not a file
        // whose normal directory entry happens to have punctuation in its name.
        fs::write(&stream, b"unsigned attachment").unwrap();
        assert_eq!(fs::read(&stream).unwrap(), b"unsigned attachment");
        let root = NativeRoot::open(&package).unwrap();
        let ordinary = root
            .hash_relative("gge/assets/asset.bin", 64)
            .unwrap()
            .unwrap();
        assert!(ordinary.digest == Sha256(Hasher::digest(b"ordinary signed bytes").into()));
        assert_eq!(
            root.read_relative("release-manifest.json", 64)
                .unwrap()
                .unwrap()
                .bytes,
            b"ordinary metadata"
        );
        assert!(root.walk_regular("", 2).is_err());
        assert!(root.open_inventory("", 2).is_err());
        assert_eq!(fs::read(&stream).unwrap(), b"unsigned attachment");
        assert_eq!(fs::read(&payload).unwrap(), b"ordinary signed bytes");
        assert_eq!(fs::read(&metadata).unwrap(), b"ordinary metadata");
        drop(root);
        // Remove only the test-created ADS (never the base path) after closing read pins.
        fs::remove_file(&stream).unwrap();
        assert!(!stream.exists());
        let root = NativeRoot::open(&package).unwrap();
        assert_eq!(root.walk_regular("", 2).unwrap().unwrap(), expected);
        assert_eq!(root.open_inventory("", 2).unwrap().unwrap().len(), 2);
    }
    assert_eq!(fs::read(&outside).unwrap(), b"outside package");
    fs::remove_file(outside).unwrap();
}

#[test]
fn package_final_stream_check_uses_original_file_and_root_pins() {
    let t = fixture_tempdir();
    let p = t.path();
    fs::create_dir(p.join("gge")).unwrap();
    let asset = p.join("gge/asset.bin");
    fs::write(&asset, b"signed bytes").unwrap();
    let root = NativeRoot::open(p).unwrap();
    let mut files = root.open_inventory("", 1).unwrap().unwrap();
    let mut bytes = Vec::new();
    files[0].1.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"signed bytes");
    let stream = fixture_ads(p);
    // Directory pins deny replacement/delete sharing; NTFS can permit a distinct named
    // data stream even while the directory's ordinary handle is pinned. If this particular
    // OS locks it, the pre-existing actual-stream fixtures cover rejection; never weaken pins.
    let created = fs::write(&stream, b"late stream").is_ok();
    if created {
        assert!(files[0].1.verify_package_streams().is_err());
        assert!(root.walk_regular("", 1).is_err());
        assert_eq!(fs::read(&stream).unwrap(), b"late stream");
    } else {
        files[0].1.verify_package_streams().unwrap();
        eprintln!("fixture OS refused adding a stream with root pins held");
    }
    assert_eq!(fs::read(&asset).unwrap(), b"signed bytes");
    drop(files);
    drop(root);
    if created {
        fs::remove_file(stream).unwrap();
    }
}
