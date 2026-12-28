//! Explicit bounded own offscreen AO+Auto Manager peer and graph timing
//! report. No game, display capture, runtime shader compilation or FPS.
fn main() -> std::process::ExitCode {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        match run() {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("owned combined profile: {error}");
                std::process::ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        eprintln!("owned combined profile requires actual Windows x64; no GPU measurement ran");
        std::process::ExitCode::FAILURE
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn run() -> Result<(), String> {
    use gge_gfx_d3d11::device_session::{DeviceSession, Driver};
    use gge_ipc::{
        diagnostics::Backend,
        runtime::RuntimeOwner,
        transport::{ConsoleStop, OwnedServer},
    };
    use gge_profiler::{d3d11::describe_adapter, report::Backend as NativeBackend};
    use gge_test_harness::owned_ao::combined::{
        CombinedProfileReport, MAX_COMBINED_PROFILE_FRAMES, Route, Setup,
    };
    use std::{
        ffi::OsStr,
        io::Write,
        path::PathBuf,
        time::{Duration, Instant},
    };

    let mut args = std::env::args_os().skip(1);
    let (driver, backend, native_backend) = match args.next().as_deref().and_then(OsStr::to_str) {
        Some("--warp") => (Driver::Warp, Backend::Warp, NativeBackend::Warp),
        Some("--hardware") => (Driver::Hardware, Backend::Hardware, NativeBackend::Hardware),
        _ => return Err("select explicit --warp or --hardware first".into()),
    };
    let target = args
        .next()
        .as_deref()
        .and_then(OsStr::to_str)
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|n| (1..=MAX_COMBINED_PROFILE_FRAMES).contains(n))
        .ok_or("select 1..16 accepted combined frames")?;
    let bundle = PathBuf::from(args.next().ok_or("missing trusted AO development bundle")?);
    if args.next().is_some() {
        return Err("unexpected extra argument; no output path accepted".into());
    }
    let console = ConsoleStop::install().map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut device = DeviceSession::<()>::new().map_err(|e| format!("owned device: {e:?}"))?;
    let ticket = match device.start_with(driver, |_, _| Ok::<(), String>(())) {
        Ok(ticket) => ticket,
        Err(e) => {
            device.shutdown();
            return Err(format!("owned device start: {e:?}"));
        }
    };
    let outcome = device.with_current(ticket, |_, d, c| -> Result<(CombinedProfileReport, &'static str), String> {
        // Explicit same native adapter class, no fallback, no enumeration.
        let actual = describe_adapter(d, native_backend).map_err(|e| format!("owned adapter: {e:?}"))?;
        if actual.metadata().software != (backend == Backend::Warp) {
            return Err("owned adapter class differs from explicit selection".into());
        }
        let mut setup = unsafe { Setup::new(d, ticket.generation(), &bundle) }
            .map_err(|e| format!("owned combined setup: {e:?}"))?;
        let mut lab = unsafe { setup.attach(c) }.map_err(|e| format!("owned combined lease: {e:?}"))?;
        let (mut owner, handle) = RuntimeOwner::new().map_err(|e| e.to_string())?;
        let first = lab.submit_frame(&mut owner).map_err(|e| format!("owned initial frame: {e:?}"))?;
        if first.frame() != 1 || first.revision() != 0 || first.route() != Route::Original
            || lab.counts() != (0,0) || owner.submitted_frames() != 1
        {
            return Err("owned profile baseline was not actual accepted Original".into());
        }
        if console.requested() || Instant::now() >= deadline {
            return Err("owned combined profile stopped before capture/endpoint setup".into());
        }
        lab.start_combined_profile(backend, target).map_err(|e| format!("owned profile setup: {e:?}"))?;
        let server = OwnedServer::start(handle).map_err(|e| format!("owned combined profile endpoint: {e}"))?;
        eprintln!("GGE IPC owned combined profile ready: scope=owned_harness target={target} effects_applied=false; send Master+AO+Auto Exposure from Manager; Ctrl+C stops");
        let result: Result<&str, String> = (|| {
            for _ in 0..1800 {
                let progress = lab.combined_profile_progress().ok_or("missing owned capture")?;
                if progress.target_reached() {
                    return Ok("active_target");
                }
                if console.requested() {
                    return Ok("cancelled");
                }
                if Instant::now() >= deadline {
                    return Ok("deadline");
                }
                if !server.is_running() {
                    return Err("owned combined profile endpoint stopped".into());
                }
                match lab.submit_frame(&mut owner) {
                    Ok(_) => {}
                    // Genuine pre-native request refusal only. The rejected
                    // command is not retried; healthy future frames remain
                    // available, as in the original combined peer.
                    Err(e) if e.is_request_refusal() => {}
                    Err(e) => return Err(format!("owned combined native frame: {e:?}")),
                }
                std::thread::sleep(Duration::from_millis(16));
            }
            if lab.combined_profile_progress().is_some_and(|p| p.target_reached()) {
                Ok("active_target")
            } else {
                Ok("attempt_cap")
            }
        })();
        // Always stop/join the real endpoint before drain, graph retirement
        // or releasing the native device, including ordinary error paths.
        let stopped = server.stop().map_err(|e| format!("owned endpoint stop: {e}"));
        let reason = result?;
        stopped?;
        let report = lab.finish_combined_profile().map_err(|e| format!("owned profile report: {e:?}"))?;
        drop(lab);
        let stats = unsafe { setup.retire_storage_checked(c) }
            .map_err(|e| format!("owned checked storage retirement: {e:?}"))?;
        if stats.active || stats.allocations != 0 || stats.native_refs != 0 || stats.logical_bytes != 0 {
            return Err("owned profile native storage retirement mismatch".into());
        }
        unsafe { d.GetDeviceRemovedReason() }.map_err(|e| format!("owned final health: {e}"))?;
        Ok((report, reason))
    }).map_err(|e| format!("owned device lease: {e:?}"));
    device.shutdown();
    let (report, reason) = outcome??;
    // Only the existing canonical importable report goes to stdout. The
    // separate aggregate and local stop reason go to stderr, no path or ID.
    let json = report
        .json()
        .map_err(|e| format!("owned profile JSON: {e:?}"))?;
    let mut local = std::io::stderr().lock();
    writeln!(
        local,
        "OWNED_COMBINED_PROFILE_STOP stopped={reason} checked_storage_retired=true"
    )
    .map_err(|e| e.to_string())?;
    report
        .write_aggregates(&mut local)
        .map_err(|e| e.to_string())?;
    let mut out = std::io::stdout().lock();
    out.write_all(&json)
        .and_then(|_| out.write_all(b"\n"))
        .and_then(|_| out.flush())
        .map_err(|e| e.to_string())
}
