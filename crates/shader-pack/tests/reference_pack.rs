use gge_shader_pack::{SHADERS, reference_manifest, verify_bundle};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::{TempDir, tempdir};

fn post() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/post")
}
fn reference() -> PathBuf {
    post().join("reference-sm5")
}
#[test]
fn embedded_fullscreen_returns_verified_original_and_checks_its_companion() {
    use gge_shader_pack::verify_fullscreen_slices;
    let dir = reference();
    let m = fs::read(dir.join("manifest.json")).unwrap();
    let vs = fs::read(dir.join("fullscreen_vs.dxbc")).unwrap();
    let ps = fs::read(dir.join("copy_ps.dxbc")).unwrap();
    let selected = verify_fullscreen_slices(&m, &vs, &ps).unwrap();
    assert!(std::ptr::eq(selected, vs.as_slice()));
    let mut wrong = ps;
    wrong[4] ^= 1;
    assert!(verify_fullscreen_slices(&m, &vs, &wrong).is_err());
    assert!(verify_fullscreen_slices(b"{}", &vs, &wrong).is_err());
}
fn copy_bundle() -> TempDir {
    let dir = tempdir().unwrap();
    for file in ["fullscreen_vs.dxbc", "copy_ps.dxbc", "manifest.json"] {
        fs::copy(reference().join(file), dir.path().join(file)).unwrap();
    }
    dir
}

#[test]
fn actual_shipped_fxc_bundle_verifies_without_compiler() {
    let root = reference();
    let pack = verify_bundle(&root).unwrap();
    assert!(pack.fullscreen_vs.starts_with(b"DXBC") && pack.copy_ps.starts_with(b"DXBC"));
    assert_eq!(
        reference_manifest(&root).unwrap(),
        fs::read(root.join("manifest.json")).unwrap()
    );
    assert!(
        Command::new(env!("CARGO_BIN_EXE_gge-shader-pack"))
            .args(["verify", "--bundle"])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn corruption_and_missing_shader_are_rejected() {
    let dir = copy_bundle();
    let file = dir.path().join(SHADERS[1].file);
    let mut bytes = fs::read(&file).unwrap();
    bytes[4] ^= 1; // keep the DXBC header/layout intact, alter an embedded byte.
    fs::write(&file, bytes).unwrap();
    assert!(
        verify_bundle(dir.path())
            .unwrap_err()
            .to_string()
            .contains("SHA-256")
    );
    fs::remove_file(file).unwrap();
    assert!(verify_bundle(dir.path()).is_err());
}

#[test]
fn wrong_stage_and_truncated_container_cannot_be_manifested() {
    let dir = copy_bundle();
    let vs = dir.path().join(SHADERS[0].file);
    let ps = dir.path().join(SHADERS[1].file);
    fs::copy(&ps, &vs).unwrap();
    assert!(
        reference_manifest(dir.path())
            .unwrap_err()
            .to_string()
            .contains("program stage")
    );
    fs::write(&vs, b"DXBC").unwrap();
    assert!(reference_manifest(dir.path()).is_err());
}

#[test]
fn reject_paths_unknown_schema_unknown_fields_and_oversized_manifest() {
    let dir = copy_bundle();
    let path = dir.path().join("manifest.json");
    let base: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut path_spec = base.clone();
    path_spec["shaders"][0]["file"] = "../outside.dxbc".into();
    let mut schema = base.clone();
    schema["schema"] = 999.into();
    let mut fields = base;
    fields["execute"] = "no".into();
    for data in [path_spec, schema, fields] {
        fs::write(&path, serde_json::to_vec(&data).unwrap()).unwrap();
        assert!(verify_bundle(dir.path()).is_err());
    }
    fs::write(&path, vec![b' '; 16 * 1024 + 1]).unwrap();
    assert!(
        verify_bundle(dir.path())
            .unwrap_err()
            .to_string()
            .contains("limit")
    );
}
