//! Explicit standalone native G10 owner for a trusted development bundle.
//! It never discovers game data or claims applied runtime capabilities.
#![forbid(unsafe_op_in_unsafe_fn)]
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "owned_material_lighting/native.rs"]
mod native;

fn main() -> std::process::ExitCode {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        match native::run_cli(std::env::args_os().skip(1)) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("owned material lighting: {error}");
                std::process::ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        eprintln!("owned material lighting requires Windows x64; no native work ran");
        std::process::ExitCode::FAILURE
    }
}
