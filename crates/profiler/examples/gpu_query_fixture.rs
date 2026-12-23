#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "../tests/support/mod.rs"]
mod support;

#[cfg(all(windows, target_arch = "x86_64"))]
fn run() -> Result<(), String> {
    use gge_profiler::{Poll, Submission, d3d11::TimestampRing};
    use support::{Fixture, clears, drain};
    let args: Vec<_> = std::env::args().skip(1).collect();
    let backend = match args.as_slice() {
        [one] if one == "--warp" => "warp",
        [one] if one == "--hardware" => "hardware",
        _ => return Err("usage: gpu_query_fixture --warp | --hardware".into()),
    };
    let fixture = Fixture::new(backend == "warp")?;
    // Keep an explicit owner reference for the entire query session.
    let Fixture {
        device: _device,
        ctx,
        target,
    } = fixture;
    // SAFETY: this program is the sole owner of its immediate context and intervals.
    let mut ring = unsafe { TimestampRing::new(&ctx, 2) }
        .map_err(|e| format!("queries unavailable: {e:?}"))?;
    let (mut ready, mut invalid, mut pending, mut skipped) = (0, 0, 0, 0);
    println!("frame,backend,workload,status,start_tick,end_tick,frequency_hz,elapsed_ns");
    for batch in 0..4_u64 {
        for offset in 0..3_u64 {
            let frame = batch * 3 + offset;
            let (work, status) = ring.record(frame, |c| {
                clears(c, &target, frame);
                Ok::<_, ()>(frame)
            });
            if work != Ok(frame) {
                return Err("work not forwarded".into());
            }
            if offset == 2 {
                if status != Submission::SkippedFull {
                    return Err("full ring did not skip".into());
                }
                println!("{frame},{backend},rgba8_clear_512x512_x16,skipped_full,,,,");
                skipped += 1;
            } else if status != Submission::Recorded {
                return Err(format!("unexpected submission: {status:?}"));
            }
        }
        let (terminal, polls) = drain(&ctx, &mut ring)?;
        pending += polls;
        for result in terminal {
            match result {
                Poll::Ready(s) => {
                    let ns = s.elapsed_ns().ok_or("invalid interval")?;
                    println!(
                        "{},{backend},rgba8_clear_512x512_x16,valid,{},{},{},{ns}",
                        s.frame, s.start_tick, s.end_tick, s.frequency_hz
                    );
                    ready += 1;
                }
                Poll::Discarded { frame, reason } => {
                    println!("{frame},{backend},rgba8_clear_512x512_x16,{reason:?},,,,");
                    invalid += 1;
                }
                other => return Err(format!("nonterminal receipt: {other:?}")),
            }
        }
    }
    eprintln!(
        "own_host backend={backend} valid={ready} discarded={invalid} skipped_full={skipped} pending_observations={pending}; no GTA, FPS or performance comparison"
    );
    if ready == 0 {
        return Err("no calibrated sample from this run".into());
    }
    Ok(())
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(s) => {
            eprintln!("{s}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn main() {
    eprintln!("requires Windows x64 D3D11");
    std::process::exit(2);
}
