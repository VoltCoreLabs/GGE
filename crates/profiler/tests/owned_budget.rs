#![cfg(all(windows, target_arch = "x86_64"))]
#[allow(
    dead_code,
    reason = "Native fixture helpers are shared with the independent query test binary"
)]
mod support;
use gge_core::adaptive_budget::{
    Adapter, Decision, Hold, Mode, Settings, StateKey, Tier, Timing, Unavailable,
};
use gge_profiler::{
    Discard, Poll, Submission,
    owned_budget::{
        Error, OwnedBudget, OwnerCompletion, PolicyReceipt, PollResult, ProcessMemoryRead,
        Suppression, TimedReceipt,
    },
    report::Backend,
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
fn settings() -> Settings {
    Settings {
        enabled: true,
        mode: Mode::Adaptive,
        requested_tier: Tier::Ultra,
        target_gpu_ns: n(1_000_000),
        max_owned_logical_bytes: n(8 * 1024 * 1024),
    }
}
fn key() -> StateKey {
    StateKey {
        device_epoch: n(1),
        graph_generation: n(1),
        config_revision: 0,
        quality_revision: 0,
        adapter: Adapter::Warp,
        active_tier: Tier::Quality,
    }
}
fn read_pixels(f: &Fixture) -> Vec<u8> {
    let source: ID3D11Texture2D = unsafe { f.target.GetResource() }.unwrap().cast().unwrap();
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { source.GetDesc(&mut desc) };
    assert_eq!(
        (desc.Width, desc.Height, desc.Format),
        (512, 512, DXGI_FORMAT_R8G8B8A8_UNORM)
    );
    let mut st = None;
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
            Some(&mut st),
        )
    }
    .unwrap();
    let st = st.unwrap();
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        f.ctx.CopyResource(&st, &source);
        f.ctx
            .Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut map))
            .unwrap();
    }
    assert!(!map.pData.is_null() && map.RowPitch >= 512 * 4);
    let mut out = Vec::with_capacity(512 * 512 * 4);
    for y in 0..512 {
        out.extend_from_slice(unsafe {
            std::slice::from_raw_parts(
                map.pData.cast::<u8>().add(y * map.RowPitch as usize),
                512 * 4,
            )
        });
    }
    unsafe { f.ctx.Unmap(&st, 0) };
    out
}
fn assert_color(f: &Fixture, frame: u64) {
    let a = ((frame % 16) as u32 + 15) as f32 / 32.;
    let first = (a * 255.).round() as i32;
    let second = ((1. - a) * 255.).round() as i32;
    assert!(
        read_pixels(f)
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| (i32::from(p[0]) - first).abs() <= 1
                && (i32::from(p[1]) - second).abs() <= 1
                && (i32::from(p[2]) - 128).abs() <= 1
                && p[3] == 255)
    );
}
fn drain(f: &Fixture, b: &mut OwnedBudget<'_>) -> Vec<TimedReceipt> {
    let count = b.pending_count();
    let mut out = Vec::with_capacity(count);
    // Test-only actual command submission, outside all timing intervals. The adapter only polls DONOTFLUSH.
    unsafe { f.ctx.Flush() };
    let until = Instant::now() + Duration::from_secs(8);
    while out.len() < count {
        match b.poll_once() {
            PollResult::Completed(row) => out.push(row),
            PollResult::Pending { state, frame } if Instant::now() < until => {
                assert_eq!(state.adapter, Adapter::Warp);
                assert!(frame.get() > 0);
                std::thread::sleep(Duration::from_millis(1));
            }
            other => panic!("actual native query drain failed: {other:?}"),
        }
    }
    assert_eq!(b.pending_count(), 0);
    assert_eq!(b.poll_once(), PollResult::Empty);
    out
}
#[test]
fn actual_aggregate_warp_complete_scope_full_ring_and_exact_native_memory_boundary() {
    let f = Fixture::new(true).unwrap();
    assert!(matches!(
        unsafe {
            OwnedBudget::new(
                &f.ctx,
                2,
                settings(),
                StateKey {
                    adapter: Adapter::Hardware,
                    ..key()
                },
                None,
            )
        },
        Err(Error::Adapter(_))
    ));
    let mut b = unsafe { OwnedBudget::new(&f.ctx, 2, settings(), key(), None) }.unwrap();
    assert_eq!(b.query_init_error(), None);
    assert_eq!(b.adapter(), &f.adapter);
    assert_eq!(b.adapter().backend(), Backend::Warp);
    let other = unsafe { OwnedBudget::new(&f.ctx, 1, settings(), key(), None) }.unwrap();
    let foreign = other
        .sample_memory(key(), n(1), Some(512 * 512 * 4))
        .unwrap();
    let calls = Cell::new(0);
    let render = |ctx: &ID3D11DeviceContext, frame: u64| {
        calls.set(calls.get() + 1);
        clears(ctx, &f.target, frame);
        Ok::<_, u8>(frame)
    };
    assert!(matches!(
        unsafe { b.record_scope(key(), n(1), Some(foreign), |c| render(c, 1)) },
        Err(Error::ForeignMemory)
    ));
    assert_eq!(calls.get(), 0);
    assert_eq!(b.pending_count(), 0);
    let memory = b.sample_memory(key(), n(1), Some(512 * 512 * 4)).unwrap();
    assert_eq!(
        (memory.state(), memory.frame(), memory.logical()),
        (key(), n(1), Some(512 * 512 * 4))
    );
    match memory.process() {
        ProcessMemoryRead::Reported(m) => assert!(m.budget_bytes.get() > 0),
        ProcessMemoryRead::UnavailableNative(hr) => assert!(hr < 0),
        ProcessMemoryRead::UnavailableZeroBudget => {}
    }
    let one = unsafe { b.record_scope(key(), n(1), Some(memory), |c| render(c, 1)) }.unwrap();
    assert_eq!(
        (one.render, one.completion, one.query, one.immediate_policy),
        (
            Ok(1),
            OwnerCompletion::Submitted,
            Submission::Recorded,
            None
        )
    );
    let prematurely_sampled = b.sample_memory(key(), n(4), Some(512 * 512 * 4)).unwrap();
    let two = unsafe { b.record_scope(key(), n(2), None, |c| render(c, 2)) }.unwrap();
    assert_eq!(two.query, Submission::Recorded);
    let three = unsafe { b.record_scope(key(), n(3), None, |c| render(c, 3)) }.unwrap();
    assert_eq!(
        (three.query, three.completion, calls.get()),
        (Submission::SkippedFull, OwnerCompletion::Submitted, 3)
    );
    assert!(
        matches!(three.immediate_policy,Some(PolicyReceipt::Observed(Ok(d))) if d.frame==n(3) && d.timing==Timing::Unavailable(Unavailable::RingFull) && d.decision==Decision::Hold(Hold::SoftwareAdapter))
    );
    // All real work ran despite full ring; no receipt about prior rows is retagged.
    assert_color(&f, 3);
    let old = drain(&f, &mut b);
    assert_eq!(
        old.iter().map(|r| r.frame.get()).collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(old[0].memory.owned_logical_bytes, Some(512 * 512 * 4));
    assert_eq!(old[1].memory.owned_logical_bytes, None);
    assert!(old.iter().all(|r| matches!(
        r.policy,
        PolicyReceipt::Suppressed(Suppression::GapOrUnqualified | Suppression::AlreadyObserved)
    )));
    assert!(matches!(
        unsafe { b.record_scope(key(), n(4), Some(prematurely_sampled), |c| render(c, 4)) },
        Err(Error::StaleMemory)
    ));
    assert_eq!(calls.get(), 3);
    assert_eq!(b.pending_count(), 0);
    assert_color(&f, 3);
    let mut sampled_before_poll = None;
    let mut valid = old
        .iter()
        .filter(|r| matches!(r.raw, Poll::Ready(_)))
        .count();
    for frame in 4..=6 {
        if let Some(stale) = sampled_before_poll.take() {
            let before_calls = calls.get();
            assert!(matches!(
                unsafe { b.record_scope(key(), n(frame), Some(stale), |c| render(c, frame)) },
                Err(Error::StaleMemory)
            ));
            assert_eq!(calls.get(), before_calls);
            assert_eq!(b.pending_count(), 0);
        }
        let mem = b
            .sample_memory(key(), n(frame), Some(512 * 512 * 4))
            .unwrap();
        let got =
            unsafe { b.record_scope(key(), n(frame), Some(mem), |c| render(c, frame)) }.unwrap();
        assert_eq!(got.query, Submission::Recorded);
        assert_eq!(got.completion, OwnerCompletion::Submitted);
        if frame < 6 {
            sampled_before_poll = Some(
                b.sample_memory(key(), n(frame + 1), Some(512 * 512 * 4))
                    .unwrap(),
            );
        }
        let rows = drain(&f, &mut b);
        assert_eq!(rows.len(), 1);
        let row = rows[0];
        assert_eq!(row.frame, n(frame));
        assert_eq!(row.state, key());
        let PolicyReceipt::Observed(Ok(decision)) = row.policy else {
            panic!("fresh actual receipt not observed: {row:?}")
        };
        assert_eq!(decision.decision, Decision::Hold(Hold::SoftwareAdapter));
        match row.raw {
            Poll::Ready(s) => {
                assert_eq!(s.frame, frame);
                assert_eq!(decision.timing, Timing::ReportedNs(s.elapsed_ns().unwrap()));
                valid += 1;
            }
            Poll::Discarded {
                frame: f,
                reason: Discard::ClockDisjoint,
            } => {
                assert_eq!(f, frame);
                assert_eq!(
                    decision.timing,
                    Timing::Unavailable(Unavailable::ClockDisjoint)
                );
            }
            other => panic!("unexpected actual WARP row {other:?}"),
        }
    }
    assert!(
        valid > 0,
        "no actual calibrated aggregate WARP interval was observed"
    );
    assert_eq!(calls.get(), 6);
    assert_color(&f, 6);
    assert!(matches!(
        unsafe { b.record_scope(key(), n(6), None, |c| render(c, 6)) },
        Err(Error::StaleFrame)
    ));
    assert!(matches!(
        unsafe {
            b.record_scope(
                StateKey {
                    quality_revision: 1,
                    ..key()
                },
                n(7),
                None,
                |c| render(c, 7),
            )
        },
        Err(Error::ForeignState)
    ));
    assert_eq!(calls.get(), 6);
    assert_eq!(b.controller().active(), key());
    assert!(b.controller().pending().is_none());
}
#[test]
fn actual_unsubmitted_error_unwind_and_retired_state_no_fake_receipt_and_off_no_work() {
    let f = Fixture::new(true).unwrap();
    let mut b = unsafe { OwnedBudget::new(&f.ctx, 4, settings(), key(), None) }.unwrap();
    assert_eq!(b.query_init_error(), None);
    let one = unsafe {
        b.record_scope(key(), n(1), None, |c| {
            clears(c, &f.target, 1);
            Ok::<_, u8>(())
        })
    }
    .unwrap();
    assert_eq!(one.query, Submission::Recorded);
    let two = unsafe {
        b.record_scope(key(), n(2), None, |c| {
            clears(c, &f.target, 2);
            Err::<(), _>(7u8)
        })
    }
    .unwrap();
    assert_eq!(
        (two.render, two.completion, two.query),
        (Err(7), OwnerCompletion::Failed, Submission::Recorded)
    );
    let panic = catch_unwind(AssertUnwindSafe(|| {
        let _ = unsafe {
            b.record_scope(key(), n(3), None, |c| -> Result<(), u8> {
                clears(c, &f.target, 3);
                panic!("intentional actual native partial scope unwind")
            })
        };
    }));
    assert!(panic.is_err());
    assert_eq!(b.pending_count(), 3);
    assert_eq!(b.controller().last_frame(), None);
    let old = drain(&f, &mut b);
    assert_eq!(old.len(), 3);
    assert!(matches!(
        old[0].policy,
        PolicyReceipt::Suppressed(Suppression::GapOrUnqualified)
    ));
    assert_eq!(
        old[1].raw,
        Poll::Discarded {
            frame: 2,
            reason: Discard::PassFailed
        }
    );
    assert_eq!(
        old[2].raw,
        Poll::Discarded {
            frame: 3,
            reason: Discard::PassUnwound
        }
    );
    for row in &old[1..] {
        assert_eq!(
            row.policy,
            PolicyReceipt::Suppressed(Suppression::NoSubmission)
        );
        assert_eq!(row.owner_completion, OwnerCompletion::Failed);
    }
    assert_eq!(b.controller().last_frame(), None);
    assert_color(&f, 3);
    let four = unsafe {
        b.record_scope(key(), n(4), None, |c| {
            clears(c, &f.target, 4);
            Ok::<_, u8>(())
        })
    }
    .unwrap();
    assert_eq!(four.query, Submission::Recorded);
    let cfg = Settings {
        enabled: false,
        ..settings()
    };
    let new = StateKey {
        config_revision: 1,
        graph_generation: n(2),
        ..key()
    };
    // The owner actually submits its original outside the aggregate scope at this fresh boundary.
    clears(&f.ctx, &f.target, 5);
    unsafe {
        f.device.GetDeviceRemovedReason().unwrap();
    }
    assert_eq!(
        unsafe { b.rebind(cfg, new, Some(n(4))) },
        Err(Error::Policy(
            gge_core::adaptive_budget::Error::RebindNotFresh
        ))
    );
    assert_eq!(unsafe { b.rebind(cfg, new, Some(n(5))) }, Ok(()));
    let retired = drain(&f, &mut b);
    assert_eq!(retired.len(), 1);
    assert_eq!(retired[0].state, key());
    assert_eq!(retired[0].frame, n(4));
    assert_eq!(
        retired[0].policy,
        PolicyReceipt::Suppressed(Suppression::RetiredState)
    );
    let calls = Cell::new(0);
    assert!(matches!(
        unsafe {
            b.record_scope(new, n(6), None, |_| {
                calls.set(1);
                Ok::<_, u8>(())
            })
        },
        Err(Error::DisabledScope)
    ));
    assert_eq!(calls.get(), 0);
    assert_eq!(b.pending_count(), 0);
    // Actual unchanged original owner submission for frame 6; the repeated
    // upstream clear is the known original scene (not a GGE optional pass).
    clears(&f.ctx, &f.target, 5);
    unsafe {
        f.device.GetDeviceRemovedReason().unwrap();
    }
    let original = read_pixels(&f);
    let skipped = unsafe { b.skip_frame(new, n(6)) }.unwrap();
    assert!(
        matches!(skipped,PolicyReceipt::Observed(Ok(d)) if d.frame==n(6) && d.timing==Timing::Unavailable(Unavailable::NoDispatch) && d.decision==Decision::Hold(Hold::Disabled))
    );
    assert_eq!(b.poll_once(), PollResult::Empty);
    assert_eq!(read_pixels(&f), original);
    assert_eq!(b.pending_count(), 0);
    assert_eq!(
        unsafe {
            b.rebind(
                cfg,
                StateKey {
                    device_epoch: n(2),
                    ..new
                },
                None,
            )
        },
        Err(Error::NewDeviceRequired)
    );
    assert_eq!(b.controller().active(), new);
    assert!(b.controller().pending().is_none());
}
