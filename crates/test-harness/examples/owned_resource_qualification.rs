//! Explicit owned native format/allocation qualification; no game capability.
#![forbid(unsafe_op_in_unsafe_fn)]
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "owned_resource_qualification/native.rs"]
mod native;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
#[path = "owned_resource_qualification/report.rs"]
mod report;
fn main() -> std::process::ExitCode {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        let result = report::Driver::parse(std::env::args_os().skip(1)).and_then(native::run_cli);
        match result {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("owned resource qualification: {error}");
                std::process::ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        eprintln!("owned resource qualification requires Windows x64; no native observations");
        std::process::ExitCode::FAILURE
    }
}
