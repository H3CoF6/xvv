//! Tauri command surface (thin wrappers over the tested core).

use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Emitter, State};

use crate::credentials::{self, StoredCredential};
use crate::error::XvvError;
use crate::net::discover_svc::{self, DeviceSnapshot, DiscoveryConfig};
use crate::protocol::login::{self, LoginSession};
use crate::state::AppState;

/// Start (or restart) the background discovery service.
#[tauri::command]
pub fn start_discovery(app: AppHandle, state: State<'_, AppState>) -> Result<(), XvvError> {
    let mut guard = state
        .discovery
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))?;
    if guard.is_some() {
        return Ok(());
    }

    let sink_app = app.clone();
    let sink: discover_svc::EventSink = Arc::new(move |delta| {
        let _ = sink_app.emit("discovery://changed", &delta);
    });

    let handle = discover_svc::spawn(DiscoveryConfig::default(), sink)?;
    *guard = Some(handle);
    Ok(())
}

/// Stop the background discovery service.
#[tauri::command]
pub fn stop_discovery(state: State<'_, AppState>) -> Result<(), XvvError> {
    let mut guard = state
        .discovery
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))?;
    if let Some(handle) = guard.take() {
        handle.stop();
    }
    Ok(())
}

/// Snapshot of the current device table.
#[tauri::command]
pub fn list_devices(state: State<'_, AppState>) -> Result<Vec<DeviceSnapshot>, XvvError> {
    let guard = state
        .discovery
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))?;
    Ok(guard.as_ref().map(|h| h.snapshot()).unwrap_or_default())
}

/// Perform a login handshake against a device.
#[tauri::command]
pub async fn login(
    ip: String,
    dev_id: u32,
    username: String,
    password: String,
) -> Result<LoginSession, XvvError> {
    let ip: std::net::IpAddr = ip
        .parse()
        .map_err(|_| XvvError::Network(format!("invalid ip: {ip}")))?;
    login::login(ip, dev_id, &username, &password, Duration::from_secs(5)).await
}

#[tauri::command]
pub fn save_credential(app: AppHandle, cred: StoredCredential) -> Result<(), XvvError> {
    credentials::save_credential(&app, &cred)
}

#[tauri::command]
pub fn load_credential(app: AppHandle, dev_id: u32) -> Result<Option<StoredCredential>, XvvError> {
    Ok(credentials::load_credential(&app, dev_id))
}

#[tauri::command]
pub fn list_credentials(app: AppHandle) -> Result<Vec<StoredCredential>, XvvError> {
    Ok(credentials::list_credentials(&app))
}

#[tauri::command]
pub fn delete_credential(app: AppHandle, dev_id: u32) -> Result<(), XvvError> {
    credentials::delete_credential(&app, dev_id)
}
