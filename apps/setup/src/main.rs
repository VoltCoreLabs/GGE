#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    {
        gge_setup::ui::run()
    }
    #[cfg(not(windows))]
    {
        eprintln!("GGE Setup is supported only on Windows.");
        std::process::ExitCode::FAILURE
    }
}
