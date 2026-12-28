#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod advanced_diagnostics;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod diagnostic_export;
#[cfg(windows)]
mod diagnostics;
#[cfg(windows)]
mod editor;
#[cfg(windows)]
mod history_preview;
#[cfg(windows)]
mod lab_diagnostics;
#[cfg(windows)]
mod language_preference;
#[cfg(windows)]
mod offline_support;
#[cfg(windows)]
mod owned_gpu_history;
#[cfg(windows)]
mod parameter_controls;
#[cfg(windows)]
mod preset_compare;
#[cfg(windows)]
mod preset_files;
#[cfg(windows)]
mod preset_store;
#[cfg(windows)]
mod profile_removal;
#[cfg(windows)]
mod release_preflight;
#[cfg(windows)]
mod runtime_live;
#[cfg(windows)]
mod selected_json;
#[cfg(windows)]
mod semantics;
#[cfg(windows)]
mod state;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    desktop::run()
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("GGE Manager requires Windows x64.");
    std::process::ExitCode::FAILURE
}
