#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod native {
    /// This describes the local manager process, never a scan or test of a running game.
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ManagerStatus {
        schema_version: u32,
        manager_version: &'static str,
        target: &'static str,
        runtime_link: &'static str,
    }

    #[tauri::command]
    fn manager_status() -> ManagerStatus {
        ManagerStatus {
            schema_version: 1,
            manager_version: env!("CARGO_PKG_VERSION"),
            target: "legacy_d3d11",
            runtime_link: "not_connected",
        }
    }

    pub fn run() {
        tauri::Builder::default()
            .invoke_handler(tauri::generate_handler![manager_status])
            .run(tauri::generate_context!())
            .expect("GGE Manager could not start its native window");
    }
}
#[cfg(windows)]
fn main() {
    native::run();
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("GGE Manager requires Windows x64; use the web preview to inspect the design.");
    std::process::ExitCode::FAILURE
}
