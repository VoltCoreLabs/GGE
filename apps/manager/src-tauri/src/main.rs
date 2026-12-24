#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod preset_store;
#[cfg(windows)]
mod runtime_live;

#[cfg(windows)]
mod native {
    use super::preset_store::{self, EditRequest, LocalError, LocalSnapshot, RecoveryExport};
    use super::runtime_live::{
        self, ApplyRequest, BridgeError, ResetRequest, RuntimeAck, RuntimeSnapshot, SaveOutcome,
        SaveRequest,
    };
    use tauri::Manager;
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

    // Resolve only the OS local-data root. The storage library creates/reopens a fixed
    // app identifier with anchored checks. No frontend path, process or game command.
    #[tauri::command]
    fn preset_local_open(app: tauri::AppHandle) -> Result<LocalSnapshot, LocalError> {
        let root = app
            .path()
            .local_data_dir()
            .map_err(|_| LocalError::Unavailable)?;
        preset_store::open_local(&root)
    }
    #[tauri::command]
    fn preset_local_change(
        app: tauri::AppHandle,
        request: EditRequest,
    ) -> Result<LocalSnapshot, LocalError> {
        let root = app
            .path()
            .local_data_dir()
            .map_err(|_| LocalError::Unavailable)?;
        preset_store::edit_local(&root, request)
    }
    #[tauri::command]
    fn preset_local_recover(
        app: tauri::AppHandle,
        profile: Option<String>,
    ) -> Result<RecoveryExport, LocalError> {
        let root = app
            .path()
            .local_data_dir()
            .map_err(|_| LocalError::Unavailable)?;
        preset_store::recover_local(&root, profile.as_deref())
    }

    // Every explicit owned-lab invocation uses a native blocking worker; the WebView
    // never receives a pipe handle, endpoint, process name or arbitrary command.
    #[tauri::command]
    async fn runtime_lab_connect() -> Result<RuntimeSnapshot, BridgeError> {
        tauri::async_runtime::spawn_blocking(runtime_live::connect)
            .await
            .map_err(|_| BridgeError::Unavailable)?
    }
    #[tauri::command]
    async fn runtime_lab_refresh(session_id: String) -> Result<RuntimeSnapshot, BridgeError> {
        tauri::async_runtime::spawn_blocking(move || runtime_live::refresh(&session_id))
            .await
            .map_err(|_| BridgeError::Unavailable)?
    }
    #[tauri::command]
    async fn runtime_lab_apply(request: ApplyRequest) -> Result<RuntimeAck, BridgeError> {
        tauri::async_runtime::spawn_blocking(move || runtime_live::apply(request))
            .await
            .map_err(|_| BridgeError::Uncertain)?
    }
    #[tauri::command]
    async fn runtime_lab_reset(request: ResetRequest) -> Result<RuntimeAck, BridgeError> {
        tauri::async_runtime::spawn_blocking(move || runtime_live::reset(request))
            .await
            .map_err(|_| BridgeError::Uncertain)?
    }
    #[tauri::command]
    async fn runtime_lab_save(
        app: tauri::AppHandle,
        request: SaveRequest,
    ) -> Result<SaveOutcome, BridgeError> {
        let root = app
            .path()
            .local_data_dir()
            .map_err(|_| BridgeError::LocalUnavailable)?;
        tauri::async_runtime::spawn_blocking(move || runtime_live::save(&root, request))
            .await
            .map_err(|_| BridgeError::Uncertain)?
    }

    pub fn run() {
        tauri::Builder::default()
            .invoke_handler(tauri::generate_handler![
                manager_status,
                preset_local_open,
                preset_local_change,
                preset_local_recover,
                runtime_lab_connect,
                runtime_lab_refresh,
                runtime_lab_apply,
                runtime_lab_reset,
                runtime_lab_save
            ])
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
