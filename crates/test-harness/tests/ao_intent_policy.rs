//! Portable validated-v2 intent checks used by the genuine Windows owner
//! fixture. Arithmetic and codec evidence only; no native/GTA claim.
#[path = "ao_checked_graph/intent_policy.rs"]
mod policy;
use gge_presets::{Preset, QualityTier};
use policy::*;

#[test]
fn exact_validated_v2_strength_and_independent_global_quality() {
    for strength in [0.25f32, 0.75, 1., 0.1] {
        for tier in [QualityTier::Performance, QualityTier::Ultra] {
            let value = preset(true, true, f64::from(strength), tier);
            let Route::Active { strength: actual } = route(&value).unwrap() else {
                panic!("normal positive strength must be admitted");
            };
            assert_eq!(actual.to_bits(), strength.to_bits());
        }
    }
    assert_eq!(
        route(&preset(true, true, 0.1f64, QualityTier::Balanced)),
        Ok(Route::Active { strength: 0.1f32 }),
    );
}
#[test]
fn off_zero_legacy_and_unrepresentable_positive_are_distinct() {
    for (master, enabled, value) in [
        (false, true, 0.75),
        (true, false, 1.),
        (true, true, 0.),
        (true, true, -0.),
    ] {
        assert_eq!(
            route(&preset(master, enabled, value, QualityTier::Balanced)),
            Ok(Route::Original),
        );
    }
    assert_eq!(route(&legacy()), Err(Refusal::Schema));
    for intensity in [f64::MIN_POSITIVE, f64::from(f32::from_bits(1))] {
        assert_eq!(
            route(&preset(true, true, intensity, QualityTier::Balanced)),
            Err(Refusal::UnrepresentableStrength),
        );
        assert_eq!(
            route(&preset(false, true, intensity, QualityTier::Balanced)),
            Ok(Route::Original),
        );
    }
}
#[test]
fn malformed_ao_intensity_never_constructs_validated_preset() {
    let value = preset(true, true, 0.25, QualityTier::Balanced);
    let mut json: serde_json::Value = serde_json::from_slice(&value.to_json().unwrap()).unwrap();
    for invalid in [
        serde_json::json!(-0.25),
        serde_json::json!(1.00001),
        serde_json::json!("NaN"),
        serde_json::Value::Null,
    ] {
        json["effects"]["ao"]["intensity"] = invalid;
        assert!(Preset::from_json(&serde_json::to_vec(&json).unwrap()).is_err());
    }
}
