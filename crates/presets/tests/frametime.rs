use gge_presets::{
    frametime::{
        Boundary, BoundaryState, CaptureState, Header, MAX_CLOCK_HZ, Metric, Mode, Outcome, Ratio,
        ReportedRun, Source, SummaryError, TraceFailure, analyze, summarize,
    },
    quality_profiles::{Digest, MAX_PRESENT_INTERVALS, MAX_ROUNDS, MAX_WINDOW_NS, MIN_WARMUP_NS},
};

fn id(n: u8) -> Digest {
    Digest::new([n; 32]).unwrap()
}
fn trace(ordinal: u32, hz: u64, ticks: &[u64]) -> (Header, Vec<Boundary>) {
    let count = ticks.len() as u64;
    let first = 999_999_999_999u64 + u64::from(ordinal) * 1_000_000_000_000;
    let sequence = 1000 + u64::from(ordinal) * 100_000;
    let clock_id = u64::from(ordinal) + 10;
    let mut time = first;
    let mut rows = vec![Boundary {
        clock_id,
        sequence,
        tick: time,
        state: BoundaryState::Presented,
    }];
    for (i, &dt) in ticks.iter().enumerate() {
        time += dt;
        rows.push(Boundary {
            clock_id,
            sequence: sequence + i as u64 + 1,
            tick: time,
            state: BoundaryState::Presented,
        });
    }
    (
        Header {
            source: Source::ReportedLegacyPresentation,
            mode: Mode::Quality,
            cohort: id(255),
            attempt_receipt: id(ordinal as u8 + 1),
            ordinal,
            capture: CaptureState::Complete,
            warmup_ns: MIN_WARMUP_NS,
            clock_id,
            clock_hz: hz,
            anchor_sequence: sequence,
            anchor_tick: first,
            final_tick: time,
            intervals: count,
        },
        rows,
    )
}
fn fail(h: Header, rows: &[Boundary], reason: TraceFailure) {
    let result = analyze(h, rows);
    assert_eq!(result.header(), &h);
    assert_eq!(result.outcome(), &Outcome::Incomplete(reason));
}
fn complete(report: &ReportedRun) -> &gge_presets::frametime::CompleteRun {
    let Outcome::Complete(run) = report.outcome() else {
        panic!("synthetic complete trace refused: {:?}", report.outcome());
    };
    run
}
fn exact(r: Ratio, n: u128, d: u128) {
    assert_eq!((r.numerator(), r.denominator()), (n, d));
}

#[test]
fn anchor_excluded_nearest_rank_tail_ceil_strict_thresholds_and_no_fps_average() {
    // 101 full intervals, exactly 120 seconds. The short threshold samples
    // are not dropped as outliers, and the two slowest include a 1.2s frame.
    let mut dts = vec![1200; 98];
    dts.extend([33, 50, 2317]);
    dts.reverse(); // raw order is not assumed sorted
    let (h, rows) = trace(0, 1000, &dts);
    let r = analyze(h, &rows);
    let metrics = complete(&r).metrics();
    use Metric::*;
    for (metric, n, d) in [
        (Intervals, 101, 1),
        (DurationNs, 120_000_000_000, 1),
        (Fps, 101, 120),
        (MedianNs, 1_200_000_000, 1),
        (P95Ns, 1_200_000_000, 1),
        (P99Ns, 1_200_000_000, 1),
        (LowOnePercentFps, 2000, 3517),
        (WorstNs, 2_317_000_000, 1),
        (Over33Ms, 100, 1),
        (Over50Ms, 99, 1),
    ] {
        exact(metrics.value(metric), n, d);
    }
    assert_eq!(metrics.slowest_count(), 2);
    assert_eq!(metrics.slowest_ticks(), 3517);
    assert_eq!(rows.len(), 102);
    assert_eq!(r.header(), &h);
}

#[test]
fn even_median_fractional_tick_nanoseconds_and_noninteger_thresholds_are_exact() {
    let (h, rows) = trace(0, 3, &[1, 2, 3, 354]);
    let r = analyze(h, &rows);
    let m = complete(&r).metrics();
    exact(m.value(Metric::MedianNs), 2_500_000_000, 3);
    exact(m.value(Metric::Fps), 1, 30);
    exact(m.value(Metric::LowOnePercentFps), 1, 118);
    exact(m.value(Metric::P95Ns), 118_000_000_000, 1);
    exact(m.value(Metric::P99Ns), 118_000_000_000, 1);
    assert_eq!(m.slowest_count(), 1);
    let (h, rows) = trace(1, 1001, &[33, 34, 50, 51, 120 * 1001 - 168]);
    let r = analyze(h, &rows);
    let m = complete(&r).metrics();
    exact(m.value(Metric::Over33Ms), 4, 1);
    exact(m.value(Metric::Over50Ms), 2, 1);
    exact(m.value(Metric::MedianNs), 50_000_000_000, 1001);
}

#[test]
fn ineligible_sources_incomplete_capture_and_missing_windows_never_yield_metrics() {
    let (h, rows) = trace(0, 1000, &[120_000]);
    for source in [
        Source::LegacyApiCallOnly,
        Source::OwnedWarp,
        Source::OwnedHardware,
        Source::Unknown,
    ] {
        fail(
            Header { source, ..h },
            &rows,
            TraceFailure::IneligibleSource(source),
        );
    }
    for capture in [
        CaptureState::Interrupted,
        CaptureState::LostEvents,
        CaptureState::Unknown,
    ] {
        fail(
            Header { capture, ..h },
            &rows,
            TraceFailure::IncompleteCapture(capture),
        );
    }
    for clock_hz in [0, MAX_CLOCK_HZ + 1, u64::MAX] {
        fail(Header { clock_hz, ..h }, &rows, TraceFailure::InvalidClock);
    }
    fail(
        Header { clock_id: 0, ..h },
        &rows,
        TraceFailure::InvalidClock,
    );
    for warmup_ns in [0, MIN_WARMUP_NS - 1, 60_000_000_001] {
        fail(
            Header { warmup_ns, ..h },
            &rows,
            TraceFailure::InvalidWarmup,
        );
    }
    for intervals in [0, MAX_PRESENT_INTERVALS + 1, u64::MAX] {
        fail(
            Header { intervals, ..h },
            &rows,
            TraceFailure::InvalidIntervalCount,
        );
    }
    fail(
        Header {
            intervals: MAX_PRESENT_INTERVALS,
            ..h
        },
        &rows,
        TraceFailure::WrongBoundaryCount,
    );
    fail(h, &[], TraceFailure::WrongBoundaryCount);
    fail(h, &rows[..1], TraceFailure::WrongBoundaryCount);
    fail(
        Header {
            anchor_tick: h.anchor_tick + 1,
            ..h
        },
        &rows,
        TraceFailure::AnchorOrEndMismatch,
    );
    fail(
        Header {
            final_tick: h.final_tick + 1,
            ..h
        },
        &rows,
        TraceFailure::AnchorOrEndMismatch,
    );
    fail(
        Header {
            anchor_sequence: u64::MAX,
            ..h
        },
        &rows,
        TraceFailure::SequenceOverflow,
    );
}

#[test]
fn foreign_clock_skipped_duplicate_ordinal_unpresented_and_nonmonotonic_rows_refuse_entire_run() {
    let (h, rows) = trace(0, 1000, &[40_000, 40_000, 40_000]);
    let mut changed = rows.clone();
    changed[1].clock_id += 1;
    fail(h, &changed, TraceFailure::WrongClock(1));
    for sequence in [rows[1].sequence - 1, rows[1].sequence + 1] {
        let mut changed = rows.clone();
        changed[1].sequence = sequence;
        fail(h, &changed, TraceFailure::NonconsecutiveSequence(1));
    }
    for state in [
        BoundaryState::Dropped,
        BoundaryState::Occluded,
        BoundaryState::Missing,
        BoundaryState::Failed,
        BoundaryState::Unknown,
    ] {
        for index in [0, 1, rows.len() - 1] {
            let mut changed = rows.clone();
            changed[index].state = state;
            fail(h, &changed, TraceFailure::UnqualifiedBoundary(index, state));
        }
    }
    for tick in [rows[0].tick, rows[0].tick - 1, rows[2].tick + 1] {
        let mut changed = rows.clone();
        changed[1].tick = tick;
        let index = if tick > rows[2].tick { 2 } else { 1 };
        fail(h, &changed, TraceFailure::NonincreasingTick(index));
    }
    complete(&analyze(h, &rows));
}

#[test]
fn exact_duration_boundaries_and_maximum_absolute_ticks_without_overflow() {
    let hz = MAX_CLOCK_HZ;
    for (ticks, reason) in [
        (119_999_999_999, TraceFailure::WindowTooShort),
        (MAX_WINDOW_NS + 1, TraceFailure::WindowTooLong),
    ] {
        let (h, rows) = trace(0, hz, &[ticks]);
        fail(h, &rows, reason);
    }
    for ticks in [120_000_000_000, MAX_WINDOW_NS] {
        let (mut h, mut rows) = trace(0, hz, &[ticks]);
        // Absolute clock/sequence can end exactly at u64::MAX without
        // rounding, saturating or subtracting across an overflow.
        rows[0].tick = u64::MAX - ticks;
        rows[1].tick = u64::MAX;
        rows[0].sequence = u64::MAX - 1;
        rows[1].sequence = u64::MAX;
        h.anchor_tick = rows[0].tick;
        h.final_tick = rows[1].tick;
        h.anchor_sequence = rows[0].sequence;
        h.warmup_ns = 60_000_000_000;
        let r = analyze(h, &rows);
        let m = complete(&r).metrics();
        exact(m.value(Metric::DurationNs), u128::from(ticks), 1);
        exact(m.value(Metric::Fps), 1, u128::from(ticks / hz));
    }
    // A frequency with a noninteger tick boundary cannot be rounded into
    // a valid 120s or 600s window.
    let hz = 999_999_937;
    for (ticks, reason) in [
        (120 * hz - 1, TraceFailure::WindowTooShort),
        (600 * hz + 1, TraceFailure::WindowTooLong),
    ] {
        let (h, rows) = trace(0, hz, &[ticks]);
        fail(h, &rows, reason);
    }
}
fn run(ordinal: u32, seconds: u64, count: usize) -> ReportedRun {
    let hz = 6000;
    let total_ticks = seconds * hz;
    assert_eq!(total_ticks % count as u64, 0);
    let (h, rows) = trace(ordinal, hz, &vec![total_ticks / count as u64; count]);
    analyze(h, &rows)
}

#[test]
fn five_independent_runs_unpooled_and_failed_attempt_preserved() {
    let (mut h, rows) = trace(2, 1000, &[120_000]);
    h.capture = CaptureState::LostEvents;
    let failed = analyze(h, &rows);
    let reports = [
        run(0, 120, 120), // 1 FPS
        run(1, 120, 240), // 2 FPS
        failed,
        run(3, 600, 900), // 1.5 FPS
        run(4, 120, 480), // 4 FPS
        run(5, 600, 300), // 0.5 FPS
    ];
    let partial = summarize(&reports[..5]).unwrap();
    assert_eq!(partial.completed(), 4);
    assert_eq!(partial.total_attempts(), 5);
    assert_eq!(partial.failures().len(), 1);
    for metric in Metric::ALL {
        assert_eq!(partial.range(metric), None);
    }
    let report = summarize(&reports).unwrap();
    assert_eq!(report.total_attempts(), 6);
    assert_eq!(report.completed(), 5);
    assert_eq!(report.mode(), Mode::Quality);
    assert_eq!(report.cohort(), id(255));
    assert_eq!(report.failures().len(), 1);
    assert_eq!(report.failures()[0].ordinal, 2);
    assert_eq!(report.failures()[0].receipt, h.attempt_receipt);
    assert_eq!(
        report.failures()[0].reason,
        TraceFailure::IncompleteCapture(CaptureState::LostEvents)
    );
    let rate = report.range(Metric::Fps).unwrap();
    exact(rate.min(), 1, 2);
    exact(rate.median(), 3, 2); // not pooled 2040 / 1560
    exact(rate.max(), 4, 1);
    let median = report.range(Metric::MedianNs).unwrap();
    exact(median.min(), 250_000_000, 1);
    exact(median.median(), 2_000_000_000, 3);
    exact(median.max(), 2_000_000_000, 1);
    let length = report.range(Metric::DurationNs).unwrap();
    exact(length.min(), 120_000_000_000, 1);
    exact(length.median(), 120_000_000_000, 1);
    exact(length.max(), 600_000_000_000, 1);
}

#[test]
fn even_run_median_independent_rational_rates_and_wide_clock_bound() {
    let mut reports = Vec::new();
    for (i, (hz, ticks)) in [
        (MAX_CLOCK_HZ, 120),
        (999_999_937, 240),
        (6000, 360),
        (48000, 480),
        (MAX_CLOCK_HZ, 600),
        (999_999_937, 720),
    ]
    .into_iter()
    .enumerate()
    {
        // Exact 120s, distribute the remainder without inventing timestamps.
        let total = 120 * hz;
        let base = total / ticks;
        let rem = total % ticks;
        let dts: Vec<_> = (0..ticks).map(|p| base + u64::from(p < rem)).collect();
        let (h, rows) = trace(i as u32, hz, &dts);
        reports.push(analyze(h, &rows));
    }
    let r = summarize(&reports).unwrap();
    let rate = r.range(Metric::Fps).unwrap();
    exact(rate.min(), 1, 1);
    exact(rate.median(), 7, 2);
    exact(rate.max(), 6, 1);
}
#[test]
fn exact_replay_cross_mode_cohort_order_and_attempt_capacity_refuse() {
    let (h, rows) = trace(0, 1000, &[120_000]);
    let r = analyze(h, &rows);
    let (mut other, other_rows) = trace(1, 1000, &[100_000, 20_000]);
    let original_other = other;
    other.attempt_receipt = h.attempt_receipt;
    assert_eq!(
        summarize(&[r.clone(), analyze(other, &other_rows)]),
        Err(SummaryError::ReusedReceipt)
    );

    let mut retagged = rows.clone();
    for b in &mut retagged {
        b.clock_id = 666;
    }
    let duplicate = analyze(
        Header {
            clock_id: 666,
            ordinal: 1,
            attempt_receipt: id(2),
            ..h
        },
        &retagged,
    );
    assert_eq!(
        complete(&r).boundary_digest(),
        complete(&duplicate).boundary_digest()
    );
    assert_eq!(
        summarize(&[r.clone(), duplicate]),
        Err(SummaryError::ReusedBoundaryTrace)
    );
    for header in [
        Header {
            mode: Mode::Enb,
            ..original_other
        },
        Header {
            cohort: id(254),
            ..original_other
        },
    ] {
        assert_eq!(
            summarize(&[r.clone(), analyze(header, &other_rows)]),
            Err(SummaryError::MixedCohort)
        );
    }
    assert_eq!(
        summarize(&[
            r.clone(),
            analyze(
                Header {
                    ordinal: 0,
                    ..original_other
                },
                &other_rows
            )
        ]),
        Err(SummaryError::NonincreasingOrdinal)
    );
    assert_eq!(summarize(&[]), Err(SummaryError::AttemptCount));
    assert_eq!(
        summarize(&vec![r; MAX_ROUNDS + 1]),
        Err(SummaryError::AttemptCount)
    );
}
