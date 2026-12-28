//! Explicit standalone Master-only owned overlay development preview.
//! No GTA access/installation, automatic endpoint connection or global input.
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "owned_overlay_preview/bridge.rs"]
mod bridge;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "owned_overlay_preview/native.rs"]
mod native;

fn main() -> std::process::ExitCode {
    if std::env::args_os().len() != 1 {
        eprintln!(
            "No arguments. Start the explicit owned local peer separately; F10 opens, F9 reads."
        );
        return std::process::ExitCode::FAILURE;
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        match native::run() {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Owned overlay preview stopped: {error}");
                std::process::ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        eprintln!("Owned overlay preview requires Windows x64.");
        std::process::ExitCode::FAILURE
    }
}
