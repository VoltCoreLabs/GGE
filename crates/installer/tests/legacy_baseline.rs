#![cfg(all(windows, target_arch = "x86_64"))]

#[path = "support/fixture_pe.rs"]
mod fixture;
#[path = "../examples/legacy_baseline_support/native.rs"]
mod native;
#[path = "../examples/legacy_baseline_support/policy.rs"]
mod policy;

use gge_installer::{discovery::manual_candidate, native::NativeRoot};
use policy::*;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Cursor;

#[test]
fn actual_bounded_selected_baseline_preserves_foreign_bytes_and_compares() {
    // Reuse the accepted data-only PE (no executable code) and canonical
    // owned temp root, never real game files/launchers.
    let temp = fixture::fixture_tempdir();
    let path = temp.path();
    let exe = fixture::fixture_pe("GTA5.exe", "GGE P03.1 Fixture", [1, 2, 3, 4]);
    fs::write(path.join("GTA5.exe"), &exe).unwrap();
    fs::create_dir(path.join("update")).unwrap();
    fs::write(path.join("update/update.rpf"), b"small fixture").unwrap();
    fs::write(path.join("x64a.rpf"), b"small fixture").unwrap();
    fs::write(path.join("dinput8.dll"), b"not executable code").unwrap();
    let foreign = b"private fixture content";
    fs::write(path.join("enblocal.ini"), foreign).unwrap();

    let candidate = manual_candidate(path).unwrap();
    let root = NativeRoot::open(candidate.local_path()).unwrap();
    let before = native::capture(&root, &candidate);
    assert_eq!(before.shape, EditionShape::LegacyExecutableShape);
    assert_eq!(before.build, Some([1, 2, 3, 4]));
    assert_eq!(before.process, Process::ClearNameSnapshot);
    assert!(before.complete());
    assert_eq!(before.records.len(), MAX_ROWS);
    let initial = serde_json::to_value(before.report("before")).unwrap();
    assert_eq!(initial["foreign_markers_observed"], true);
    assert_eq!(initial["vanilla_confirmed"], false);
    assert_eq!(initial["compatibility_confirmed"], false);
    assert_eq!(initial["game_install_authorized"], false);
    let original = before
        .records
        .iter()
        .find(|r| r.row.name == "GTA5.exe")
        .unwrap();
    assert_eq!(
        original.row.data,
        Data::Hashed {
            bytes: exe.len() as u64,
            sha256: Sha256::digest(&exe)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        }
    );
    let same = native::capture(&root, &candidate);
    assert_eq!(compare(&before, &same).outcome, Outcome::SameLimitedSet);

    // Independent test actor replaces one ordinary fixture file with a new
    // backing containing identical bytes; keeps the old file alive so the
    // native ID cannot be immediately reused. Also changes a second file
    // and adds a marker directory whose contents are deliberately not read.
    fs::rename(path.join("enblocal.ini"), path.join("retained-old")).unwrap();
    fs::write(path.join("enblocal.ini"), foreign).unwrap();
    fs::write(path.join("dinput8.dll"), b"changed fixture").unwrap();
    fs::create_dir(path.join("enbseries")).unwrap();
    fs::write(path.join("enbseries/private.txt"), b"never read").unwrap();
    let changed = native::capture(&root, &candidate);
    let result = compare(&before, &changed);
    assert_eq!(result.outcome, Outcome::ChangesDetected);
    assert!(!changed.complete());
    let value = serde_json::to_value(&result).unwrap();
    let rows = value["differences"].as_array().unwrap();
    let change = |name: &str| {
        rows.iter().find(|r| r["name"] == name).unwrap()["difference"]
            .as_str()
            .unwrap()
    };
    assert_eq!(change("enblocal.ini"), "replaced_same_bytes");
    assert_eq!(change("dinput8.dll"), "changed_bytes");
    assert_eq!(change("enbseries"), "new_present");
    assert_eq!(
        changed
            .records
            .iter()
            .find(|r| r.row.name == "enbseries")
            .unwrap()
            .row
            .data,
        Data::DirectoryPresenceOnly
    );
    // The aggregate cap refuses without reading even a tiny actual ordinary
    // file. The per-file cap refuses the oversized fixture before reading.
    let mut budget = MAX_TOTAL_BYTES;
    let mut selected = root.open_file("GTA5.exe").unwrap().unwrap();
    assert_eq!(
        native::hash_held(&mut selected, &mut budget),
        Data::Limit {
            bytes: exe.len() as u64,
            reason: Limit::Aggregate,
        }
    );
    assert_eq!(budget, MAX_TOTAL_BYTES);
    drop(selected);
    let large = fs::OpenOptions::new()
        .write(true)
        .open(path.join("update/update.rpf"))
        .unwrap();
    large.set_len(MAX_FILE_BYTES + 1).unwrap();
    drop(large);

    let args = [
        "--root".into(),
        path.as_os_str().to_owned(),
        "--compare".into(),
    ];
    let mut input = Cursor::new(b"compare\r\n");
    let mut output = Vec::new();
    let mut notices = Vec::new();
    assert!(!native::run(args.into_iter(), &mut input, &mut output, &mut notices).unwrap());
    let json = String::from_utf8(output).unwrap();
    let projected: Vec<serde_json::Value> = json
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(projected.len(), 2);
    assert_eq!(projected[0]["complete_limited_snapshot"], false);
    let archive = projected[0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "update/update.rpf")
        .unwrap();
    assert_eq!(archive["data"]["state"], "limit");
    assert_eq!(archive["data"]["reason"], "per_file");
    assert_eq!(archive["data"]["bytes"], MAX_FILE_BYTES + 1);
    assert_eq!(projected[1]["outcome"], "incomplete");
    assert_eq!(projected[1]["same_pinned_root"], true);
    assert_eq!(projected[1]["game_install_authorized"], false);
    assert!(!json.contains(path.file_name().unwrap().to_str().unwrap()));
    assert!(!json.contains("\"scope_id\""));
    assert!(!json.contains("\"native_id\""));
    assert!(!json.contains("private fixture content"));
    assert!(!json.contains("never read"));
    assert_eq!(fs::read(path.join("enblocal.ini")).unwrap(), foreign);
    assert_eq!(fs::read(path.join("retained-old")).unwrap(), foreign);
    assert_eq!(
        fs::read(path.join("enbseries/private.txt")).unwrap(),
        b"never read"
    );
    assert_eq!(fs::read(path.join("GTA5.exe")).unwrap(), exe);
    drop(root);
}
