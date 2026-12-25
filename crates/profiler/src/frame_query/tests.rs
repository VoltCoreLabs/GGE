use super::*;
fn n(v: u64) -> NonZeroU64 {
    NonZeroU64::new(v).unwrap()
}
fn p(effect: u8, ordinal: u8) -> PassKey {
    PassKey::new(effect, ordinal).unwrap()
}
fn plan() -> Plan {
    Plan::new(&[p(1, 0), p(3, 1), p(11, 15)]).unwrap()
}
fn schedule() -> Schedule {
    plan()
        .schedule(&[
            Lane::Active,
            Lane::Skipped(Skip::InputUnavailable),
            Lane::Active,
        ])
        .unwrap()
}
fn markers() -> Markers {
    let mut lanes = [None; MAX_PASSES];
    lanes[0] = Some([10, 14]);
    lanes[2] = Some([19, 19]);
    Markers {
        clock_hz: 3,
        disjoint: false,
        aggregate: [8, 22],
        lanes,
    }
}
#[test]
fn exact_closed_plan_unique_bounded_and_schedule_preserves_order() {
    for (e, i) in [(0, 0), (12, 0), (1, 16), (255, 255)] {
        assert_eq!(PassKey::new(e, i), None)
    }
    assert_eq!(Plan::new(&[]), Err(PlanError::Empty));
    assert_eq!(
        Plan::new(&[p(1, 0); MAX_PASSES + 1]),
        Err(PlanError::TooMany)
    );
    assert_eq!(Plan::new(&[p(1, 0), p(1, 0)]), Err(PlanError::Duplicate));
    let plan = plan();
    assert_eq!(plan.len(), 3);
    assert!(!plan.is_empty());
    assert_eq!(
        plan.keys()
            .map(|k| (k.effect(), k.ordinal()))
            .collect::<Vec<_>>(),
        [(1, 0), (3, 1), (11, 15)]
    );
    assert_eq!(
        plan.schedule(&[Lane::Active]),
        Err(PlanError::ScheduleCount)
    );
    let s = schedule();
    assert_eq!(s.plan(), plan);
    assert_eq!(s.active_count(), 2);
    assert_eq!(s.next_active(0), Some(0));
    assert_eq!(s.next_active(1), Some(2));
    assert_eq!(s.next_active(3), None);
    let none = plan.schedule(&[Lane::Skipped(Skip::Disabled); 3]).unwrap();
    assert_eq!(none.active_count(), 0);
}
#[test]
fn same_clock_aggregate_contains_ordered_passes_without_summing_and_zero_valid() {
    let r = classify(
        FrameOwner(n(5)),
        n(91),
        schedule(),
        FrameStatus::Complete,
        markers(),
    );
    let Aggregate::Interval(a) = r.aggregate() else {
        panic!()
    };
    assert_eq!(r.owner(), FrameOwner(n(5)));
    let rows = r.passes().collect::<Vec<_>>();
    let PassTiming::Interval(x) = rows[0].timing else {
        panic!()
    };
    let PassTiming::Interval(y) = rows[2].timing else {
        panic!()
    };
    assert_eq!((a.frame, x.frame, y.frame), (91, 91, 91));
    assert_eq!((a.frequency_hz, x.frequency_hz, y.frequency_hz), (3, 3, 3));
    assert_eq!(
        (
            a.start_tick,
            a.end_tick,
            x.start_tick,
            x.end_tick,
            y.start_tick,
            y.end_tick
        ),
        (8, 22, 10, 14, 19, 19)
    );
    assert_eq!(a.elapsed_ns(), Some(4_666_666_666));
    assert_eq!(x.elapsed_ns(), Some(1_333_333_333));
    assert_eq!(y.elapsed_ns(), Some(0));
    assert_ne!(
        a.elapsed_ns(),
        Some(x.elapsed_ns().unwrap() + y.elapsed_ns().unwrap())
    );
    assert_eq!(
        rows[1],
        PassReceipt {
            key: p(3, 1),
            timing: PassTiming::Skipped(Skip::InputUnavailable)
        }
    );
    let mut high = markers();
    high.aggregate = [0, u64::MAX];
    high.lanes[0] = Some([0, u64::MAX - 1]);
    high.lanes[2] = Some([u64::MAX - 1, u64::MAX]);
    high.clock_hz = 1;
    let Aggregate::Interval(a) = classify(
        FrameOwner(n(5)),
        n(u64::MAX),
        schedule(),
        FrameStatus::Complete,
        high,
    )
    .aggregate() else {
        panic!()
    };
    assert_eq!(a.elapsed_ns(), Some(u128::from(u64::MAX) * 1_000_000_000));
}
fn reject(m: Markers, status: FrameStatus, reason: Reject) {
    let r = classify(FrameOwner(n(5)), n(1), schedule(), status, m);
    assert_eq!(r.aggregate(), Aggregate::Discarded(reason));
    assert_eq!(r.owner(), FrameOwner(n(5)));
    let rows = r.passes().collect::<Vec<_>>();
    assert_eq!(rows[0].timing, PassTiming::Discarded(reason));
    assert_eq!(rows[2].timing, PassTiming::Discarded(reason));
    assert_eq!(rows[1].timing, PassTiming::Skipped(Skip::InputUnavailable));
}
#[test]
fn invalid_calibration_missing_reversed_overlap_outside_no_partial_numeric() {
    reject(
        Markers {
            disjoint: true,
            ..markers()
        },
        FrameStatus::Complete,
        Reject::ClockDisjoint,
    );
    reject(
        Markers {
            clock_hz: 0,
            ..markers()
        },
        FrameStatus::Complete,
        Reject::ZeroFrequency,
    );
    reject(
        Markers {
            aggregate: [22, 8],
            ..markers()
        },
        FrameStatus::Complete,
        Reject::ReversedAggregate,
    );
    for (lane, value, reason) in [
        (0, None, Reject::MissingOrUnexpectedMarker),
        (1, Some([15, 16]), Reject::MissingOrUnexpectedMarker),
        (3, Some([15, 16]), Reject::MissingOrUnexpectedMarker),
        (0, Some([7, 14]), Reject::MarkerOrderOrContainment),
        (0, Some([12, 11]), Reject::MarkerOrderOrContainment),
        (2, Some([12, 19]), Reject::MarkerOrderOrContainment),
        (2, Some([19, 23]), Reject::MarkerOrderOrContainment),
    ] {
        let mut m = markers();
        m.lanes[lane] = value;
        reject(m, FrameStatus::Complete, reason);
    }
    for status in [
        FrameStatus::CallbackFailed,
        FrameStatus::CallbackUnwound,
        FrameStatus::PassFailed,
        FrameStatus::PassUnwound,
        FrameStatus::WrongOrder,
        FrameStatus::Incomplete,
        FrameStatus::DeviceLost(-1),
        FrameStatus::NoDispatch,
    ] {
        reject(markers(), status, Reject::Frame(status));
    }
}
