#![cfg(all(windows, target_arch = "x86_64"))]
mod support;

use gge_profiler::{
    Discard, Poll, Submission,
    d3d11::{InitError, MAX_SLOTS, TimestampRing},
};
use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
};
use support::{Fixture, clears, drain};

#[test]
fn actual_warp_full_old_duplicates_pass_errors_and_unwind() {
    let f = Fixture::new(true).unwrap();
    // SAFETY: our independent WARP context is private to this test.
    let mut ring = unsafe { TimestampRing::new(&f.ctx, 2) }.unwrap();
    assert_eq!(ring.poll_oldest(), Poll::Empty);
    let called = Cell::new(0);
    let render = |ctx: &_| {
        called.set(called.get() + 1);
        clears(ctx, &f.target, 4);
        Ok::<_, u8>(17)
    };
    assert_eq!(ring.record(3, render), (Ok(17), Submission::Recorded));
    assert_eq!(
        ring.record(3, render),
        (Ok(17), Submission::SkippedDuplicateOrOlder)
    );
    assert_eq!(
        ring.record(2, render),
        (Ok(17), Submission::SkippedDuplicateOrOlder)
    );
    assert_eq!(
        ring.record(4, |c| {
            clears(c, &f.target, 41);
            Err::<u8, _>(23)
        }),
        (Err(23), Submission::Recorded)
    );
    assert_eq!(ring.record(5, render), (Ok(17), Submission::SkippedFull));
    assert_eq!(called.get(), 4);
    let (observed, _) = drain(&f.ctx, &mut ring).unwrap();
    assert!(
        matches!(observed[0],Poll::Ready(s) if s.frame==3 && s.elapsed_ns().is_some())
            || matches!(
                observed[0],
                Poll::Discarded {
                    frame: 3,
                    reason: Discard::ClockDisjoint
                }
            )
    );
    assert_eq!(
        observed[1],
        Poll::Discarded {
            frame: 4,
            reason: Discard::PassFailed
        }
    );

    let panic = catch_unwind(AssertUnwindSafe(|| {
        let _unexpected_return = ring.record(6, |c| -> Result<(), ()> {
            clears(c, &f.target, 6);
            panic!("intentional profile fixture unwind")
        });
    }));
    assert!(panic.is_err());
    assert_eq!(ring.record(7, render), (Ok(17), Submission::Recorded));
    let (second, _) = drain(&f.ctx, &mut ring).unwrap();
    assert_eq!(
        second[0],
        Poll::Discarded {
            frame: 6,
            reason: Discard::PassUnwound
        }
    );
    assert!(
        matches!(second[1],Poll::Ready(s) if s.frame==7)
            || matches!(
                second[1],
                Poll::Discarded {
                    frame: 7,
                    reason: Discard::ClockDisjoint
                }
            )
    );
}

#[test]
fn actual_device_rejects_bad_capacity_and_a_deferred_context() {
    let f = Fixture::new(true).unwrap();
    for n in [0, MAX_SLOTS + 1] {
        assert!(matches!(
            unsafe { TimestampRing::new(&f.ctx, n) },
            Err(InitError::SlotCountOutOfRange)
        ));
    }
    let mut deferred = None;
    unsafe { f.device.CreateDeferredContext(0, Some(&mut deferred)) }.unwrap();
    let deferred = deferred.unwrap();
    assert!(matches!(
        unsafe { TimestampRing::new(&deferred, 1) },
        Err(InitError::NotAnImmediateContext)
    ));
}
