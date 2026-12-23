use gge_shader_pack::{
    Layout, offline_manifest, verify_bundle, verify_scene_depth_bundle, verify_scene_depth_slices,
};
use std::path::Path;
use std::process::Command;

const SCENE_MANIFEST: &[u8] = include_bytes!("../../../shaders/scene/depth-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../shaders/scene/depth-sm5/scene_vs.dxbc");
const PS: &[u8] = include_bytes!("../../../shaders/scene/depth-sm5/scene_color_ps.dxbc");
const COPY_MANIFEST: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/manifest.json");

#[test]
fn embedded_verified_without_files_or_compiler_and_typed() {
    let kit = verify_scene_depth_slices(SCENE_MANIFEST, VS, PS).unwrap();
    assert!(std::ptr::eq(kit.scene_vs, VS));
    assert!(std::ptr::eq(kit.scene_color_ps, PS));
    assert!(verify_scene_depth_slices(COPY_MANIFEST, VS, PS).is_err());
    assert!(verify_scene_depth_slices(SCENE_MANIFEST, PS, VS).is_err());
    let mut bad = PS.to_vec();
    bad[4] ^= 1;
    assert!(verify_scene_depth_slices(SCENE_MANIFEST, VS, &bad).is_err());
}

#[test]
fn correct_cli_and_disk_abi_required_for_scene_fixture() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let scene = base.join("scene/depth-sm5");
    let copy = base.join("post/reference-sm5");
    assert_eq!(
        offline_manifest(&scene, Layout::SceneDepth).unwrap(),
        SCENE_MANIFEST
    );
    let kit = verify_scene_depth_bundle(&scene).unwrap();
    assert_eq!(kit.scene_vs.as_ref(), VS);
    assert_eq!(kit.scene_color_ps.as_ref(), PS);
    assert!(verify_bundle(&scene).is_err() && verify_scene_depth_bundle(&copy).is_err());
    let tool = env!("CARGO_BIN_EXE_gge-shader-pack");
    let run = |dir: &Path| {
        Command::new(tool)
            .args(["verify-scene-depth", "--bundle"])
            .arg(dir)
            .output()
            .unwrap()
    };
    assert!(run(&scene).status.success());
    assert!(!run(&copy).status.success());
}
