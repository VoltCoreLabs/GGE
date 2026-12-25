//! Synthetic contract tests only; no native HRESULT or timing is measured here.
use super::*;
fn call(t: &mut Trace, start: u128, end: u128, hr: i32) -> Outcome {
    let ticket = t.reserve_present(t.extent).unwrap();
    t.complete_present(ticket, Some(start), Some(end), hr)
        .unwrap()
}
fn present(t: &Trace, index: usize) -> PresentRow {
    let Event::Present(p) = t.rows[index].event else {
        panic!("not Present row")
    };
    p
}
fn meta(planned_calls: u32) -> Metadata {
    Metadata {
        driver: Driver::Warp,
        software: true,
        feature_level: "11_0",
        vendor: 5140,
        device: 140,
        planned_calls,
    }
}
#[test]
fn exact_adjacent_accepted_calls_only_and_actual_gap_boundaries_model() {
    let mut t = Trace::new(FIRST).unwrap();
    assert_eq!(call(&mut t, 10, 12, 0), Outcome::Accepted);
    assert_eq!(present(&t, 0).adjacent, None);
    assert_eq!(call(&mut t, 20, 23, 0), Outcome::Accepted);
    assert_eq!(present(&t, 1).duration, Some(3));
    assert_eq!(present(&t, 1).adjacent, Some(10));
    assert_eq!(call(&mut t, 30, 31, OCCLUDED), Outcome::Occluded);
    assert_eq!(present(&t, 2).adjacent, None);
    call(&mut t, 40, 41, 0);
    assert_eq!(present(&t, 3).adjacent, None);
    call(&mut t, 50, 51, 0);
    assert_eq!(present(&t, 4).adjacent, Some(10));
    t.observe_resize(FIRST, Some(FIRST), 0).unwrap();
    assert_eq!((t.rows[5].before, t.rows[5].after), (1, 2));
    call(&mut t, 60, 61, 0);
    assert_eq!(present(&t, 6).adjacent, None);
    t.suspend_zero(FIRST).unwrap();
    assert!(t.reserve_present(t.extent).is_err());
    t.observe_resize(SECOND, Some(SECOND), 0).unwrap();
    assert_eq!((t.rows[8].before, t.rows[8].after), (2, 3));
    call(&mut t, 70, 71, 0);
    assert_eq!(present(&t, 9).adjacent, None);
    call(&mut t, 80, 81, -2005270523);
    assert_eq!(t.stop(), Some(Stop::NativePresentFailure));
    assert_eq!(present(&t, 10).hr, -2005270523);
    assert_eq!(present(&t, 10).adjacent, None);
    assert!(t.reserve_present(t.extent).is_err());
    let mut out = Vec::new();
    t.write_csv(&mut out, meta(PLANNED), 8).unwrap();
    let text = String::from_utf8(out).unwrap();
    let mut lines = text.lines();
    let header = lines.next().unwrap().split(',').collect::<Vec<_>>();
    let rows = lines
        .map(|line| line.split(',').collect::<Vec<_>>())
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 11);
    assert!(rows.iter().all(|row| row.len() == header.len()));
    let field = |i: usize, key: &str| rows[i][header.iter().position(|&x| x == key).unwrap()];
    assert_eq!(field(2, "present_outcome"), "occluded");
    assert_eq!(field(2, "dxgi_hresult"), OCCLUDED.to_string());
    assert_eq!(field(2, "adjacent_accepted_call_start_interval_ns"), "");
    assert_eq!(field(5, "event_kind"), "resize_completed");
    assert_eq!(field(5, "present_start_ns"), "");
    assert_eq!(field(7, "event_kind"), "suspend_zero");
    assert_eq!(field(7, "observed_client_width"), "0");
    assert_eq!(field(7, "dxgi_hresult"), "");
    assert_eq!(field(10, "run_stop"), "present_failed");
    assert_eq!(field(10, "cpu_present_call_ns"), "1");
}
#[test]
fn clock_failure_retains_actual_hresult_but_no_numeric_duration_and_tickets_cannot_replay() {
    let mut a = Trace::new(FIRST).unwrap();
    let mut b = Trace::new(FIRST).unwrap();
    let x = a.reserve_present(FIRST).unwrap();
    let y = b.reserve_present(FIRST).unwrap();
    assert!(a.reserve_present(FIRST).is_err());
    assert!(a.complete_present(y, Some(1), Some(2), 0).is_err());
    assert_eq!(a.attempts(), 0);
    assert!(a.observe_resize(SECOND, Some(SECOND), 0).is_err());
    assert!(a.write_csv(&mut Vec::new(), meta(1), 0).is_err());
    assert_eq!(
        a.complete_present(x, Some(100), Some(99), 0).unwrap(),
        Outcome::Accepted
    );
    assert_eq!(a.stop(), Some(Stop::ClockInvalid));
    let row = present(&a, 0);
    assert_eq!(
        (
            row.hr,
            row.start,
            row.end,
            row.duration,
            row.adjacent,
            row.clock_valid
        ),
        (0, Some(100), Some(99), None, None, false)
    );
    assert!(a.complete_present(x, Some(100), Some(101), 0).is_err());
    assert!(a.reserve_present(FIRST).is_err());
    let mut out = Vec::new();
    a.write_csv(&mut out, meta(1), 1).unwrap();
    assert!(
        String::from_utf8(out)
            .unwrap()
            .contains(",100,99,,0,accepted_s_ok,false,")
    );
    b.complete_present(y, None, Some(10), -7).unwrap();
    assert_eq!(present(&b, 0).hr, -7);
    assert_eq!(b.stop(), Some(Stop::ClockInvalid));
    let mut t = Trace::new(FIRST).unwrap();
    call(&mut t, 10, 20, 0);
    call(&mut t, 19, 21, 0);
    assert_eq!(t.stop(), Some(Stop::ClockInvalid));
    assert_eq!(present(&t, 1).duration, None);
    assert_eq!(present(&t, 1).adjacent, None);
}
#[test]
fn nonaccepted_native_status_resize_mismatch_and_capacity_never_mint_epoch() {
    assert_eq!(Driver::parse([OsString::from("--warp")]), Ok(Driver::Warp));
    assert_eq!(
        Driver::parse([OsString::from("--hardware")]),
        Ok(Driver::Hardware)
    );
    assert!(Driver::parse([]).is_err());
    assert!(Driver::parse([OsString::from("--warp"), OsString::from("--hardware")]).is_err());
    assert!(Trace::new([0, 5]).is_err());
    let mut t = Trace::new(FIRST).unwrap();
    assert_eq!(call(&mut t, 1, 1, 9), Outcome::Unexpected);
    assert_eq!(t.stop(), Some(Stop::UnexpectedPresentStatus));
    assert_eq!(present(&t, 0).duration, Some(0));
    assert_eq!(present(&t, 0).adjacent, None);
    for (hr, obs, expected) in [
        (-11, Some(FIRST), Stop::ResizeFailure),
        (7, Some(SECOND), Stop::ResizeUnexpected),
        (0, Some(FIRST), Stop::ResizeMismatch),
        (0, None, Stop::ResizeMismatch),
    ] {
        let mut t = Trace::new(FIRST).unwrap();
        t.observe_resize(SECOND, obs, hr).unwrap();
        assert_eq!(t.stop(), Some(expected));
        assert_eq!((t.rows[0].before, t.rows[0].after), (1, 1));
        assert_eq!(t.reserve_present(t.extent), Err("trace stopped"));
        let mut out = Vec::new();
        t.write_csv(&mut out, meta(1), 0).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("resize_refused"));
    }
    let mut t = Trace::new(FIRST).unwrap();
    for i in 0..MAX_EVENTS {
        call(&mut t, i as u128 * 2, i as u128 * 2 + 1, 0);
    }
    assert!(t.reserve_present(t.extent).is_err());
    t.abort(Stop::Complete);
    assert!(
        t.write_csv(&mut Vec::new(), meta(MAX_EVENTS as u32), MAX_EVENTS as u32)
            .is_ok()
    );
    assert!(
        t.write_csv(&mut Vec::new(), meta(PLANNED), MAX_EVENTS as u32)
            .is_err()
    );
    assert!(
        t.write_csv(
            &mut Vec::new(),
            Metadata {
                software: false,
                ..meta(MAX_EVENTS as u32)
            },
            MAX_EVENTS as u32
        )
        .is_err()
    );
    for stop in [
        Stop::PreparationFailed,
        Stop::HealthFailed,
        Stop::Deadline,
        Stop::Integrity,
    ] {
        let mut t = Trace::new(FIRST).unwrap();
        t.abort(stop);
        assert_eq!(t.stop(), Some(stop));
        assert!(t.reserve_present(t.extent).is_err());
    }
}

#[test]
fn preadmission_and_preparation_failure_never_invent_native_attempt() {
    let mut trace = Trace::new(FIRST).unwrap();
    assert!(trace.reserve_present(SECOND).is_err());
    assert!(trace.admit_resize(SECOND, FIRST).is_err());
    assert!(trace.admit_suspend_zero(SECOND).is_err());
    assert_eq!(trace.attempts(), 0);
    let ticket = trace.reserve_present(FIRST).unwrap();
    let mut foreign = Trace::new(FIRST).unwrap();
    let foreign_ticket = foreign.reserve_present(FIRST).unwrap();
    assert!(trace.cancel_before_call(foreign_ticket).is_err());
    assert!(trace.admit_resize(FIRST, SECOND).is_err());
    trace.cancel_before_call(ticket).unwrap();
    assert_eq!(trace.stop(), Some(Stop::PreparationFailed));
    assert_eq!(trace.attempts(), 0);
    assert!(trace.rows.is_empty());
    assert!(trace.reserve_present(FIRST).is_err());
    assert!(trace.admit_resize(FIRST, SECOND).is_err());
    let mut out = Vec::new();
    trace.write_csv(&mut out, meta(PLANNED), 0).unwrap();
    assert_eq!(String::from_utf8(out).unwrap().lines().count(), 1);
}
