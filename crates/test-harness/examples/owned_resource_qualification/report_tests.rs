//! Synthetic contract fixtures only, never actual adapter flags or native results.
use super::*;
fn meta() -> Metadata {
    Metadata {
        driver: Driver::Warp,
        adapter_flags: 2,
        software: true,
        feature_level: "11_0",
        vendor: 5140,
        device: 140,
        options: Options::from_raw(0, true, false, true),
    }
}
fn probes(case: Case, hr: i32, flags: u32) -> [Option<Probe>; 3] {
    case.probes()
        .map(|name| name.map(|name| Probe::from_raw(name, 3, hr, flags)))
}
fn created(case: Case) -> CaseRow {
    CaseRow {
        case,
        probes: probes(case, 0, 3),
        admission: Admission::Created {
            logical_bytes: case.logical_bytes(),
            native_refs: case.native_refs(),
        },
        retired: Some(true),
    }
}
fn output(report: &Report) -> String {
    let mut b = Vec::new();
    report.write_csv(&mut b).unwrap();
    String::from_utf8(b).unwrap()
}
fn field(text: &str, index: usize, name: &str) -> String {
    let mut lines = text.lines();
    let c = lines.next().unwrap().split(',').collect::<Vec<_>>();
    let row = lines.nth(index).unwrap().split(',').collect::<Vec<_>>();
    assert_eq!(row.len(), c.len());
    row[c.iter().position(|&x| x == name).unwrap()].to_owned()
}
#[test]
fn exact_finite_matrix_and_actual_witness_arithmetic_model() {
    let matrix = Case::matrix();
    assert_eq!(matrix.len(), CASE_COUNT);
    for (i, &case) in matrix.iter().enumerate() {
        assert!(!matrix[..i].contains(&case));
        assert!(case.logical_bytes() > 0 && case.logical_bytes() <= 512);
        assert!((1..=4).contains(&case.native_refs()));
    }
    assert_eq!(
        matrix
            .iter()
            .filter(|case| case.required_baseline())
            .count(),
        4
    );
    assert_eq!(Driver::parse([OsString::from("--warp")]), Ok(Driver::Warp));
    assert_eq!(
        Driver::parse([OsString::from("--hardware")]),
        Ok(Driver::Hardware)
    );
    assert!(Driver::parse([]).is_err());
    assert!(Driver::parse([OsString::from("--warp"), OsString::from("extra")]).is_err());
    let mut report = Report::new(meta()).unwrap();
    for case in matrix {
        report.append(created(case)).unwrap();
    }
    report.finish().unwrap();
    assert!(report.successful());
    assert!(report.baseline_verified());
    assert_eq!(report.created_count(), 28);
    let text = output(&report);
    assert_eq!(text.lines().count(), 29);
    assert_eq!(
        field(&text, 0, "scope"),
        "owned_native_resource_creation_only"
    );
    assert_eq!(field(&text, 0, "actual_logical_bytes"), "128");
    assert_eq!(field(&text, 0, "actual_owned_native_refs"), "3");
    assert_eq!(field(&text, 2, "actual_owned_native_refs"), "4");
    assert_eq!(field(&text, 23, "advertised"), "not_applicable");
    assert_eq!(field(&text, 23, "actual_logical_bytes"), "64");
    assert_eq!(field(&text, 23, "probe0_hresult"), "");
    assert_eq!(field(&text, 27, "retired_owner_zero_refs"), "true");
}
#[test]
fn raw_unknown_status_never_becomes_flags_or_created_and_optional_refusal_is_explicit() {
    for hr in [-22, 7] {
        let p = Probe::from_raw("rgba8_unorm", 3, hr, u32::MAX);
        assert_eq!(p.flags, None);
        let o = Options::from_raw(hr, true, true, true);
        assert_eq!(
            (o.constant_offsetting, o.partial_update, o.clear_view),
            (None, None, None)
        );
    }
    let mut report = Report::new(meta()).unwrap();
    let case = report.next_case().unwrap();
    let mut row = created(case);
    row.probes = probes(case, 7, u32::MAX);
    assert!(report.append(row).is_err());
    row.admission = Admission::ProbeUnreported;
    report.append(row).unwrap();
    while let Some(case) = report.next_case() {
        report.append(created(case)).unwrap();
    }
    report.finish().unwrap();
    assert!(!report.successful());
    assert!(!report.baseline_verified());
    let text = output(&report);
    assert_eq!(field(&text, 0, "probe0_hresult"), "7");
    assert_eq!(field(&text, 0, "probe0_flags"), "");
    assert_eq!(field(&text, 0, "advertised"), "unreported");
    assert_eq!(
        field(&text, 0, "arena_result"),
        "not_attempted_unreported_probe"
    );
    assert_eq!(field(&text, 0, "actual_logical_bytes"), "");
    let mut report = Report::new(meta()).unwrap();
    for (i, case) in Case::matrix().into_iter().enumerate() {
        let mut row = created(case);
        if i == 1 {
            row.probes = probes(case, 0, 1);
            row.admission = Admission::UnsupportedFormat;
        }
        report.append(row).unwrap();
    }
    report.finish().unwrap();
    assert!(report.successful());
    assert_eq!(report.created_count(), 27);
    let text = output(&report);
    assert_eq!(field(&text, 1, "advertised"), "missing_required_bits");
    assert_eq!(field(&text, 1, "arena_result"), "arena_unsupported_format");
    assert_eq!(field(&text, 1, "actual_owned_native_refs"), "");
}
#[test]
fn descriptor_witness_mismatch_advertisement_mismatch_and_native_failure_never_qualify() {
    let mut report = Report::new(meta()).unwrap();
    let case = report.next_case().unwrap();
    let mut row = created(case);
    row.retired = Some(false);
    assert!(report.append(row).is_err());
    row.retired = Some(true);
    row.admission = Admission::Created {
        logical_bytes: 1,
        native_refs: 1,
    };
    assert!(report.append(row).is_err());
    row = created(case);
    row.probes[0].as_mut().unwrap().format = "wrong";
    assert!(report.append(row).is_err());
    row = created(case);
    row.admission = Admission::NativeFailure(1);
    assert!(report.append(row).is_err());
    let mut r = Report::new(meta()).unwrap();
    for (i, case) in Case::matrix().into_iter().enumerate() {
        let mut row = created(case);
        if i == 1 {
            row.probes = probes(case, 0, 1);
        }
        if i == 2 {
            row.admission = Admission::NativeFailure(-42);
        }
        r.append(row).unwrap();
    }
    r.finish().unwrap();
    assert!(r.baseline_verified());
    assert!(!r.successful());
    let text = output(&r);
    assert_eq!(field(&text, 1, "arena_result"), "created_verified");
    assert_eq!(field(&text, 1, "advertised"), "missing_required_bits");
    assert_eq!(field(&text, 2, "arena_hresult"), "-42");
    assert_eq!(field(&text, 2, "actual_logical_bytes"), "");
    let mut r = Report::new(Metadata {
        options: Options::from_raw(-99, true, true, true),
        ..meta()
    })
    .unwrap();
    for case in Case::matrix() {
        r.append(created(case)).unwrap();
    }
    r.finish().unwrap();
    assert!(!r.successful());
    let text = output(&r);
    assert_eq!(field(&text, 0, "options_hresult"), "-99");
    assert_eq!(field(&text, 0, "constant_buffer_offsetting"), "");
    assert!(
        Report::new(Metadata {
            software: false,
            ..meta()
        })
        .is_err()
    );
}
#[test]
fn actual_loss_or_retirement_failure_stops_and_keeps_unattempted_rows_blank() {
    let mut r = Report::new(meta()).unwrap();
    assert!(r.finish().is_err());
    let case = r.next_case().unwrap();
    r.append(created(case)).unwrap();
    let case = r.next_case().unwrap();
    r.append(CaseRow {
        case,
        probes: probes(case, -2, u32::MAX),
        admission: Admission::DeviceRemoved(-2005270523),
        retired: Some(true),
    })
    .unwrap();
    assert!(r.next_case().is_none());
    r.finish().unwrap();
    assert!(!r.successful());
    let text = output(&r);
    assert_eq!(field(&text, 1, "run_stop"), "device_removed");
    assert_eq!(field(&text, 1, "arena_hresult"), "-2005270523");
    for col in [
        "probe0_hresult",
        "probe0_flags",
        "actual_logical_bytes",
        "retired_owner_zero_refs",
    ] {
        assert_eq!(field(&text, 2, col), "");
    }
    assert_eq!(field(&text, 2, "arena_result"), "not_attempted_stopped");
    assert_eq!(field(&text, 2, "advertised"), "not_attempted");
    let mut r = Report::new(meta()).unwrap();
    let case = r.next_case().unwrap();
    r.append(CaseRow {
        case,
        probes: probes(case, 0, 3),
        admission: Admission::InvariantFailure,
        retired: Some(false),
    })
    .unwrap();
    r.finish().unwrap();
    assert_eq!(field(&output(&r), 0, "run_stop"), "invariant_failure");
    let mut r = Report::new(meta()).unwrap();
    r.stop(Stop::Deadline);
    r.finish().unwrap();
    assert_eq!(field(&output(&r), 27, "run_stop"), "deadline");
}
