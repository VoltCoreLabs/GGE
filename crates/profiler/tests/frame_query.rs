#![cfg(all(windows, target_arch = "x86_64"))]
#[allow(
    dead_code,
    reason = "Shared native fixtures also exercise the independent original profiler"
)]
mod support;
use gge_profiler::frame_query::{
    Aggregate, FrameStatus, Lane, MAX_FRAME_SLOTS, PassKey, PassTiming, Plan, PlanError, Reject,
    Schedule, Skip,
    d3d11::{Admission, FramePoll, FrameRing, FrameScope, InitError, ScopeError},
};
use std::{
    cell::Cell,
    num::NonZeroU64,
    panic::{AssertUnwindSafe, catch_unwind},
    time::{Duration, Instant},
};
use support::{Fixture, clears};
use windows::{
    Win32::Graphics::{Direct3D11::*, Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM},
    core::Interface,
};
fn n(v: u64) -> NonZeroU64 {
    NonZeroU64::new(v).unwrap()
}
fn k(e: u8, p: u8) -> PassKey {
    PassKey::new(e, p).unwrap()
}
fn plan() -> Plan {
    Plan::new(&[k(1, 0), k(2, 0), k(3, 1)]).unwrap()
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
fn make_target(f: &Fixture) -> ID3D11RenderTargetView {
    let source: ID3D11Texture2D = unsafe { f.target.GetResource() }.unwrap().cast().unwrap();
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { source.GetDesc(&mut desc) };
    let mut t = None;
    let mut r = None;
    unsafe {
        f.device.CreateTexture2D(&desc, None, Some(&mut t)).unwrap();
        f.device
            .CreateRenderTargetView(&t.unwrap(), None, Some(&mut r))
            .unwrap();
    }
    r.unwrap()
}
fn read(f: &Fixture, view: &ID3D11RenderTargetView) -> Vec<u8> {
    let source: ID3D11Texture2D = unsafe { view.GetResource() }.unwrap().cast().unwrap();
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { source.GetDesc(&mut desc) };
    assert_eq!(
        (desc.Width, desc.Height, desc.Format),
        (512, 512, DXGI_FORMAT_R8G8B8A8_UNORM)
    );
    let mut t = None;
    unsafe {
        f.device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                ..desc
            },
            None,
            Some(&mut t),
        )
    }
    .unwrap();
    let t = t.unwrap();
    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        f.ctx.CopyResource(&t, &source);
        f.ctx.Map(&t, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
    }
    assert!(!m.pData.is_null() && m.RowPitch >= 512 * 4);
    let mut out = Vec::with_capacity(512 * 512 * 4);
    for y in 0..512 {
        out.extend_from_slice(unsafe {
            std::slice::from_raw_parts(m.pData.cast::<u8>().add(y * m.RowPitch as usize), 512 * 4)
        });
    }
    unsafe { f.ctx.Unmap(&t, 0) };
    out
}
fn color(f: &Fixture, view: &ID3D11RenderTargetView, frame: u64) {
    let a = ((frame % 16) as u32 + 15) as f32 / 32.;
    let r = (a * 255.).round() as i32;
    let g = ((1. - a) * 255.).round() as i32;
    assert!(
        read(f, view)
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| (i32::from(p[0]) - r).abs() <= 1
                && (i32::from(p[1]) - g).abs() <= 1
                && (i32::from(p[2]) - 128).abs() <= 1
                && p[3] == 255)
    );
}
fn drain(f: &Fixture, ring: &mut FrameRing<'_>) -> Vec<gge_profiler::frame_query::FrameReceipt> {
    let count = ring.pending_count();
    let mut v = Vec::with_capacity(count);
    // Actual test-only flush/readback lives outside all measured scopes.
    unsafe { f.ctx.Flush() };
    let deadline = Instant::now() + Duration::from_secs(8);
    while v.len() < count {
        match ring.poll_oldest() {
            FramePoll::Completed(r) => v.push(r),
            FramePoll::Pending { frame } if Instant::now() < deadline => {
                assert!(frame.get() > 0);
                std::thread::sleep(Duration::from_millis(1));
            }
            other => panic!("actual common-clock query drain failed: {other:?}"),
        }
    }
    assert_eq!(ring.pending_count(), 0);
    assert_eq!(ring.poll_oldest(), FramePoll::Empty);
    v
}
fn two_passes(
    scope: &mut FrameScope<'_>,
    a: &ID3D11RenderTargetView,
    b: &ID3D11RenderTargetView,
    frame: u64,
    calls: &Cell<usize>,
) -> Result<(), u8> {
    scope
        .pass(k(1, 0), |c| {
            calls.set(calls.get() + 1);
            clears(c, a, frame);
            Ok::<_, u8>(())
        })
        .unwrap()?;
    scope
        .pass(k(3, 1), |c| {
            calls.set(calls.get() + 1);
            clears(c, b, frame + 7);
            Ok::<_, u8>(())
        })
        .unwrap()?;
    Ok(())
}
fn verify_ready(r: &gge_profiler::frame_query::FrameReceipt) -> bool {
    let passes = r.passes().collect::<Vec<_>>();
    assert_eq!(
        passes.iter().map(|p| p.key).collect::<Vec<_>>(),
        [k(1, 0), k(2, 0), k(3, 1)]
    );
    assert_eq!(
        passes[1].timing,
        PassTiming::Skipped(Skip::InputUnavailable)
    );
    match r.aggregate() {
        Aggregate::Interval(a) => {
            let PassTiming::Interval(x) = passes[0].timing else {
                panic!()
            };
            let PassTiming::Interval(y) = passes[2].timing else {
                panic!()
            };
            assert_eq!(
                (a.frame, x.frame, y.frame),
                (r.frame().get(), r.frame().get(), r.frame().get())
            );
            assert!(a.frequency_hz > 0);
            assert_eq!(
                (x.frequency_hz, y.frequency_hz),
                (a.frequency_hz, a.frequency_hz)
            );
            assert!(
                a.start_tick <= x.start_tick
                    && x.start_tick <= x.end_tick
                    && x.end_tick <= y.start_tick
                    && y.start_tick <= y.end_tick
                    && y.end_tick <= a.end_tick
            );
            for s in [a, x, y] {
                assert_eq!(
                    s.elapsed_ns(),
                    Some(
                        u128::from(s.end_tick - s.start_tick) * 1_000_000_000
                            / u128::from(s.frequency_hz)
                    )
                );
            }
            assert!(a.elapsed_ns().unwrap() >= x.elapsed_ns().unwrap() + y.elapsed_ns().unwrap());
            true
        }
        Aggregate::Discarded(Reject::ClockDisjoint) => {
            assert_eq!(
                passes[0].timing,
                PassTiming::Discarded(Reject::ClockDisjoint)
            );
            assert_eq!(
                passes[2].timing,
                PassTiming::Discarded(Reject::ClockDisjoint)
            );
            false
        }
        other => panic!("unexpected native calibrated frame {other:?}"),
    }
}
#[test]
fn actual_one_disjoint_domain_whole_and_ordered_native_passes_full_off_and_replay() {
    let f = Fixture::new(true).unwrap();
    let second = make_target(&f);
    let mut ring = unsafe { FrameRing::new(&f.ctx, plan(), 2) }.unwrap();
    let calls = Cell::new(0);
    let outer = Cell::new(0);
    assert_eq!(ring.poll_oldest(), FramePoll::Empty);
    for (frame, admission) in [
        (1, Admission::Recorded),
        (2, Admission::Recorded),
        (3, Admission::Full),
        (2, Admission::DuplicateOrOlder),
    ] {
        let result = unsafe {
            ring.record(n(frame), schedule(), |s| {
                outer.set(outer.get() + 1);
                two_passes(s, &f.target, &second, frame, &calls)
            })
        }
        .unwrap();
        assert_eq!(
            (result.admission, result.status, result.render),
            (admission, FrameStatus::Complete, Ok(()))
        );
        if frame == 3 {
            color(&f, &f.target, 3);
            color(&f, &second, 10);
        }
    }
    assert_eq!((outer.get(), calls.get(), ring.pending_count()), (4, 8, 2));
    // Full and duplicate timing admission still rendered the actual workload.
    color(&f, &f.target, 2);
    color(&f, &second, 9);
    let before_a = read(&f, &f.target);
    let before_b = read(&f, &second);
    let off = plan()
        .schedule(&[Lane::Skipped(Skip::Disabled); 3])
        .unwrap();
    let result = unsafe {
        ring.record(n(4), off, |_| {
            outer.set(outer.get() + 1);
            Ok::<_, u8>(())
        })
    }
    .unwrap();
    assert_eq!(
        (result.admission, result.status, result.render),
        (Admission::NoDispatch, FrameStatus::NoDispatch, Ok(()))
    );
    assert_eq!((outer.get(), calls.get(), ring.pending_count()), (5, 8, 2));
    assert_eq!(read(&f, &f.target), before_a);
    assert_eq!(read(&f, &second), before_b);
    let owner = ring.owner();
    let receipts = drain(&f, &mut ring);
    assert!(receipts.iter().all(|row| row.owner() == owner));
    assert_eq!(
        receipts.iter().map(|r| r.frame().get()).collect::<Vec<_>>(),
        [1, 2]
    );
    let mut valid = receipts.iter().filter(|r| verify_ready(r)).count();
    for frame in 5..=7 {
        let result = unsafe {
            ring.record(n(frame), schedule(), |s| {
                two_passes(s, &f.target, &second, frame, &calls)
            })
        }
        .unwrap();
        assert_eq!(result.admission, Admission::Recorded);
        let rows = drain(&f, &mut ring);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].frame(), n(frame));
        valid += usize::from(verify_ready(&rows[0]));
    }
    assert!(
        valid > 0,
        "no actual calibrated WARP common-disjoint frame receipt"
    );
    assert_eq!(calls.get(), 14);
    color(&f, &f.target, 7);
    color(&f, &second, 14);
}
#[test]
fn actual_failed_order_partial_error_unwind_and_missing_scope_discard_all_numeric() {
    let f = Fixture::new(true).unwrap();
    let second = make_target(&f);
    let mut r = unsafe { FrameRing::new(&f.ctx, plan(), MAX_FRAME_SLOTS) }.unwrap();
    let called = Cell::new(0);
    let foreign = Plan::new(&[k(1, 0), k(4, 0), k(3, 1)])
        .unwrap()
        .schedule(&[Lane::Active, Lane::Skipped(Skip::Disabled), Lane::Active])
        .unwrap();
    assert!(matches!(
        unsafe {
            r.record(n(1), foreign, |_| {
                called.set(100);
                Ok::<_, u8>(())
            })
        },
        Err(PlanError::ForeignSchedule)
    ));
    assert_eq!(called.get(), 0);
    assert_eq!(r.pending_count(), 0);
    let bad = unsafe {
        r.record(n(1), schedule(), |s| {
            assert_eq!(
                s.pass(k(3, 1), |_| {
                    called.set(100);
                    Ok::<_, u8>(())
                }),
                Err(ScopeError::WrongOrder)
            );
            assert_eq!(
                s.pass(k(1, 0), |_| {
                    called.set(100);
                    Ok::<_, u8>(())
                }),
                Err(ScopeError::AlreadyFailed)
            );
            Ok::<_, u8>(())
        })
    }
    .unwrap();
    assert_eq!(bad.status, FrameStatus::WrongOrder);
    assert_eq!(called.get(), 0);
    let partial = unsafe {
        r.record(n(2), schedule(), |s| {
            s.pass(k(1, 0), |c| {
                called.set(called.get() + 1);
                clears(c, &f.target, 2);
                Ok::<_, u8>(())
            })
            .unwrap()?;
            Ok::<_, u8>(())
        })
    }
    .unwrap();
    assert_eq!(partial.status, FrameStatus::Incomplete);
    let fail = unsafe {
        r.record(n(3), schedule(), |s| {
            assert_eq!(
                s.pass(k(1, 0), |c| {
                    called.set(called.get() + 1);
                    clears(c, &f.target, 3);
                    Err::<(), u8>(23)
                }),
                Ok(Err(23))
            );
            assert_eq!(
                s.pass(k(3, 1), |_| {
                    called.set(100);
                    Ok::<_, u8>(())
                }),
                Err(ScopeError::AlreadyFailed)
            );
            Ok::<_, u8>(())
        })
    }
    .unwrap();
    assert_eq!(fail.status, FrameStatus::PassFailed);
    let panic = catch_unwind(AssertUnwindSafe(|| {
        let _ = unsafe {
            r.record(n(4), schedule(), |s| {
                let _ = s.pass(k(1, 0), |c| -> Result<(), u8> {
                    called.set(called.get() + 1);
                    clears(c, &f.target, 4);
                    panic!("actual pass unwind")
                });
                Ok::<_, u8>(())
            })
        };
    }));
    assert!(panic.is_err());
    let panic = catch_unwind(AssertUnwindSafe(|| {
        let _ = unsafe {
            r.record(n(5), schedule(), |s| -> Result<(), u8> {
                s.pass(k(1, 0), |c| {
                    called.set(called.get() + 1);
                    clears(c, &f.target, 5);
                    Ok::<_, u8>(())
                })
                .unwrap()?;
                panic!("actual outer unwind")
            })
        };
    }));
    assert!(panic.is_err());
    let failed = unsafe {
        r.record(n(6), schedule(), |s| {
            two_passes(s, &f.target, &second, 6, &called)?;
            Err::<(), u8>(17)
        })
    }
    .unwrap();
    assert_eq!(
        (failed.render, failed.status),
        (Err(17), FrameStatus::CallbackFailed)
    );
    assert_eq!(called.get(), 6);
    assert_eq!(r.pending_count(), 6);
    color(&f, &f.target, 6);
    color(&f, &second, 13);
    let rows = drain(&f, &mut r);
    let reasons = [
        FrameStatus::WrongOrder,
        FrameStatus::Incomplete,
        FrameStatus::PassFailed,
        FrameStatus::PassUnwound,
        FrameStatus::CallbackUnwound,
        FrameStatus::CallbackFailed,
    ];
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row.frame(), n(i as u64 + 1));
        let reason = Reject::Frame(reasons[i]);
        assert_eq!(row.aggregate(), Aggregate::Discarded(reason));
        let passes = row.passes().collect::<Vec<_>>();
        assert_eq!(passes[0].timing, PassTiming::Discarded(reason));
        assert_eq!(
            passes[1].timing,
            PassTiming::Skipped(Skip::InputUnavailable)
        );
        assert_eq!(passes[2].timing, PassTiming::Discarded(reason));
    }
    // Actual native ring can safely record a new complete scope after all prior
    // failed/unwound slots were resolved and retired; no query reuse in flight.
    let ok = unsafe {
        r.record(n(7), schedule(), |s| {
            two_passes(s, &f.target, &second, 7, &called)
        })
    }
    .unwrap();
    assert_eq!(
        (ok.admission, ok.status),
        (Admission::Recorded, FrameStatus::Complete)
    );
    let rows = drain(&f, &mut r);
    assert_eq!(rows.len(), 1);
    let _ = verify_ready(&rows[0]);
}
#[test]
fn actual_native_reject_bad_slot_capacity_and_deferred_context() {
    let f = Fixture::new(true).unwrap();
    for slots in [0, MAX_FRAME_SLOTS + 1] {
        assert!(matches!(
            unsafe { FrameRing::new(&f.ctx, plan(), slots) },
            Err(InitError::SlotCount)
        ))
    }
    let mut deferred = None;
    unsafe { f.device.CreateDeferredContext(0, Some(&mut deferred)) }.unwrap();
    let deferred = deferred.unwrap();
    assert!(matches!(
        unsafe { FrameRing::new(&deferred, plan(), 1) },
        Err(InitError::DeferredContext)
    ));
}

#[test]
fn actual_capacity_one_reuses_the_same_retired_failed_slot_and_distinct_ring_identity() {
    let f = Fixture::new(true).unwrap();
    let second = make_target(&f);
    let calls = Cell::new(0);
    let mut ring = unsafe { FrameRing::new(&f.ctx, plan(), 1) }.unwrap();
    let owner = ring.owner();
    let failed = unsafe {
        ring.record(n(1), schedule(), |s| {
            assert_eq!(
                s.pass(k(1, 0), |c| {
                    clears(c, &f.target, 1);
                    Err::<(), u8>(7)
                }),
                Ok(Err(7))
            );
            Ok::<_, u8>(())
        })
    }
    .unwrap();
    assert_eq!(
        (failed.admission, failed.status, ring.pending_count()),
        (Admission::Recorded, FrameStatus::PassFailed, 1)
    );
    let rows = drain(&f, &mut ring);
    assert_eq!(rows[0].owner(), owner);
    assert_eq!(
        rows[0].aggregate(),
        Aggregate::Discarded(Reject::Frame(FrameStatus::PassFailed))
    );
    let panic = catch_unwind(AssertUnwindSafe(|| {
        let _ = unsafe {
            ring.record(n(2), schedule(), |s| {
                let _ = s.pass(k(1, 0), |c| -> Result<(), u8> {
                    clears(c, &f.target, 2);
                    panic!("reclaimed native slot unwind")
                });
                Ok::<_, u8>(())
            })
        };
    }));
    assert!(panic.is_err());
    assert_eq!(ring.pending_count(), 1);
    let rows = drain(&f, &mut ring);
    assert_eq!(rows[0].owner(), owner);
    assert_eq!(
        rows[0].aggregate(),
        Aggregate::Discarded(Reject::Frame(FrameStatus::PassUnwound))
    );
    let ok = unsafe {
        ring.record(n(3), schedule(), |s| {
            two_passes(s, &f.target, &second, 3, &calls)
        })
    }
    .unwrap();
    assert_eq!(
        (ok.admission, ok.status, ring.pending_count()),
        (Admission::Recorded, FrameStatus::Complete, 1)
    );
    let rows = drain(&f, &mut ring);
    assert_eq!(rows[0].owner(), owner);
    assert_eq!(rows[0].frame(), n(3));
    let _ = verify_ready(&rows[0]);
    // Same exact plan and frame on a separately created ring is not the same
    // provenance. One accepted receipt cannot be relabelled for another owner.
    let mut separate = unsafe { FrameRing::new(&f.ctx, plan(), 1) }.unwrap();
    assert_ne!(separate.owner(), owner);
    let ok = unsafe {
        separate.record(n(3), schedule(), |s| {
            two_passes(s, &f.target, &second, 3, &calls)
        })
    }
    .unwrap();
    assert_eq!(ok.admission, Admission::Recorded);
    let newer = drain(&f, &mut separate);
    assert_eq!(newer[0].frame(), rows[0].frame());
    assert_ne!(newer[0].owner(), rows[0].owner());
    assert_eq!(newer[0].owner(), separate.owner());
}
