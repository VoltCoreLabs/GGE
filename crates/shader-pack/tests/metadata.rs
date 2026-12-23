use gge_shader_pack::verify_scene_depth_slices;
use serde_json::{Value, json};

const MANIFEST: &[u8] = include_bytes!("../../../shaders/scene/depth-sm5/manifest.json");
const COPY: &[u8] = include_bytes!("../../../shaders/post/reference-sm5/manifest.json");
const VS: &[u8] = include_bytes!("../../../shaders/scene/depth-sm5/scene_vs.dxbc");
const PS: &[u8] = include_bytes!("../../../shaders/scene/depth-sm5/scene_color_ps.dxbc");

#[track_caller]
fn check_rejection(edit: impl FnOnce(&mut Value)) -> String {
    let mut m: Value = serde_json::from_slice(MANIFEST).unwrap();
    edit(&mut m);
    verify_scene_depth_slices(&serde_json::to_vec(&m).unwrap(), VS, PS)
        .map(|_| ())
        .expect_err("invalid metadata unexpectedly accepted")
        .to_string()
}

#[test]
fn schema_one_fails_by_version_even_without_the_new_fields() {
    let error = check_rejection(|m| {
        m["schema"] = 1.into();
        m.as_object_mut().unwrap().remove("effect");
    });
    assert!(
        error.contains("unsupported shader manifest schema 1; expected 2"),
        "{error}"
    );
}

#[test]
fn only_known_formats_bindings_layouts_and_attribution_are_accepted() {
    check_rejection(|m| m["effect"]["inputs"][0]["format"] = "R16G16_FLOAT".into());
    check_rejection(|m| m["effect"]["inputs"][2]["binding"]["offset_bytes"] = 20.into());
    check_rejection(|m| m["effect"]["inputs"][3]["binding"]["slot"] = 1.into());
    check_rejection(|m| m["effect"]["inputs"][4]["binding"]["active"] = true.into());
    check_rejection(|m| m["effect"]["outputs"][1]["format"] = "R32_FLOAT".into());
    check_rejection(|m| m["effect"]["requirements"]["min_feature_level"] = "12_0".into());
    check_rejection(|m| m["effect"]["quality"]["levels"] = json!(["ultra"]));
    check_rejection(|m| m["effect"]["dependencies"] = json!(["external-pack"]));
    check_rejection(|m| {
        m["effect"]["tunable_params"] =
            json!([{"name":"test","default":1,"min":0,"max":2,"unit":"none"}])
    });
    check_rejection(|m| m["effect"]["license"] = "unknown".into());
    check_rejection(|m| {
        m["effect"].as_object_mut().unwrap().remove("author");
    });
    check_rejection(|m| m["effect"]["requirements"]["extra"] = 0.into());
    check_rejection(|m| m["effect"]["outputs"][1]["binding"]["extra"] = true.into());
}

#[test]
fn reference_fixtures_do_not_claim_user_tunables_or_advanced_effect_capabilities() {
    let copy: Value = serde_json::from_slice(COPY).unwrap();
    let scene: Value = serde_json::from_slice(MANIFEST).unwrap();
    for manifest in [&copy, &scene] {
        assert_eq!(manifest["schema"], 2);
        let e = &manifest["effect"];
        assert_eq!(e["scope"], "owned_synthetic_fixture");
        assert_eq!(e["license"], "MIT");
        assert_eq!(e["requirements"]["samples"], 1);
        assert_eq!(
            e["quality"]["applicability"],
            "not_applicable_reference_fixture"
        );
        for list in [
            &e["quality"]["levels"],
            &e["dependencies"],
            &e["tunable_params"],
        ] {
            assert_eq!(list, &json!([]));
        }
    }
    assert_eq!(copy["effect"]["requirements"]["depth"], "off");
    assert_eq!(copy["effect"]["outputs"].as_array().unwrap().len(), 1);
    let s = &scene["effect"];
    assert_eq!(s["inputs"][3]["binding"]["active"], true); // CurrentVP
    assert_eq!(s["inputs"][4]["binding"]["active"], false); // PreviousVP is not motion
    assert_eq!(s["inputs"][5]["binding"]["active"], false); // controls currently ignored
    assert_eq!(s["outputs"][1]["binding"]["kind"], "depth_stencil");
    assert_eq!(s["outputs"].as_array().unwrap().len(), 2); // color + native depth, no normal/motion MRTs
}

#[test]
fn arrays_cannot_stand_in_for_json_objects_and_duplicate_keys_remain_invalid() {
    check_rejection(|m| {
        let r = &m["effect"]["requirements"];
        let keys = [
            "api",
            "min_feature_level",
            "shader_model",
            "capabilities",
            "topology",
            "samples",
            "viewport",
            "culling",
            "blending",
            "depth",
            "vertex_stride_bytes",
            "vs_b0_bytes",
        ];
        let positional = keys.iter().map(|k| r[*k].clone()).collect::<Vec<_>>();
        m["effect"]["requirements"] = Value::Array(positional);
    });
    check_rejection(|m| {
        let p = &m["effect"]["inputs"][0];
        let encoded = json!([p["name"], p["format"], p["binding"]]);
        m["effect"]["inputs"][0] = encoded;
    });
    let text = std::str::from_utf8(MANIFEST).unwrap();
    let doubled = text.replacen(
        "\"effect_version\": \"1.0.0\"",
        "\"effect_version\": \"bad\", \"effect_version\": \"1.0.0\"",
        1,
    );
    assert_ne!(doubled, text);
    assert!(verify_scene_depth_slices(doubled.as_bytes(), VS, PS).is_err());
}

#[test]
fn effect_record_cannot_be_a_positional_array() {
    check_rejection(|m| {
        let keys = [
            "effect_id",
            "effect_version",
            "scope",
            "author",
            "license",
            "inputs",
            "outputs",
            "requirements",
            "dependencies",
            "tunable_params",
            "quality",
        ];
        let effect = &m["effect"];
        m["effect"] = Value::Array(keys.iter().map(|k| effect[*k].clone()).collect());
    });
}

#[test]
fn reordered_named_records_and_whitespace_verify() {
    let m: Value = serde_json::from_slice(MANIFEST).unwrap();
    // Different root order; serde_json's Value maps use sorted nested keys without preserve_order.
    let reordered = format!(
        "{{\n \"shaders\":{}, \"effect\":{},\n \"abi\":{}, \"schema\":2 }}\n",
        m["shaders"], m["effect"], m["abi"]
    );
    assert_ne!(reordered.as_bytes(), MANIFEST);
    assert!(verify_scene_depth_slices(reordered.as_bytes(), VS, PS).is_ok());
}
