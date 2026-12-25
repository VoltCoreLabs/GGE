//! Shared native binary/example entrypoint; only the explicit laboratory producer
//! submits work and waits on its control path. The hot-path TimestampRing is unchanged.
use crate::support::{Fixture, clears, drain};
use gge_profiler::{
    d3d11::TimestampRing,
    report::{Backend, FIXTURE_FRAMES, FixtureReport, ReportBuilder},
};
use std::{io::Write, process::ExitCode};

fn capture(backend: Backend) -> Result<FixtureReport, String> {
    let Fixture {
        adapter,
        device: _device,
        ctx,
        target,
    } = Fixture::new(backend == Backend::Warp)?;
    // SAFETY: this program is the sole owner of its immediate context and intervals.
    let mut ring = unsafe { TimestampRing::new(&ctx, 2) }
        .map_err(|e| format!("queries unavailable: {e:?}"))?;
    let mut report = ReportBuilder::new(adapter);
    for batch in 0..(FIXTURE_FRAMES as u64 / 3) {
        for offset in 0..3_u64 {
            let frame = batch * 3 + offset;
            let (work, status) = ring.record(frame, |c| {
                clears(c, &target, frame);
                Ok::<_, ()>(frame)
            });
            if work != Ok(frame) {
                return Err("work not forwarded".into());
            }
            report
                .observe_submission(frame, status)
                .map_err(|e| format!("submission: {e:?}"))?;
        }
        // Explicit submission/drain is a bounded fixture-only control action.
        let (terminal, polls) = drain(&ctx, &mut ring)?;
        report
            .observe_pending_count(polls)
            .map_err(|e| format!("poll count: {e:?}"))?;
        for result in terminal {
            report
                .observe_terminal(result)
                .map_err(|e| format!("terminal: {e:?}"))?;
        }
    }
    report.finish().map_err(|e| format!("report: {e:?}"))
}

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let backend = match args.as_slice() {
        [one] if one == "--warp" => Backend::Warp,
        [one] if one == "--hardware" => Backend::Hardware,
        _ => return Err("usage: gpu_query_fixture --warp | --hardware".into()),
    };
    let report = capture(backend)?;
    let counts = report.counts();
    // The full validated receipt is generated before any fields are printed.
    // I/O failures remain errors rather than incomplete successful reports.
    let mut out = std::io::stdout().lock();
    report
        .write_csv(&mut out)
        .map_err(|e| format!("write report: {e}"))?;
    out.flush().map_err(|e| format!("flush report: {e}"))?;
    let metadata = report.adapter().metadata();
    eprintln!(
        "own_host backend={} adapter={:?} feature_level={} software={} valid={} discarded={} skipped_full={} pending_observations={}; no GTA, FPS or performance comparison",
        backend.as_str(),
        metadata.name,
        metadata.feature_level.as_str(),
        metadata.software,
        counts.valid,
        counts.discarded,
        counts.skipped_full,
        counts.pending_observations,
    );
    if counts.valid == 0 {
        return Err("no calibrated sample from this run (GPU interval time N/A)".into());
    }
    Ok(())
}

pub fn entry() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(s) => {
            eprintln!("{s}");
            ExitCode::FAILURE
        }
    }
}
