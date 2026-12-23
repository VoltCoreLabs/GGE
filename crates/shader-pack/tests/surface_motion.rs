use gge_shader_pack::{
    Layout, offline_manifest, verify_bundle, verify_scene_depth_bundle,
    verify_surface_motion_bundle, verify_surface_motion_slices,
};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

const MANIFEST: &[u8] = include_bytes!("../../../shaders/scene/surface-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../shaders/scene/surface-sm5/surface_vs.dxbc");
const NO_HISTORY: &[u8] =
    include_bytes!("../../../shaders/scene/surface-sm5/surface_no_history_ps.dxbc");
const HISTORY: &[u8] = include_bytes!("../../../shaders/scene/surface-sm5/surface_history_ps.dxbc");
const DEPTH_MANIFEST: &[u8] = include_bytes!("../../../shaders/scene/depth-sm5/manifest.json");

#[test]
fn exact_stage_roles_count_and_content_for_embedded_programs() {
    let pack = verify_surface_motion_slices(MANIFEST, VS, NO_HISTORY, HISTORY).unwrap();
    assert!(std::ptr::eq(pack.surface_vs, VS));
    assert!(std::ptr::eq(pack.surface_no_history_ps, NO_HISTORY));
    assert!(std::ptr::eq(pack.surface_history_ps, HISTORY));
    assert!(verify_surface_motion_slices(DEPTH_MANIFEST, VS, NO_HISTORY, HISTORY).is_err());
    assert!(verify_surface_motion_slices(MANIFEST, VS, HISTORY, NO_HISTORY).is_err());
    assert!(verify_surface_motion_slices(MANIFEST, NO_HISTORY, VS, HISTORY).is_err());
    let mut broken = HISTORY.to_vec();
    broken[4] ^= 1;
    assert!(verify_surface_motion_slices(MANIFEST, VS, NO_HISTORY, &broken).is_err());
    let m: Value = serde_json::from_slice(MANIFEST).unwrap();
    let mut missing = m.clone();
    missing["shaders"].as_array_mut().unwrap().pop();
    let mut extra = m.clone();
    extra["shaders"]
        .as_array_mut()
        .unwrap()
        .push(m["shaders"][0].clone());
    let mut swapped = m.clone();
    swapped["shaders"].as_array_mut().unwrap().swap(1, 2);
    let mut profile = m.clone();
    profile["shaders"][2]["profile"] = json!("vs_5_0");
    for bad in [missing, extra, swapped, profile] {
        assert!(
            verify_surface_motion_slices(
                &serde_json::to_vec(&bad).unwrap(),
                VS,
                NO_HISTORY,
                HISTORY
            )
            .is_err()
        );
    }
}
#[test]
fn mrt_and_previous_depth_require_the_specific_history_program() {
    let m: Value = serde_json::from_slice(MANIFEST).unwrap();
    let e = &m["effect"];
    let ports = e["inputs"].as_array().unwrap();
    let p = ports
        .iter()
        .position(|p| p["name"] == "previous_depth")
        .unwrap();
    assert_eq!(ports[p]["format"], "R32_FLOAT");
    assert_eq!(
        ports[p]["binding"],
        json!({"kind":"program_resource","stage":"pixel","slot":0,"program":"surface_history_ps"})
    );
    assert_eq!(e["outputs"][0]["format"], "R32G32B32A32_FLOAT");
    assert_eq!(
        e["outputs"][0]["binding"],
        json!({"kind":"render_target","slot":0})
    );
    assert_eq!(e["outputs"][1]["format"], "R32G32B32A32_FLOAT");
    assert_eq!(
        e["outputs"][1]["binding"],
        json!({"kind":"render_target","slot":1})
    );
    assert_eq!(e["outputs"][2]["format"], "D32_FLOAT");
    let mut wrong_program = m.clone();
    wrong_program["effect"]["inputs"][p]["binding"]["program"] = json!("surface_no_history_ps");
    let mut wrong_slot = m.clone();
    wrong_slot["effect"]["outputs"][1]["binding"]["slot"] = json!(0);
    for bad in [wrong_program, wrong_slot] {
        assert!(
            verify_surface_motion_slices(
                &serde_json::to_vec(&bad).unwrap(),
                VS,
                NO_HISTORY,
                HISTORY
            )
            .is_err()
        );
    }
}
#[test]
fn disk_and_cli_require_this_bundle_and_no_external_compiler() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let surface = root.join("scene/surface-sm5");
    let copy = root.join("post/reference-sm5");
    let depth = root.join("scene/depth-sm5");
    assert_eq!(
        offline_manifest(&surface, Layout::SurfaceMotion).unwrap(),
        MANIFEST
    );
    let p = verify_surface_motion_bundle(&surface).unwrap();
    assert_eq!(p.surface_vs.as_ref(), VS);
    assert_eq!(p.surface_no_history_ps.as_ref(), NO_HISTORY);
    assert_eq!(p.surface_history_ps.as_ref(), HISTORY);
    assert!(verify_bundle(&surface).is_err() && verify_scene_depth_bundle(&surface).is_err());
    let scratch = tempfile::tempdir().unwrap();
    let run = |dir: &Path| {
        Command::new(env!("CARGO_BIN_EXE_gge-shader-pack"))
            .current_dir(scratch.path())
            .env("PATH", scratch.path())
            .env_remove("GGE_FXC")
            .args(["verify-surface-motion", "--bundle"])
            .arg(dir)
            .output()
            .unwrap()
    };
    assert!(run(&surface).status.success());
    assert!(!run(&copy).status.success() && !run(&depth).status.success());
}
