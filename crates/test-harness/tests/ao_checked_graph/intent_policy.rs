//! Use the reusable validated request preparation; only fixture construction
//! belongs here. Native owner/geometry proof remains separate.
pub(crate) use gge_presets::owned_intent::{AoRefusal as Refusal, AoRoute as Route, ao as route};
use gge_presets::{BuiltinProfile, Preset, QualityTier};

pub(crate) fn preset(master: bool, enabled: bool, intensity: f64, tier: QualityTier) -> Preset {
    let base = Preset::builtin(BuiltinProfile::Natural)
        .unwrap()
        .migrate_v2();
    let mut json: serde_json::Value = serde_json::from_slice(&base.to_json().unwrap()).unwrap();
    json["master_enabled"] = serde_json::json!(master);
    json["effects"]["ao"]["enabled"] = serde_json::json!(enabled);
    json["effects"]["ao"]["intensity"] = serde_json::json!(intensity);
    json["quality"]["tier"] = serde_json::json!(tier);
    // These separately requested settings are not an AO camera or AO quality.
    json["effects"]["ssgi"]["enabled"] = serde_json::json!(true);
    json["effects"]["ssgi"]["quality"] = serde_json::json!("high");
    Preset::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
}
pub(crate) fn legacy() -> Preset {
    Preset::from_json(b"{\"schema_version\":1,\"preset_name\":\"Legacy\",\"look\":\"natural\",\"master_enabled\":true,\"quality\":{\"tier\":\"balanced\",\"mode\":\"adaptive\",\"target_extra_gpu_ms\":1.5,\"max_vram_mib\":400}}")
        .unwrap()
}
