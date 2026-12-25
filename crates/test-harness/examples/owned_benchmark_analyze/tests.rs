//! Synthetic contract fixtures only. No actual GPU measurements or performance evidence.
use super::receipt::{HEADER, MAX_INPUT_BYTES, Summary, analyze};

struct Fixture {
    rows: Vec<Vec<String>>,
}
impl Fixture {
    fn complete() -> Self {
        Self::complete_pairs(4)
    }
    fn complete_pairs(pairs: usize) -> Self {
        let mut rows = Vec::new();
        for i in 0..pairs * 2 {
            let pair = i / 2;
            let order = i % 2;
            let off = order == pair % 2;
            let (mode, draws) = if off {
                ("off", "0")
            } else {
                ("reference_copy", "1")
            };
            // Deliberately negative and positive arithmetic differences, fractional
            // calibration and very high raw endpoints. These are fabricated TEST data.
            let (begin, end, hz) = if off {
                (u64::MAX - 9, u64::MAX, 3_000_000u64)
            } else {
                (13, 13 + (pair as u64 + 1) * 4, 3_000_000)
            };
            let ns = u128::from(end - begin) * 1_000_000_000 / u128::from(hz);
            let bg = ["c91b37ff", "1dab535b", "4963ddc1"][pair % 3];
            let mut r = [
                "1",
                "owned_patch_reference_copy",
                "warp",
                "true",
                "11_1",
                "5140",
                "140",
                "320",
                "180",
                "17",
                "13",
                "11c73d7b",
                "4",
                "4",
                "8",
                "true",
                "true",
                "complete",
                "4",
                "0",
            ]
            .map(str::to_owned)
            .to_vec();
            r[13] = pairs.to_string();
            r[18] = pairs.to_string();
            r.extend([
                (i + 1).to_string(),
                pair.to_string(),
                order.to_string(),
                mode.to_owned(),
                bg.to_owned(),
                ((pair * 37 + 3) % (320 - 17 + 1)).to_string(),
                ((pair * 23 + 5) % (180 - 13 + 1)).to_string(),
                "submitted".into(),
                draws.into(),
                "456".into(),
                "valid".into(),
                begin.to_string(),
                end.to_string(),
                hz.to_string(),
                ns.to_string(),
                String::new(),
            ]);
            rows.push(r);
        }
        Self { rows }
    }
    fn set_meta(&mut self, field: usize, value: &str) {
        for row in &mut self.rows {
            row[field] = value.to_owned();
        }
    }
    fn missing(&mut self, index: usize, status: &str, native: &str) {
        self.rows[index][30] = status.to_owned();
        for field in &mut self.rows[index][31..35] {
            field.clear();
        }
        self.rows[index][35] = native.to_owned();
    }
    fn not_submitted(&mut self, index: usize, status: &str) {
        self.missing(index, "not_submitted", "");
        self.rows[index][27] = status.to_owned();
        self.rows[index][28].clear();
        self.rows[index][29].clear();
    }
    fn bytes(&self) -> Vec<u8> {
        let mut s = String::from(HEADER);
        s.push('\n');
        for row in &self.rows {
            s.push_str(&row.join(","));
            s.push('\n');
        }
        s.into_bytes()
    }
}
fn accepted(f: &Fixture) -> (Summary, String) {
    let mut out = Vec::new();
    let summary = analyze(&f.bytes(), &mut out).expect("synthetic schema fixture");
    (summary, String::from_utf8(out).unwrap())
}
fn rejected(f: &Fixture) {
    let mut out = Vec::new();
    assert!(analyze(&f.bytes(), &mut out).is_err());
    assert!(out.is_empty(), "invalid input must not emit partial report");
}
fn output_field(text: &str, pair: usize, key: &str) -> String {
    let mut lines = text.lines();
    let cols = lines.next().unwrap().split(',').collect::<Vec<_>>();
    let row = lines.nth(pair).unwrap().split(',').collect::<Vec<_>>();
    assert_eq!(row.len(), cols.len());
    row[cols.iter().position(|&s| s == key).unwrap()].to_owned()
}

#[test]
fn exact_v1_producer_header_and_opposite_signed_deltas_in_stable_pair_order() {
    // Compatibility witness on the genuine writer schema, without using its
    // parser/calibration (there is none) or claiming actual native measurements.
    let source = include_str!("../owned_benchmark/report.rs");
    assert!(source.contains(HEADER));
    let mut f = Fixture::complete();
    let (s, text) = accepted(&f);
    assert_eq!(
        s,
        Summary {
            pairs: 4,
            submitted: 8,
            raw_valid_pairs: 4,
            delta_pairs: 4
        }
    );
    assert_eq!(text.lines().count(), 5);
    for i in 0..4 {
        assert_eq!(
            output_field(&text, i, "source_trust"),
            "imported_unverified"
        );
        assert_eq!(
            output_field(&text, i, "pair_qualification"),
            "software_lab_arithmetic"
        );
        assert_eq!(
            output_field(&text, i, "first_mode"),
            if i % 2 == 0 { "off" } else { "reference_copy" }
        );
        assert_eq!(
            output_field(&text, i, "off_frame"),
            (i * 2 + if i % 2 == 0 { 1 } else { 2 }).to_string()
        );
        assert_eq!(
            output_field(&text, i, "reference_copy_frame"),
            (i * 2 + if i % 2 == 0 { 2 } else { 1 }).to_string()
        );
    }
    assert_eq!(
        output_field(&text, 0, "reference_minus_off_gpu_ns"),
        "-1667"
    );
    assert_eq!(output_field(&text, 1, "reference_minus_off_gpu_ns"), "-334");
    assert_eq!(output_field(&text, 2, "reference_minus_off_gpu_ns"), "1000");
    assert_eq!(output_field(&text, 3, "reference_minus_off_gpu_ns"), "2333");
    f.set_meta(2, "hardware");
    f.set_meta(3, "false");
    let (_, text) = accepted(&f);
    assert_eq!(
        output_field(&text, 0, "pair_qualification"),
        "hardware_labelled_arithmetic"
    );
    assert_eq!(
        output_field(&text, 0, "source_trust"),
        "imported_unverified"
    );
}
#[test]
fn valid_missing_gaps_retain_raw_cpu_and_no_ineligible_delta() {
    let mut f = Fixture::complete();
    f.missing(1, "clock_disjoint", "");
    f.missing(4, "zero_frequency", "");
    f.set_meta(18, "2");
    let (s, text) = accepted(&f);
    assert_eq!(
        s,
        Summary {
            pairs: 4,
            submitted: 8,
            raw_valid_pairs: 2,
            delta_pairs: 2
        }
    );
    assert_eq!(text.lines().count(), 5);
    assert_eq!(
        output_field(&text, 0, "reference_copy_gpu_status"),
        "clock_disjoint"
    );
    assert_eq!(output_field(&text, 0, "reference_copy_gpu_ns"), "");
    assert_eq!(
        output_field(&text, 0, "reference_copy_cpu_submit_ns"),
        "456"
    );
    assert_eq!(output_field(&text, 0, "reference_minus_off_gpu_ns"), "");
    assert_eq!(
        output_field(&text, 0, "pair_qualification"),
        "gpu_pair_unavailable"
    );
    assert_eq!(output_field(&text, 2, "off_gpu_status"), "zero_frequency");
    assert_eq!(output_field(&text, 2, "reference_minus_off_gpu_ns"), "");
    assert_eq!(output_field(&text, 3, "reference_minus_off_gpu_ns"), "2333");
}
#[test]
fn forced_native_drain_only_fixture_and_all_query_setup_unavailable_are_not_comparisons() {
    let mut f = Fixture::complete();
    f.set_meta(14, "2");
    f.set_meta(15, "false");
    f.set_meta(18, "1");
    for i in 2..8 {
        f.missing(i, "ring_full", "");
    }
    let (s, text) = accepted(&f);
    assert_eq!(
        s,
        Summary {
            pairs: 4,
            submitted: 8,
            raw_valid_pairs: 1,
            delta_pairs: 0
        }
    );
    for i in 0..4 {
        assert_eq!(
            output_field(&text, i, "pair_qualification"),
            "diagnostic_drain_only"
        );
        assert_eq!(output_field(&text, i, "reference_minus_off_gpu_ns"), "");
    }
    assert_eq!(output_field(&text, 1, "off_gpu_status"), "ring_full");
    f.missing(2, "clock_disjoint", "");
    rejected(&f);
    let mut f = Fixture::complete();
    f.set_meta(18, "0");
    for i in 0..8 {
        f.missing(i, "query_setup_unavailable", "");
    }
    let (s, text) = accepted(&f);
    assert_eq!(s.delta_pairs, 0);
    assert_eq!(
        output_field(&text, 0, "off_gpu_status"),
        "query_setup_unavailable"
    );
    assert_eq!(output_field(&text, 0, "off_gpu_ns"), "");
    f.set_meta(19, "1");
    rejected(&f);
}
#[test]
fn interrupted_and_deadline_and_postflight_and_query_timeout_preserve_every_pair() {
    let mut f = Fixture::complete();
    f.set_meta(16, "false");
    f.set_meta(17, "native_submission_failure");
    f.set_meta(19, "1");
    f.set_meta(18, "1");
    f.missing(2, "run_interrupted", "");
    f.not_submitted(3, "unacknowledged");
    for i in 4..8 {
        f.not_submitted(i, "not_attempted");
    }
    let (s, text) = accepted(&f);
    assert_eq!(
        s,
        Summary {
            pairs: 4,
            submitted: 3,
            raw_valid_pairs: 1,
            delta_pairs: 0
        }
    );
    assert_eq!(output_field(&text, 0, "off_gpu_ns"), "3000");
    assert_eq!(output_field(&text, 0, "reference_minus_off_gpu_ns"), "");
    assert_eq!(output_field(&text, 1, "off_submission"), "unacknowledged");
    assert_eq!(output_field(&text, 1, "off_cpu_submit_ns"), "");
    assert_eq!(
        output_field(&text, 1, "reference_copy_gpu_status"),
        "run_interrupted"
    );
    assert_eq!(
        output_field(&text, 3, "reference_copy_submission"),
        "not_attempted"
    );
    f.set_meta(17, "submission_deadline");
    rejected(&f);
    f.not_submitted(3, "not_attempted");
    let (s, _) = accepted(&f);
    assert_eq!(s.submitted, 3);
    let mut f = Fixture::complete();
    f.set_meta(16, "false");
    f.set_meta(17, "query_drain_timeout");
    f.set_meta(19, "4");
    f.set_meta(18, "3");
    f.missing(7, "drain_timeout", "");
    let (s, text) = accepted(&f);
    assert_eq!(s.delta_pairs, 0);
    assert_eq!(output_field(&text, 3, "off_gpu_status"), "drain_timeout");
    f.set_meta(17, "postflight_failure");
    rejected(&f);
    let mut f = Fixture::complete();
    f.set_meta(16, "false");
    f.set_meta(17, "postflight_failure");
    assert_eq!(accepted(&f).0.delta_pairs, 0);
}
#[test]
fn native_quarantine_reason_and_invalid_missing_status_refusals() {
    let mut f = Fixture::complete();
    f.set_meta(18, "1");
    for i in 2..8 {
        f.missing(i, "native_query_failure", "-2005270523");
    }
    let (s, text) = accepted(&f);
    assert_eq!(s.raw_valid_pairs, 1);
    assert_eq!(
        output_field(&text, 2, "off_query_native_status"),
        "-2005270523"
    );
    assert_eq!(output_field(&text, 2, "off_gpu_ns"), "");
    f.missing(6, "native_query_failure", "-1");
    rejected(&f);
    for (status, hr) in [
        ("native_query_failure", "1"),
        ("unexpected_query_status", "0"),
        ("unexpected_query_status", "1"),
        ("unexpected_query_status", "-2"),
        ("clock_disjoint", "9"),
        ("pass_failed", ""),
        ("pass_unwound", ""),
        ("unknown", ""),
    ] {
        let mut f = Fixture::complete();
        f.set_meta(18, "3");
        f.missing(7, status, hr);
        rejected(&f);
    }
    let mut f = Fixture::complete();
    f.set_meta(18, "3");
    f.missing(6, "native_query_failure", "-1");
    rejected(&f); // later valid raw row impossible
}
#[test]
fn malformed_tampered_calibration_and_workload_refused_before_any_output() {
    for (row, col, bad) in [
        (0, 0, "2"),
        (0, 1, "game"),
        (0, 3, "false"),
        (1, 5, "999"),
        (0, 11, "00000000"),
        (0, 13, "5"),
        (0, 14, "33"),
        (0, 16, "false"),
        (0, 18, "3"),
        (3, 20, "3"),
        (3, 21, "2"),
        (3, 22, "0"),
        (3, 23, "reference_copy"),
        (3, 24, "ffffff00"),
        (3, 25, "99999"),
        (0, 28, "1"),
        (0, 29, "-1"),
        (0, 29, "01"),
        (0, 31, "18446744073709551616"),
        (0, 32, "2"),
        (0, 33, "0"),
        (0, 34, "3001"),
        (0, 35, "-1"),
    ] {
        let mut f = Fixture::complete();
        f.rows[row][col] = bad.to_owned();
        rejected(&f);
    }
    let mut f = Fixture::complete();
    f.missing(7, "clock_disjoint", "");
    f.rows[7][34] = "0".into();
    f.set_meta(18, "3");
    rejected(&f);
    let mut f = Fixture::complete();
    f.rows.swap(2, 3);
    rejected(&f);
    let mut f = Fixture::complete();
    f.rows.pop();
    rejected(&f);
    let mut f = Fixture::complete();
    f.rows.push(f.rows[7].clone());
    rejected(&f);
}
#[test]
fn bounded_raw_stdin_format_rejects_mixed_runs_and_control_or_truncated_data() {
    let original = Fixture::complete().bytes();
    let mut crlf = String::from_utf8(original.clone())
        .unwrap()
        .replace('\n', "\r\n")
        .into_bytes();
    assert_eq!(analyze(&crlf, &mut Vec::new()).unwrap().delta_pairs, 4);
    let pos = crlf.iter().position(|&x| x == b'\r').unwrap();
    crlf.remove(pos);
    for input in [
        vec![b'x'; MAX_INPUT_BYTES + 1],
        original[..original.len() - 1].to_vec(),
        [b"\xef\xbb\xbf".as_slice(), &original].concat(),
        [original.as_slice(), original.as_slice()].concat(),
        crlf,
        [original.as_slice(), b"\0\n"].concat(),
    ] {
        let mut out = Vec::new();
        assert!(analyze(&input, &mut out).is_err());
        assert!(out.is_empty());
    }
    let mut f = Fixture::complete();
    f.rows[0][29] = "9".repeat(129);
    rejected(&f);
}

#[test]
fn full_width_calibration_zero_resolution_and_retired_suffix_are_exact() {
    let mut f = Fixture::complete();
    // Maximum u64 tick difference with a frequency of one, still exactly within
    // i128 after converting to nanoseconds. Zero is a valid equal-ticks receipt.
    f.rows[0][31] = "0".into();
    f.rows[0][32] = u64::MAX.to_string();
    f.rows[0][33] = "1".into();
    let huge = u128::from(u64::MAX) * 1_000_000_000;
    f.rows[0][34] = huge.to_string();
    f.rows[1][31] = "99".into();
    f.rows[1][32] = "99".into();
    f.rows[1][33] = "3".into();
    f.rows[1][34] = "0".into();
    let (_, text) = accepted(&f);
    assert_eq!(output_field(&text, 0, "off_gpu_ns"), huge.to_string());
    assert_eq!(output_field(&text, 0, "reference_copy_gpu_ns"), "0");
    assert_eq!(
        output_field(&text, 0, "reference_minus_off_gpu_ns"),
        format!("-{huge}")
    );
    let mut f = Fixture::complete();
    f.set_meta(16, "false");
    f.set_meta(17, "query_drain_timeout");
    f.set_meta(19, "4");
    f.set_meta(18, "2");
    f.missing(4, "drain_timeout", "");
    f.missing(5, "drain_timeout", "");
    f.missing(7, "drain_timeout", "");
    rejected(&f); // a later successful raw row cannot follow retired oldest suffix
    f.missing(6, "drain_timeout", "");
    assert_eq!(accepted(&f).0.raw_valid_pairs, 2);
    let mut f = Fixture::complete();
    f.set_meta(18, "0");
    for i in 0..8 {
        f.missing(i, "unexpected_query_status", "7");
    }
    let (_, text) = accepted(&f);
    assert_eq!(output_field(&text, 0, "off_query_native_status"), "7");
    assert_eq!(output_field(&text, 0, "off_gpu_ns"), "");
}

#[test]
fn normal_ring_full_and_retired_pending_requires_actual_pending_lower_bound() {
    // Eight normal measured pairs, ninth frame ring-full, all other rows
    // calibrated. Genuine after-each polling cannot fill eight slots without
    // at least eight cumulative Pending observations. This is synthetic input.
    let mut f = Fixture::complete_pairs(8);
    f.missing(8, "ring_full", "");
    f.set_meta(18, "7");
    rejected(&f);
    f.set_meta(19, "7");
    rejected(&f);
    f.set_meta(19, "8");
    let (summary, text) = accepted(&f);
    assert_eq!(
        summary,
        Summary {
            pairs: 8,
            submitted: 16,
            raw_valid_pairs: 7,
            delta_pairs: 7
        }
    );
    assert_eq!(output_field(&text, 4, "off_gpu_status"), "ring_full");
    assert_eq!(output_field(&text, 4, "reference_minus_off_gpu_ns"), "");

    let mut f = Fixture::complete();
    f.set_meta(16, "false");
    f.set_meta(17, "query_drain_timeout");
    f.set_meta(18, "3");
    f.missing(6, "drain_timeout", "");
    f.missing(7, "drain_timeout", "");
    rejected(&f);
    f.set_meta(19, "1");
    rejected(&f);
    f.set_meta(19, "2");
    assert_eq!(accepted(&f).0.delta_pairs, 0);

    let mut f = Fixture::complete();
    f.set_meta(16, "false");
    f.set_meta(17, "submission_deadline");
    f.set_meta(18, "1");
    f.missing(2, "run_interrupted", "");
    for i in 3..8 {
        f.not_submitted(i, "not_attempted");
    }
    rejected(&f);
    f.set_meta(19, "1");
    assert_eq!(accepted(&f).0.submitted, 3);
}
