use super::*;
use gge_ipc::diagnostics::{
    AdapterClass, Backend, FeatureLevel, RuntimeReport, RuntimeUnavailable, export_json,
};
use gge_profiler::Sample;

const FIRST: Pass = Pass {
    effect: EffectId::G01,
    ordinal: 0,
};
const SECOND: Pass = Pass {
    effect: EffectId::G02,
    ordinal: 2,
};
fn ledger(passes: &[Pass], slots: usize, rows: usize) -> Ledger {
    Ledger::new(NonZeroU64::MIN, passes, slots, rows).unwrap()
}
fn adapter() -> AdapterInfo {
    AdapterInfo::new(
        Backend::Warp,
        true,
        FeatureLevel::L11_0,
        AdapterClass::NotReported,
    )
    .unwrap()
}
fn rows(value: &Ledger, timed_out: bool) -> Vec<serde_json::Value> {
    let report = value.snapshot(adapter(), timed_out).unwrap();
    let bytes = export_json(
        &RuntimeReport::unavailable(RuntimeUnavailable::NotRead),
        &report,
        None,
    )
    .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    json["lab"]["observation"]["raw_samples"]
        .as_array()
        .unwrap()
        .clone()
}
fn sample(frame: u64) -> Poll {
    Poll::Ready(Sample {
        frame,
        start_tick: 10,
        end_tick: 15,
        frequency_hz: 1_000_000,
    })
}
fn queue(value: &mut Ledger, ticket: FrameTicket, pass: Pass) {
    let admission = value.admit(ticket, pass).unwrap();
    value
        .record(ticket, admission, RecordStatus::Queued, false)
        .unwrap();
}

#[test]
fn setup_admission_and_epoch_are_exact_bounded_no_forget_bypass() {
    for passes in [
        &[][..],
        &[FIRST, FIRST],
        &[Pass {
            effect: EffectId::G01,
            ordinal: 16,
        }],
    ] {
        assert!(matches!(
            Ledger::new(NonZeroU64::MIN, passes, 1, 1),
            Err(Error::InvalidSetup)
        ));
    }
    for (slots, rows) in [(0, 1), (17, 1), (1, 0), (1, MAX_RAW_SAMPLES + 1)] {
        assert!(matches!(
            Ledger::new(NonZeroU64::MIN, &[FIRST, SECOND], slots, rows),
            Err(Error::InvalidSetup)
        ));
    }
    let mut old = ledger(&[FIRST], 1, 2);
    let owner = old.begin(0).unwrap();
    assert_eq!(owner.frame(), 0);
    // Losing the copyable ticket cannot clear independent outstanding state.
    assert_eq!(old.begin(1), Err(Error::ActiveFrame));
    assert!(matches!(
        old.snapshot(adapter(), false),
        Err(Error::ActiveFrame)
    ));
    let mut new = ledger(&[FIRST], 1, 2);
    let current = new.begin(0).unwrap();
    assert_ne!(owner, current);
    assert_eq!(new.admit(owner, FIRST), Err(Error::ForeignOrStaleTicket));
    assert_eq!(new.admit(current, SECOND), Err(Error::UnknownPass));
    let admission = new.admit(current, FIRST).unwrap();
    assert_eq!(new.admit(current, FIRST), Err(Error::DuplicatePass));
    new.record(
        current,
        admission,
        RecordStatus::Skipped(SkipReason::EffectDisabled),
        false,
    )
    .unwrap();
    assert_eq!(
        new.record(current, admission, RecordStatus::Queued, false),
        Err(Error::Correlation)
    );
    new.can_submit(current).unwrap();
    new.finish(current, true).unwrap();
    assert_eq!(new.finish(current, true), Err(Error::ForeignOrStaleTicket));
    assert_eq!(new.begin(0), Err(Error::StaleFrame));
    assert_eq!(new.total_pending(), 0);
}

#[test]
fn exact_frame_ack_and_fifo_per_lane_sort_without_cross_adoption() {
    let mut value = ledger(&[SECOND, FIRST], 2, 8);
    let f0 = value.begin(0).unwrap();
    queue(&mut value, f0, SECOND);
    queue(&mut value, f0, FIRST);
    assert_eq!(
        value.poll(0, Poll::Pending { frame: 0 }),
        Err(Error::ActiveFrame)
    );
    value.finish(f0, true).unwrap();
    let f1 = value.begin(1).unwrap();
    queue(&mut value, f1, FIRST);
    value.finish(f1, false).unwrap();
    assert_eq!(value.total_pending(), 3);
    assert_eq!(value.poll(1, sample(1)), Err(Error::Correlation));
    assert_eq!(value.poll(1, Poll::Pending { frame: 0 }), Ok(None));
    assert_eq!(value.poll(1, sample(0)), Ok(None));
    assert_eq!(value.poll(1, sample(1)), Ok(None));
    assert_eq!(value.poll(0, sample(0)), Ok(None));
    assert_eq!(value.poll(0, Poll::Empty), Ok(None));
    let samples = rows(&value, false);
    assert_eq!(samples.len(), 3);
    assert_eq!(samples[0]["effect"], "G01");
    assert_eq!(samples[0]["outcome"]["elapsed_ns"], "5000");
    assert_eq!(samples[1]["frame_index"], "1");
    assert_eq!(samples[1]["outcome"]["reason"], "submission_unavailable");
    assert!(samples[1]["outcome"].get("elapsed_ns").is_none());
    assert_eq!(samples[2]["effect"], "G02");
    assert_eq!(samples[2]["pass_index"], 2);
}

#[test]
fn full_rows_do_not_evict_pending_and_timeout_has_no_numeric_claim() {
    let mut value = ledger(&[FIRST], 1, 1);
    let first = value.begin(0).unwrap();
    queue(&mut value, first, FIRST);
    value.finish(first, true).unwrap();
    let next = value.begin(1).unwrap();
    let admission = value.admit(next, FIRST).unwrap();
    assert_eq!(admission.row, None);
    assert_eq!(value.admit(next, FIRST), Err(Error::DuplicatePass));
    value
        .record(next, admission, RecordStatus::ReportFull, false)
        .unwrap();
    value.finish(next, true).unwrap();
    assert_eq!(value.total_pending(), 1);
    assert_eq!(rows(&value, false)[0]["outcome"]["status"], "pending");
    assert_eq!(
        rows(&value, true)[0]["outcome"]["reason"],
        "unresolved_teardown_timeout"
    );
    assert_eq!(value.poll(0, sample(0)), Ok(None));
    assert_eq!(rows(&value, false).len(), 1);
    assert_eq!(rows(&value, false)[0]["outcome"]["elapsed_ns"], "5000");
}

#[test]
fn native_failure_quarantines_only_exact_lane_and_invalid_data_never_serializes() {
    let mut value = ledger(&[FIRST, SECOND], 2, 8);
    for f in 0..2 {
        let ticket = value.begin(f).unwrap();
        queue(&mut value, ticket, FIRST);
        queue(&mut value, ticket, SECOND);
        value.finish(ticket, true).unwrap();
    }
    let reason = QueryUnavailable::AbandonedNativeQueryFailure { hresult: -5 };
    assert_eq!(
        value.poll(
            0,
            Poll::Unavailable {
                hresult: -5,
                abandoned: 2
            }
        ),
        Ok(Some(reason))
    );
    assert_eq!(value.pending_count(0), 0);
    assert_eq!(value.pending_count(1), 2);
    assert_eq!(
        value.poll(
            1,
            Poll::Ready(Sample {
                frame: 0,
                start_tick: 10,
                end_tick: 1,
                frequency_hz: 0
            })
        ),
        Err(Error::Correlation)
    );
    value.fail_lane(1, QueryUnavailable::SubmissionUnavailable);
    let samples = rows(&value, false);
    assert_eq!(samples[0]["outcome"]["hresult"], -5);
    assert_eq!(
        samples[1]["outcome"]["reason"],
        "abandoned_native_query_failure"
    );
    assert_eq!(samples[2]["outcome"]["reason"], "submission_unavailable");
    for sample in samples {
        assert!(sample["outcome"].get("elapsed_ns").is_none());
    }

    let mut invalid = ledger(&[FIRST], 1, 2);
    let ticket = invalid.begin(3).unwrap();
    queue(&mut invalid, ticket, FIRST);
    invalid.finish(ticket, true).unwrap();
    assert_eq!(
        invalid.poll(
            0,
            Poll::Unavailable {
                hresult: 9,
                abandoned: 1
            }
        ),
        Ok(Some(QueryUnavailable::SubmissionUnavailable))
    );
    let sample = &rows(&invalid, false)[0];
    assert!(sample["outcome"].get("hresult").is_none());
}

#[test]
fn callback_failure_discards_and_init_unavailability_is_typed() {
    let mut value = ledger(&[FIRST], 1, 3);
    let failed = value.begin(0).unwrap();
    let admission = value.admit(failed, FIRST).unwrap();
    value
        .record(failed, admission, RecordStatus::Queued, true)
        .unwrap();
    assert_eq!(value.can_submit(failed), Err(Error::FailedFrame));
    assert_eq!(value.finish(failed, true), Err(Error::FailedFrame));
    assert_eq!(
        value.poll(
            0,
            Poll::Discarded {
                frame: 0,
                reason: Discard::PassFailed
            }
        ),
        Ok(None)
    );

    let next = value.begin(1).unwrap();
    let admission = value.admit(next, FIRST).unwrap();
    let reason = QueryUnavailable::InitMissingQuery;
    value
        .record(next, admission, RecordStatus::Unavailable(reason), false)
        .unwrap();
    value.finish(next, true).unwrap();
    let samples = rows(&value, false);
    assert_eq!(samples[0]["outcome"]["reason"], "pass_failed");
    assert_eq!(samples[1]["outcome"]["reason"], "init_missing_query");
}

#[test]
fn every_configured_lane_must_settle_before_ack_even_if_report_full() {
    let mut value = ledger(&[FIRST, SECOND], 1, 3);

    // One genuinely queued lane is not an authoritative whole frame schedule.
    let omitted = value.begin(10).unwrap();
    queue(&mut value, omitted, FIRST);
    assert_eq!(value.can_submit(omitted), Err(Error::IncompleteFrame));
    assert_eq!(value.finish(omitted, true), Err(Error::IncompleteFrame));
    assert_eq!(value.poll(0, sample(10)), Ok(None));
    let samples = rows(&value, false);
    assert_eq!(samples[0]["outcome"]["reason"], "submission_unavailable");
    assert!(samples[0]["outcome"].get("elapsed_ns").is_none());

    // Seeing both lanes without actually settling the second is also incomplete.
    let forgotten = value.begin(11).unwrap();
    let first = value.admit(forgotten, FIRST).unwrap();
    value
        .record(
            forgotten,
            first,
            RecordStatus::Skipped(SkipReason::NoDispatch),
            false,
        )
        .unwrap();
    let second = value.admit(forgotten, SECOND).unwrap();
    assert!(second.row.is_some());
    assert_eq!(value.can_submit(forgotten), Err(Error::IncompleteFrame));
    assert_eq!(
        value.record(
            forgotten,
            Admission {
                lane: second.lane,
                row: None
            },
            RecordStatus::ReportFull,
            false
        ),
        Err(Error::Correlation)
    );
    assert_eq!(value.finish(forgotten, true), Err(Error::IncompleteFrame));
    assert_eq!(value.total_pending(), 0);

    // All report rows have been consumed; still require an explicit outcome
    // for both lanes before submitting the real frame, without retaining rows.
    let full = value.begin(12).unwrap();
    let first = value.admit(full, FIRST).unwrap();
    let second = value.admit(full, SECOND).unwrap();
    assert!(first.row.is_none() && second.row.is_none());
    value
        .record(full, first, RecordStatus::ReportFull, false)
        .unwrap();
    assert_eq!(value.can_submit(full), Err(Error::IncompleteFrame));
    value
        .record(full, second, RecordStatus::ReportFull, false)
        .unwrap();
    value.can_submit(full).unwrap();
    value.finish(full, true).unwrap();
    assert_eq!(rows(&value, false).len(), 3);
}
