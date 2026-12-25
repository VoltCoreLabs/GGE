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

// The tested binary is actually launched, not replaced by a synthetic report. Read
// both pipes concurrently with hard byte limits so the wait cannot deadlock on a
// full pipe, and permit only the fixture's own bounded lifetime.
fn run_fixture_binary(args: &[&str]) -> std::process::Output {
    use std::{
        io::Read,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let mut child = Command::new(env!("CARGO_BIN_EXE_gpu_query_fixture"))
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start actual query fixture binary");
    fn read_bounded<R: Read + Send + 'static>(
        pipe: R,
        limit: u64,
    ) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            pipe.take(limit + 1)
                .read_to_end(&mut out)
                .expect("read child receipt");
            out
        })
    }
    let stdout = read_bounded(child.stdout.take().unwrap(), 32 * 1024);
    let stderr = read_bounded(child.stderr.take().unwrap(), 4096);
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("actual query fixture exceeded 30 seconds");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let stdout = stdout.join().unwrap();
    let stderr = stderr.join().unwrap();
    assert!(
        stdout.len() <= 32 * 1024 && stderr.len() <= 4096,
        "unbounded fixture report"
    );
    std::process::Output {
        status,
        stdout,
        stderr,
    }
}

#[test]
fn actual_query_fixture_binary_raw_report_and_adapter_identity() {
    use gge_profiler::{
        d3d11::{AdapterError, describe_adapter},
        report::{Backend, ReportError},
    };
    use windows::{
        Win32::Graphics::{
            Direct3D::{D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1},
            Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice},
        },
        core::Interface,
    };
    // Independently obtain actual descriptor and selected feature level from another
    // explicitly requested WARP device, not from the report's parser or metadata.
    let fixture = Fixture::new(true).unwrap();
    let dxgi: IDXGIDevice = fixture.device.cast().unwrap();
    let adapter: IDXGIAdapter1 = unsafe { dxgi.GetAdapter().unwrap().cast().unwrap() };
    let desc = unsafe { adapter.GetDesc1().unwrap() };
    assert_ne!(desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32, 0);
    let level = match unsafe { fixture.device.GetFeatureLevel() } {
        D3D_FEATURE_LEVEL_11_0 => "11_0",
        D3D_FEATURE_LEVEL_11_1 => "11_1",
        other => panic!("actual feature level {other:?}"),
    };
    let len = desc
        .Description
        .iter()
        .position(|u| *u == 0)
        .unwrap_or(desc.Description.len());
    let name = String::from_utf16(&desc.Description[..len]).unwrap();
    assert_eq!(fixture.adapter.metadata().name, name);
    assert_eq!(
        describe_adapter(&fixture.device, Backend::Hardware),
        Err(AdapterError::Evidence(ReportError::BackendMismatch))
    );
    let hex: String = name.bytes().map(|b| format!("{b:02x}")).collect();
    let output = run_fixture_binary(&["--warp"]);
    assert!(
        output.status.success(),
        "native report failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let raw = String::from_utf8(output.stdout).unwrap();
    let mut lines = raw.lines();
    assert_eq!(
        lines.next().unwrap(),
        "frame,backend,workload,status,start_tick,end_tick,frequency_hz,elapsed_ns,adapter_name_utf8_hex,adapter_vendor_id,adapter_device_id,adapter_subsys_id,adapter_revision,software_adapter,feature_level,pending_observations_run"
    );
    let (mut valid, mut discarded, mut skipped) = (0, 0, 0);
    let mut pending = None;
    for expected in 0..12_u64 {
        let row: Vec<_> = lines
            .next()
            .expect("missing raw frame")
            .split(',')
            .collect();
        assert_eq!(row.len(), 16, "malformed raw frame");
        assert_eq!(row[0].parse::<u64>().unwrap(), expected);
        assert_eq!(&row[1..3], &["warp", "rgba8_clear_512x512_x16"]);
        assert_eq!(row[8], hex);
        assert_eq!(row[9].parse::<u32>().unwrap(), desc.VendorId);
        assert_eq!(row[10].parse::<u32>().unwrap(), desc.DeviceId);
        assert_eq!(row[11].parse::<u32>().unwrap(), desc.SubSysId);
        assert_eq!(row[12].parse::<u32>().unwrap(), desc.Revision);
        assert_eq!(&row[13..15], &["true", level]);
        let p = row[15].parse::<usize>().unwrap();
        if let Some(prior) = pending {
            assert_eq!(p, prior);
        }
        pending = Some(p);
        if expected % 3 == 2 {
            assert_eq!(row[3], "skipped_full");
            skipped += 1;
        } else if row[3] == "valid" {
            let start = row[4].parse::<u64>().unwrap();
            let end = row[5].parse::<u64>().unwrap();
            let frequency = row[6].parse::<u64>().unwrap();
            assert!(frequency > 0 && end >= start);
            let expected_ns = u128::from(end - start) * 1_000_000_000 / u128::from(frequency);
            assert_eq!(row[7].parse::<u128>().unwrap(), expected_ns);
            valid += 1;
        } else {
            assert!(matches!(
                row[3],
                "ClockDisjoint" | "ZeroFrequency" | "ReversedTicks"
            ));
            discarded += 1;
        }
        if row[3] != "valid" {
            assert_eq!(&row[4..8], &["", "", "", ""]);
        }
    }
    assert!(lines.next().is_none());
    assert_eq!(skipped, 4);
    assert_eq!(valid + discarded, 8);
    assert!(valid > 0, "no calibrated WARP interval");
    let receipt = String::from_utf8(output.stderr).unwrap();
    assert!(receipt.contains(&format!(
        "valid={valid} discarded={discarded} skipped_full={skipped} pending_observations={}",
        pending.unwrap()
    )));
    assert!(receipt.contains("no GTA, FPS or performance comparison"));
    // Actual malformed CLI refuses before creating a device or printing a report.
    for args in [
        &[][..],
        &["--unknown"][..],
        &["--warp", "--warp"][..],
        &["--warp", "--hardware"][..],
    ] {
        let refusal = run_fixture_binary(args);
        assert!(!refusal.status.success());
        assert!(refusal.stdout.is_empty());
        assert!(
            String::from_utf8(refusal.stderr)
                .unwrap()
                .contains("usage:")
        );
    }
    // The only emitted native receipt is a real software-adapter fixture, not a
    // hardware-performance measurement. Keep the raw rows available in CI logs.
    // Direct IO is intentional: libtest captures println!/eprint! on success,
    // while the actual raw rows must remain reviewable in the Windows CI job.
    use std::io::Write;
    {
        let mut stdout = std::io::stdout().lock();
        stdout.write_all(raw.as_bytes()).unwrap();
        stdout.flush().unwrap();
    }
    {
        let mut stderr = std::io::stderr().lock();
        stderr.write_all(receipt.as_bytes()).unwrap();
        stderr.flush().unwrap();
    }
}
