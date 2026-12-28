//! Explicit standalone G01 Neutral / Auto / Original peer, no GTA source.
fn main() -> std::process::ExitCode {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        match run() {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("owned post peer: {error}");
                std::process::ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        eprintln!("owned post peer requires actual Windows x64");
        std::process::ExitCode::FAILURE
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn run() -> Result<(), String> {
    use gge_gfx_d3d11::device_session::{DeviceSession, Driver};
    use gge_ipc::{
        runtime::RuntimeOwner,
        transport::{ConsoleStop, OwnedServer},
    };
    use gge_test_harness::owned_exposure::post::{PostKind, PostSetup};
    use std::{
        ffi::OsStr,
        time::{Duration, Instant},
    };
    use windows::{
        Win32::Graphics::Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice},
        core::Interface,
    };

    let mut args = std::env::args_os().skip(1);
    let driver = match args.next().as_deref().and_then(OsStr::to_str) {
        Some("--warp") => Driver::Warp,
        Some("--hardware") => Driver::Hardware,
        _ => return Err("select exactly --warp or --hardware".into()),
    };
    if args.next().is_some() {
        return Err("unexpected owned post peer argument".into());
    }
    let console = ConsoleStop::install().map_err(|e| e.to_string())?;
    let mut device = DeviceSession::<()>::new().map_err(|e| format!("{e:?}"))?;
    let ticket = device
        .start_with(driver, |_, _| Ok::<(), String>(()))
        .map_err(|e| format!("{e:?}"))?;
    let result = device.with_current(ticket, |_, d, c| -> Result<(), String> {
        let dxgi = d.cast::<IDXGIDevice>().map_err(|e| e.to_string())?;
        let adapter: IDXGIAdapter1 = unsafe { dxgi.GetAdapter() }.map_err(|e| e.to_string())?.cast().map_err(|e| e.to_string())?;
        let desc = unsafe { adapter.GetDesc1() }.map_err(|e| e.to_string())?;
        if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0) != (driver == Driver::Warp) {
            return Err("actual adapter class does not match explicit driver".into());
        }
        let mut setup = unsafe { PostSetup::new(d, ticket.generation()) }.map_err(|e| format!("{e:?}"))?;
        let mut lab = unsafe { setup.attach(c) }.map_err(|e| format!("{e:?}"))?;
        let (mut owner, handle) = RuntimeOwner::new().map_err(|e| format!("{e:?}"))?;
        let deadline = Instant::now() + Duration::from_secs(60);
        if console.requested() {
            return Ok(());
        }
        let first = lab.submit_frame(&mut owner).map_err(|e| format!("{e:?}"))?;
        if (first.frame, first.revision, first.kind) != (1, 0, PostKind::Original) {
            return Err("expected actual initial Original consumer".into());
        }
        if console.requested() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("owned post peer cooperative deadline".into());
        }
        let server = OwnedServer::start(handle).map_err(|e| format!("{e:?}"))?;
        println!("GGE IPC owned post peer ready: synthetic HDR, no HUD, scope=owned_harness effects_applied=false; Ctrl+C to stop");
        let result = (|| -> Result<(), String> {
            for _ in 1..1800 {
                if console.requested() {
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err("owned post peer cooperative deadline".to_owned());
                }
                if !server.is_running() {
                    return Err("owned post peer worker stopped".into());
                }
                match lab.submit_frame(&mut owner) {
                    Ok(_) => {}
                    Err(error) if error.is_request_refusal() => {}
                    Err(error) => return Err(format!("owned post peer terminal native/owner error: {error:?}")),
                }
                // Deliberate CPU pacing, not GPU/display FPS.
                std::thread::sleep(Duration::from_millis(16));
            }
            if Instant::now() >= deadline {
                return Err("owned post peer cooperative deadline".into());
            }
            Ok(())
        })();
        let stopped = server.stop().map_err(|e| e.to_string());
        result?;
        stopped?;
        println!("GGE IPC owned post peer stopped: accepted={} native_counts={:?} effects_applied=false", owner.submitted_frames(), lab.counts());
        Ok(())
    });
    device.shutdown();
    result.map_err(|e| format!("{e:?}"))?
}
