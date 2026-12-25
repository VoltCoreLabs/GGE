//! Explicit private D3D11/DXGI call-boundary trace, not displayed FPS.
#![forbid(unsafe_op_in_unsafe_fn)]
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "owned_present_trace/native.rs"]
mod native;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
#[path = "owned_present_trace/trace.rs"]
mod trace;
fn main() -> std::process::ExitCode {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        let result = trace::Driver::parse(std::env::args_os().skip(1)).and_then(native::run_cli);
        match result {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("owned present trace: {error}");
                std::process::ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        eprintln!("owned present trace requires Windows x64; no calls measured");
        std::process::ExitCode::FAILURE
    }
}
