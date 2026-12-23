use gge_shader_pack::{
    Layout, offline_manifest, verify_lit_water_bundle, verify_lit_water_slices,
    verify_surface_motion_bundle,
};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

const MANIFEST: &[u8] = include_bytes!("../../../shaders/scene/lit-water-sm5/manifest.json");
const NOH: &[u8] = include_bytes!("../../../shaders/scene/lit-water-sm5/lit_no_history_ps.dxbc");
const HIST: &[u8] = include_bytes!("../../../shaders/scene/lit-water-sm5/lit_history_ps.dxbc");
const SURFACE: &[u8] = include_bytes!("../../../shaders/scene/surface-sm5/manifest.json");

#[test]
fn two_embedded_pixel_programs_are_not_interchangeable() {
    let pair = verify_lit_water_slices(MANIFEST, NOH, HIST).unwrap();
    assert!(std::ptr::eq(pair.lit_no_history_ps, NOH) && std::ptr::eq(pair.lit_history_ps, HIST));
    assert!(verify_lit_water_slices(SURFACE, NOH, HIST).is_err());
    assert!(verify_lit_water_slices(MANIFEST, HIST, NOH).is_err());
    let mut broken = HIST.to_vec();
    broken[4] ^= 1;
    assert!(verify_lit_water_slices(MANIFEST, NOH, &broken).is_err());
}
#[test]
fn fixed_dependency_and_real_light_hdr_mask_contract_are_enforced() {
    let m: Value = serde_json::from_slice(MANIFEST).unwrap();
    let e = &m["effect"];
    assert_eq!(
        e["dependencies"],
        json!(["gge.d3d11.surface-motion.v1:surface_vs"])
    );
    assert_eq!(e["requirements"]["ps_b1_bytes"], 48);
    for (i, name, fmt) in [
        (2, "scene_linear_radiance", "R32G32B32A32_FLOAT"),
        (3, "visible_water_material", "R32_UINT"),
    ] {
        assert_eq!(e["outputs"][i]["name"], name);
        assert_eq!(e["outputs"][i]["format"], fmt);
        assert_eq!(e["outputs"][i]["binding"]["slot"], i);
    }
    let mut no_vs = m.clone();
    no_vs["effect"]["dependencies"] = json!([]);
    let mut bad_water = m.clone();
    bad_water["effect"]["outputs"][3]["format"] = json!("R32_FLOAT");
    let mut ldr = m.clone();
    ldr["effect"]["outputs"][2]["format"] = json!("R8G8B8A8_UNORM");
    let mut smaller = m.clone();
    smaller["effect"]["requirements"]["ps_b1_bytes"] = json!(32);
    let mut phantom = m.clone();
    phantom["shaders"]
        .as_array_mut()
        .unwrap()
        .push(m["shaders"][0].clone());
    for bad in [no_vs, bad_water, ldr, smaller, phantom] {
        assert!(verify_lit_water_slices(&serde_json::to_vec(&bad).unwrap(), NOH, HIST).is_err());
    }
}
#[test]
fn standalone_cli_verifies_exact_pixel_pair_not_an_invented_vertex_program() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/scene");
    let lit = root.join("lit-water-sm5");
    let surface = root.join("surface-sm5");
    assert_eq!(offline_manifest(&lit, Layout::LitWater).unwrap(), MANIFEST);
    let pair = verify_lit_water_bundle(&lit).unwrap();
    assert_eq!(pair.lit_no_history_ps.as_ref(), NOH);
    assert_eq!(pair.lit_history_ps.as_ref(), HIST);
    assert!(verify_surface_motion_bundle(&lit).is_err());
    let scratch = tempfile::tempdir().unwrap();
    let run = |dir: &Path| {
        Command::new(env!("CARGO_BIN_EXE_gge-shader-pack"))
            .current_dir(scratch.path())
            .env("PATH", scratch.path())
            .env_remove("GGE_FXC")
            .args(["verify-lit-water", "--bundle"])
            .arg(dir)
            .output()
            .unwrap()
    };
    let yes = run(&lit);
    assert!(yes.status.success());
    assert_eq!(
        String::from_utf8_lossy(&yes.stdout).trim(),
        "Verified gge.d3d11.lit-water.v1: 2 fixed programs"
    );
    assert!(!run(&surface).status.success());
}
