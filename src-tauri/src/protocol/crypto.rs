//! Password crypto used by the V380 login handshake.
//!
//! Wire scheme (verified against the vendor app):
//! ```text
//! inner = AES-128-ECB(PKCS5(password), key = "macrovideo+*#!^@")
//! outer = AES-128-ECB(PKCS5(inner),    key = 16-char randomKey)
//! ```
//! PKCS5/PKCS7 padding is mandatory — zero padding silently fails on real
//! hardware (the camera reports a wrong password).
//!
//! Additionally, passwords longer than 28 bytes are transformed first:
//! `password = base64(lowercase_hex(md5(password)))`.

use aes::Aes128;
use base64::Engine;
use cipher::block_padding::Pkcs7;
use cipher::{BlockDecryptMut, BlockEncryptMut, KeyInit};
use md5::{Digest, Md5};
use rand::Rng;
use rand::distributions::Alphanumeric;

use crate::error::XvvError;

/// Hard-coded AES key shared by every camera of this family.
pub const PASSWORD_KEY: &[u8; 16] = b"macrovideo+*#!^@";

/// Threshold above which the password is md5/base64-normalised.
const LONG_PASSWORD_THRESHOLD: usize = 28;

/// AES-128-ECB encrypt with PKCS7 padding.
pub fn aes128_ecb_encrypt(key: &[u8; 16], plaintext: &[u8]) -> Vec<u8> {
    Aes128::new(key.into()).encrypt_padded_vec_mut::<Pkcs7>(plaintext)
}

/// AES-128-ECB decrypt with PKCS7 padding removal.
pub fn aes128_ecb_decrypt(key: &[u8; 16], ciphertext: &[u8]) -> Result<Vec<u8>, XvvError> {
    Aes128::new(key.into())
        .decrypt_padded_vec_mut::<Pkcs7>(ciphertext)
        .map_err(|e| XvvError::Crypto(format!("decrypt: {e}")))
}

/// 16 random ASCII alphanumeric characters.
pub fn random_key() -> [u8; 16] {
    let mut rng = rand::thread_rng();
    let s: String = (&mut rng)
        .sample_iter(&Alphanumeric)
        .take(16)
        .map(char::from)
        .collect();
    let mut out = [0u8; 16];
    out.copy_from_slice(s.as_bytes());
    out
}

/// Apply the >28-byte password transform, returning the bytes that go on the wire.
pub fn normalize_password(password: &str) -> Vec<u8> {
    if password.len() > LONG_PASSWORD_THRESHOLD {
        let digest = Md5::digest(password.as_bytes());
        let hex = hex::encode(digest);
        base64::engine::general_purpose::STANDARD.encode(hex).into_bytes()
    } else {
        password.as_bytes().to_vec()
    }
}

/// Full double-encryption of the password with the given random key.
pub fn encrypt_password(password: &str, random_key: &[u8; 16]) -> Vec<u8> {
    let normalized = normalize_password(password);
    let inner = aes128_ecb_encrypt(PASSWORD_KEY, &normalized);
    aes128_ecb_encrypt(random_key, &inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkcs7_always_pads() {
        // AES output is always a multiple of 16, and a full block is added
        // when the input is already aligned (PKCS7 semantics).
        assert_eq!(aes128_ecb_encrypt(PASSWORD_KEY, b"0123456789abcdef").len(), 32);
        assert_eq!(aes128_ecb_encrypt(PASSWORD_KEY, b"short").len(), 16);
    }

    #[test]
    fn roundtrip() {
        let key = b"0123456789abcdef";
        let ct = aes128_ecb_encrypt(key, b"hello world");
        let pt = aes128_ecb_decrypt(key, &ct).unwrap();
        assert_eq!(pt, b"hello world");
    }

    #[test]
    fn long_password_transform() {
        // 32 chars > 28 -> base64(lowercase_hex(md5))
        let pw = "abcdefghijklmnopqrstuvwxyz012345";
        let got = normalize_password(pw);
        let expected = base64::engine::general_purpose::STANDARD
            .encode(hex::encode(Md5::digest(pw.as_bytes())))
            .into_bytes();
        assert_eq!(got, expected);
    }

    #[test]
    fn short_password_untouched() {
        assert_eq!(normalize_password("admin"), b"admin");
    }

    #[test]
    fn encrypted_password_length() {
        let rk = b"0123456789abcdef";
        // short password -> 16B inner -> 32B outer
        assert_eq!(encrypt_password("admin", rk).len(), 32);
        // long password -> base64 string -> inner 48/64 -> outer 64/80
        let got = encrypt_password("abcdefghijklmnopqrstuvwxyz012345", rk);
        assert!(got.len().is_multiple_of(16));
    }
}
