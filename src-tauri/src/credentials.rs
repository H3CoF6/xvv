//! Credential persistence via `tauri-plugin-store`.
//!
//! The store is plain JSON managed by the plugin, which resolves the correct
//! per-platform config directory. This is an intranet tool; we intentionally
//! do not use OS keychains so the same code runs everywhere.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

use crate::error::XvvError;

pub const STORE_FILE: &str = "settings.json";
const CREDENTIALS_KEY: &str = "credentials";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoredCredential {
    pub dev_id: u32,
    pub username: String,
    pub password: String,
}

type CredentialMap = HashMap<String, StoredCredential>;

fn load_map(app: &AppHandle) -> Result<CredentialMap, XvvError> {
    let store = app
        .store(STORE_FILE)
        .map_err(|e| XvvError::Config(format!("open store: {e}")))?;
    match store.get(CREDENTIALS_KEY) {
        Some(value) => serde_json::from_value(value)
            .map_err(|e| XvvError::Config(format!("decode credentials: {e}"))),
        None => Ok(HashMap::new()),
    }
}

fn write_map(app: &AppHandle, map: &CredentialMap) -> Result<(), XvvError> {
    let store = app
        .store(STORE_FILE)
        .map_err(|e| XvvError::Config(format!("open store: {e}")))?;
    let value = serde_json::to_value(map)
        .map_err(|e| XvvError::Config(format!("encode credentials: {e}")))?;
    store.set(CREDENTIALS_KEY, value);
    store
        .save()
        .map_err(|e| XvvError::Config(format!("save store: {e}")))
}

pub fn save_credential(app: &AppHandle, cred: &StoredCredential) -> Result<(), XvvError> {
    let mut map = load_map(app)?;
    map.insert(cred.dev_id.to_string(), cred.clone());
    write_map(app, &map)
}

pub fn load_credential(app: &AppHandle, dev_id: u32) -> Option<StoredCredential> {
    load_map(app)
        .ok()
        .and_then(|m| m.get(&dev_id.to_string()).cloned())
}

pub fn list_credentials(app: &AppHandle) -> Vec<StoredCredential> {
    load_map(app)
        .map(|m| m.into_values().collect())
        .unwrap_or_default()
}

pub fn delete_credential(app: &AppHandle, dev_id: u32) -> Result<(), XvvError> {
    let mut map = load_map(app)?;
    map.remove(&dev_id.to_string());
    write_map(app, &map)
}
