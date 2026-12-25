use super::*;

// Independently validate the exact actual production writer bytes, without
// changing any timed native operation or the raw receipt. Import structure
// validation is not authentication of physical/game measurements.
#[path = "../owned_benchmark_analyze/receipt.rs"]
mod imported_audit;

fn assert_actual_csv_import(bytes: &[u8], raw_valid_pairs: usize, delta_pairs: usize) {
    let mut worksheet = Vec::new();
    let summary = imported_audit::analyze(bytes, &mut worksheet)
        .expect("independent analyzer must accept the genuine native writer bytes");
    assert_eq!(
        summary,
        imported_audit::Summary {
            pairs: 4,
            submitted: 8,
            raw_valid_pairs,
            delta_pairs
        }
    );
    let text = String::from_utf8(worksheet).unwrap();
    assert_eq!(text.lines().count(), 5);
    let mut lines = text.lines();
    let cols = lines.next().unwrap().split(',').collect::<Vec<_>>();
    let trust = cols.iter().position(|&s| s == "source_trust").unwrap();
    let delta = cols
        .iter()
        .position(|&s| s == "reference_minus_off_gpu_ns")
        .unwrap();
    let status = cols
        .iter()
        .position(|&s| s == "pair_qualification")
        .unwrap();
    let mut numerics = 0;
    for row in lines {
        let fields = row.split(',').collect::<Vec<_>>();
        assert_eq!(fields.len(), cols.len());
        assert_eq!(fields[trust], "imported_unverified");
        if !fields[delta].is_empty() {
            assert_eq!(fields[status], "software_lab_arithmetic");
            assert!(fields[delta].parse::<i128>().is_ok());
            numerics += 1;
        } else if delta_pairs == 0 {
            assert_eq!(fields[status], "diagnostic_drain_only");
        }
    }
    assert_eq!(numerics, delta_pairs);
}

#[test]
fn actual_warp_matched_submission_native_pixels_and_raw_receipts() {
    let config =
        Config::parse(["--warp", "--pairs", "4", "--extent", "320x180"].map(str::to_owned))
            .unwrap();
    // Deliberately hold a two-slot native ring until after the whole measured
    // schedule. First balanced pair gets real intervals; six still submit actual
    // work but cannot claim timings. No synthetic ring or calibrated fallback.
    let run = collect(config, 2, false).expect("actual WARP owner workload");
    assert!(
        run.successful(),
        "stop={}, matched={}, post_pixels={}",
        run.stop,
        run.report.matched_pairs(),
        run.post_pixels_verified
    );
    assert!(run.meta.software);
    assert_eq!(run.report.matched_pairs(), 1);
    assert!(run.post_pixels_verified);
    let mut bytes = Vec::new();
    run.csv(&mut bytes).unwrap();
    assert_actual_csv_import(&bytes, run.report.matched_pairs(), 0);
    let text = String::from_utf8(bytes).unwrap();
    let mut lines = text.lines();
    let headers = lines.next().unwrap().split(',').collect::<Vec<_>>();
    let rows = lines
        .map(|line| line.split(',').collect::<Vec<_>>())
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 8);
    let field =
        |row: usize, name: &str| rows[row][headers.iter().position(|&h| h == name).unwrap()];
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row.len(), headers.len());
        assert_eq!(field(i, "frame").parse::<usize>().unwrap(), i + 1);
        assert_eq!(field(i, "pair").parse::<usize>().unwrap(), i / 2);
        assert_eq!(field(i, "order").parse::<usize>().unwrap(), i % 2);
        assert_eq!(field(i, "submission"), "submitted");
        assert_eq!(field(i, "requested_driver"), "warp");
        assert_eq!(field(i, "observed_software"), "true");
        assert_eq!(
            field(i, "optional_draws"),
            if field(i, "mode") == "off" { "0" } else { "1" }
        );
        assert!(field(i, "cpu_submit_ns").parse::<u128>().is_ok());
        if i < 2 {
            assert_eq!(field(i, "gpu_status"), "valid");
            let start = field(i, "gpu_start_tick").parse::<u64>().unwrap();
            let end = field(i, "gpu_end_tick").parse::<u64>().unwrap();
            let hz = field(i, "gpu_frequency_hz").parse::<u64>().unwrap();
            assert!(hz > 0 && end >= start);
            assert_eq!(
                field(i, "gpu_ns").parse::<u128>().unwrap(),
                u128::from(end - start) * 1_000_000_000 / u128::from(hz)
            );
        } else {
            assert_eq!(field(i, "gpu_status"), "ring_full");
            for name in [
                "gpu_start_tick",
                "gpu_end_tick",
                "gpu_frequency_hz",
                "gpu_ns",
            ] {
                assert_eq!(field(i, name), "");
            }
        }
        assert_eq!(field(i, "post_pixels_verified"), "true");
        assert_eq!(field(i, "requested_query_slots"), "2");
        assert_eq!(field(i, "poll_after_each_submission"), "false");
        assert_eq!(field(i, "paired_valid_gpu"), "1");
    }
    for pair in 0..4 {
        for name in ["background_rgba_hex", "patch_x", "patch_y"] {
            assert_eq!(field(pair * 2, name), field(pair * 2 + 1, name));
        }
        assert_ne!(field(pair * 2, "mode"), field(pair * 2 + 1, "mode"));
    }
    // Preserve actual native raw rows in CI output; no computed FPS or speedup.
    // Bypass libtest's success-output capture. The stdout lock serializes the
    // entire raw receipt against the other native example test.
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(text.as_bytes()).unwrap();
    stdout.flush().unwrap();
}

#[test]
fn actual_warp_regular_polling_entry_collects_real_matched_pairs() {
    let config = Config::parse(["--warp", "--pairs", "4"].map(str::to_owned)).unwrap();
    let run = collect(config, RING_CAPACITY, true).expect("actual regular WARP owner workload");
    assert!(
        run.successful(),
        "stop={}, matched={}, post_pixels={}",
        run.stop,
        run.report.matched_pairs(),
        run.post_pixels_verified
    );
    assert!(run.report.submissions_complete());
    let mut bytes = Vec::new();
    run.csv(&mut bytes).unwrap();
    assert_actual_csv_import(
        &bytes,
        run.report.matched_pairs(),
        run.report.matched_pairs(),
    );
    let text = String::from_utf8(bytes).unwrap();
    let mut lines = text.lines();
    let headers = lines.next().unwrap().split(',').collect::<Vec<_>>();
    let rows = lines
        .map(|line| line.split(',').collect::<Vec<_>>())
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 8);
    let field =
        |row: usize, name: &str| rows[row][headers.iter().position(|&h| h == name).unwrap()];
    let mut matched = 0;
    for i in 0..rows.len() {
        assert_eq!(field(i, "submission"), "submitted");
        assert_eq!(field(i, "poll_after_each_submission"), "true");
        assert_eq!(field(i, "requested_query_slots"), "8");
        if field(i, "gpu_status") == "valid" {
            let start = field(i, "gpu_start_tick").parse::<u64>().unwrap();
            let end = field(i, "gpu_end_tick").parse::<u64>().unwrap();
            let hz = field(i, "gpu_frequency_hz").parse::<u64>().unwrap();
            assert!(hz > 0 && end >= start);
            assert_eq!(
                field(i, "gpu_ns").parse::<u128>().unwrap(),
                u128::from(end - start) * 1_000_000_000 / u128::from(hz)
            );
        } else {
            for name in [
                "gpu_start_tick",
                "gpu_end_tick",
                "gpu_frequency_hz",
                "gpu_ns",
            ] {
                assert_eq!(field(i, name), "");
            }
        }
        if i % 2 == 1 && field(i - 1, "gpu_status") == "valid" && field(i, "gpu_status") == "valid"
        {
            matched += 1;
        }
    }
    assert_eq!(matched, run.report.matched_pairs());
    assert!(matched > 0);
    // Bypass libtest's success-output capture. The stdout lock serializes the
    // entire raw receipt against the other native example test.
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(text.as_bytes()).unwrap();
    stdout.flush().unwrap();
}
