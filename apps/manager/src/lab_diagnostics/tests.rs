use super::*;
use gge_ipc::diagnostics::{
    LabReport, LabUnavailable, RuntimeReport, RuntimeUnavailable, export_json,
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
    let csv = s.copy_timing_csv().unwrap();
    assert_eq!(s.status, Status::CsvCopyRequested);
    assert!(csv.ends_with(
        "standalone_owned_lab,source_unauthenticated,,,,,,report_unavailable,not_measured,,,,\r\n"
    ));
    let copy = s.copy().unwrap();
    assert_eq!(copy.bytes(), source());
    let save = s.begin_export().unwrap();
    assert!(s.begin_import().is_none());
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
}
