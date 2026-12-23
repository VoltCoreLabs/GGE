use gge_presets::{
    BudgetMode, Error, Look, MAX_DOCUMENT_BYTES, MAX_NAME_BYTES, Preset, QualityTier,
};
use serde_json::{Value, json};

const EXAMPLE: &[u8] = br#"{"schema_version":1,"preset_name":"Natural","look":"natural","master_enabled":true,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}"#;

fn edit(change: impl FnOnce(&mut Value)) -> Result<Preset, Error> {
    let mut value: Value = serde_json::from_slice(EXAMPLE).unwrap();
    change(&mut value);
    Preset::from_json(&serde_json::to_vec(&value).unwrap())
}

fn rejects(bytes: &[u8], error: Error) {
    assert_eq!(Preset::from_json(bytes).err(), Some(error));
}

#[test]
fn round_trip_is_typed_and_deterministic() {
    let p = Preset::from_json(EXAMPLE).unwrap();
    assert_eq!(
        (p.name(), p.look(), p.tier()),
        ("Natural", Look::Natural, QualityTier::Balanced)
    );
    assert!(p.master_requested());
    assert_eq!(p.budget_mode(), BudgetMode::Adaptive);
    assert_eq!((p.target_extra_gpu_ms(), p.max_vram_mib()), (1.5, 400));
    assert_eq!(p.to_json().unwrap(), EXAMPLE);
    let spaced = edit(|v| {
        v["preset_name"] = json!("Вечер · 東京");
    })
    .unwrap();
    assert_eq!(spaced.name(), "Вечер · 東京");
    let bytes = spaced.to_json().unwrap();
    assert_eq!(Preset::from_json(&bytes).unwrap().to_json().unwrap(), bytes);
}

#[test]
fn tiers_and_looks_are_independent() {
    for look in ["natural", "cinematic", "performance"] {
        for tier in ["performance", "balanced", "quality", "ultra"] {
            let p = edit(|v| {
                v["look"] = json!(look);
                v["quality"]["tier"] = json!(tier);
                v["quality"]["mode"] = json!("manual");
                v["master_enabled"] = json!(false);
            })
            .unwrap();
            assert!(!p.master_requested());
            assert_eq!(p.budget_mode(), BudgetMode::Manual);
            let exported: Value = serde_json::from_slice(&p.to_json().unwrap()).unwrap();
            assert_eq!(exported["look"], look);
            assert_eq!(exported["quality"]["tier"], tier);
        }
    }
}

#[test]
fn document_and_name_limits_in_utf8_bytes() {
    let mut at_limit = EXAMPLE.to_vec();
    at_limit.resize(MAX_DOCUMENT_BYTES, b' ');
    assert!(Preset::from_json(&at_limit).is_ok());
    at_limit.push(b' ');
    rejects(&at_limit, Error::TooLarge);
    let exact = "я".repeat(MAX_NAME_BYTES / 2);
    assert!(edit(|v| v["preset_name"] = json!(&exact)).is_ok());
    assert_eq!(
        edit(|v| v["preset_name"] = json!(exact + "a")).err(),
        Some(Error::InvalidName)
    );
}

#[test]
fn invalid_names_do_not_escape_to_errors() {
    for name in [
        "",
        " ",
        " padded",
        "padded ",
        "..",
        ".",
        "../x",
        "a\\b",
        "C:x",
        "a/b",
        "a\0b",
        "a\u{202e}b",
        "a\u{2067}b",
        "a\u{061c}b",
        "a\u{2028}b",
        "a\u{feff}b",
        "a*b",
    ] {
        let err = edit(|v| v["preset_name"] = json!(name)).err().unwrap();
        assert_eq!(err, Error::InvalidName);
        assert_eq!(err.to_string(), "invalid preset display name");
    }
}

#[test]
fn versions_and_shape_are_closed() {
    rejects(
        br#"{"schema_version":2,"future_payload":[]}"#,
        Error::UnsupportedVersion,
    );
    for input in [
        br#"{}"#.as_slice(),
        br#"null"#,
        br#"[1]"#,
        br#"{"schema_version":"1"}"#,
        br#"{"schema_version":1} extra"#,
        b"\xff",
        br#"{"schema_version":1,"schema_version":2}"#,
    ] {
        rejects(input, Error::InvalidDocument);
    }
    for change in [
        ("/look", json!("unknown")),
        ("/look", json!({"natural":null})),
        ("/quality/tier", json!({"balanced":null})),
        ("/quality/mode", json!({"adaptive":null})),
        ("/quality/mode", json!("turbo")),
        ("/quality/tier", json!("max")),
        ("/quality", json!(["balanced", "adaptive", 1.5, 400])),
        ("/master_enabled", json!(1)),
        ("/quality/target_extra_gpu_ms", json!("1.5")),
        ("/quality/max_vram_mib", json!(3.5)),
    ] {
        assert_eq!(
            edit(|v| *v.pointer_mut(change.0).unwrap() = change.1).err(),
            Some(Error::InvalidDocument)
        );
    }
    assert_eq!(
        edit(|v| { v["effects"] = json!({"unknown":true}) }).err(),
        Some(Error::InvalidDocument)
    );
    assert_eq!(
        edit(|v| { v["quality"]["exec"] = json!("not a command") }).err(),
        Some(Error::InvalidDocument)
    );
    assert_eq!(
        edit(|v| {
            v.as_object_mut().unwrap().remove("master_enabled");
        })
        .err(),
        Some(Error::InvalidDocument)
    );
}

#[test]
fn duplicates_do_not_overwrite_or_override() {
    let original = std::str::from_utf8(EXAMPLE).unwrap();
    for (field, replacement) in [
        (
            r#""look":"natural""#,
            r#""look":"natural","look":"cinematic""#,
        ),
        (
            r#""tier":"balanced""#,
            r#""tier":"balanced","tier":"ultra""#,
        ),
        (
            r#""schema_version":1"#,
            r#""schema_version":1,"schema_version":1"#,
        ),
    ] {
        rejects(
            original.replace(field, replacement).as_bytes(),
            Error::InvalidDocument,
        );
    }
}

#[test]
fn numeric_envelopes_do_not_become_hardware_claims() {
    for (value, ok) in [
        (0.01, true),
        (1000.0, true),
        (0.0, false),
        (-1.0, false),
        (1000.01, false),
    ] {
        let result = edit(|v| v["quality"]["target_extra_gpu_ms"] = json!(value));
        if ok {
            assert_eq!(result.unwrap().target_extra_gpu_ms(), value);
        } else {
            assert_eq!(result.err(), Some(Error::InvalidBudget));
        }
    }
    assert_eq!(
        edit(|v| v["quality"]["max_vram_mib"] = json!(0)).err(),
        Some(Error::InvalidMemoryLimit)
    );
    for n in [json!(-1), json!(4294967296u64), json!(null)] {
        assert_eq!(
            edit(|v| v["quality"]["max_vram_mib"] = n).err(),
            Some(Error::InvalidDocument)
        );
    }
    for bad in ["NaN", "Infinity", "1e9999"] {
        rejects(
            std::str::from_utf8(EXAMPLE)
                .unwrap()
                .replace("1.5", bad)
                .as_bytes(),
            Error::InvalidDocument,
        );
    }
}
