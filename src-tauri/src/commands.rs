//! Tauri command surface (thin wrappers over the tested core).

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_store::StoreExt;

use crate::auth::{self, KEY_LEN};
use crate::credentials::{self, CredentialView, StoredCredential};
use crate::error::XvvError;
use crate::net::discover_svc::{self, DeviceSnapshot, DiscoveryConfig};
use crate::protocol::login::{self, LoginSession};
use crate::state::AppState;

/// Start (or restart) the background discovery service.
#[tauri::command]
pub async fn start_discovery(app: AppHandle, state: State<'_, AppState>) -> Result<(), XvvError> {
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

// ---------------------------------------------------------------------------
// Application password / vault
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    /// A password has been configured.
    pub initialized: bool,
    /// The vault key is present in memory.
    pub unlocked: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordPolicyCheck {
    pub ok: bool,
    pub violations: Vec<String>,
}

#[tauri::command]
pub fn app_status(app: AppHandle, state: State<'_, AppState>) -> Result<AppStatus, XvvError> {
    let initialized = auth::load_record(&app)?.is_some();
    let unlocked = state
        .vault_key
        .lock()
        .map(|g| g.is_some())
        .unwrap_or(false);
    Ok(AppStatus {
        initialized,
        unlocked,
    })
}

#[tauri::command]
pub fn check_password_policy(password: String) -> PasswordPolicyCheck {
    let violations = auth::policy_violations(&password);
    PasswordPolicyCheck {
        ok: violations.is_empty(),
        violations: violations.into_iter().map(String::from).collect(),
    }
}

/// First-run setup: validate the policy, persist the hash, unlock the vault.
#[tauri::command]
pub fn setup_app_password(
    app: AppHandle,
    state: State<'_, AppState>,
    password: String,
    confirm: String,
) -> Result<(), XvvError> {
    if auth::load_record(&app)?.is_some() {
        return Err(XvvError::Config("password already configured".into()));
    }
    if password != confirm {
        return Err(XvvError::Config("passwords do not match".into()));
    }
    let violations = auth::policy_violations(&password);
    if !violations.is_empty() {
        return Err(XvvError::Config(format!(
            "password policy: {}",
            violations.join(",")
        )));
    }
    let record = auth::create_record(&password)?;
    let key = auth::derive_key(&record, &password)?;
    auth::write_record(&app, &record)?;
    *state
        .vault_key
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))? = Some(key);
    Ok(())
}

/// Verify the app password. On success the vault key stays in memory.
#[tauri::command]
pub fn unlock(
    app: AppHandle,
    state: State<'_, AppState>,
    password: String,
) -> Result<bool, XvvError> {
    let Some(record) = auth::load_record(&app)? else {
        return Err(XvvError::Config("no password configured".into()));
    };
    if !auth::verify_record(&record, &password) {
        return Ok(false);
    }
    let key = auth::derive_key(&record, &password)?;
    *state
        .vault_key
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))? = Some(key);
    Ok(true)
}

/// Drop the vault key. Credentials stay on disk but cannot be read.
#[tauri::command]
pub fn lock_app(state: State<'_, AppState>) -> Result<(), XvvError> {
    *state
        .vault_key
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))? = None;
    Ok(())
}

/// Change the app password and re-encrypt stored camera credentials.
#[tauri::command]
pub fn change_app_password(
    app: AppHandle,
    state: State<'_, AppState>,
    current: String,
    password: String,
    confirm: String,
) -> Result<(), XvvError> {
    let Some(record) = auth::load_record(&app)? else {
        return Err(XvvError::Config("no password configured".into()));
    };
    if !auth::verify_record(&record, &current) {
        return Err(XvvError::Config("current password is wrong".into()));
    }
    if password != confirm {
        return Err(XvvError::Config("passwords do not match".into()));
    }
    let violations = auth::policy_violations(&password);
    if !violations.is_empty() {
        return Err(XvvError::Config(format!(
            "password policy: {}",
            violations.join(",")
        )));
    }

    let old_key: [u8; KEY_LEN] = auth::derive_key(&record, &current)?;
    let new_record = auth::create_record(&password)?;
    let new_key = auth::derive_key(&new_record, &password)?;

    credentials::reencrypt_all(&app, &old_key, &new_key)?;
    auth::write_record(&app, &new_record)?;
    *state
        .vault_key
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))? = Some(new_key);
    Ok(())
}

/// Danger zone: delete every stored setting and credential.
#[tauri::command]
pub fn reset_app_configuration(app: AppHandle, state: State<'_, AppState>) -> Result<(), XvvError> {
    *state
        .vault_key
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))? = None;
    let store = app
        .store(auth::STORE_FILE)
        .map_err(|e| XvvError::Config(format!("open store: {e}")))?;
    store.clear();
    store
        .save()
        .map_err(|e| XvvError::Config(format!("save store: {e}")))
}

// ---------------------------------------------------------------------------
// Camera credentials (encrypted at rest)
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn save_credential(
    app: AppHandle,
    state: State<'_, AppState>,
    dev_id: u32,
    username: String,
    password: String,
) -> Result<(), XvvError> {
    let key = state.key()?;
    credentials::save_credential(&app, &key, dev_id, &username, &password)
}

#[tauri::command]
pub fn load_credential(
    app: AppHandle,
    state: State<'_, AppState>,
    dev_id: u32,
) -> Result<Option<CredentialView>, XvvError> {
    let key = state.key()?;
    credentials::load_credential(&app, &key, dev_id)
}

#[tauri::command]
pub fn list_credentials(app: AppHandle) -> Result<Vec<StoredCredential>, XvvError> {
    credentials::list_credentials(&app)
}

#[tauri::command]
pub fn delete_credential(app: AppHandle, dev_id: u32) -> Result<(), XvvError> {
    credentials::delete_credential(&app, dev_id)
}
