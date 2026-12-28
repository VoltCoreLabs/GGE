use super::*;

fn report(samples: &[RawGpuSample]) -> Vec<u8> {
    export_json(
        &RuntimeReport::unavailable(RuntimeUnavailable::NotRead),
        &LabReport::reported(
            AdapterInfo::new(
                Backend::Warp,
                true,
                FeatureLevel::L11_0,
                AdapterClass::NotReported,
            )
            .unwrap(),
            samples,
        )
        .unwrap(),
        None,
    )
    .unwrap()
}
fn sample(frame_index: u64, outcome: RawGpuOutcome) -> RawGpuSample {
    RawGpuSample {
        effect: EffectId::G01,
        frame_index,
        pass_index: 0,
        outcome,
    }
}
fn mixed() -> Vec<RawGpuSample> {
    vec![
        sample(
            0,
            RawGpuOutcome::Interval {
                start_tick: 3,
                end_tick: 7,
                frequency_hz: 3,
            },
        ),
        sample(
            1,
            RawGpuOutcome::Interval {
                start_tick: u64::MAX,
                end_tick: u64::MAX,
                frequency_hz: 1,
            },
        ),
        sample(
            2,
            RawGpuOutcome::Skipped {
                reason: SkipReason::RingFull,
            },
        ),
        sample(
            3,
            RawGpuOutcome::Discarded {
                reason: DiscardReason::ClockDisjoint,
            },
        ),
        sample(
            4,
            RawGpuOutcome::Unavailable {
                reason: QueryUnavailable::NativeQueriesUnavailable { hresult: -1 },
            },
        ),
        sample(5, RawGpuOutcome::Pending),
    ]
}
#[test]
fn exact_stdout_rebuilds_wide_interval_counts_missing_and_zero() {
    let samples = mixed();
    let bytes = report(&samples);
    let mut stdout = bytes.clone();
    stdout.extend_from_slice(b"\r\n");
    let parsed = ImportedLabReport::parse_stdout(&stdout).unwrap();
    assert_eq!(parsed.canonical_bytes(), bytes);
    assert_eq!(parsed.adapter().unwrap().backend, Backend::Warp);
    assert!(parsed.unavailable().is_none());
    assert_eq!(
        parsed.counts()[0],
        ImportedCounts {
            valid: 2,
            skipped: 1,
            discarded: 1,
            unavailable: 1,
            pending: 1
        }
    );
    assert!(
        parsed.counts()[1..]
            .iter()
            .all(|c| *c == ImportedCounts::default())
    );
    assert_eq!(
        parsed.samples().iter().map(|s| s.raw).collect::<Vec<_>>(),
        samples
    );
    assert_eq!(parsed.samples()[0].elapsed_ns, Some(1_333_333_333));
    assert_eq!(parsed.samples()[1].elapsed_ns, Some(0));
    assert!(parsed.samples()[2..].iter().all(|s| s.elapsed_ns.is_none()));
    assert_eq!(
        parsed.timing_csv().unwrap(),
        concat!(
            "scope,source_authentication,backend,feature_level,effect,frame_index,pass_index,outcome,reason,start_tick,end_tick,frequency_hz,elapsed_ns\r\n",
            "standalone_owned_lab,source_unauthenticated,warp,11_0,G01,0,0,interval,,3,7,3,1333333333\r\n",
            "standalone_owned_lab,source_unauthenticated,warp,11_0,G01,1,0,interval,,18446744073709551615,18446744073709551615,1,0\r\n",
            "standalone_owned_lab,source_unauthenticated,warp,11_0,G01,2,0,skipped,ring_full,,,,\r\n",
            "standalone_owned_lab,source_unauthenticated,warp,11_0,G01,3,0,discarded,clock_disjoint,,,,\r\n",
            "standalone_owned_lab,source_unauthenticated,warp,11_0,G01,4,0,unavailable,native_queries_unavailable,,,,\r\n",
            "standalone_owned_lab,source_unauthenticated,warp,11_0,G01,5,0,pending,,,,,\r\n"
        )
    );
    let unavailable = export_json(
        &RuntimeReport::unavailable(RuntimeUnavailable::NotRead),
        &LabReport::unavailable(LabUnavailable::NotMeasured),
        None,
    )
    .unwrap();
    let parsed = ImportedLabReport::parse_stdout(&unavailable).unwrap();
    assert_eq!(parsed.unavailable(), Some(LabUnavailable::NotMeasured));
    assert!(parsed.adapter().is_none() && parsed.samples().is_empty());
    assert_eq!(
        parsed.timing_csv().unwrap(),
        concat!(
            "scope,source_authentication,backend,feature_level,effect,frame_index,pass_index,outcome,reason,start_tick,end_tick,frequency_hz,elapsed_ns\r\n",
            "standalone_owned_lab,source_unauthenticated,,,,,,report_unavailable,not_measured,,,,\r\n"
        )
    );
    // Separate memory envelope policy, not hardware execution evidence.
    use serde_json::json;
    let memory = |requested: &str, observation: Value| {
        serde_json::to_vec(&json!({
        "schema":"owned_video_memory_v1","scope":"owned_d3d11_process_node0",
        "producer":"owned_g01_diagnostic","sample_boundary":"after_owned_submissions_and_bounded_profile_collection",
        "requested_driver":requested,"observation":observation,
    })).unwrap()
    };
    let hardware = json!({
        "status":"hardware_segments","observed_adapter":"hardware",
        "local":{"status":"reported","budget_bytes":"1","current_usage_bytes":u64::MAX.to_string(),"available_for_reservation_bytes":"0","current_reservation_bytes":"0"},
        "non_local":{"status":"unavailable","reason":"zero_budget"},
    });
    let parsed =
        ImportedVideoMemoryReport::parse_stdout(&memory("hardware", hardware.clone())).unwrap();
    assert_eq!(parsed.requested_driver(), Backend::Hardware);
    assert_eq!(
        parsed.observation(),
        ImportedMemoryObservation::Hardware {
            local: ImportedMemorySegment::Reported(ImportedSegmentMemory {
                budget_bytes: std::num::NonZeroU64::MIN,
                current_usage_bytes: u64::MAX,
                available_for_reservation_bytes: 0,
                current_reservation_bytes: 0,
            }),
            non_local: ImportedMemorySegment::ZeroBudget,
        }
    );
    // Fixed wire literals, independent of this test binary's serde_json
    // feature setting. Both legitimate producer orders are exact, including
    // recursively sorted nested segment fields; an arbitrary third is not.
    let producer = concat!(
        r#"{"schema":"owned_video_memory_v1","scope":"owned_d3d11_process_node0","producer":"owned_g01_diagnostic","sample_boundary":"after_owned_submissions_and_bounded_profile_collection","requested_driver":"hardware","observation":{"status":"hardware_segments","observed_adapter":"hardware","#,
        r#""local":{"status":"reported","budget_bytes":"1","current_usage_bytes":"18446744073709551615","available_for_reservation_bytes":"0","current_reservation_bytes":"0"},"non_local":{"status":"unavailable","reason":"zero_budget"}}}"#,
    );
    let sorted = concat!(
        r#"{"observation":{"local":{"available_for_reservation_bytes":"0","budget_bytes":"1","current_reservation_bytes":"0","current_usage_bytes":"18446744073709551615","status":"reported"},"non_local":{"reason":"zero_budget","status":"unavailable"},"observed_adapter":"hardware","status":"hardware_segments"},"#,
        r#""producer":"owned_g01_diagnostic","requested_driver":"hardware","sample_boundary":"after_owned_submissions_and_bounded_profile_collection","schema":"owned_video_memory_v1","scope":"owned_d3d11_process_node0"}"#,
    );
    for wire in [producer, sorted] {
        assert_eq!(
            ImportedVideoMemoryReport::parse_stdout(wire.as_bytes()).unwrap(),
            parsed
        );
    }
    let third = producer.replace(
        r#""schema":"owned_video_memory_v1","scope":"owned_d3d11_process_node0""#,
        r#""scope":"owned_d3d11_process_node0","schema":"owned_video_memory_v1""#,
    );
    assert_ne!(third, producer);
    assert!(ImportedVideoMemoryReport::parse_stdout(third.as_bytes()).is_err());
    let duplicate = sorted.replace(
        r#""budget_bytes":"1""#,
        r#""budget_bytes":"1","budget_bytes":"1""#,
    );
    assert_ne!(duplicate, sorted);
    assert!(ImportedVideoMemoryReport::parse_stdout(duplicate.as_bytes()).is_err());
    let warp_producer = r#"{"schema":"owned_video_memory_v1","scope":"owned_d3d11_process_node0","producer":"owned_g01_diagnostic","sample_boundary":"after_owned_submissions_and_bounded_profile_collection","requested_driver":"warp","observation":{"status":"unavailable","observed_adapter":"software","reason":{"kind":"software_adapter"}}}"#;
    let warp_sorted = r#"{"observation":{"observed_adapter":"software","reason":{"kind":"software_adapter"},"status":"unavailable"},"producer":"owned_g01_diagnostic","requested_driver":"warp","sample_boundary":"after_owned_submissions_and_bounded_profile_collection","schema":"owned_video_memory_v1","scope":"owned_d3d11_process_node0"}"#;
    assert_eq!(
        ImportedVideoMemoryReport::parse_stdout(warp_producer.as_bytes()).unwrap(),
        ImportedVideoMemoryReport::parse_stdout(warp_sorted.as_bytes()).unwrap()
    );
    let warp = json!({"status":"unavailable","observed_adapter":"software","reason":{"kind":"software_adapter"}});
    assert_eq!(
        ImportedVideoMemoryReport::parse_stdout(&memory("warp", warp.clone()))
            .unwrap()
            .observation(),
        ImportedMemoryObservation::Unavailable {
            observed_adapter: Some(ImportedMemoryAdapter::Software),
            reason: ImportedMemoryUnavailable::SoftwareAdapter,
        }
    );
    assert!(ImportedLabReport::parse_stdout(&memory("warp", warp.clone())).is_err());
    assert!(ImportedVideoMemoryReport::parse_stdout(&bytes).is_err());
    for (field, value) in [
        ("budget_bytes", json!("0")),
        ("current_usage_bytes", json!("01")),
        ("current_reservation_bytes", json!(0)),
        (
            "available_for_reservation_bytes",
            json!("18446744073709551616"),
        ),
        ("total_vram_bytes", json!("8")),
    ] {
        let mut bad = hardware.clone();
        bad["local"][field] = value;
        assert!(
            ImportedVideoMemoryReport::parse_stdout(&memory("hardware", bad)).is_err(),
            "{field}"
        );
    }
    assert!(ImportedVideoMemoryReport::parse_stdout(&memory("warp", hardware)).is_err());
    assert!(ImportedVideoMemoryReport::parse_stdout(&memory("hardware", warp.clone())).is_err());
    let mut bad = warp;
    bad["reason"] = json!({"kind":"adapter_identity_failed","native_hresult":-1});
    assert!(ImportedVideoMemoryReport::parse_stdout(&memory("warp", bad.clone())).is_err());
    bad["observed_adapter"] = Value::Null;
    bad["reason"]["native_hresult"] = json!(0);
    assert!(ImportedVideoMemoryReport::parse_stdout(&memory("warp", bad)).is_err());
    let duplicate = String::from_utf8(memory("warp", json!({"status":"unavailable","observed_adapter":"software","reason":{"kind":"software_adapter"}}))).unwrap().replace("\"requested_driver\":\"warp\"", "\"requested_driver\":\"warp\",\"requested_driver\":\"warp\"");
    assert!(ImportedVideoMemoryReport::parse_stdout(duplicate.as_bytes()).is_err());
}
#[test]
fn duplicate_unknown_private_and_forged_fields_refuse_not_redact_by_guessing() {
    let bytes = report(&mixed());
    let text = std::str::from_utf8(&bytes).unwrap();
    for (before, after) in [
        (
            "\"schema_version\":1",
            "\"schema_version\":1,\"schema_version\":1",
        ),
        (
            "\"frame_index\":\"0\"",
            "\"frame_index\":\"0\",\"frame_index\":\"0\"",
        ),
        (
            "\"effect\":\"G01\"",
            "\"effect\":\"G01\",\"private_path\":\"C:/secret\"",
        ),
        (
            "\"elapsed_ns\":\"1333333333\"",
            "\"elapsed_ns\":\"1333333334\"",
        ),
        ("\"valid\":2", "\"valid\":3"),
        (
            "\"linked_to_runtime_session\":false",
            "\"linked_to_runtime_session\":true",
        ),
        (
            "\"is_performance_benchmark\":false",
            "\"is_performance_benchmark\":true",
        ),
        ("\"software_adapter\":true", "\"software_adapter\":false"),
        ("\"frame_index\":\"0\"", "\"frame_index\":\"00\""),
        ("\"frequency_hz\":\"3\"", "\"frequency_hz\":\"0\""),
        ("\"hresult\":-1", "\"hresult\":0"),
        ("\"reason\":\"ring_full\"", "\"reason\":\"not_known\""),
        ("\"reason\":\"not_read\"", "\"reason\":\"disconnected\""),
        (
            "\"status\":\"pending\"",
            "\"status\":\"pending\",\"elapsed_ns\":\"0\"",
        ),
        ("\"fps\":\"unavailable\"", "\"fps\":\"120\""),
    ] {
        assert!(text.contains(before), "{before}");
        assert!(
            ImportedLabReport::parse_stdout(text.replacen(before, after, 1).as_bytes()).is_err(),
            "{after}"
        );
    }
    let wrapper = format!(
        "{{\"schema_version\":1,\"scope\":\"owned_g01_common_bracket\",\"diagnostics\":{text},\"aggregate_scopes\":[],\"not_game_or_benchmark\":true}}"
    );
    assert!(ImportedLabReport::parse_stdout(wrapper.as_bytes()).is_err());
    assert!(ImportedLabReport::parse_stdout(b"{").is_err());
    assert!(ImportedLabReport::parse_stdout(&vec![b' '; MAX_DIAGNOSTIC_BYTES + 1]).is_err());
    let mut extra = bytes;
    extra.extend_from_slice(b"\n\n");
    assert!(ImportedLabReport::parse_stdout(&extra).is_err());
}
#[test]
fn max_samples_and_bounds_recomputed_without_float_or_extra_row_authority() {
    let samples: Vec<_> = (0..MAX_RAW_SAMPLES as u64)
        .map(|i| {
            sample(
                i,
                RawGpuOutcome::Interval {
                    start_tick: 0,
                    end_tick: u64::MAX,
                    frequency_hz: 1,
                },
            )
        })
        .collect();
    let bytes = report(&samples);
    let report = ImportedLabReport::parse_stdout(&bytes).unwrap();
    assert_eq!(report.samples().len(), MAX_RAW_SAMPLES);
    assert_eq!(
        report.samples()[0].elapsed_ns,
        Some(u128::from(u64::MAX) * 1_000_000_000)
    );
    let csv = report.timing_csv().unwrap();
    assert_eq!(csv.lines().count(), MAX_RAW_SAMPLES + 1);
    assert!(
        csv.lines()
            .nth(1)
            .unwrap()
            .ends_with(",18446744073709551615,1,18446744073709551615000000000")
    );
    let mut v: Value = serde_json::from_slice(&bytes).unwrap();
    let rows = v["lab"]["observation"]["raw_samples"]
        .as_array_mut()
        .unwrap();
    rows.push(rows[0].clone());
    assert_eq!(
        ImportedLabReport::parse_stdout(&serde_json::to_vec(&v).unwrap()).unwrap_err(),
        DiagnosticError::SampleLimit
    );
}

#[test]
fn every_closed_missing_reason_and_adapter_kind_roundtrips_without_numeric_timing() {
    let mut outcomes = vec![RawGpuOutcome::Pending];
    outcomes.extend(
        [
            DiscardReason::ClockDisjoint,
            DiscardReason::ZeroFrequency,
            DiscardReason::ReversedTicks,
            DiscardReason::PassFailed,
            DiscardReason::PassUnwound,
        ]
        .into_iter()
        .map(|reason| RawGpuOutcome::Discarded { reason }),
    );
    outcomes.extend(
        [
            SkipReason::RingFull,
            SkipReason::DuplicateOrOlder,
            SkipReason::NoDispatch,
            SkipReason::EffectDisabled,
            SkipReason::InputUnavailable,
            SkipReason::Unsupported,
        ]
        .into_iter()
        .map(|reason| RawGpuOutcome::Skipped { reason }),
    );
    outcomes.extend(
        [
            QueryUnavailable::InitSlotCountOutOfRange,
            QueryUnavailable::InitNotImmediateContext,
            QueryUnavailable::InitMissingQuery,
            QueryUnavailable::InitNativeFailure { hresult: i32::MIN },
            QueryUnavailable::NativeQueriesUnavailable { hresult: -1 },
            QueryUnavailable::AbandonedNativeQueryFailure { hresult: -2 },
            QueryUnavailable::SubmissionUnavailable,
            QueryUnavailable::UnresolvedTeardownTimeout,
        ]
        .into_iter()
        .map(|reason| RawGpuOutcome::Unavailable { reason }),
    );
    let rows: Vec<_> = outcomes
        .into_iter()
        .enumerate()
        .map(|(i, outcome)| sample(i as u64, outcome))
        .collect();
    for (backend, fl, class) in [
        (
            Backend::Warp,
            FeatureLevel::L11_0,
            AdapterClass::NotReported,
        ),
        (
            Backend::Hardware,
            FeatureLevel::L11_1,
            AdapterClass::Pci {
                vendor_id: 1,
                device_id: u16::MAX,
            },
        ),
    ] {
        let lab = LabReport::reported(
            AdapterInfo::new(backend, backend == Backend::Warp, fl, class).unwrap(),
            &rows,
        )
        .unwrap();
        let bytes = export_json(
            &RuntimeReport::unavailable(RuntimeUnavailable::NotRead),
            &lab,
            None,
        )
        .unwrap();
        let import = ImportedLabReport::parse_stdout(&bytes).unwrap();
        assert_eq!(
            import.adapter(),
            Some(ImportedAdapter {
                backend,
                feature_level: fl,
                class
            })
        );
        assert_eq!(
            import.counts()[0],
            ImportedCounts {
                valid: 0,
                discarded: 5,
                skipped: 6,
                unavailable: 8,
                pending: 1
            }
        );
        assert!(import.samples().iter().all(|row| row.elapsed_ns.is_none()));
        let csv = import.timing_csv().unwrap();
        let original: Value = serde_json::from_slice(&bytes).unwrap();
        let raw_rows = original["lab"]["observation"]["raw_samples"]
            .as_array()
            .unwrap();
        assert_eq!(csv.lines().count(), raw_rows.len() + 1);
        for (line, raw) in csv.lines().skip(1).zip(raw_rows) {
            let fields: Vec<_> = line.split(',').collect();
            assert_eq!(fields.len(), 13);
            assert_eq!(
                &fields[..2],
                ["standalone_owned_lab", "source_unauthenticated"]
            );
            assert_eq!(
                fields[2],
                if backend == Backend::Warp {
                    "warp"
                } else {
                    "hardware"
                }
            );
            assert_eq!(fields[7], raw["outcome"]["status"].as_str().unwrap());
            assert_eq!(fields[8], raw["outcome"]["reason"].as_str().unwrap_or(""));
            assert_eq!(&fields[9..], ["", "", "", ""]);
        }
        assert_eq!(
            import
                .samples()
                .iter()
                .map(|row| row.raw)
                .collect::<Vec<_>>(),
            rows
        );
        let supplied_build = BuildEvidence::new([1; 20], [2; 32]).unwrap();
        let with_build = export_json(
            &RuntimeReport::unavailable(RuntimeUnavailable::NotRead),
            &lab,
            Some(&supplied_build),
        )
        .unwrap();
        assert!(ImportedLabReport::parse_stdout(&with_build).is_err());
    }
    for reason in [
        LabUnavailable::NotCollected,
        LabUnavailable::NotMeasured,
        LabUnavailable::Unsupported,
        LabUnavailable::Refused,
    ] {
        let data = export_json(
            &RuntimeReport::unavailable(RuntimeUnavailable::NotRead),
            &LabReport::unavailable(reason),
            None,
        )
        .unwrap();
        assert_eq!(
            ImportedLabReport::parse_stdout(&data)
                .unwrap()
                .unavailable(),
            Some(reason)
        );
    }
}
