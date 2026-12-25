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
        _ => return Err("usage: owned_runtime_graph --warp | --hardware".into()),
    };
    if args.next().is_some() {
        return Err("no additional paths, endpoint or arguments accepted".into());
    }
    native::run(driver)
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
