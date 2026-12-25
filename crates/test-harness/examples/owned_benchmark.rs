//! Explicit standalone matched native workload; not a game, effect or FPS test.
#![forbid(unsafe_op_in_unsafe_fn)]
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "owned_benchmark/native.rs"]
mod native;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
#[path = "owned_benchmark/report.rs"]
mod report;

fn main() -> std::process::ExitCode {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        let result = report::Config::parse(std::env::args().skip(1)).and_then(native::run_cli);
        match result {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("owned benchmark: {error}");
                std::process::ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        eprintln!("owned benchmark requires Windows x64; no measurements collected");
        std::process::ExitCode::FAILURE
    }
}
