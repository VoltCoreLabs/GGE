use super::*;
use crate::protocol::{CapabilityRow, SessionId};
use serde_json::Value;

struct Reads {
    status_request: Request,
    status: Response,
    caps_request: Request,
    caps: Response,
    metrics_request: Request,
    metrics: Response,
}
fn session(value: u8) -> SessionId {
    SessionId::from_bytes([value; 16]).unwrap()
}
fn effects(master: bool) -> Vec<CapabilityRow> {
    EffectId::ALL
        .into_iter()
        .enumerate()
        .map(|(index, effect)| {
            let requested = index % 2 == 0;
            CapabilityRow {
                effect,
                requested,
                effective: requested && master,
                availability: Availability::Unavailable,
                applied: false,
            }
        })
        .collect()
}
impl Reads {
    fn new(
        revision: u64,
        status_frame: Option<u64>,
        metrics_frame: Option<u64>,
        count: u64,
        cpu: Option<u64>,
        master: bool,
    ) -> Self {
        // Exact nontrivial opaque token and request IDs must not leak into JSON.
        let s = session(0xa7);
        let ids = [
            9_007_199_254_740_993,
            9_007_199_254_740_994,
            9_007_199_254_740_995,
        ];
        Self {
            status_request: Request::new(ids[0], None, Command::GetStatus).unwrap(),
            status: Response::new(
                ids[0],
                s,
                revision,
                Reply::Status {
                    scope: RuntimeScope::OwnedHarness,
                    frame_id: status_frame,
                    master_requested: master,
                    applied: false,
                },
            )
            .unwrap(),
            caps_request: Request::new(ids[1], Some(s), Command::GetCapabilities).unwrap(),
            caps: Response::new(
                ids[1],
                s,
                revision,
                Reply::Capabilities {
                    effects: effects(master),
                },
            )
            .unwrap(),
            metrics_request: Request::new(ids[2], Some(s), Command::GetMetrics).unwrap(),
            metrics: Response::new(
                ids[2],
                s,
                revision,
                Reply::Metrics {
                    frame_id: metrics_frame,
                    submitted_frames: count,
                    cpu_submit_ns: cpu,
                },
            )
            .unwrap(),
        }
    }
    fn report(&self) -> Result<RuntimeReport, DiagnosticError> {
        RuntimeReport::from_owned_reads(
            Exchange {
                request: &self.status_request,
                response: &self.status,
            },
            Exchange {
                request: &self.caps_request,
                response: &self.caps,
            },
            Exchange {
                request: &self.metrics_request,
                response: &self.metrics,
            },
        )
    }
}
fn json(
    runtime: &RuntimeReport,
    lab: &LabReport,
    build: Option<&BuildEvidence>,
) -> (Vec<u8>, Value) {
    let encoded = export_json(runtime, lab, build).unwrap();
    let decoded = serde_json::from_slice(&encoded).unwrap();
    (encoded, decoded)
}
fn adapter(backend: Backend) -> AdapterInfo {
    AdapterInfo::new(
        backend,
        backend == Backend::Warp,
        FeatureLevel::L11_1,
        AdapterClass::Pci {
            vendor_id: 0x1414,
            device_id: 0x008c,
        },
    )
    .unwrap()
}
fn sample(
    effect: EffectId,
    frame_index: u64,
    pass_index: u8,
    outcome: RawGpuOutcome,
) -> RawGpuSample {
    RawGpuSample {
        effect,
        frame_index,
        pass_index,
        outcome,
    }
}
fn interval(start_tick: u64, end_tick: u64, frequency_hz: u64) -> RawGpuOutcome {
    RawGpuOutcome::Interval {
        start_tick,
        end_tick,
        frequency_hz,
    }
}

#[test]
fn default_unavailable_export_is_explicit_and_never_fabricates_numeric_metrics() {
    let runtime = RuntimeReport::unavailable(RuntimeUnavailable::Disconnected);
    let lab = LabReport::unavailable(LabUnavailable::NotCollected);
    let (a, v) = json(&runtime, &lab, None);
    let (b, _) = json(&runtime, &lab, None);
    assert_eq!(a, b);
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["privacy"], "allowlist_no_unique_session_or_paths");
    assert_eq!(
        v["runtime"],
        serde_json::json!({"status":"unavailable","reason":"disconnected"})
    );
    assert_eq!(
        v["lab"],
        serde_json::json!({"status":"unavailable","reason":"not_collected"})
    );
    assert_eq!(
        v["build"],
        serde_json::json!({"status":"unavailable","reason":"not_provided"})
    );
    assert_eq!(v["game"]["fps"], "unavailable");
    assert_eq!(v["game"]["effects_applied"], "unavailable");
    assert!(v["runtime"].get("observation").is_none());
    assert!(v["lab"].get("observation").is_none());
}

#[test]
fn exact_correlated_runtime_observation_redacts_opaque_ids_and_marks_intent_not_application() {
    let reads = Reads::new(8, Some(21), Some(22), 20, Some(0), false);
    let runtime = reads.report().unwrap();
    let lab = LabReport::unavailable(LabUnavailable::NotMeasured);
    let build = BuildEvidence::new([0xab; 20], [0xcd; 32]).unwrap();
    let (a, v) = json(&runtime, &lab, Some(&build));
    let (b, _) = json(&runtime, &lab, Some(&build));
    assert_eq!(a, b);
    let text = std::str::from_utf8(&a).unwrap();
    assert!(!text.contains(&reads.status.session().as_token()));
    for id in [
        reads.status.request_id(),
        reads.caps.request_id(),
        reads.metrics.request_id(),
    ] {
        assert!(!text.contains(&id.to_string()));
    }
    for forbidden in [
        "request_id",
        "session_id",
        "preset_name",
        "profile_id",
        "config",
        "root_path",
        "adapter_name",
        "driver_version",
        "luid",
        "subsys_id",
        "command_line",
        "hostname",
        "username",
    ] {
        assert!(
            !text.contains(forbidden),
            "unexpected diagnostic field: {forbidden}"
        );
    }
    assert_eq!(v["runtime"]["status"], "reported_owned_harness");
    let data = &v["runtime"]["observation"];
    assert_eq!(data["session_scope"], "current_report_local_owned_session");
    assert_eq!(data["runtime_revision"], "8");
    assert_eq!(data["status_frame"]["frame_id"], "21");
    assert_eq!(data["metrics_frame"]["frame_id"], "22");
    assert_eq!(data["submitted_frames"], "20");
    assert_eq!(
        data["cpu_submit"],
        serde_json::json!({"status":"reported","nanoseconds":"0"})
    );
    assert_eq!(data["master_requested"], false);
    let rows = data["effects"].as_array().unwrap();
    assert_eq!(rows.len(), 11);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row["effect"], EffectId::ALL[i].as_str());
        assert_eq!(row["requested"], i % 2 == 0);
        assert_eq!(row["effective_intent"], false);
        assert_eq!(row["availability"], "unavailable");
        assert_eq!(row["applied"], false);
    }
    assert_eq!(v["build"]["evidence"]["code_git_sha"], "ab".repeat(20));
    assert_eq!(v["build"]["evidence"]["artifact_sha256"], "cd".repeat(32));
    assert!(BuildEvidence::new([0; 20], [1; 32]).is_err());
    assert!(BuildEvidence::new([1; 20], [0; 32]).is_err());
}

#[test]
fn exact_integer_metrics_and_no_frame_or_unreported_cpu_remain_distinct() {
    let lab = LabReport::unavailable(LabUnavailable::NotMeasured);
    let no = Reads::new(0, None, None, 0, None, true).report().unwrap();
    let (_, v) = json(&no, &lab, None);
    let report = &v["runtime"]["observation"];
    assert_eq!(report["status_frame"]["status"], "unavailable");
    assert_eq!(report["status_frame"]["reason"], "no_submitted_frame");
    assert_eq!(report["metrics_frame"]["status"], "unavailable");
    assert_eq!(report["submitted_frames"], "0");
    assert_eq!(report["cpu_submit"]["reason"], "no_submitted_frame");
    let active = Reads::new(0, None, Some(3), 2, None, true)
        .report()
        .unwrap();
    let (_, v) = json(&active, &lab, None);
    assert_eq!(
        v["runtime"]["observation"]["cpu_submit"]["reason"],
        "not_reported"
    );
    let max = Reads::new(
        u64::MAX,
        Some(u64::MAX),
        Some(u64::MAX),
        u64::MAX,
        Some(u64::MAX),
        true,
    )
    .report()
    .unwrap();
    let (_, v) = json(&max, &lab, None);
    let report = &v["runtime"]["observation"];
    for field in ["runtime_revision", "submitted_frames"] {
        assert_eq!(report[field], u64::MAX.to_string());
    }
    assert_eq!(report["cpu_submit"]["nanoseconds"], u64::MAX.to_string());
}

#[test]
fn incoherent_epochs_revisions_duplicate_requests_wrong_kind_and_refusals_never_export_observation()
{
    let base = || Reads::new(1, Some(5), Some(6), 6, Some(123), true);
    let mut r = base();
    r.metrics = Response::new(
        r.metrics.request_id(),
        session(0xb8),
        1,
        r.metrics.reply().clone(),
    )
    .unwrap();
    assert_eq!(
        r.report().err(),
        Some(DiagnosticError::Protocol(ProtocolError::SessionMismatch))
    );
    let mut r = base();
    r.metrics = Response::new(
        r.metrics.request_id(),
        r.metrics.session(),
        2,
        r.metrics.reply().clone(),
    )
    .unwrap();
    assert_eq!(r.report().err(), Some(DiagnosticError::IncoherentRuntime));
    let mut r = base();
    r.metrics = Response::new(1, r.metrics.session(), 1, r.metrics.reply().clone()).unwrap();
    assert_eq!(
        r.report().err(),
        Some(DiagnosticError::Protocol(
            ProtocolError::CorrelationMismatch
        ))
    );
    let mut r = base();
    let duplicate = r.status.request_id();
    r.caps_request = Request::new(
        duplicate,
        Some(r.status.session()),
        Command::GetCapabilities,
    )
    .unwrap();
    r.caps = Response::new(
        duplicate,
        r.status.session(),
        1,
        Reply::Capabilities {
            effects: effects(true),
        },
    )
    .unwrap();
    assert_eq!(r.report().err(), Some(DiagnosticError::IncoherentRuntime));
    let r = base();
    assert_eq!(
        RuntimeReport::from_owned_reads(
            Exchange {
                request: &r.metrics_request,
                response: &r.metrics
            },
            Exchange {
                request: &r.caps_request,
                response: &r.caps
            },
            Exchange {
                request: &r.status_request,
                response: &r.status
            },
        )
        .err(),
        Some(DiagnosticError::WrongRead)
    );
    let mut r = base();
    r.metrics = Response::new(
        r.metrics.request_id(),
        session(0xb8),
        8,
        Reply::Error {
            code: ErrorCode::SessionMismatch,
        },
    )
    .unwrap();
    assert_eq!(
        r.report().err(),
        Some(DiagnosticError::RuntimeRefused(ErrorCode::SessionMismatch))
    );
    let mut r = base();
    r.caps = Response::new(
        r.caps.request_id(),
        r.caps.session(),
        1,
        Reply::Capabilities {
            effects: effects(false),
        },
    )
    .unwrap();
    assert_eq!(r.report().err(), Some(DiagnosticError::IncoherentRuntime));
}

#[test]
fn impossible_runtime_cross_fields_refuse_even_if_each_wire_reply_is_valid() {
    for r in [
        Reads::new(1, None, Some(1), 1, None, true),
        Reads::new(5, Some(4), Some(5), 5, None, true),
        Reads::new(4, Some(5), Some(6), 3, None, true),
        Reads::new(1, Some(6), Some(5), 5, Some(1), true),
        Reads::new(0, Some(1), None, 0, None, true),
    ] {
        assert_eq!(r.report().err(), Some(DiagnosticError::ImplausibleFrame));
    }
}

#[test]
fn reported_separate_raw_lab_receipts_keep_tick_units_invalid_reasons_and_measured_zero() {
    let effect = EffectId::ALL[0];
    let second = EffectId::ALL[1];
    let raw = [
        sample(effect, 0, 0, interval(u64::MAX - 2, u64::MAX, 3)),
        sample(effect, 0, 1, interval(9, 9, 1)),
        sample(
            effect,
            1,
            0,
            RawGpuOutcome::Discarded {
                reason: DiscardReason::ClockDisjoint,
            },
        ),
        sample(
            effect,
            2,
            0,
            RawGpuOutcome::Skipped {
                reason: SkipReason::RingFull,
            },
        ),
        sample(effect, 3, 0, RawGpuOutcome::Pending),
        sample(
            second,
            0,
            0,
            RawGpuOutcome::Discarded {
                reason: DiscardReason::ZeroFrequency,
            },
        ),
    ];
    let lab = LabReport::reported(adapter(Backend::Warp), &raw).unwrap();
    let runtime = RuntimeReport::unavailable(RuntimeUnavailable::NotRead);
    let (_, v) = json(&runtime, &lab, None);
    assert_eq!(v["lab"]["status"], "reported_owned_lab");
    let lab = &v["lab"]["observation"];
    assert_eq!(lab["source"], "reported_owned_lab_query_receipts");
    assert_eq!(lab["linked_to_runtime_session"], false);
    assert_eq!(lab["is_performance_benchmark"], false);
    assert_eq!(lab["adapter"]["backend"], "warp");
    assert_eq!(lab["adapter"]["software_adapter"], true);
    assert_eq!(lab["adapter"]["feature_level"], "11_1");
    assert_eq!(lab["adapter"]["class"]["vendor_id"], 0x1414);
    let values = lab["raw_samples"].as_array().unwrap();
    assert_eq!(values.len(), 6);
    assert_eq!(values[0]["frame_index"], "0");
    assert_eq!(
        values[0]["outcome"]["start_tick"],
        (u64::MAX - 2).to_string()
    );
    assert_eq!(values[0]["outcome"]["end_tick"], u64::MAX.to_string());
    assert_eq!(values[0]["outcome"]["frequency_hz"], "3");
    assert_eq!(values[0]["outcome"]["elapsed_ns"], "666666666");
    assert_eq!(values[1]["outcome"]["elapsed_ns"], "0");
    assert_eq!(
        values[2]["outcome"],
        serde_json::json!({"status":"discarded","reason":"clock_disjoint"})
    );
    assert_eq!(
        values[3]["outcome"],
        serde_json::json!({"status":"skipped","reason":"ring_full"})
    );
    assert_eq!(
        values[4]["outcome"],
        serde_json::json!({"status":"pending"})
    );
    assert_eq!(
        values[5]["outcome"],
        serde_json::json!({"status":"discarded","reason":"zero_frequency"})
    );
    let summary = lab["summary"].as_array().unwrap();
    assert_eq!(summary.len(), 11);
    assert_eq!(summary[0]["state"], "raw_intervals_available");
    assert_eq!(
        summary[0]["counts"],
        serde_json::json!({"valid":2,"discarded":1,"skipped":1,"unavailable":0,"pending":1})
    );
    assert_eq!(summary[1]["state"], "no_valid_interval");
    assert_eq!(summary[2]["state"], "not_measured");
    assert_eq!(
        summary[2]["counts"],
        serde_json::json!({"valid":0,"discarded":0,"skipped":0,"unavailable":0,"pending":0})
    );
    assert_eq!(v["game"]["fps"], "unavailable");
}

#[test]
fn typed_adapter_raw_order_pass_and_interval_refusals_and_full_bound() {
    assert_eq!(
        AdapterInfo::new(
            Backend::Hardware,
            true,
            FeatureLevel::L11_0,
            AdapterClass::NotReported
        )
        .err(),
        Some(DiagnosticError::BackendMismatch)
    );
    assert_eq!(
        AdapterInfo::new(
            Backend::Warp,
            false,
            FeatureLevel::L11_1,
            AdapterClass::NotReported
        )
        .err(),
        Some(DiagnosticError::BackendMismatch)
    );
    assert_eq!(
        AdapterInfo::new(
            Backend::Warp,
            true,
            FeatureLevel::L11_1,
            AdapterClass::Pci {
                vendor_id: 0,
                device_id: 1
            }
        )
        .err(),
        Some(DiagnosticError::InvalidAdapterClass)
    );
    let gpu = adapter(Backend::Hardware);
    let effect = EffectId::ALL[0];
    let other = EffectId::ALL[1];
    let row = sample(effect, 0, 0, interval(0, 1, 1));
    assert_eq!(
        LabReport::reported(gpu, &[row, row]).err(),
        Some(DiagnosticError::DuplicateOrUnorderedSample)
    );
    assert_eq!(
        LabReport::reported(gpu, &[sample(other, 0, 0, RawGpuOutcome::Pending), row]).err(),
        Some(DiagnosticError::DuplicateOrUnorderedSample)
    );
    assert_eq!(
        LabReport::reported(
            gpu,
            &[sample(
                effect,
                0,
                MAX_PASS_INDEX + 1,
                RawGpuOutcome::Pending
            )]
        )
        .err(),
        Some(DiagnosticError::InvalidPass)
    );
    for invalid in [interval(0, 1, 0), interval(2, 1, 1)] {
        assert_eq!(
            LabReport::reported(gpu, &[sample(effect, 0, 0, invalid)]).err(),
            Some(DiagnosticError::InvalidInterval)
        );
    }
    let rows: Vec<_> = (0..MAX_RAW_SAMPLES as u64)
        .map(|i| sample(effect, i, 0, interval(0, u64::MAX, 1)))
        .collect();
    let full = LabReport::reported(gpu, &rows).unwrap();
    let runtime = Reads::new(
        u64::MAX,
        Some(u64::MAX),
        Some(u64::MAX),
        u64::MAX,
        Some(u64::MAX),
        true,
    )
    .report()
    .unwrap();
    let build = BuildEvidence::new([0xab; 20], [0xcd; 32]).unwrap();
    let (bytes, v) = json(&runtime, &full, Some(&build));
    assert_eq!(export_json(&runtime, &full, Some(&build)).unwrap(), bytes);
    assert!(bytes.len() <= MAX_DIAGNOSTIC_BYTES);
    assert_eq!(
        v["lab"]["observation"]["raw_samples"]
            .as_array()
            .unwrap()
            .len(),
        MAX_RAW_SAMPLES
    );
    assert_eq!(
        v["lab"]["observation"]["raw_samples"][0]["outcome"]["elapsed_ns"],
        (u128::from(u64::MAX) * 1_000_000_000).to_string()
    );
    assert_eq!(
        v["lab"]["observation"]["summary"][0]["counts"]["valid"],
        MAX_RAW_SAMPLES
    );
    let mut too_many = rows;
    too_many.push(sample(
        effect,
        MAX_RAW_SAMPLES as u64,
        0,
        RawGpuOutcome::Pending,
    ));
    assert_eq!(
        LabReport::reported(gpu, &too_many).err(),
        Some(DiagnosticError::SampleLimit)
    );
    let empty = LabReport::reported(gpu, &[]).unwrap();
    let (_, v) = json(&runtime, &empty, None);
    assert_eq!(
        v["lab"]["observation"]["summary"][0]["state"],
        "not_measured"
    );
    assert_eq!(
        v["lab"]["observation"]["raw_samples"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn mixed_valid_intervals_and_native_unavailable_rows_preserve_exact_reasons_without_fake_times() {
    let effect = EffectId::ALL[0];
    let second = EffectId::ALL[1];
    let unavailable = [
        (
            QueryUnavailable::InitSlotCountOutOfRange,
            "init_slot_count_out_of_range",
            None,
        ),
        (
            QueryUnavailable::InitNotImmediateContext,
            "init_not_immediate_context",
            None,
        ),
        (
            QueryUnavailable::InitMissingQuery,
            "init_missing_query",
            None,
        ),
        (
            QueryUnavailable::InitNativeFailure { hresult: -42 },
            "init_native_failure",
            Some(-42),
        ),
        (
            QueryUnavailable::NativeQueriesUnavailable { hresult: -17 },
            "native_queries_unavailable",
            Some(-17),
        ),
        (
            QueryUnavailable::AbandonedNativeQueryFailure { hresult: -17 },
            "abandoned_native_query_failure",
            Some(-17),
        ),
        (
            QueryUnavailable::SubmissionUnavailable,
            "submission_unavailable",
            None,
        ),
        (
            QueryUnavailable::UnresolvedTeardownTimeout,
            "unresolved_teardown_timeout",
            None,
        ),
    ];
    let mut raw = vec![sample(effect, 0, 0, interval(10, 15, 1000))];
    for (i, (reason, _, _)) in unavailable.iter().enumerate() {
        raw.push(sample(
            effect,
            i as u64 + 1,
            0,
            RawGpuOutcome::Unavailable { reason: *reason },
        ));
    }
    raw.push(sample(
        effect,
        9,
        0,
        RawGpuOutcome::Skipped {
            reason: SkipReason::NoDispatch,
        },
    ));
    raw.push(sample(
        second,
        0,
        0,
        RawGpuOutcome::Unavailable {
            reason: QueryUnavailable::InitMissingQuery,
        },
    ));
    let lab = LabReport::reported(adapter(Backend::Warp), &raw).unwrap();
    let runtime = RuntimeReport::unavailable(RuntimeUnavailable::NotRead);
    let (_, v) = json(&runtime, &lab, None);
    let lab = &v["lab"]["observation"];
    assert_eq!(lab["raw_samples"][0]["outcome"]["elapsed_ns"], "5000000");
    for (i, (_, reason, hresult)) in unavailable.iter().enumerate() {
        let row = &lab["raw_samples"][i + 1]["outcome"];
        assert_eq!(row["status"], "unavailable");
        assert_eq!(row["reason"], *reason);
        if let Some(hresult) = hresult {
            assert_eq!(row["hresult"], *hresult);
        } else {
            assert!(row.get("hresult").is_none());
        }
        for field in ["start_tick", "end_tick", "frequency_hz", "elapsed_ns"] {
            assert!(row.get(field).is_none());
        }
    }
    assert_eq!(
        lab["raw_samples"][9]["outcome"],
        serde_json::json!({"status":"skipped","reason":"no_dispatch"})
    );
    assert_eq!(
        lab["summary"][0]["counts"],
        serde_json::json!({"valid":1,"discarded":0,"skipped":1,"unavailable":8,"pending":0})
    );
    assert_eq!(lab["summary"][0]["state"], "raw_intervals_available");
    assert_eq!(lab["summary"][1]["state"], "no_valid_interval");
    assert_eq!(lab["summary"][1]["counts"]["unavailable"], 1);
    for reason in [
        QueryUnavailable::InitNativeFailure { hresult: 0 },
        QueryUnavailable::NativeQueriesUnavailable { hresult: 1 },
        QueryUnavailable::AbandonedNativeQueryFailure { hresult: i32::MAX },
    ] {
        assert_eq!(
            LabReport::reported(
                adapter(Backend::Warp),
                &[sample(effect, 0, 0, RawGpuOutcome::Unavailable { reason })]
            )
            .err(),
            Some(DiagnosticError::InvalidNativeFailure)
        );
    }
}
