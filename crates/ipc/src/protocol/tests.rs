use super::*;
use serde_json::{Value, json};
use std::io::Cursor;

const TOKEN: &str = "0102030405060708090a0b0c0d0e0f10";
const OTHER: &str = "1102030405060708090a0b0c0d0e0f10";
const V1:&[u8]=br#"{"schema_version":1,"preset_name":"Natural","look":"natural","master_enabled":true,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}"#;
const V2: &str = r#"{"schema_version":2,"preset_name":"Natural","look":"natural","master_enabled":true,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400},"effects":{"post":{"enabled":false,"tone_mapping":"auto"},"ao":{"enabled":false,"intensity":0.0},"ssgi":{"enabled":false,"quality":"low"},"skylight":{"enabled":false},"reflections":{"enabled":false,"quality":"low"},"contact_shadows":{"enabled":false},"fog":{"enabled":false},"clouds":{"enabled":false,"coverage":0.0},"water_wetness":{"enabled":false},"materials":{"enabled":false},"weather":{"enabled":false,"phase":"day","weather":"clear"}}}"#;
fn session() -> SessionId {
    SessionId::parse(TOKEN).unwrap()
}
fn other() -> SessionId {
    SessionId::parse(OTHER).unwrap()
}
fn document() -> ConfigDocument {
    ConfigDocument::from_json(V2.as_bytes()).unwrap()
}
fn request(command: Command) -> Request {
    Request::new(73, Some(session()), command).unwrap()
}
fn response(revision: u64, reply: Reply) -> Response {
    Response::new(73, session(), revision, reply).unwrap()
}
fn status() -> Reply {
    Reply::Status {
        scope: RuntimeScope::OwnedHarness,
        frame_id: Some(9),
        master_requested: true,
        applied: false,
    }
}
fn req_body(command: &str) -> String {
    format!(r#"{{"protocol_version":1,"request_id":73,"session":"{TOKEN}","command":{command}}}"#)
}
fn resp_body(revision: u64, reply: &str) -> String {
    format!(
        r#"{{"protocol_version":1,"request_id":73,"session":"{TOKEN}","runtime_revision":{revision},"reply":{reply}}}"#
    )
}
fn encode_req_json(v: &Value) -> Result<Request, ProtocolError> {
    decode_request(&serde_json::to_vec(v).unwrap())
}
fn encode_resp_json(v: &Value) -> Result<Response, ProtocolError> {
    decode_response(&serde_json::to_vec(v).unwrap())
}

#[test]
fn golden_seven_requests_and_explicit_bootstrap_epoch() {
    assert_eq!(PROTOCOL_VERSION, 1);
    assert_eq!(CONFIG_SCHEMA_VERSION, 2);
    assert_eq!(MAX_FRAME_BYTES, 65536);
    assert_eq!(session().as_token(), TOKEN);
    assert_eq!(
        session().as_bytes(),
        [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
    );
    let initial = Request::new(1, None, Command::GetStatus).unwrap();
    let golden=br#"{"protocol_version":1,"request_id":1,"session":null,"command":{"method":"get_status"}}"#;
    assert_eq!(encode_request(&initial).unwrap(), golden);
    assert_eq!(decode_request(golden).unwrap(), initial);
    let fixtures = [
        (Command::GetStatus, r#"{"method":"get_status"}"#.into()),
        (
            Command::GetCapabilities,
            r#"{"method":"get_capabilities"}"#.into(),
        ),
        (Command::GetMetrics, r#"{"method":"get_metrics"}"#.into()),
        (
            Command::GetOwnedExposureGpuMetricsV1,
            r#"{"method":"get_owned_exposure_gpu_metrics_v1"}"#.into(),
        ),
        (Command::GetConfig, r#"{"method":"get_config"}"#.into()),
        (
            Command::ApplyConfig {
                expected_revision: 8,
                config: document(),
            },
            format!(r#"{{"method":"apply_config","expected_revision":8,"config":{V2}}}"#),
        ),
        (
            Command::SavePreset {
                expected_revision: 8,
            },
            r#"{"method":"save_preset","expected_revision":8}"#.into(),
        ),
        (
            Command::ResetEffect {
                expected_revision: 8,
                effect: EffectId::G08,
            },
            r#"{"method":"reset_effect","expected_revision":8,"effect":"G08"}"#.into(),
        ),
    ];
    for (command, body) in fixtures {
        let req = request(command);
        let exact = req_body(&body);
        assert_eq!(encode_request(&req).unwrap(), exact.as_bytes());
        let decoded = decode_request(exact.as_bytes()).unwrap();
        assert_eq!(decoded, req);
        assert_eq!(
            (
                decoded.request_id(),
                decoded.session(),
                decoded.protocol_version()
            ),
            (73, Some(session()), 1)
        );
        assert_eq!(encode_request(&decoded).unwrap(), exact.as_bytes());
    }
    for command in [
        Command::GetCapabilities,
        Command::GetMetrics,
        Command::GetOwnedExposureGpuMetricsV1,
        Command::GetConfig,
        Command::ApplyConfig {
            expected_revision: 0,
            config: document(),
        },
        Command::SavePreset {
            expected_revision: 0,
        },
        Command::ResetEffect {
            expected_revision: 0,
            effect: EffectId::G01,
        },
    ] {
        assert_eq!(
            Request::new(1, None, command).err(),
            Some(ProtocolError::InvalidRequest)
        );
    }
}

// Codec-only owned observation fixture, never evidence of native GPU work.
const OWNED_GPU_REPLY: &str = r#"{"kind":"owned_exposure_gpu_metrics_v1","read_frame":9,"observation":{"status":"settled","snapshot":{"frame_id":8,"revision":9,"route":"warm","backend":"warp","capture_state":"collecting","latest_attempt":{"ordinal":0,"intended_frame":8,"accepted":{"frame_id":8,"revision":9,"route":"warm"},"outcome":"calibrated"},"latest_calibrated":{"frame_id":8,"revision":9,"route":"warm","start_tick":10,"end_tick":12,"frequency_hz":1000000000,"freshness":"exact_accepted_frame"}}}}"#;
fn owned_gpu_reply() -> Reply {
    let receipt = OwnedGpuReceipt {
        frame_id: 8,
        revision: 9,
        route: OwnedGpuRoute::Warm,
    };
    Reply::OwnedExposureGpuMetricsV1 {
        read_frame: 9,
        observation: OwnedGpuObservation::Settled {
            snapshot: OwnedGpuSnapshot {
                frame_id: receipt.frame_id,
                revision: receipt.revision,
                route: receipt.route,
                backend: Some(OwnedGpuBackend::Warp),
                capture_state: OwnedGpuCaptureState::Collecting,
                latest_attempt: Some(OwnedGpuAttempt {
                    ordinal: 0,
                    intended_frame: receipt.frame_id,
                    accepted: Some(receipt),
                    outcome: OwnedGpuAttemptOutcome::Calibrated,
                }),
                latest_calibrated: Some(OwnedGpuSample {
                    frame_id: receipt.frame_id,
                    revision: receipt.revision,
                    route: receipt.route,
                    start_tick: 10,
                    end_tick: 12,
                    frequency_hz: 1_000_000_000,
                    freshness: OwnedGpuFreshness::ExactAcceptedFrame,
                }),
            },
        },
    }
}

fn all_capabilities_json() -> String {
    let rows=(1..=11).map(|id|format!(r#"{{"effect":"G{id:02}","requested":false,"effective":false,"availability":"unavailable","applied":false}}"#)).collect::<Vec<_>>().join(",");
    format!(r#"{{"kind":"capabilities","effects":[{rows}]}}"#)
}

#[test]
fn golden_all_reply_kinds_are_exact_bounded_data_not_effect_claims() {
    let fixtures=[
        (status(),r#"{"kind":"status","scope":"owned_harness","frame_id":9,"master_requested":true,"applied":false}"#.into()),
        (Reply::Capabilities{effects:capability_rows(document().preset())},all_capabilities_json()),
        (Reply::Metrics{frame_id:Some(9),submitted_frames:9,cpu_submit_ns:Some(2100)},r#"{"kind":"metrics","frame_id":9,"submitted_frames":9,"cpu_submit_ns":2100}"#.into()),
        (owned_gpu_reply(), OWNED_GPU_REPLY.into()),
        (Reply::OwnedExposureGpuMetricsV1{read_frame:9,observation:OwnedGpuObservation::Unavailable{reason:OwnedGpuUnavailableReason::NoSettledSnapshot}},r#"{"kind":"owned_exposure_gpu_metrics_v1","read_frame":9,"observation":{"status":"unavailable","reason":"no_settled_snapshot"}}"#.into()),
        (Reply::Config{config:document()},format!(r#"{{"kind":"config","config":{V2}}}"#)),
        (Reply::AppliedConfig{frame_id:9,config:document()},format!(r#"{{"kind":"applied_config","frame_id":9,"config":{V2}}}"#)),
        (Reply::EffectReset{frame_id:9,effect:EffectId::G02,config:document()},format!(r#"{{"kind":"effect_reset","frame_id":9,"effect":"G02","config":{V2}}}"#)),
        (Reply::PresetSnapshot{frame_id:9,config:document()},format!(r#"{{"kind":"preset_snapshot","frame_id":9,"config":{V2}}}"#)),
        (Reply::Error{code:ErrorCode::Conflict},r#"{"kind":"error","code":"conflict"}"#.into()),
    ];
    for (reply, body) in fixtures {
        let expected = response(9, reply);
        let raw = resp_body(9, &body);
        assert_eq!(encode_response(&expected).unwrap(), raw.as_bytes());
        let got = decode_response(raw.as_bytes()).unwrap();
        assert_eq!(got, expected);
        assert_eq!(
            (got.request_id(), got.session(), got.runtime_revision()),
            (73, session(), 9)
        );
        assert_eq!(encode_response(&got).unwrap(), raw.as_bytes());
    }
    for code in [
        ErrorCode::InvalidRequest,
        ErrorCode::ProtocolMismatch,
        ErrorCode::SessionMismatch,
        ErrorCode::Conflict,
        ErrorCode::Unavailable,
        ErrorCode::Timeout,
        ErrorCode::Uncertain,
        ErrorCode::Busy,
        ErrorCode::Capacity,
        ErrorCode::Replay,
    ] {
        let r = response(0, Reply::Error { code });
        assert_eq!(decode_response(&encode_response(&r).unwrap()).unwrap(), r);
        assert_eq!(serde_json::to_value(code).unwrap(), json!(code.as_str()));
    }
    let before = response(
        0,
        Reply::Metrics {
            frame_id: None,
            submitted_frames: 0,
            cpu_submit_ns: None,
        },
    );
    assert_eq!(
        decode_response(&encode_response(&before).unwrap()).unwrap(),
        before
    );
    let before_status = response(
        0,
        Reply::Status {
            scope: RuntimeScope::OwnedHarness,
            frame_id: None,
            master_requested: false,
            applied: false,
        },
    );
    assert_eq!(
        decode_response(&encode_response(&before_status).unwrap()).unwrap(),
        before_status
    );
}

// Build duplicate keys from an independent Value tree using a unique marker.
// Raw JSON, not normalization through Value, is passed to the actual decoder.
fn duplicate_at(value: &Value, path: &str, key: &str) -> String {
    let mut v = value.clone();
    let object = v.pointer_mut(path).unwrap().as_object_mut().unwrap();
    let existing = object[key].clone();
    let marker = "__gge_duplicate_fixture__";
    object.insert(marker.into(), existing);
    serde_json::to_string(&v).unwrap().replace(
        &format!("\"{marker}\":"),
        &format!("{}:", serde_json::to_string(key).unwrap()),
    )
}
fn matrix(value: &Value, path: &str, fields: &[&str], mut rejects: impl FnMut(&[u8])) {
    let object = value.pointer(path).unwrap();
    // Positional values in exact schema order, not an accidental malformed tuple.
    let positional = Value::Array(fields.iter().map(|field| object[*field].clone()).collect());
    for bad in [
        positional,
        json!(null),
        json!(false),
        json!("object"),
        json!(0),
    ] {
        let mut v = value.clone();
        *v.pointer_mut(path).unwrap() = bad;
        rejects(&serde_json::to_vec(&v).unwrap());
    }
    let mut v = value.clone();
    v.pointer_mut(path)
        .unwrap()
        .as_object_mut()
        .unwrap()
        .insert("unknown".into(), json!(true));
    rejects(&serde_json::to_vec(&v).unwrap());
    for field in fields {
        let mut v = value.clone();
        v.pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(*field);
        rejects(&serde_json::to_vec(&v).unwrap());
        rejects(duplicate_at(value, path, field).as_bytes());
    }
}

#[test]
fn every_request_envelope_and_operation_requires_closed_object_and_keys() {
    let cases = [
        (r#"{"method":"get_status"}"#.to_owned(), &["method"][..]),
        (
            r#"{"method":"get_capabilities"}"#.to_owned(),
            &["method"][..],
        ),
        (r#"{"method":"get_metrics"}"#.to_owned(), &["method"][..]),
        (
            r#"{"method":"get_owned_exposure_gpu_metrics_v1"}"#.to_owned(),
            &["method"][..],
        ),
        (r#"{"method":"get_config"}"#.to_owned(), &["method"][..]),
        (
            format!(r#"{{"method":"apply_config","expected_revision":8,"config":{V2}}}"#),
            &["method", "expected_revision", "config"][..],
        ),
        (
            r#"{"method":"save_preset","expected_revision":8}"#.to_owned(),
            &["method", "expected_revision"][..],
        ),
        (
            r#"{"method":"reset_effect","expected_revision":8,"effect":"G07"}"#.to_owned(),
            &["method", "expected_revision", "effect"][..],
        ),
    ];
    for (body, fields) in cases {
        let v: Value = serde_json::from_str(&req_body(&body)).unwrap();
        let rejects = |raw: &[u8]| {
            assert!(
                decode_request(raw).is_err(),
                "accepted malformed request: {}",
                String::from_utf8_lossy(raw)
            )
        };
        matrix(
            &v,
            "",
            &["protocol_version", "request_id", "session", "command"],
            rejects,
        );
        matrix(&v, "/command", fields, rejects);
    }
    let v: Value = serde_json::from_str(&req_body(
        r#"{"method":"save_preset","expected_revision":8}"#,
    ))
    .unwrap();
    for field in [
        "path",
        "store_id",
        "profile_id",
        "expected_store_revision",
        "script",
        "args",
    ] {
        let mut bad = v.clone();
        bad["command"][field] = json!("not_a_peer_operation");
        assert!(encode_req_json(&bad).is_err(), "{field}");
    }
    for method in [
        json!("unknown"),
        json!("GET_STATUS"),
        json!({"get_status":null}),
        json!(0),
        json!(false),
    ] {
        let mut bad: Value = serde_json::from_str(&req_body(r#"{"method":"get_status"}"#)).unwrap();
        bad["command"]["method"] = method;
        assert!(encode_req_json(&bad).is_err());
    }
}

#[test]
fn every_reply_envelope_kind_and_capability_row_is_closed_and_object_only() {
    let cases=[
        (r#"{"kind":"status","scope":"owned_harness","frame_id":9,"master_requested":true,"applied":false}"#.into(),&["kind","scope","frame_id","master_requested","applied"][..]),
        (all_capabilities_json(),&["kind","effects"][..]),
        (r#"{"kind":"metrics","frame_id":9,"submitted_frames":9,"cpu_submit_ns":2100}"#.into(),&["kind","frame_id","submitted_frames","cpu_submit_ns"][..]),
        (OWNED_GPU_REPLY.into(), &["kind","read_frame","observation"][..]),
        (format!(r#"{{"kind":"config","config":{V2}}}"#),&["kind","config"][..]),
        (format!(r#"{{"kind":"applied_config","frame_id":9,"config":{V2}}}"#),&["kind","frame_id","config"][..]),
        (format!(r#"{{"kind":"effect_reset","frame_id":9,"effect":"G02","config":{V2}}}"#),&["kind","frame_id","effect","config"][..]),
        (format!(r#"{{"kind":"preset_snapshot","frame_id":9,"config":{V2}}}"#),&["kind","frame_id","config"][..]),
        (r#"{"kind":"error","code":"conflict"}"#.into(),&["kind","code"][..]),
    ];
    for (body, fields) in cases {
        let v: Value = serde_json::from_str(&resp_body(9, &body)).unwrap();
        let rejects = |raw: &[u8]| {
            assert!(
                decode_response(raw).is_err(),
                "accepted malformed reply: {}",
                String::from_utf8_lossy(raw)
            )
        };
        matrix(
            &v,
            "",
            &[
                "protocol_version",
                "request_id",
                "session",
                "runtime_revision",
                "reply",
            ],
            rejects,
        );
        matrix(&v, "/reply", fields, rejects);
        if v["reply"]["kind"] == "owned_exposure_gpu_metrics_v1" {
            let path = "/reply/observation";
            matrix(&v, path, &["status", "snapshot"], rejects);
            // The calibrated fixture requires these objects semantically:
            // reject exact positional arrays (as well as other bad shapes),
            // missing/duplicate keys and unknown keys at every nested level.
            for (suffix, keys) in [
                (
                    "/snapshot",
                    &[
                        "frame_id",
                        "revision",
                        "route",
                        "backend",
                        "capture_state",
                        "latest_attempt",
                        "latest_calibrated",
                    ][..],
                ),
                (
                    "/snapshot/latest_attempt",
                    &["ordinal", "intended_frame", "accepted", "outcome"][..],
                ),
                (
                    "/snapshot/latest_attempt/accepted",
                    &["frame_id", "revision", "route"][..],
                ),
                (
                    "/snapshot/latest_calibrated",
                    &[
                        "frame_id",
                        "revision",
                        "route",
                        "start_tick",
                        "end_tick",
                        "frequency_hz",
                        "freshness",
                    ][..],
                ),
            ] {
                matrix(&v, &format!("{path}{suffix}"), keys, rejects);
            }
        }
        if v["reply"]["kind"] == "capabilities" {
            for i in 0..11 {
                matrix(
                    &v,
                    &format!("/reply/effects/{i}"),
                    &[
                        "effect",
                        "requested",
                        "effective",
                        "availability",
                        "applied",
                    ],
                    rejects,
                );
            }
        }
    }
}

#[test]
fn ids_versions_wrong_types_trailing_and_size_envelopes_fail_closed() {
    for token in [
        "",
        "00000000000000000000000000000000",
        "0102030405060708090A0B0C0D0E0F10",
        "01020304-0506-0708-090a-0b0c0d0e0f10",
        "0102030405060708090a0b0c0d0e0f1g",
        "0123",
        "éééééééééééééééé",
    ] {
        assert_eq!(
            SessionId::parse(token).err(),
            Some(ProtocolError::InvalidId)
        );
    }
    assert_eq!(
        SessionId::from_bytes([0; 16]).err(),
        Some(ProtocolError::InvalidId)
    );
    let req = req_body(r#"{"method":"get_status"}"#);
    let resp = resp_body(0, r#"{"kind":"error","code":"unavailable"}"#);
    for (raw, is_request) in [(req, true), (resp, false)] {
        let valid: Value = serde_json::from_str(&raw).unwrap();
        let reject = |bytes: &[u8]| {
            let err = if is_request {
                decode_request(bytes).err()
            } else {
                decode_response(bytes).err()
            };
            assert!(err.is_some(), "accepted {}", String::from_utf8_lossy(bytes));
        };
        for bad in [
            json!(0),
            json!(-1),
            json!(1.25),
            json!("73"),
            json!(null),
            json!(true),
            json!([]),
        ] {
            let mut v = valid.clone();
            v["request_id"] = bad;
            reject(&serde_json::to_vec(&v).unwrap());
        }
        for bad in [
            json!("00000000000000000000000000000000"),
            json!("UPPER"),
            json!(1),
            json!({}),
            json!([]),
            json!(true),
        ] {
            let mut v = valid.clone();
            v["session"] = bad;
            reject(&serde_json::to_vec(&v).unwrap());
        }
        for bad in [json!("1"), json!(1.5), json!(null), json!({}), json!(-1)] {
            let mut v = valid.clone();
            v["protocol_version"] = bad;
            reject(&serde_json::to_vec(&v).unwrap());
        }
        let mut future = valid.clone();
        future["protocol_version"] = json!(2);
        let bytes = serde_json::to_vec(&future).unwrap();
        let err = if is_request {
            decode_request(&bytes).err()
        } else {
            decode_response(&bytes).err()
        };
        assert_eq!(err, Some(ProtocolError::VersionMismatch));
        reject(
            raw.replace("\"request_id\":73", "\"request_id\":18446744073709551616")
                .as_bytes(),
        );
        reject(&[0xff]);
        reject(format!("{raw}{{}}").as_bytes());
        reject(format!("{raw} ").as_bytes());
        reject(format!(" {raw}").as_bytes());
        reject(format!("{raw}\n").as_bytes());
        reject(&raw.as_bytes()[..raw.len() - 1]);
        // Exact size boundary with allowed whitespace *inside* the root braces.
        let mut exact = vec![b'{'];
        exact.resize(1 + MAX_FRAME_BYTES - raw.len(), b' ');
        exact.extend_from_slice(&raw.as_bytes()[1..]);
        assert_eq!(exact.len(), MAX_FRAME_BYTES);
        assert!(if is_request {
            decode_request(&exact).is_ok()
        } else {
            decode_response(&exact).is_ok()
        });
        exact.insert(1, b' ');
        let err = if is_request {
            decode_request(&exact).err()
        } else {
            decode_response(&exact).err()
        };
        assert_eq!(err, Some(ProtocolError::FrameTooLarge));
    }
    let p = Preset::from_json(V1).unwrap();
    assert_eq!(
        ConfigDocument::from_preset(&p).err(),
        Some(ProtocolError::InvalidConfig)
    );
    assert_eq!(
        ConfigDocument::from_json(V1).err(),
        Some(ProtocolError::InvalidConfig)
    );
}

#[test]
fn raw_v2_config_validation_does_not_normalize_duplicate_or_untrusted_fields() {
    let doc = document();
    assert_eq!(doc.as_json(), V2);
    assert_eq!(doc.preset().schema_version(), 2);
    let valid = serde_json::from_str::<Value>(V2).unwrap();
    // Noncanonical object order is valid on IPC; after checking every raw field,
    // the preset codec emits its deterministic v2 form.
    let reordered = serde_json::to_string(&valid).unwrap();
    assert_eq!(
        ConfigDocument::from_json(reordered.as_bytes()).unwrap(),
        doc
    );

    for bad in [
        duplicate_at(&valid, "", "schema_version"),
        duplicate_at(&valid, "/quality", "tier"),
        duplicate_at(&valid, "/effects", "clouds"),
        duplicate_at(&valid, "/effects/clouds", "coverage"),
        duplicate_at(&valid, "/effects/post", "enabled"),
        V2.replace("\"coverage\":0.0", "\"coverage\":NaN"),
        V2.replace("\"coverage\":0.0", "\"coverage\":1e9999"),
        V2.replace("\"coverage\":0.0", "\"coverage\":1.01"),
        V2.replace("\"intensity\":0.0", "\"intensity\":-0.1"),
        V2.replace(
            "\"tone_mapping\":\"auto\"",
            "\"tone_mapping\":{\"auto\":null}",
        ),
        V2.replace("{\"enabled\":false,\"coverage\":0.0}", "[false,0.0]"),
        V2.replace("\"effects\":{", "\"arbitrary\":true,\"effects\":{"),
        std::str::from_utf8(V1).unwrap().into(),
        r#""{\"schema_version\":2}""#.into(),
        "[]".into(),
        "null".into(),
    ] {
        let req = req_body(&format!(
            r#"{{"method":"apply_config","expected_revision":1,"config":{bad}}}"#
        ));
        assert!(
            decode_request(req.as_bytes()).is_err(),
            "accepted invalid nested config"
        );
        for body in [
            format!(r#"{{"kind":"config","config":{bad}}}"#),
            format!(r#"{{"kind":"applied_config","frame_id":9,"config":{bad}}}"#),
            format!(r#"{{"kind":"effect_reset","frame_id":9,"effect":"G01","config":{bad}}}"#),
            format!(r#"{{"kind":"preset_snapshot","frame_id":9,"config":{bad}}}"#),
        ] {
            assert!(decode_response(resp_body(1, &body).as_bytes()).is_err());
        }
    }
    let mut untrusted = valid;
    untrusted["effects"]["post"]["enabled"] = json!(true);
    untrusted["effects"]["clouds"]["enabled"] = json!(true);
    for master in [false, true] {
        untrusted["master_enabled"] = json!(master);
        let config = ConfigDocument::from_json(&serde_json::to_vec(&untrusted).unwrap()).unwrap();
        let rows = capability_rows(config.preset());
        for (i, row) in rows.iter().enumerate() {
            let wanted = [0, 7].contains(&i);
            assert_eq!(row.effect, EffectId::ALL[i]);
            assert_eq!(row.requested, wanted);
            assert_eq!(row.effective, wanted && master);
            assert_eq!(row.availability, Availability::Unavailable);
            assert!(!row.applied);
        }
        assert!(Response::new(1, session(), 0, Reply::Capabilities { effects: rows }).is_ok());
    }
}

#[test]
fn typed_replies_refuse_fabricated_capabilities_metrics_and_invalid_frame_ids() {
    let status:Value=serde_json::from_str(&resp_body(0,r#"{"kind":"status","scope":"owned_harness","frame_id":null,"master_requested":false,"applied":false}"#)).unwrap();
    for (field, bad) in [
        ("scope", json!("gta_legacy")),
        ("scope", json!({"owned_harness":null})),
        ("frame_id", json!(0)),
        ("frame_id", json!(-1)),
        ("frame_id", json!("1")),
        ("master_requested", json!(1)),
        ("applied", json!(true)),
        ("applied", json!(0)),
    ] {
        let mut v = status.clone();
        v["reply"][field] = bad;
        assert!(encode_resp_json(&v).is_err());
    }
    let caps: Value = serde_json::from_str(&resp_body(0, &all_capabilities_json())).unwrap();
    for (field, bad) in [
        ("effect", json!("G12")),
        ("effect", json!({"G01":null})),
        ("effect", json!("G02")),
        ("requested", json!(1)),
        ("effective", json!(true)),
        ("availability", json!("verified")),
        ("availability", json!({"unavailable":null})),
        ("applied", json!(true)),
    ] {
        let mut v = caps.clone();
        v["reply"]["effects"][0][field] = bad;
        assert!(encode_resp_json(&v).is_err());
    }
    let mut missing = caps.clone();
    missing["reply"]["effects"].as_array_mut().unwrap().pop();
    assert!(encode_resp_json(&missing).is_err());
    let mut extra = caps.clone();
    extra["reply"]["effects"]
        .as_array_mut()
        .unwrap()
        .push(caps["reply"]["effects"][0].clone());
    assert!(encode_resp_json(&extra).is_err());
    let mut inconsistent = caps.clone();
    inconsistent["reply"]["effects"][0]["requested"] = json!(true);
    inconsistent["reply"]["effects"][0]["effective"] = json!(true);
    inconsistent["reply"]["effects"][1]["requested"] = json!(true);
    assert_eq!(
        encode_resp_json(&inconsistent).err(),
        Some(ProtocolError::InvalidResponse)
    );
    let metrics: Value = serde_json::from_str(&resp_body(
        0,
        r#"{"kind":"metrics","frame_id":9,"submitted_frames":9,"cpu_submit_ns":2100}"#,
    ))
    .unwrap();
    for (field, bad) in [
        ("frame_id", json!(null)),
        ("frame_id", json!(0)),
        ("frame_id", json!(8)),
        ("submitted_frames", json!(0)),
        ("submitted_frames", json!(-1)),
        ("submitted_frames", json!("9")),
        ("cpu_submit_ns", json!(-1)),
        ("cpu_submit_ns", json!(1.5)),
        ("cpu_submit_ns", json!("1")),
    ] {
        let mut v = metrics.clone();
        v["reply"][field] = bad;
        assert!(encode_resp_json(&v).is_err());
    }
    let gpu: Value = serde_json::from_str(&resp_body(9, OWNED_GPU_REPLY)).unwrap();
    let snap = "/reply/observation/snapshot";
    for (field, bad) in [
        ("/reply/read_frame", json!(10)),
        ("/reply/observation/snapshot/revision", json!(8)),
        ("/reply/observation/snapshot/backend", json!({"warp":null})),
        (
            "/reply/observation/snapshot/capture_state",
            json!("disabled"),
        ),
        (
            "/reply/observation/snapshot/latest_attempt/ordinal",
            json!(64),
        ),
        ("/reply/observation/snapshot/latest_calibrated", json!(null)),
        (
            "/reply/observation/snapshot/latest_calibrated/route",
            json!("original"),
        ),
        (
            "/reply/observation/snapshot/latest_calibrated/start_tick",
            json!(13),
        ),
        (
            "/reply/observation/snapshot/latest_calibrated/frequency_hz",
            json!(0),
        ),
        (
            "/reply/observation/snapshot/latest_calibrated/freshness",
            json!("historical"),
        ),
    ] {
        let mut bad_gpu = gpu.clone();
        *bad_gpu.pointer_mut(field).unwrap() = bad;
        assert!(encode_resp_json(&bad_gpu).is_err(), "{field}");
    }
    let mut pending = gpu.clone();
    *pending
        .pointer_mut(&format!("{snap}/latest_attempt/outcome"))
        .unwrap() = json!("pending");
    *pending
        .pointer_mut(&format!("{snap}/latest_calibrated"))
        .unwrap() = json!(null);
    assert!(encode_resp_json(&pending).is_ok());
    // Required nullable objects still accept explicit null when the
    // observed native state actually has no such receipt/sample.
    let mut unaccepted = pending.clone();
    unaccepted["reply"]["observation"]["snapshot"]["latest_attempt"]["outcome"] =
        json!("unavailable");
    unaccepted["reply"]["observation"]["snapshot"]["latest_attempt"]["accepted"] = json!(null);
    assert!(encode_resp_json(&unaccepted).is_ok());
    let mut disabled = gpu.clone();
    let disabled_snapshot = disabled.pointer_mut(snap).unwrap();
    disabled_snapshot["capture_state"] = json!("disabled");
    disabled_snapshot["backend"] = json!(null);
    disabled_snapshot["latest_attempt"] = json!(null);
    disabled_snapshot["latest_calibrated"] = json!(null);
    assert!(encode_resp_json(&disabled).is_ok());
    let mut fps = metrics.clone();
    fps["reply"]["fps"] = json!(60);
    assert!(encode_resp_json(&fps).is_err());
    let mut completion = metrics.clone();
    completion["reply"]["gpu_duration_ns"] = json!(123);
    assert!(encode_resp_json(&completion).is_err());
    assert_eq!(
        Response::new(
            1,
            session(),
            0,
            Reply::Metrics {
                frame_id: None,
                submitted_frames: 0,
                cpu_submit_ns: Some(1)
            }
        )
        .err(),
        Some(ProtocolError::InvalidResponse)
    );
    for reply in [
        Reply::AppliedConfig {
            frame_id: 0,
            config: document(),
        },
        Reply::EffectReset {
            frame_id: 0,
            effect: EffectId::G01,
            config: document(),
        },
        Reply::PresetSnapshot {
            frame_id: 0,
            config: document(),
        },
    ] {
        assert_eq!(
            Response::new(1, session(), 1, reply).err(),
            Some(ProtocolError::InvalidResponse)
        );
    }
    for kind in ["unknown", "APPLIED", "ack"] {
        let mut v = status.clone();
        v["reply"]["kind"] = json!(kind);
        assert!(encode_resp_json(&v).is_err());
    }
    for code in [
        json!("ok"),
        json!({"timeout":null}),
        json!(false),
        json!("raw error with path"),
    ] {
        let mut v: Value =
            serde_json::from_str(&resp_body(0, r#"{"kind":"error","code":"timeout"}"#)).unwrap();
        v["reply"]["code"] = code;
        assert!(encode_resp_json(&v).is_err());
    }
}

#[test]
fn correlations_bind_request_epoch_method_config_revision_and_capture_receipt() {
    let gpu = request(Command::GetOwnedExposureGpuMetricsV1);
    let valid_gpu = response(9, owned_gpu_reply());
    assert!(validate_response(&gpu, &valid_gpu).is_ok());
    assert_eq!(
        validate_response(&request(Command::GetMetrics), &valid_gpu),
        Err(ProtocolError::CorrelationMismatch)
    );
    let apply = request(Command::ApplyConfig {
        expected_revision: 8,
        config: document(),
    });
    let good = response(
        9,
        Reply::AppliedConfig {
            frame_id: 1,
            config: document(),
        },
    );
    assert!(validate_response(&apply, &good).is_ok());
    let wrong_id = Response::new(74, session(), 9, good.reply().clone()).unwrap();
    assert_eq!(
        validate_response(&apply, &wrong_id),
        Err(ProtocolError::CorrelationMismatch)
    );
    let wrong_epoch = Response::new(73, other(), 9, good.reply().clone()).unwrap();
    assert_eq!(
        validate_response(&apply, &wrong_epoch),
        Err(ProtocolError::SessionMismatch)
    );
    let wrong_revision = response(8, good.reply().clone());
    assert_eq!(
        validate_response(&apply, &wrong_revision),
        Err(ProtocolError::RevisionMismatch)
    );
    let mut changed: Value = serde_json::from_str(V2).unwrap();
    changed["master_enabled"] = json!(false);
    let changed = ConfigDocument::from_json(&serde_json::to_vec(&changed).unwrap()).unwrap();
    assert_eq!(
        validate_response(
            &apply,
            &response(
                9,
                Reply::AppliedConfig {
                    frame_id: 1,
                    config: changed
                }
            )
        ),
        Err(ProtocolError::CorrelationMismatch)
    );
    assert_eq!(
        validate_response(&apply, &response(9, Reply::Config { config: document() })),
        Err(ProtocolError::CorrelationMismatch)
    );
    let overflow = request(Command::ApplyConfig {
        expected_revision: u64::MAX,
        config: document(),
    });
    assert_eq!(
        validate_response(&overflow, &response(0, good.reply().clone())),
        Err(ProtocolError::RevisionMismatch)
    );

    let reset = request(Command::ResetEffect {
        expected_revision: 9,
        effect: EffectId::G08,
    });
    let reset_ack = response(
        10,
        Reply::EffectReset {
            frame_id: 2,
            effect: EffectId::G08,
            config: document(),
        },
    );
    assert!(validate_response(&reset, &reset_ack).is_ok());
    assert_eq!(
        validate_response(
            &reset,
            &response(
                10,
                Reply::EffectReset {
                    frame_id: 2,
                    effect: EffectId::G07,
                    config: document()
                }
            )
        ),
        Err(ProtocolError::CorrelationMismatch)
    );
    let save = request(Command::SavePreset {
        expected_revision: 10,
    });
    let capture = response(
        10,
        Reply::PresetSnapshot {
            frame_id: 3,
            config: document(),
        },
    );
    assert!(validate_response(&save, &capture).is_ok());
    assert_eq!(
        validate_response(&save, &response(11, capture.reply().clone())),
        Err(ProtocolError::RevisionMismatch)
    );
    assert_eq!(
        validate_response(&save, &reset_ack),
        Err(ProtocolError::CorrelationMismatch)
    );
    assert_eq!(
        validate_response(
            &save,
            &Response::new(73, other(), 10, capture.reply().clone()).unwrap()
        ),
        Err(ProtocolError::SessionMismatch)
    );

    // Epoch discovery is read-only. A stale-epoch error is correlated refusal, not
    // a successful state adoption/ACK; the exact same stale success is rejected.
    let initial = Request::new(73, None, Command::GetStatus).unwrap();
    assert!(validate_response(&initial, &Response::new(73, other(), 0, status()).unwrap()).is_ok());
    assert_eq!(
        validate_response(&initial, &good),
        Err(ProtocolError::CorrelationMismatch)
    );
    let stale = Response::new(
        73,
        other(),
        0,
        Reply::Error {
            code: ErrorCode::SessionMismatch,
        },
    )
    .unwrap();
    assert!(validate_response(&apply, &stale).is_ok());
    assert!(matches!(
        stale.reply(),
        Reply::Error {
            code: ErrorCode::SessionMismatch
        }
    ));
    let fake_error = Response::new(
        73,
        other(),
        0,
        Reply::Error {
            code: ErrorCode::Timeout,
        },
    )
    .unwrap();
    assert_eq!(
        validate_response(&apply, &fake_error),
        Err(ProtocolError::SessionMismatch)
    );
    let wrong_id = Response::new(
        74,
        other(),
        0,
        Reply::Error {
            code: ErrorCode::SessionMismatch,
        },
    )
    .unwrap();
    assert_eq!(
        validate_response(&apply, &wrong_id),
        Err(ProtocolError::CorrelationMismatch)
    );
    for code in [
        ErrorCode::Conflict,
        ErrorCode::Timeout,
        ErrorCode::Replay,
        ErrorCode::Uncertain,
        ErrorCode::Unavailable,
    ] {
        let refused = response(8, Reply::Error { code });
        assert!(validate_response(&apply, &refused).is_ok());
        assert!(matches!(refused.reply(), Reply::Error { .. }));
    }
    for (command, reply) in [
        (Command::GetStatus, status()),
        (
            Command::GetCapabilities,
            Reply::Capabilities {
                effects: capability_rows(document().preset()),
            },
        ),
        (
            Command::GetMetrics,
            Reply::Metrics {
                frame_id: Some(1),
                submitted_frames: 1,
                cpu_submit_ns: None,
            },
        ),
        (Command::GetConfig, Reply::Config { config: document() }),
    ] {
        let req = request(command);
        let rep = response(9, reply);
        assert!(validate_response(&req, &rep).is_ok());
        assert_eq!(
            validate_response(&req, &capture),
            Err(ProtocolError::CorrelationMismatch)
        );
    }
}

#[test]
fn exact_length_frames_stream_eof_truncation_overflow_and_io_are_bounded() {
    let a = encode_request(&request(Command::GetStatus)).unwrap();
    let b = encode_response(&response(0, status())).unwrap();
    let first = encode_frame(&a).unwrap();
    let second = encode_frame(&b).unwrap();
    assert_eq!(&first[..4], &(a.len() as u32).to_le_bytes());
    assert_eq!(frame_payload(&first).unwrap(), a);
    assert_eq!(frame_payload(&second).unwrap(), b);
    for n in 0..first.len() {
        assert_eq!(frame_payload(&first[..n]), Err(ProtocolError::Truncated));
        let result = read_frame(&mut Cursor::new(&first[..n]));
        if n == 0 {
            assert_eq!(result, Ok(None));
        } else {
            assert_eq!(result, Err(ProtocolError::Truncated));
        }
    }
    let mut bad = first.clone();
    bad.push(0);
    assert_eq!(frame_payload(&bad), Err(ProtocolError::InvalidFrame));
    assert_eq!(encode_frame(b""), Err(ProtocolError::InvalidFrame));
    assert_eq!(
        frame_payload(&0u32.to_le_bytes()),
        Err(ProtocolError::InvalidFrame)
    );
    assert_eq!(
        read_frame(&mut Cursor::new(0u32.to_le_bytes())),
        Err(ProtocolError::InvalidFrame)
    );
    for len in [MAX_FRAME_BYTES as u32 + 1, u32::MAX] {
        assert_eq!(
            frame_payload(&len.to_le_bytes()),
            Err(ProtocolError::FrameTooLarge)
        );
        assert_eq!(
            read_frame(&mut Cursor::new(len.to_le_bytes())),
            Err(ProtocolError::FrameTooLarge)
        );
    }
    let max = vec![b'x'; MAX_FRAME_BYTES];
    assert_eq!(frame_payload(&encode_frame(&max).unwrap()).unwrap(), max);
    assert_eq!(
        encode_frame(&vec![0; MAX_FRAME_BYTES + 1]),
        Err(ProtocolError::FrameTooLarge)
    );
    struct Chunks {
        inner: Cursor<Vec<u8>>,
        interrupted: bool,
    }
    impl Read for Chunks {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if !self.interrupted {
                self.interrupted = true;
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
            let n = out.len().min(3);
            self.inner.read(&mut out[..n])
        }
    }
    let mut reader = Chunks {
        inner: Cursor::new([first, second].concat()),
        interrupted: false,
    };
    assert_eq!(read_frame(&mut reader).unwrap(), Some(a));
    assert_eq!(read_frame(&mut reader).unwrap(), Some(b));
    assert_eq!(read_frame(&mut reader).unwrap(), None);
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        }
    }
    assert_eq!(read_frame(&mut Broken), Err(ProtocolError::Io));
}

#[test]
fn mutation_revision_and_ack_scalars_reject_wrong_types_without_implicit_casts() {
    for command in [
        format!(r#"{{"method":"apply_config","expected_revision":8,"config":{V2}}}"#),
        r#"{"method":"save_preset","expected_revision":8}"#.into(),
        r#"{"method":"reset_effect","expected_revision":8,"effect":"G08"}"#.into(),
    ] {
        let v: Value = serde_json::from_str(&req_body(&command)).unwrap();
        for bad in [
            json!(null),
            json!(false),
            json!("8"),
            json!(-1),
            json!(1.5),
            json!([]),
            json!({}),
            json!(1.0),
        ] {
            let mut altered = v.clone();
            altered["command"]["expected_revision"] = bad;
            assert!(encode_req_json(&altered).is_err());
        }
        let overflow = req_body(&command).replace(
            "\"expected_revision\":8",
            "\"expected_revision\":18446744073709551616",
        );
        assert!(decode_request(overflow.as_bytes()).is_err());
        // Zero is a real initial revision and max is representable; no ACK may
        // wrap max to zero (separate correlation regression).
        for rev in [0, u64::MAX] {
            let mut boundary = v.clone();
            boundary["command"]["expected_revision"] = json!(rev);
            assert_eq!(
                encode_req_json(&boundary)
                    .unwrap()
                    .command()
                    .expected_revision(),
                Some(rev)
            );
        }
    }

    let reset: Value = serde_json::from_str(&req_body(
        r#"{"method":"reset_effect","expected_revision":8,"effect":"G08"}"#,
    ))
    .unwrap();
    let reset_ack: Value = serde_json::from_str(&resp_body(
        9,
        &format!(r#"{{"kind":"effect_reset","frame_id":9,"effect":"G08","config":{V2}}}"#),
    ))
    .unwrap();
    for invalid in [
        json!("g08"),
        json!("G00"),
        json!("G12"),
        json!({"G08":null}),
        json!(8),
        json!(false),
        json!(null),
        json!([]),
    ] {
        let mut r = reset.clone();
        r["command"]["effect"] = invalid.clone();
        assert!(encode_req_json(&r).is_err());
        let mut r = reset_ack.clone();
        r["reply"]["effect"] = invalid;
        assert!(encode_resp_json(&r).is_err());
    }
    for body in [
        format!(r#"{{"kind":"applied_config","frame_id":9,"config":{V2}}}"#),
        format!(r#"{{"kind":"effect_reset","frame_id":9,"effect":"G08","config":{V2}}}"#),
        format!(r#"{{"kind":"preset_snapshot","frame_id":9,"config":{V2}}}"#),
    ] {
        let v: Value = serde_json::from_str(&resp_body(9, &body)).unwrap();
        for bad in [
            json!(null),
            json!(false),
            json!("9"),
            json!(-1),
            json!(9.5),
            json!([]),
            json!({}),
            json!(9.0),
        ] {
            let mut altered = v.clone();
            altered["runtime_revision"] = bad.clone();
            assert!(encode_resp_json(&altered).is_err());
            let mut altered = v.clone();
            altered["reply"]["frame_id"] = bad;
            assert!(encode_resp_json(&altered).is_err());
        }
        let zero = resp_body(9, &body).replace("\"frame_id\":9", "\"frame_id\":0");
        assert_eq!(
            decode_response(zero.as_bytes()).err(),
            Some(ProtocolError::InvalidResponse)
        );
        let overflow = resp_body(9, &body).replace(
            "\"runtime_revision\":9",
            "\"runtime_revision\":18446744073709551616",
        );
        assert!(decode_response(overflow.as_bytes()).is_err());
    }
}
