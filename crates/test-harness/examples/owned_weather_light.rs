//! Explicit owner of a synthetic G11 component-light transition; no game access.
#![forbid(unsafe_op_in_unsafe_fn)]
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "owned_weather_light/native.rs"]
mod native;

fn main() -> std::process::ExitCode {
    #[cfg(all(windows, target_arch = "x86_64"))]
    match native::run(std::env::args_os().skip(1)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("owned weather light: {e}");
            std::process::ExitCode::FAILURE
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        eprintln!("owned weather light requires Windows x64; no native work ran");
        std::process::ExitCode::FAILURE
    }
}
