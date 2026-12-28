//! Explicit standalone G04 owned hemisphere ambient replacement peer.
fn main() -> std::process::ExitCode {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        match run() {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("owned hemisphere peer: {error}");
                std::process::ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        eprintln!("owned hemisphere peer requires actual Windows x64");
        std::process::ExitCode::FAILURE
    }
}
#[cfg(all(windows, target_arch = "x86_64"))]
fn run() -> Result<(), String> {
    use gge_gfx_d3d11::device_session::Driver;
    use gge_ipc::{
        runtime::RuntimeOwner,
        transport::{ConsoleStop, OwnedServer},
    };
    use gge_test_harness::owned_fog::ambient::{self, Selection};
    use std::{
        ffi::OsStr,
        path::PathBuf,
        time::{Duration, Instant},
    };
    let mut args = std::env::args_os().skip(1);
    let driver = match args.next().as_deref().and_then(OsStr::to_str) {
        Some("--warp") => Driver::Warp,
        Some("--hardware") => Driver::Hardware,
        _ => return Err("select exactly --warp or --hardware first".into()),
    };
    if args.next().as_deref() != Some(OsStr::new("--ambient-bundle")) {
        return Err("explicit trusted --ambient-bundle is required".into());
    }
    let dir = PathBuf::from(args.next().ok_or("missing trusted hemisphere bundle")?);
    if !dir.is_absolute() || args.next().is_some() {
        return Err("expected one absolute trusted hemisphere development bundle".into());
    }
    let console = ConsoleStop::install().map_err(|e| e.to_string())?;
    // SAFETY: explicit user-designated trusted SDK bundle; the owner is
    // private and the endpoint stops before the callback returns.
    unsafe {
        ambient::with_bundle(driver, &dir, |lab| {
            let (mut owner, handle) = RuntimeOwner::new().map_err(|e| format!("{e:?}"))?;
            let deadline = Instant::now() + Duration::from_secs(60);
            if console.requested() {
                return Ok(());
            }
            let first = lab.submit_frame(&mut owner).map_err(|e| format!("{e:?}"))?;
            if (first.frame, first.revision, first.selection) != (1, 0, Selection::Original) {
                return Err("expected initial actual Original consumer".into());
            }
            if console.requested() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err("owned hemisphere cooperative deadline".into());
            }
            let server = OwnedServer::start(handle).map_err(|e| format!("{e:?}"))?;
            println!(
                "GGE IPC owned hemisphere peer ready: authored known ambient component, scope=owned_harness effects_applied=false; Ctrl+C to stop"
            );
            let result = (|| -> Result<(), String> {
                for _ in 1..1800 {
                    if console.requested() {
                        return Ok(());
                    }
                    if Instant::now() >= deadline {
                        return Err("owned hemisphere cooperative deadline".into());
                    }
                    if !server.is_running() {
                        return Err("owned hemisphere IPC worker stopped".into());
                    }
                    match lab.submit_frame(&mut owner) {
                        Ok(_) => {}
                        Err(error) if error.is_request_refusal() => {}
                        Err(error) => {
                            return Err(format!(
                                "owned hemisphere terminal native/owner error: {error:?}"
                            ));
                        }
                    }
                    std::thread::sleep(Duration::from_millis(16));
                }
                if Instant::now() >= deadline {
                    return Err("owned hemisphere cooperative deadline".into());
                }
                Ok(())
            })();
            let stopped = server.stop().map_err(|e| e.to_string());
            result?;
            stopped?;
            println!(
                "GGE IPC owned hemisphere stopped: accepted={} native_counts={:?} effects_applied=false",
                owner.submitted_frames(),
                lab.counts()
            );
            Ok(())
        })
    }
}
