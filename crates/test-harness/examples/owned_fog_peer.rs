//! Explicit standalone G07 fog peer on authored current native depth planes.
fn main() -> std::process::ExitCode {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        match run() {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("owned fog peer: {error}");
                std::process::ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        eprintln!("owned fog peer requires actual Windows x64");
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
    use gge_shader_pack::verify_fog_owned_bundle;
    use gge_test_harness::owned_fog;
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
    if args.next().as_deref() != Some(OsStr::new("--fog-bundle")) {
        return Err("explicit trusted --fog-bundle is required".into());
    }
    let dir = PathBuf::from(args.next().ok_or("missing trusted fog bundle")?);
    if !dir.is_absolute() || args.next().is_some() {
        return Err("expected one absolute trusted fog development bundle".into());
    }
    let pack = verify_fog_owned_bundle(&dir).map_err(|e| format!("{e:?}"))?;
    let console = ConsoleStop::install().map_err(|e| e.to_string())?;
    // SAFETY: user-designated trusted offline development bundle, checked
    // above. Only this private owned native device/context is used.
    unsafe {
        owned_fog::with_owner(driver, &pack, |lab| {
            let (mut owner, handle) = RuntimeOwner::new().map_err(|e| format!("{e:?}"))?;
            let deadline = Instant::now() + Duration::from_secs(60);
            if console.requested() {
                return Ok(());
            }
            let first = lab.submit_frame(&mut owner).map_err(|e| format!("{e:?}"))?;
            if (first.frame, first.revision, first.work.is_none()) != (1, 0, true) {
                return Err("expected initial actual Original consumer".into());
            }
            if console.requested() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err("owned fog cooperative deadline".into());
            }
            let server = OwnedServer::start(handle).map_err(|e| format!("{e:?}"))?;
            println!(
                "GGE IPC owned fog peer ready: authored Clear-to-Fog virtual timeline, actual native depth planes, scope=owned_harness effects_applied=false; Ctrl+C to stop"
            );
            let result = (|| -> Result<(), String> {
                for _ in 1..1800 {
                    if console.requested() {
                        return Ok(());
                    }
                    if Instant::now() >= deadline {
                        return Err("owned fog cooperative deadline".into());
                    }
                    if !server.is_running() {
                        return Err("owned fog IPC worker stopped".into());
                    }
                    match lab.submit_frame(&mut owner) {
                        Ok(_) => {}
                        Err(error) if error.is_request_refusal() => {}
                        Err(error) => {
                            return Err(format!(
                                "owned fog terminal native/owner error: {error:?}"
                            ));
                        }
                    }
                    // Deliberate CPU pacing, not GPU/display FPS or virtual weather time.
                    std::thread::sleep(Duration::from_millis(16));
                }
                if Instant::now() >= deadline {
                    return Err("owned fog cooperative deadline".into());
                }
                Ok(())
            })();
            let stopped = server.stop().map_err(|e| e.to_string());
            result?;
            stopped?;
            println!(
                "GGE IPC owned fog stopped: accepted={} native_counts={:?} effects_applied=false",
                owner.submitted_frames(),
                lab.counts()
            );
            Ok(())
        })
    }
}
