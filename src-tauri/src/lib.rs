//! xvv — V380 / Macrovideo LAN toolkit (Tauri backend).

pub mod commands;
pub mod credentials;
pub mod error;
pub mod net;
pub mod protocol;
pub mod state;

use tauri::Manager;

use state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_store::Builder::default().build())
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            commands::start_discovery,
            commands::stop_discovery,
            commands::list_devices,
            commands::login,
            commands::save_credential,
            commands::load_credential,
            commands::list_credentials,
            commands::delete_credential,
        ])
        .setup(|app| {
            // Auto-start discovery so the device list populates without user input.
            let handle = app.handle().clone();
            if let Err(e) = commands::start_discovery(
                handle,
                app.state::<AppState>(),
            ) {
                eprintln!("failed to start discovery: {e}");
            }
            Ok(())
        })
        .build(tauri::generate_context!("tauri.conf.json"))
        .expect("failed to build tauri app")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { .. } = event
                && let Ok(mut guard) = app.state::<AppState>().discovery.lock()
                && let Some(handle) = guard.take()
            {
                handle.stop();
            }
        });
}
