use super::*;
use gge_ipc::diagnostics::{
    AdapterClass, AdapterInfo, Backend, DiscardReason, FeatureLevel, LabReport, LabUnavailable,
    QueryUnavailable, RawGpuOutcome, RawGpuSample, RuntimeReport, RuntimeUnavailable, SkipReason,
    export_json,
};
use std::{fs, path::PathBuf};
fn source() -> Vec<u8> {
    export_json(
        &RuntimeReport::unavailable(RuntimeUnavailable::NotRead),
        &LabReport::unavailable(LabUnavailable::NotMeasured),
        None,
    )
    .unwrap()
}
fn report() -> ImportedLabReport {
    ImportedLabReport::parse_stdout(&source()).unwrap()
}
fn memory_source() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "schema":"owned_video_memory_v1","scope":"owned_d3d11_process_node0",
        "producer":"owned_g01_diagnostic","sample_boundary":"after_owned_submissions_and_bounded_profile_collection",
        "requested_driver":"warp","observation":{"status":"unavailable","observed_adapter":"software","reason":{"kind":"software_adapter"}},
    })).unwrap()
}
#[test]
fn exact_standalone_import_and_export_lease_never_retargets() {
    for name in [
        "a.json",
        "Lab-01_fixture.json",
        &format!("{}.json", "x".repeat(64)),
    ] {
        assert_eq!(DocumentName::parse(name).unwrap().as_str(), name);
    }
    for name in [
        ".json",
        "../a.json",
        "C:a.json",
        "a.json:stream",
        "a.JSON",
        "a..json",
        "con.json",
        "LPT9.json",
        "COM0.json",
        "aux.json",
        "a .json",
        "-a.json",
        "雪.json",
        &format!("{}.json", "x".repeat(65)),
    ] {
        assert!(DocumentName::parse(name).is_none(), "{name}");
    }
    for name in [
        "a.csv",
        "Lab-01_fixture.csv",
        &format!("{}.csv", "x".repeat(64)),
    ] {
        assert_eq!(CsvDocumentName::parse(name).unwrap().as_str(), name);
        assert!(DocumentName::parse(name).is_none());
    }
    for name in [
        ".csv",
        "../a.csv",
        "a.csv:stream",
        "a.CSV",
        "CON.csv",
        "LPT9.csv",
        "a.json",
        &format!("{}.csv", "x".repeat(65)),
    ] {
        assert!(CsvDocumentName::parse(name).is_none(), "{name}");
    }
    let mut s = LabDiagnostics::default();
    assert!(!s.can_export());
    let a = s.begin_import().unwrap();
    assert!(s.begin_import().is_none());
    assert!(s.copy().is_none());
    assert!(s.copy_timing_csv().is_none());
    assert!(s.admit_read(a));
    s.finish_import(a, Some(Ok(report())));
    assert!(s.can_export());
    let memory = ImportedVideoMemoryReport::parse_stdout(&memory_source()).unwrap();
    let mt = s.begin_memory_import().unwrap();
    assert!(
        s.memory_report().is_none()
            && s.busy()
            && s.begin_import().is_none()
            && s.begin_export().is_none()
            && s.begin_csv_export().is_none()
    );
    assert!(s.admit_memory_read(mt));
    s.finish_memory_import(a, Some(Ok(memory)));
    assert!(s.memory_report().is_none() && s.busy());
    s.finish_memory_import(mt, Some(Ok(memory)));
    assert_eq!(s.memory_report(), Some(memory));
    assert_eq!(s.status, Status::Ready); // independent timeline state and bytes
    assert_eq!(s.report().unwrap().canonical_bytes(), source());
    let replace = s.begin_memory_import().unwrap();
    assert!(s.memory_report().is_none());
    s.finish_memory_import(replace, None);
    assert_eq!(s.memory_status(), MemoryStatus::Canceled);
    let refused = s.begin_memory_import().unwrap();
    assert!(s.admit_memory_read(refused));
    s.finish_memory_import(refused, Some(Err(())));
    assert!(
        s.memory_report().is_none() && s.memory_status() == MemoryStatus::Refused && s.can_export()
    );
    let csv = s.copy_timing_csv().unwrap();
    assert_eq!(s.status, Status::CsvCopyRequested);
    assert!(csv.ends_with(
        "standalone_owned_lab,source_unauthenticated,,,,,,report_unavailable,not_measured,,,,\r\n"
    ));
    let copy = s.copy().unwrap();
    assert_eq!(copy.bytes(), source());
    let save = s.begin_export().unwrap();
    assert!(s.begin_import().is_none());
    assert!(s.begin_memory_import().is_none());
    assert!(s.admit_write(a).is_none());
    assert!(s.copy_timing_csv().is_none());
    let bytes = s.admit_write(save).unwrap();
    assert_eq!(bytes.bytes(), source());
    s.finish_export(save, ReportStatus::Saved);
    assert_eq!(s.status, Status::Saved);
    let csv_ticket = s.begin_csv_export().unwrap();
    assert!(s.begin_import().is_none());
    assert!(s.admit_write(csv_ticket).is_none());
    assert!(s.admit_csv_write(save).is_none());
    let saved_csv = s.admit_csv_write(csv_ticket).unwrap();
    assert_eq!(saved_csv.bytes(), csv.as_bytes());
    s.finish_export(csv_ticket, ReportStatus::Saved);
    assert_eq!(s.status, Status::WritingCsv);
    s.finish_csv_export(csv_ticket, ReportStatus::Saved);
    assert_eq!(s.status, Status::CsvSaved);
    let b = s.begin_import().unwrap();
    assert!(s.report().is_none());
    s.finish_import(a, Some(Ok(report())));
    assert!(s.report().is_none());
    assert!(s.admit_read(b));
    s.finish_import(b, Some(Err(())));
    assert_eq!(s.status, Status::Refused);
    assert!(s.copy().is_none());
    assert!(s.copy_timing_csv().is_none());
    let c = s.begin_import().unwrap();
    s.finish_import(c, None);
    assert_eq!(s.status, Status::Canceled);
    assert!(!s.admit_read(c));
    assert!(s.begin_export().is_none());
    assert!(s.begin_csv_export().is_none());

    use gge_presets::EffectId;
    let sample = |effect, frame_index, pass_index, outcome| RawGpuSample {
        effect,
        frame_index,
        pass_index,
        outcome,
    };
    let zero = RawGpuOutcome::Interval {
        start_tick: u64::MAX,
        end_tick: u64::MAX,
        frequency_hz: 1,
    };
    let a = EffectId::G01;
    let b = EffectId::G02;
    let raw = [
        sample(a, 0, 0, zero),
        sample(a, 0, 1, RawGpuOutcome::Pending),
        sample(
            a,
            u64::MAX / 2,
            0,
            RawGpuOutcome::Discarded {
                reason: DiscardReason::ClockDisjoint,
            },
        ),
        sample(
            a,
            u64::MAX - 2,
            0,
            RawGpuOutcome::Skipped {
                reason: SkipReason::RingFull,
            },
        ),
        sample(
            a,
            u64::MAX - 1,
            0,
            RawGpuOutcome::Unavailable {
                reason: QueryUnavailable::NativeQueriesUnavailable { hresult: -1 },
            },
        ),
        sample(
            a,
            u64::MAX,
            0,
            RawGpuOutcome::Interval {
                start_tick: 0,
                end_tick: u64::MAX,
                frequency_hz: 1,
            },
        ),
        sample(b, 27, 2, zero),
    ];
    let bytes = export_json(
        &RuntimeReport::unavailable(RuntimeUnavailable::NotRead),
        &LabReport::reported(
            AdapterInfo::new(
                Backend::Warp,
                true,
                FeatureLevel::L11_0,
                AdapterClass::NotReported,
            )
            .unwrap(),
            &raw,
        )
        .unwrap(),
        None,
    )
    .unwrap();
    let ticket = s.begin_import().unwrap();
    assert!(s.graph_plot().is_none() && !s.select_graph_pass(0));
    assert!(s.admit_read(ticket));
    s.finish_import(
        ticket,
        Some(Ok(ImportedLabReport::parse_stdout(&bytes).unwrap())),
    );
    let plot = s.graph_plot().unwrap();
    assert_eq!(plot.series, SeriesKey { effect: a, pass: 0 });
    assert_eq!(
        (plot.first_frame, plot.last_frame, plot.max_ns),
        (0, u64::MAX, Some(u128::from(u64::MAX) * 1_000_000_000))
    );
    assert_eq!(plot.points.len(), 5);
    assert_eq!(plot.points[0].sample.elapsed_ns, Some(0));
    assert_eq!(
        (plot.points[0].x, plot.points[0].y),
        (0, Some(TIMING_SPAN_PX))
    );
    assert_eq!((plot.points[1].x, plot.points[1].y), (129, None));
    assert!(
        plot.points[1..4]
            .iter()
            .all(|p| p.y.is_none() && p.sample.elapsed_ns.is_none())
    );
    assert_eq!(
        (plot.points[4].x, plot.points[4].y),
        (FRAME_SPAN_PX, Some(0))
    );
    let initial = s.graph_binding();
    assert!(s.select_graph_pass(1));
    let missing = s.graph_plot().unwrap();
    assert_eq!(missing.max_ns, None);
    assert_eq!(missing.points[0].y, None);
    assert!(!s.select_graph_pass(15));
    assert!(s.select_graph_pass(0));
    assert_eq!(s.graph_binding().1, initial.1);
    assert!(s.graph_binding().0 > initial.0); // A→B→A cannot accept stale callbacks
    assert!(s.select_graph_effect(b));
    let zero_only = s.graph_plot().unwrap();
    assert_eq!(zero_only.series, SeriesKey { effect: b, pass: 2 });
    assert_eq!(
        (
            zero_only.first_frame,
            zero_only.last_frame,
            zero_only.max_ns
        ),
        (27, 27, Some(0))
    );
    assert_eq!(zero_only.points[0].y, Some(TIMING_SPAN_PX));
    let replacing = s.begin_import().unwrap();
    assert!(s.graph_plot().is_none() && s.graph_binding().1.is_none());
    s.finish_import(replacing, None);
    assert!(s.graph_plot().is_none() && !s.select_graph_effect(a));
    let failed = s.begin_import().unwrap();
    assert!(s.admit_read(failed));
    s.finish_import(failed, Some(Err(())));
    assert!(s.graph_plot().is_none());
}
#[test]
fn actual_native_read_preserves_bytes_and_refuses_unsafe_or_oversized_input() {
    let sandbox = tempfile::tempdir().unwrap();
    let canonical = sandbox.path().canonicalize().unwrap();
    let folder = PathBuf::from(
        canonical
            .to_str()
            .unwrap()
            .strip_prefix(r"\\?\")
            .unwrap_or(canonical.to_str().unwrap()),
    );
    let path = folder.join("report.json");
    let bytes = source();
    fs::write(&path, &bytes).unwrap();
    assert_eq!(read_selected(&path).unwrap().canonical_bytes(), bytes);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(read_selected(&folder.join("missing.json")).is_err());
    let other = folder.join("alias.json");
    fs::hard_link(&path, &other).unwrap();
    assert!(read_selected(&path).is_err());
    assert!(read_selected(&other).is_err());
    fs::remove_file(&other).unwrap();
    let stream = folder.join("report.json:secret");
    fs::write(&stream, b"private fixture").unwrap();
    assert!(read_selected(&path).is_err());
    assert_eq!(fs::read(&stream).unwrap(), b"private fixture");
    assert_eq!(fs::read(&path).unwrap(), bytes);
    fs::remove_file(&stream).unwrap();
    let oversized = folder.join("large.json");
    fs::write(&oversized, vec![b' '; MAX_DIAGNOSTIC_BYTES + 3]).unwrap();
    assert!(read_selected(&oversized).is_err());
    let invalid = folder.join("invalid.json");
    fs::write(&invalid, b"{private}").unwrap();
    assert!(read_selected(&invalid).is_err());
    assert_eq!(fs::read(&invalid).unwrap(), b"{private}");
    assert_eq!(read_selected(&path).unwrap().canonical_bytes(), bytes);
    assert!(read_memory_selected(&path).is_err());
    let memory = memory_source();
    fs::write(&path, &memory).unwrap();
    assert_eq!(
        read_memory_selected(&path).unwrap(),
        ImportedVideoMemoryReport::parse_stdout(&memory).unwrap()
    );
    assert!(read_selected(&path).is_err());
    assert_eq!(fs::read(&path).unwrap(), memory);
}
