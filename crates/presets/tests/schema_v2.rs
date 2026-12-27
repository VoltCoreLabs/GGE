//! Independent fixtures for the complete local v2 codec, not runtime/game capabilities.
use gge_presets::{
    BuiltinProfile, EffectId, Error, LEGACY_SCHEMA_VERSION, Look, MAX_DOCUMENT_BYTES,
    MAX_NAME_BYTES, Preset, SCHEMA_VERSION,
};
use serde_json::{Value, json};

const V1: &[u8] = br#"{"schema_version":1,"preset_name":"Natural","look":"natural","master_enabled":true,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}"#;
const V2: &[u8] = br#"{"schema_version":2,"preset_name":"Natural","look":"natural","master_enabled":true,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400},"effects":{"post":{"enabled":false,"tone_mapping":"auto"},"ao":{"enabled":false,"intensity":0.0},"ssgi":{"enabled":false,"quality":"low"},"skylight":{"enabled":false},"reflections":{"enabled":false,"quality":"low"},"contact_shadows":{"enabled":false},"fog":{"enabled":false},"clouds":{"enabled":false,"coverage":0.0},"water_wetness":{"enabled":false},"materials":{"enabled":false},"weather":{"enabled":false,"phase":"day","weather":"clear"}}}"#;
const EFFECT_KEYS: [&str; 11] = [
    "post",
    "ao",
    "ssgi",
    "skylight",
    "reflections",
    "contact_shadows",
    "fog",
    "clouds",
    "water_wetness",
    "materials",
    "weather",
];
const COMMON: [&str; 4] = ["preset_name", "look", "master_enabled", "quality"];

// Canonical field order is independent of the JSON Value map's iteration order. In
// particular, valid positional-array values in the exact struct order must be refused.
const OBJECT_FIELDS: &[(&str, &[&str])] = &[
    (
        "",
        &[
            "schema_version",
            "preset_name",
            "look",
            "master_enabled",
            "quality",
            "effects",
        ],
    ),
    (
        "/quality",
        &["tier", "mode", "target_extra_gpu_ms", "max_vram_mib"],
    ),
    ("/effects", &EFFECT_KEYS),
    ("/effects/post", &["enabled", "tone_mapping"]),
    ("/effects/ao", &["enabled", "intensity"]),
    ("/effects/ssgi", &["enabled", "quality"]),
    ("/effects/skylight", &["enabled"]),
    ("/effects/reflections", &["enabled", "quality"]),
    ("/effects/contact_shadows", &["enabled"]),
    ("/effects/fog", &["enabled"]),
    ("/effects/clouds", &["enabled", "coverage"]),
    ("/effects/water_wetness", &["enabled"]),
    ("/effects/materials", &["enabled"]),
    ("/effects/weather", &["enabled", "phase", "weather"]),
];

fn golden() -> Value {
    serde_json::from_slice(V2).unwrap()
}

fn decode(value: &Value) -> Result<Preset, Error> {
    Preset::from_json(&serde_json::to_vec(value).unwrap())
}

fn encoded(preset: &Preset) -> Value {
    serde_json::from_slice(&preset.to_json().unwrap()).unwrap()
}

fn change(path: &str, value: Value) -> Result<Preset, Error> {
    let mut document = golden();
    *document.pointer_mut(path).unwrap() = value;
    decode(&document)
}

fn rejects(bytes: &[u8], error: Error, context: &str) {
    assert_eq!(Preset::from_json(bytes).err(), Some(error), "{context}");
}

#[test]
fn golden_legacy_and_v2_migration_are_byte_stable_and_explicit() {
    assert_eq!((LEGACY_SCHEMA_VERSION, SCHEMA_VERSION), (1, 2));
    let legacy = Preset::from_json(V1).unwrap();
    assert_eq!(legacy.schema_version(), 1);
    assert_eq!(legacy.to_json().unwrap(), V1);
    assert!(legacy.master_requested());
    assert!(legacy.effects().is_none());
    assert!(
        EffectId::ALL
            .into_iter()
            .all(|id| !legacy.effect_intent(id))
    );

    let migrated = legacy.migrate_v2();
    assert_eq!(migrated.schema_version(), 2);
    assert_eq!(migrated.to_json().unwrap(), V2);
    assert!(migrated.effects().is_some());
    assert!(migrated.master_requested());
    assert!(
        EffectId::ALL
            .into_iter()
            .all(|id| !migrated.effect_intent(id))
    );
    assert_eq!(migrated.migrate_v2().to_json().unwrap(), V2);
    assert_eq!(
        legacy.to_json().unwrap(),
        V1,
        "migration must not rewrite source"
    );
    assert_eq!(Preset::from_json(V2).unwrap().to_json().unwrap(), V2);

    let renamed = legacy.with_name("Вечер · 東京").unwrap();
    assert_eq!(renamed.schema_version(), 1);
    let renamed_v2 = renamed.migrate_v2();
    assert_eq!(renamed_v2.name(), "Вечер · 東京");
    let copy = migrated.with_name("New name").unwrap();
    assert_eq!(copy.schema_version(), 2);
    let mut expected = golden();
    expected["preset_name"] = json!("New name");
    assert_eq!(encoded(&copy), expected);
    assert_eq!(migrated.to_json().unwrap(), V2);
    assert_eq!(copy.with_name("../escape").err(), Some(Error::InvalidName));
}

#[test]
fn migration_preserves_every_common_field_without_enabling_new_effects() {
    let mut legacy: Value = serde_json::from_slice(V1).unwrap();
    for look in ["natural", "cinematic", "performance"] {
        for tier in ["performance", "balanced", "quality", "ultra"] {
            for mode in ["adaptive", "manual"] {
                for enabled in [false, true] {
                    legacy["preset_name"] = json!("Настройка · 東京");
                    legacy["look"] = json!(look);
                    legacy["master_enabled"] = json!(enabled);
                    legacy["quality"] = json!({
                        "tier": tier, "mode": mode, "target_extra_gpu_ms": 99.25,
                        "max_vram_mib": 4294967295u32
                    });
                    let p = decode(&legacy).unwrap();
                    let migrated = p.migrate_v2();
                    let actual = encoded(&migrated);
                    assert_eq!(actual["schema_version"], 2);
                    for key in COMMON {
                        assert_eq!(actual[key], legacy[key], "{key}");
                    }
                    assert_eq!(actual["effects"], golden()["effects"]);
                    let bytes = migrated.to_json().unwrap();
                    assert_eq!(
                        Preset::from_json(&bytes)
                            .unwrap()
                            .migrate_v2()
                            .to_json()
                            .unwrap(),
                        bytes
                    );
                    assert_eq!(encoded(&p), legacy, "source v1 preserved");
                }
            }
        }
    }
}

#[test]
fn raw_effect_requests_map_independently_and_survive_master_off() {
    let ids = [
        EffectId::G01,
        EffectId::G02,
        EffectId::G03,
        EffectId::G04,
        EffectId::G05,
        EffectId::G06,
        EffectId::G07,
        EffectId::G08,
        EffectId::G09,
        EffectId::G10,
        EffectId::G11,
    ];
    assert_eq!(EffectId::ALL, ids);
    for (number, (wanted, key)) in ids.into_iter().zip(EFFECT_KEYS).enumerate() {
        assert_eq!(wanted.as_str(), format!("G{:02}", number + 1));
        for master in [false, true] {
            let mut v = golden();
            v["master_enabled"] = json!(master);
            v["effects"][key]["enabled"] = json!(true);
            let p = decode(&v).unwrap();
            assert_eq!(p.master_requested(), master);
            for id in ids {
                assert_eq!(p.effect_intent(id), id == wanted, "{key}: {}", id.as_str());
            }
            assert_eq!(encoded(&p), v);
            assert_eq!(encoded(&p.migrate_v2()), v);
        }
    }
}

#[test]
fn v2_enum_tokens_are_required_strings_and_cover_all_declared_choices() {
    let choices: &[(&str, &[&str])] = &[
        ("/look", &["natural", "cinematic", "performance"]),
        (
            "/quality/tier",
            &["performance", "balanced", "quality", "ultra"],
        ),
        ("/quality/mode", &["adaptive", "manual"]),
        ("/effects/post/tone_mapping", &["auto", "neutral"]),
        ("/effects/ssgi/quality", &["low", "medium", "high"]),
        ("/effects/reflections/quality", &["low", "medium", "high"]),
        (
            "/effects/weather/phase",
            &["dawn", "morning", "day", "sunset", "evening", "night"],
        ),
        (
            "/effects/weather/weather",
            &["clear", "overcast", "rain", "storm", "fog", "snow"],
        ),
    ];
    for &(path, tokens) in choices {
        for token in tokens {
            let p = change(path, json!(token)).unwrap();
            assert_eq!(encoded(&p).pointer(path), Some(&json!(token)), "{path}");
        }
        let external_tag = json!({ (tokens[0]): null });
        for invalid in [
            json!("unknown"),
            json!(tokens[0].to_uppercase()),
            json!(""),
            json!(0),
            json!(false),
            json!(null),
            json!([]),
            external_tag,
        ] {
            assert_eq!(
                change(path, invalid).err(),
                Some(Error::InvalidDocument),
                "{path}"
            );
        }
    }
}

#[test]
fn v2_bounds_wrong_types_and_nonfinite_tokens_fail_even_while_disabled() {
    for (path, field) in [
        ("/effects/ao/intensity", "intensity"),
        ("/effects/clouds/coverage", "coverage"),
    ] {
        for number in [0.0, 0.0001, 0.5, 0.9999, 1.0] {
            let p = change(path, json!(number)).unwrap();
            assert_eq!(encoded(&p).pointer(path), Some(&json!(number)));
        }
        for number in [-0.0001, -1.0, 1.0001, 2.0] {
            assert_eq!(
                change(path, json!(number)).err(),
                Some(Error::InvalidEffectParameter),
                "{path}"
            );
        }
        for invalid in [
            json!("0.5"),
            json!(false),
            json!(null),
            json!([]),
            json!({}),
        ] {
            assert_eq!(
                change(path, invalid).err(),
                Some(Error::InvalidDocument),
                "{path}"
            );
        }
        for invalid in ["NaN", "Infinity", "-Infinity", "1e9999", "-1e9999"] {
            let bad = std::str::from_utf8(V2).unwrap().replace(
                &format!("\"{field}\":0.0"),
                &format!("\"{field}\":{invalid}"),
            );
            rejects(bad.as_bytes(), Error::InvalidDocument, field);
        }
    }
    for key in EFFECT_KEYS {
        for invalid in [
            json!(0),
            json!(1),
            json!("false"),
            json!(null),
            json!([]),
            json!({}),
        ] {
            assert_eq!(
                change(&format!("/effects/{key}/enabled"), invalid).err(),
                Some(Error::InvalidDocument),
                "{key}"
            );
        }
    }
    for invalid in [json!(0), json!("true"), json!(null), json!([]), json!({})] {
        assert_eq!(
            change("/master_enabled", invalid).err(),
            Some(Error::InvalidDocument)
        );
    }
    for x in [0.01, 1000.0] {
        assert_eq!(
            change("/quality/target_extra_gpu_ms", json!(x))
                .unwrap()
                .target_extra_gpu_ms(),
            x
        );
    }
    for x in [0.0, -0.1, 1000.01] {
        assert_eq!(
            change("/quality/target_extra_gpu_ms", json!(x)).err(),
            Some(Error::InvalidBudget)
        );
    }
    assert_eq!(
        change("/quality/max_vram_mib", json!(0)).err(),
        Some(Error::InvalidMemoryLimit)
    );
    for n in [
        json!(-1),
        json!(4294967296u64),
        json!(0.5),
        json!(null),
        json!("400"),
        json!(true),
    ] {
        assert_eq!(
            change("/quality/max_vram_mib", n).err(),
            Some(Error::InvalidDocument)
        );
    }
}

#[test]
fn every_v2_object_and_member_is_closed_not_positional_or_defaulted() {
    for &(path, fields) in OBJECT_FIELDS {
        let v = golden();
        let original = v.pointer(path).unwrap();
        // Serde will otherwise accept this *exact* positional struct layout.
        let positional = Value::Array(fields.iter().map(|name| original[*name].clone()).collect());
        for invalid in [
            positional,
            json!(null),
            json!(false),
            json!("object"),
            json!(0),
        ] {
            assert_eq!(
                change(path, invalid).err(),
                Some(Error::InvalidDocument),
                "{path} accepts nonobject"
            );
        }
        let mut unknown = v.clone();
        unknown
            .pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unexpected".into(), json!(true));
        assert_eq!(
            decode(&unknown).err(),
            Some(Error::InvalidDocument),
            "{path} accepts unknown field"
        );
        for &field in fields {
            let mut missing = v.clone();
            missing
                .pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert_eq!(
                decode(&missing).err(),
                Some(Error::InvalidDocument),
                "{path}/{field} defaulted"
            );
            // Value normally erases duplicates. Put a unique marker in exactly this nested
            // object, serialize once, then replace the marker key with the existing key.
            let mut duplicate = v.clone();
            let marker = "__gge_duplicate_fixture__";
            duplicate
                .pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert(marker.into(), original[field].clone());
            let bytes = serde_json::to_string(&duplicate).unwrap().replace(
                &format!("\"{marker}\":"),
                &format!("{}:", serde_json::to_string(field).unwrap()),
            );
            rejects(
                bytes.as_bytes(),
                Error::InvalidDocument,
                &format!("{path}/{field} duplicate"),
            );
        }
    }
}

#[test]
fn version_type_input_size_and_name_limits_still_apply_to_v2() {
    assert_eq!(
        change("/schema_version", json!(1)).err(),
        Some(Error::InvalidDocument),
        "v1 must not silently drop effects"
    );
    for version in [0, 3, 42, u32::MAX] {
        assert_eq!(
            change("/schema_version", json!(version)).err(),
            Some(Error::UnsupportedVersion)
        );
    }
    rejects(
        br#"{"schema_version":3,"future_payload":[]}"#,
        Error::UnsupportedVersion,
        "future schema recognized before old payload parse",
    );
    for invalid in [
        json!("2"),
        json!(2.5),
        json!(-1),
        json!(4294967296u64),
        json!(null),
        json!(true),
    ] {
        assert_eq!(
            change("/schema_version", invalid).err(),
            Some(Error::InvalidDocument)
        );
    }
    let mut exact = V2.to_vec();
    exact.resize(MAX_DOCUMENT_BYTES, b' ');
    assert_eq!(Preset::from_json(&exact).unwrap().to_json().unwrap(), V2);
    exact.push(b' ');
    rejects(&exact, Error::TooLarge, "oversize before decode");
    let mut trailing = V2.to_vec();
    trailing.extend_from_slice(b" {}");
    rejects(
        &trailing,
        Error::InvalidDocument,
        "trailing second document",
    );
    rejects(
        &V2[..V2.len() - 1],
        Error::InvalidDocument,
        "truncated input",
    );
    let mut invalid_utf8 = V2.to_vec();
    let bad_byte = invalid_utf8.iter().position(|&b| b == b'N').unwrap();
    invalid_utf8[bad_byte] = 0xff;
    rejects(&invalid_utf8, Error::InvalidDocument, "invalid UTF8");
    let name = "я".repeat(MAX_NAME_BYTES / 2);
    assert!(change("/preset_name", json!(&name)).is_ok());
    assert_eq!(
        change("/preset_name", json!(name + "a")).err(),
        Some(Error::InvalidName)
    );
    for invalid in [
        "",
        " ..",
        "../x",
        "a\\b",
        "C:x",
        "a\0b",
        "a\u{202e}b",
        "a\u{2067}b",
        "a\u{feff}b",
    ] {
        let err = change("/preset_name", json!(invalid)).err().unwrap();
        assert_eq!(err, Error::InvalidName);
        assert_eq!(err.to_string(), "invalid preset display name");
    }
    for invalid in [json!(0), json!(null), json!({}), json!([])] {
        assert_eq!(
            change("/preset_name", invalid).err(),
            Some(Error::InvalidDocument)
        );
    }
}

#[test]
fn bundled_profiles_are_exact_local_editing_defaults_not_runtime_state() {
    let profiles = [
        BuiltinProfile::Natural,
        BuiltinProfile::Cinematic,
        BuiltinProfile::Performance,
    ];
    assert_eq!(BuiltinProfile::ALL, profiles);
    for (profile, token, name, look) in [
        (BuiltinProfile::Natural, "natural", "Natural", Look::Natural),
        (
            BuiltinProfile::Cinematic,
            "cinematic",
            "Cinematic",
            Look::Cinematic,
        ),
        (
            BuiltinProfile::Performance,
            "performance",
            "Performance",
            Look::Performance,
        ),
    ] {
        assert_eq!(profile.as_str(), token);
        assert_eq!(BuiltinProfile::parse(token), Some(profile));
        let p = Preset::builtin(profile).unwrap();
        assert_eq!((p.schema_version(), p.name(), p.look()), (2, name, look));
        assert!(!p.master_requested());
        assert_eq!(encoded(&p)["effects"], golden()["effects"]);
        assert!(EffectId::ALL.into_iter().all(|id| !p.effect_intent(id)));
        let round_trip = p.to_json().unwrap();
        assert_eq!(
            Preset::from_json(&round_trip).unwrap().to_json().unwrap(),
            round_trip
        );
    }
    for token in ["", "Natural", "ultra", " performance", "other"] {
        assert_eq!(BuiltinProfile::parse(token), None);
    }
}

#[test]
fn reset_one_effect_is_a_local_copy_without_touching_other_intent() {
    let mut raw = golden();
    for key in EFFECT_KEYS {
        raw["effects"][key]["enabled"] = json!(true);
    }
    raw["effects"]["post"]["tone_mapping"] = json!("neutral");
    raw["effects"]["ao"]["intensity"] = json!(0.75);
    raw["effects"]["ssgi"]["quality"] = json!("high");
    raw["effects"]["reflections"]["quality"] = json!("medium");
    raw["effects"]["clouds"]["coverage"] = json!(0.25);
    raw["effects"]["weather"]["phase"] = json!("night");
    raw["effects"]["weather"]["weather"] = json!("storm");
    let p = decode(&raw).unwrap();
    let baseline = Preset::from_json(V1).unwrap(); // migrate absent v1 effect to safe default
    let baseline_v2 = encoded(&baseline.migrate_v2());
    for (id, key) in EffectId::ALL.into_iter().zip(EFFECT_KEYS) {
        let reset = p.reset_effect(id, &baseline).unwrap();
        let mut expected = raw.clone();
        expected["effects"][key] = baseline_v2["effects"][key].clone();
        assert_eq!(encoded(&reset), expected, "{key}");
        assert_eq!(encoded(&p), raw, "source immutable");
        assert_eq!(baseline.to_json().unwrap(), V1);
    }

    // One typed edit affects exactly its existing JSON field, and reset restores
    // just that field, even when the baseline is v1. Reuse this codec fixture.
    use gge_presets::{
        BudgetMode, DayPhase, EffectQuality, QualityTier, ToneMapping, WeatherKind,
        parameter_edit::{Setting, Value as FieldValue},
    };
    let edits = [
        (
            Setting::Master,
            FieldValue::Bool(false),
            "/master_enabled",
            json!(false),
        ),
        (
            Setting::Tier,
            FieldValue::Tier(QualityTier::Ultra),
            "/quality/tier",
            json!("ultra"),
        ),
        (
            Setting::Look,
            FieldValue::Look(Look::Cinematic),
            "/look",
            json!("cinematic"),
        ),
        (
            Setting::BudgetMode,
            FieldValue::BudgetMode(BudgetMode::Manual),
            "/quality/mode",
            json!("manual"),
        ),
        (
            Setting::TargetExtraGpuMs,
            FieldValue::GpuMs(1.25),
            "/quality/target_extra_gpu_ms",
            json!(1.25),
        ),
        (
            Setting::MaxVramMib,
            FieldValue::VramMib(2048),
            "/quality/max_vram_mib",
            json!(2048),
        ),
        (
            Setting::ToneMapping,
            FieldValue::ToneMapping(ToneMapping::Auto),
            "/effects/post/tone_mapping",
            json!("auto"),
        ),
        (
            Setting::AoIntensity,
            FieldValue::Fraction(0.25),
            "/effects/ao/intensity",
            json!(0.25),
        ),
        (
            Setting::SsgiQuality,
            FieldValue::Quality(EffectQuality::Medium),
            "/effects/ssgi/quality",
            json!("medium"),
        ),
        (
            Setting::ReflectionQuality,
            FieldValue::Quality(EffectQuality::High),
            "/effects/reflections/quality",
            json!("high"),
        ),
        (
            Setting::CloudCoverage,
            FieldValue::Fraction(0.75),
            "/effects/clouds/coverage",
            json!(0.75),
        ),
        (
            Setting::DayPhase,
            FieldValue::DayPhase(DayPhase::Dawn),
            "/effects/weather/phase",
            json!("dawn"),
        ),
        (
            Setting::Weather,
            FieldValue::Weather(WeatherKind::Snow),
            "/effects/weather/weather",
            json!("snow"),
        ),
    ];
    for (setting, value, pointer, wire) in edits {
        let changed = p.with_setting(setting, value).unwrap();
        let mut expected = raw.clone();
        *expected.pointer_mut(pointer).unwrap() = wire;
        assert_eq!(encoded(&changed), expected);
        assert_eq!(changed.setting(setting), Some(value));
        *expected.pointer_mut(pointer).unwrap() = baseline_v2.pointer(pointer).unwrap().clone();
        assert_eq!(
            encoded(&changed.reset_setting(setting, &baseline).unwrap()),
            expected
        );
        assert_eq!(encoded(&p), raw);
    }
    for (id, key) in EffectId::ALL.into_iter().zip(EFFECT_KEYS) {
        let setting = Setting::Enabled(id);
        let mut expected = raw.clone();
        expected["effects"][key]["enabled"] = json!(false);
        let changed = p.with_setting(setting, FieldValue::Bool(false)).unwrap();
        assert_eq!(encoded(&changed), expected);
        assert_eq!(changed.setting(setting), Some(FieldValue::Bool(false)));
        assert_eq!(encoded(&changed.reset_setting(setting, &p).unwrap()), raw);
    }
    for invalid in [f64::NAN, f64::INFINITY, -0.01, 1.01] {
        for setting in [Setting::AoIntensity, Setting::CloudCoverage] {
            assert_eq!(
                p.with_setting(setting, FieldValue::Fraction(invalid)).err(),
                Some(Error::InvalidEffectParameter)
            );
        }
    }
    assert_eq!(
        p.with_setting(Setting::Master, FieldValue::Fraction(0.5))
            .err(),
        Some(Error::InvalidEffectParameter)
    );
    let gpu = Setting::TargetExtraGpuMs;
    let vram = Setting::MaxVramMib;
    for (setting, text, value) in [
        (gpu, "1.25", FieldValue::GpuMs(1.25)),
        (gpu, "5e-324", FieldValue::GpuMs(f64::from_bits(1))),
        (gpu, "1000", FieldValue::GpuMs(1000.0)),
        (vram, "1", FieldValue::VramMib(1)),
        (vram, "4294967295", FieldValue::VramMib(u32::MAX)),
    ] {
        assert_eq!(setting.parse_numeric_text(text), Some(value));
        let changed = p.with_setting(setting, value).unwrap();
        let reread = Preset::from_json(&changed.to_json().unwrap()).unwrap();
        assert_eq!(reread.setting(setting), Some(value));
    }
    for text in [
        "", "0", "-1", "1000.01", "1e-9999", "1e9999", "NaN", "inf", "1,25", " 1", "1 ms",
    ] {
        assert_eq!(gpu.parse_numeric_text(text), None, "{text}");
    }
    for text in [
        "",
        "0",
        "-1",
        "1.5",
        "+1",
        "4294967296",
        "1e2",
        " 1",
        "1 MiB",
    ] {
        assert_eq!(vram.parse_numeric_text(text), None, "{text}");
    }
    assert_eq!(gpu.parse_numeric_text(&"1".repeat(65)), None);
    assert_eq!(Setting::Tier.parse_numeric_text("1"), None);
    for value in [0.0, -1.0, 1000.01, f64::NAN, f64::INFINITY] {
        assert_eq!(
            p.with_setting(gpu, FieldValue::GpuMs(value)).err(),
            Some(Error::InvalidBudget)
        );
    }
    assert_eq!(
        p.with_setting(vram, FieldValue::VramMib(0)).err(),
        Some(Error::InvalidMemoryLimit)
    );
    assert_eq!(
        p.with_setting(gpu, FieldValue::VramMib(1)).err(),
        Some(Error::InvalidEffectParameter)
    );
    assert!(baseline.setting(Setting::Master).is_none());
    assert_eq!(
        baseline
            .with_setting(Setting::Master, FieldValue::Bool(false))
            .err(),
        Some(Error::UnsupportedVersion)
    );
    assert_eq!(
        baseline.reset_setting(Setting::Master, &p).err(),
        Some(Error::UnsupportedVersion)
    );
}

#[test]
fn effect_reset_refuses_v1_without_an_explicit_migration() {
    let legacy = Preset::from_json(V1).unwrap();
    let baseline = Preset::from_json(V2).unwrap();
    for id in EffectId::ALL {
        assert_eq!(
            legacy.reset_effect(id, &baseline).err(),
            Some(Error::UnsupportedVersion)
        );
        assert_eq!(legacy.to_json().unwrap(), V1);
        assert_eq!(legacy.schema_version(), LEGACY_SCHEMA_VERSION);
        assert_eq!(baseline.to_json().unwrap(), V2);
    }
}

#[test]
fn accepted_near_decimal_values_keep_typed_and_export_identity() {
    // Raw input avoids serde_json::Value normalization before the parser under test.
    let source = std::str::from_utf8(V2)
        .unwrap()
        .replace(
            "\"target_extra_gpu_ms\":1.5",
            "\"target_extra_gpu_ms\":0.12345678901234502",
        )
        .replace("\"intensity\":0.0", "\"intensity\":0.12345678901234502")
        .replace("\"coverage\":0.0", "\"coverage\":0.12345678901234503");
    let first = Preset::from_json(source.as_bytes()).unwrap();
    let canonical = first.to_json().unwrap();
    let reopened = Preset::from_json(&canonical).unwrap();
    assert!(
        first == reopened,
        "typed values drifted: {} -> {}",
        String::from_utf8_lossy(&canonical),
        String::from_utf8_lossy(&reopened.to_json().unwrap())
    );
    assert_eq!(reopened.to_json().unwrap(), canonical);
    assert_eq!(
        first.target_extra_gpu_ms().to_bits(),
        0.12345678901234502_f64.to_bits()
    );

    // Exercise the real append-only catalogue through two independent reopen/save cycles.
    use gge_presets::storage::{CatalogState, Store};
    let t = tempfile::tempdir().unwrap();
    let s = Store::open_managed_in_app_data(t.path()).unwrap();
    s.initialize_catalog(s.catalog_snapshot().unwrap().version)
        .unwrap();
    let snapshot = s.catalog_snapshot().unwrap();
    let CatalogState::Catalog(mut catalog) = snapshot.state else {
        panic!("expected catalogue")
    };
    let custom = catalog.import(source.as_bytes()).unwrap();
    catalog.select(custom).unwrap();
    let imported = s.save_catalog(snapshot.version, &catalog).unwrap();
    drop(s);
    let s = Store::reopen_managed_in_app_data(t.path()).unwrap();
    let snapshot = s.catalog_snapshot().unwrap();
    assert_eq!(snapshot.version, imported.version);
    let CatalogState::Catalog(mut catalog) = snapshot.state else {
        panic!("expected catalogue")
    };
    assert_eq!(
        catalog.compare(custom).unwrap().original.to_json().unwrap(),
        canonical
    );
    assert_eq!(catalog.export(custom).unwrap(), canonical);
    catalog.rename(custom, "Edited").unwrap();
    let edited = s.save_catalog(snapshot.version, &catalog).unwrap();
    drop(s);
    let s = Store::reopen_managed_in_app_data(t.path()).unwrap();
    let snapshot = s.catalog_snapshot().unwrap();
    assert_eq!(snapshot.version, edited.version);
    let CatalogState::Catalog(catalog) = snapshot.state else {
        panic!("expected catalogue")
    };
    let compare = catalog.compare(custom).unwrap();
    assert_eq!(compare.original.to_json().unwrap(), canonical);
    assert!(compare.current == &first.with_name("Edited").unwrap());
    assert_eq!(
        compare.current.target_extra_gpu_ms().to_bits(),
        first.target_extra_gpu_ms().to_bits()
    );
}
