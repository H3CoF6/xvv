//! Credential persistence via `tauri-plugin-store`.
//!
//! Camera passwords are encrypted with AES-256-GCM. The key is derived from the
//! application password (see `auth.rs`) and only lives in memory while the app
//! is unlocked, so the JSON on disk never contains a clear-text password.

use std::collections::HashMap;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

use crate::auth::KEY_LEN;
use crate::error::XvvError;

pub const STORE_FILE: &str = "settings.json";
const CREDENTIALS_KEY: &str = "credentials";
const ENC_PREFIX: &str = "v1:";

/// On-disk credential. `password` is the encrypted blob, not clear text.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoredCredential {
    pub dev_id: u32,
    pub username: String,
    pub password: String,
}

/// Clear-text credential handed to the UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialView {
    pub dev_id: u32,
    pub username: String,
    pub password: String,
}

type CredentialMap = HashMap<String, StoredCredential>;

fn b64() -> base64::engine::general_purpose::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

fn encrypt(key: &[u8; KEY_LEN], plain: &str) -> Result<String, XvvError> {
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|e| XvvError::Crypto(format!("init cipher: {e}")))?;
    let mut nonce = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce);
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce), plain.as_bytes())
        .map_err(|e| XvvError::Crypto(format!("encrypt credential: {e}")))?;
    Ok(format!("{ENC_PREFIX}{}:{}", b64().encode(nonce), b64().encode(ct)))
}

fn decrypt(key: &[u8; KEY_LEN], blob: &str) -> Result<String, XvvError> {
    let rest = blob
        .strip_prefix(ENC_PREFIX)
        .ok_or_else(|| XvvError::Crypto("unknown credential format".into()))?;
    let (nonce_b64, ct_b64) = rest
        .split_once(':')
        .ok_or_else(|| XvvError::Crypto("malformed credential".into()))?;
    let nonce = b64()
        .decode(nonce_b64)
        .map_err(|e| XvvError::Crypto(format!("decode nonce: {e}")))?;
    let ct = b64()
        .decode(ct_b64)
        .map_err(|e| XvvError::Crypto(format!("decode ciphertext: {e}")))?;
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|e| XvvError::Crypto(format!("init cipher: {e}")))?;
    let plain = cipher
        .decrypt(Nonce::from_slice(&nonce), ct.as_ref())
        .map_err(|e| XvvError::Crypto(format!("decrypt credential: {e}")))?;
    String::from_utf8(plain).map_err(|e| XvvError::Crypto(format!("credential utf8: {e}")))
}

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

/// Encrypt and persist one credential.
pub fn save_credential(
    app: &AppHandle,
    key: &[u8; KEY_LEN],
    dev_id: u32,
    username: &str,
    password: &str,
) -> Result<(), XvvError> {
    let mut map = load_map(app)?;
    map.insert(
        dev_id.to_string(),
        StoredCredential {
            dev_id,
            username: username.to_string(),
            password: encrypt(key, password)?,
        },
    );
    write_map(app, &map)
}

/// Decrypt one credential for the UI.
pub fn load_credential(
    app: &AppHandle,
    key: &[u8; KEY_LEN],
    dev_id: u32,
) -> Result<Option<CredentialView>, XvvError> {
    let map = load_map(app)?;
    let Some(rec) = map.get(&dev_id.to_string()) else {
        return Ok(None);
    };
    Ok(Some(CredentialView {
        dev_id: rec.dev_id,
        username: rec.username.clone(),
        password: decrypt(key, &rec.password)?,
    }))
}

pub fn list_credentials(app: &AppHandle) -> Result<Vec<StoredCredential>, XvvError> {
    let map = load_map(app)?;
    let mut out: Vec<StoredCredential> = map.into_values().collect();
    out.sort_by_key(|c| c.dev_id);
    Ok(out)
}

pub fn delete_credential(app: &AppHandle, dev_id: u32) -> Result<(), XvvError> {
    let mut map = load_map(app)?;
    map.remove(&dev_id.to_string());
    write_map(app, &map)
}

/// Re-encrypt every credential with a new key (used on password change).
pub fn reencrypt_all(
    app: &AppHandle,
    old_key: &[u8; KEY_LEN],
    new_key: &[u8; KEY_LEN],
) -> Result<(), XvvError> {
    let map = load_map(app)?;
    let mut next = HashMap::with_capacity(map.len());
    for (id, rec) in map {
        let plain = decrypt(old_key, &rec.password)?;
        next.insert(
            id,
            StoredCredential {
                dev_id: rec.dev_id,
                username: rec.username,
                password: encrypt(new_key, &plain)?,
            },
        );
    }
    write_map(app, &next)
}

pub fn clear_all(app: &AppHandle) -> Result<(), XvvError> {
    write_map(app, &HashMap::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; KEY_LEN] = [7u8; KEY_LEN];

    #[test]
    fn encrypt_decrypt_roundtrip() {
        let blob = encrypt(&KEY, "s3cret!").unwrap();
        assert!(blob.starts_with(ENC_PREFIX));
        assert_ne!(blob, "s3cret!");
        assert_eq!(decrypt(&KEY, &blob).unwrap(), "s3cret!");
    }

    #[test]
    fn decrypt_with_wrong_key_fails() {
        let blob = encrypt(&KEY, "s3cret!").unwrap();
        let other = [8u8; KEY_LEN];
        assert!(decrypt(&other, &blob).is_err());
    }

    #[test]
    fn nonces_differ() {
        assert_ne!(encrypt(&KEY, "x").unwrap(), encrypt(&KEY, "x").unwrap());
    }
}
