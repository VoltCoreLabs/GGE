//! Separate opt-in owned D3D11 runtime graph proof. The accepted harness peer
//! and production capability protocol remain unchanged.
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "owned_runtime_graph/native.rs"]
mod native;

#[cfg(all(windows, target_arch = "x86_64"))]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    use gge_gfx_d3d11::device_session::Driver;
    let mut args = std::env::args_os().skip(1);
    let driver = match args.next().as_deref().and_then(|v| v.to_str()) {
        Some("--warp") => Driver::Warp,
        Some("--hardware") => Driver::Hardware,
        _ => {
            return Err(
                "usage: owned_runtime_graph (--warp | --hardware) [--layout-cycle <frames-per-layout> | --device-cycle <frames-per-device>]".into(),
            );
        }
    };
    match args.next() {
        None => native::run(driver),
        Some(mode) if mode.to_str() == Some("--layout-cycle") => {
            let count = args
                .next()
                .and_then(|v| v.into_string().ok())
                .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|v| v.parse::<u32>().ok())
                .filter(|n| (1..=native::MAX_LAYOUT_CYCLE_FRAMES).contains(n))
                .ok_or("layout-cycle frames-per-layout must be an integer in 1..=240")?;
            if args.next().is_some() {
                return Err("no additional paths, endpoint or arguments accepted".into());
            }
            native::run_layout_cycle(driver, count)
        }
        Some(mode) if mode.to_str() == Some("--device-cycle") => {
            let count = args
                .next()
                .and_then(|v| v.into_string().ok())
                .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|v| v.parse::<u32>().ok())
                .filter(|n| (1..=native::MAX_LAYOUT_CYCLE_FRAMES).contains(n))
                .ok_or("device-cycle frames-per-device must be an integer in 1..=240")?;
            if args.next().is_some() {
                return Err("no additional paths, endpoint or arguments accepted".into());
            }
            native::run_device_cycle(driver, count)
        }
        Some(_) => Err("no additional paths, endpoint or arguments accepted".into()),
    }
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    Err("owned runtime graph requires Windows x64; no native work ran".into())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("FAIL: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
