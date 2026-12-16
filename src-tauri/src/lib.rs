//! xvv — V380 / Macrovideo LAN toolkit (Tauri backend).

pub mod auth;
pub mod commands;
pub mod credentials;
pub mod error;
#[cfg(target_os = "linux")]
mod linux_audio;
pub mod mic;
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
            commands::app_status,
            commands::check_password_policy,
            commands::setup_app_password,
            commands::unlock,
            commands::lock_app,
            commands::change_app_password,
            commands::reset_app_configuration,
            commands::save_credential,
            commands::load_credential,
            commands::list_credentials,
            commands::delete_credential,
            commands::start_stream,
            commands::stop_stream,
            commands::stream_status,
            commands::ptz_move,
            commands::set_light,
            commands::set_night_vision,
            commands::set_sound,
            commands::recover_audio_output,
            commands::start_talk,
            commands::talk_status,
            commands::stop_talk,
        ])
        .setup(|_app| {
            // Discovery starts from the UI once the app is unlocked.
            Ok(())
        })
        .build(tauri::generate_context!("tauri.conf.json"))
        .expect("failed to build tauri app")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { .. } = event {
                let state = app.state::<AppState>();
                if let Ok(mut guard) = state.discovery.lock()
                    && let Some(handle) = guard.take()
                {
                    handle.stop();
                }
                if let Ok(mut guard) = state.stream.lock()
                    && let Some(active) = guard.take()
                {
                    active.handle.stop();
                }
                if let Ok(mut guard) = state.talk.lock()
                    && let Some(active) = guard.take()
                {
                    active.handle.stop();
                }
            }
        });
}
