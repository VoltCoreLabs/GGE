#[cfg(any(all(windows, target_arch = "x86_64"), test))]
mod fixture;
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
mod frame_model;
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
mod lit_model;
#[cfg(all(windows, target_arch = "x86_64"))]
mod native;
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
mod scene_model;
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
mod surface_model;

use std::process::ExitCode;

const USAGE: &str = "gge-test-harness [--warp] [--debug-layer] [--offscreen-only]\nDefault: Windows x64 hardware D3D11. --warp explicitly selects software. No silent fallback. Default also exercises a hidden owned HWND; --offscreen-only runs no window test.";

#[derive(Default)]
struct Options {
    warp: bool,
    debug: bool,
    offscreen_only: bool,
}

fn entry() -> Result<(), String> {
    let mut options = Options::default();
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("--warp") if !options.warp => options.warp = true,
            Some("--debug-layer") if !options.debug => options.debug = true,
            Some("--offscreen-only") if !options.offscreen_only => options.offscreen_only = true,
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => return Err(format!("unknown or duplicate argument: {arg:?}\n{USAGE}")),
        }
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    return native::run(options);
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    Err("D3D11 fixture requires Windows x64; no GPU test ran".into())
}

fn main() -> ExitCode {
    match entry() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("FAIL: {message}");
            ExitCode::FAILURE
        }
    }
}
