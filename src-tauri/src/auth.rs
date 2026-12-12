//! Application-level password: hashing, policy, and key derivation.
//!
//! The app password protects the local vault. It is never stored. A PHC string
//! (`argon2id`) is kept in `settings.json` for verification, plus a random
//! `key_salt` used with PBKDF2-HMAC-SHA256 to derive the AES-256 vault key.

use argon2::password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, SaltString};
use argon2::{Argon2, PasswordVerifier};
use base64::Engine;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

use crate::error::XvvError;

pub const STORE_FILE: &str = "settings.json";
const AUTH_KEY: &str = "auth";
const KDF_ITERATIONS: u32 = 210_000;
pub const KEY_LEN: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthRecord {
    /// argon2id PHC string (contains its own salt).
    pub phc: String,
    /// base64 salt for PBKDF2 vault key derivation.
    pub key_salt: String,
    pub created_at_ms: i64,
}

/// Human-readable policy violations; empty when the password is acceptable.
pub fn policy_violations(password: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    if password.chars().count() < 8 {
        out.push("length");
    }
    if !password.chars().any(|c| c.is_ascii_lowercase()) {
        out.push("lowercase");
    }
    if !password.chars().any(|c| c.is_ascii_uppercase()) {
        out.push("uppercase");
    }
    if !password.chars().any(|c| c.is_ascii_digit()) {
        out.push("digit");
    }
    if !password.chars().any(|c| !c.is_ascii_alphanumeric()) {
        out.push("symbol");
    }
    out
}

pub fn create_record(password: &str) -> Result<AuthRecord, XvvError> {
    let salt = SaltString::generate(&mut OsRng);
    let phc = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| XvvError::Crypto(format!("hash password: {e}")))?
        .to_string();
    let mut salt_bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut salt_bytes);
    let key_salt = base64::engine::general_purpose::STANDARD.encode(salt_bytes);
    Ok(AuthRecord {
        phc,
        key_salt,
        created_at_ms: chrono::Utc::now().timestamp_millis(),
    })
}

pub fn verify_record(record: &AuthRecord, password: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(&record.phc) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

/// Derive the 32-byte vault key from the app password and the stored salt.
pub fn derive_key(record: &AuthRecord, password: &str) -> Result<[u8; KEY_LEN], XvvError> {
    let salt = base64::engine::general_purpose::STANDARD
        .decode(&record.key_salt)
        .map_err(|e| XvvError::Crypto(format!("decode key salt: {e}")))?;
    let mut key = [0u8; KEY_LEN];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(
        password.as_bytes(),
        &salt,
        KDF_ITERATIONS,
        &mut key,
    );
    Ok(key)
}

pub fn load_record(app: &AppHandle) -> Result<Option<AuthRecord>, XvvError> {
    let store = app
        .store(STORE_FILE)
        .map_err(|e| XvvError::Config(format!("open store: {e}")))?;
    match store.get(AUTH_KEY) {
        Some(value) => serde_json::from_value(value)
            .map(Some)
            .map_err(|e| XvvError::Config(format!("decode auth: {e}"))),
        None => Ok(None),
    }
}

pub fn write_record(app: &AppHandle, record: &AuthRecord) -> Result<(), XvvError> {
    let store = app
        .store(STORE_FILE)
        .map_err(|e| XvvError::Config(format!("open store: {e}")))?;
    let value =
        serde_json::to_value(record).map_err(|e| XvvError::Config(format!("encode auth: {e}")))?;
    store.set(AUTH_KEY, value);
    store
        .save()
        .map_err(|e| XvvError::Config(format!("save store: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_rejects_weak() {
        assert!(policy_violations("short").contains(&"length"));
        assert!(policy_violations("alllower1!").contains(&"uppercase"));
        assert!(policy_violations("ALLUPPER1!").contains(&"lowercase"));
        assert!(policy_violations("NoDigits!").contains(&"digit"));
        assert!(policy_violations("NoSymbols1").contains(&"symbol"));
        assert!(policy_violations("GoodPassw0rd!").is_empty());
    }

    #[test]
    fn hash_roundtrip_and_key() {
        let rec = create_record("GoodPassw0rd!").unwrap();
        assert!(verify_record(&rec, "GoodPassw0rd!"));
        assert!(!verify_record(&rec, "GoodPassw0rd?"));
        let k = derive_key(&rec, "GoodPassw0rd!").unwrap();
        let k2 = derive_key(&rec, "GoodPassw0rd!").unwrap();
        assert_eq!(k, k2);
    }
}
