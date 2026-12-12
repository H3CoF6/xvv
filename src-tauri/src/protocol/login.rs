//! V380 login handshake (TCP :8800).
//!
//! Request is a fixed 256-byte frame:
//! ```text
//! [0:4]    u32 LE = 1167        session constant
//! [4:8]    u32 LE = 120         login sub-command
//! [8]      u8     = 31          protocol version
//! [9:13]   u32 LE = 10          account type
//! [13:17]  u32 LE = dev_id
//! [17:36]  "YYYY-MM-DD HH:MM:SS"
//! [49:..]  username (zero padded up to 81)
//! [81:97]  16-char random key
//! [97:..]  encrypted password (PKCS5, up to 48 bytes for short passwords)
//! ```
//!
//! Response is 256 bytes:
//! ```text
//! [0:4]    u32 LE = 1168
//! [4:8]    u32 LE = 1001 success / 1011 no user / 1012 bad password / 1018 dev_id mismatch
//! [8:12]   u32 LE = result value (0)
//! [12]     u8     = 31
//! [13:17]  u32 LE = sid
//! [17:21]  u32 LE = token
//! [26:58]  "<devID>.nvdvr.net"
//! ```

use std::net::IpAddr;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::error::XvvError;
use crate::protocol::crypto;

pub const LOGIN_CMD: u32 = 1167;
pub const LOGIN_SUBCMD: u32 = 120;
pub const LOGIN_RESPONSE: u32 = 1168;
pub const MAIN_PORT: u16 = 8800;

pub const CODE_SUCCESS: u32 = 1001;
pub const CODE_NO_USER: u32 = 1011;
pub const CODE_WRONG_PASSWORD: u32 = 1012;
pub const CODE_DEVICE_ID_MISMATCH: u32 = 1018;

const PACKET_LEN: usize = 256;
const USER_OFFSET: usize = 49;
const USER_END: usize = 81;
const RANDOM_KEY_OFFSET: usize = 81;
const RANDOM_KEY_END: usize = 97;
const PASSWORD_OFFSET: usize = 97;
const DOMAIN_RANGE: std::ops::Range<usize> = 27..59;

/// Semantic login result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginResult {
    Success,
    NoSuchUser,
    WrongPassword,
    DeviceIdMismatch,
    Other(u32),
}

impl LoginResult {
    pub fn from_code(code: u32) -> Self {
        match code {
            CODE_SUCCESS => LoginResult::Success,
            CODE_NO_USER => LoginResult::NoSuchUser,
            CODE_WRONG_PASSWORD => LoginResult::WrongPassword,
            CODE_DEVICE_ID_MISMATCH => LoginResult::DeviceIdMismatch,
            other => LoginResult::Other(other),
        }
    }

    pub fn is_success(&self) -> bool {
        matches!(self, LoginResult::Success)
    }
}

/// Session data returned by a successful login.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LoginSession {
    pub dev_id: u32,
    pub sid: u32,
    pub token: u32,
    pub domain: String,
    pub result: LoginResultWire,
}

/// Convenience mirror of [`LoginResult`] that carries the raw code for the UI.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct LoginResultWire {
    pub code: u32,
    pub ok: bool,
}

impl From<LoginResult> for LoginResultWire {
    fn from(r: LoginResult) -> Self {
        LoginResultWire {
            code: match r {
                LoginResult::Success => CODE_SUCCESS,
                LoginResult::NoSuchUser => CODE_NO_USER,
                LoginResult::WrongPassword => CODE_WRONG_PASSWORD,
                LoginResult::DeviceIdMismatch => CODE_DEVICE_ID_MISMATCH,
                LoginResult::Other(c) => c,
            },
            ok: r.is_success(),
        }
    }
}

/// Build the fixed 256-byte login frame.
pub fn build_login_request(
    dev_id: u32,
    username: &str,
    password: &str,
    now: chrono::DateTime<chrono::Local>,
    random_key: &[u8; 16],
) -> Result<[u8; PACKET_LEN], XvvError> {
    if username.len() > USER_END - USER_OFFSET {
        return Err(XvvError::Protocol(format!(
            "username too long: {} bytes (max {})",
            username.len(),
            USER_END - USER_OFFSET
        )));
    }

    let mut buf = [0u8; PACKET_LEN];
    buf[0..4].copy_from_slice(&LOGIN_CMD.to_le_bytes());
    buf[4..8].copy_from_slice(&LOGIN_SUBCMD.to_le_bytes());
    buf[8] = 31;
    buf[9..13].copy_from_slice(&10u32.to_le_bytes());
    buf[13..17].copy_from_slice(&dev_id.to_le_bytes());

    let stamp = now.format("%Y-%m-%d %H:%M:%S").to_string();
    let stamp_bytes = stamp.as_bytes();
    let stamp_len = stamp_bytes.len().min(36 - 17);
    buf[17..17 + stamp_len].copy_from_slice(&stamp_bytes[..stamp_len]);

    let user_bytes = username.as_bytes();
    buf[USER_OFFSET..USER_OFFSET + user_bytes.len()].copy_from_slice(user_bytes);

    buf[RANDOM_KEY_OFFSET..RANDOM_KEY_END].copy_from_slice(random_key);

    let encrypted = crypto::encrypt_password(password, random_key);
    let max = PACKET_LEN - PASSWORD_OFFSET;
    let n = encrypted.len().min(max);
    buf[PASSWORD_OFFSET..PASSWORD_OFFSET + n].copy_from_slice(&encrypted[..n]);

    Ok(buf)
}

/// Parse a login response frame.
pub fn parse_login_response(buf: &[u8]) -> Result<(LoginResult, LoginSession), XvvError> {
    if buf.len() < DOMAIN_RANGE.end {
        return Err(XvvError::Protocol(format!(
            "login response too short: {} bytes",
            buf.len()
        )));
    }

    let cmd = u32::from_le_bytes(buf[0..4].try_into().unwrap());
    if cmd != LOGIN_RESPONSE {
        return Err(XvvError::Protocol(format!(
            "unexpected response command {cmd}, expected {LOGIN_RESPONSE}"
        )));
    }

    let code = u32::from_le_bytes(buf[4..8].try_into().unwrap());
    let result = LoginResult::from_code(code);
    let sid = u32::from_le_bytes(buf[13..17].try_into().unwrap());
    let token = u32::from_le_bytes(buf[17..21].try_into().unwrap());

    let domain_bytes = &buf[DOMAIN_RANGE];
    let end = domain_bytes
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(domain_bytes.len());
    let domain = String::from_utf8_lossy(&domain_bytes[..end]).trim().to_string();

    Ok((
        result,
        LoginSession {
            dev_id: 0, // filled by the caller which knows the requested id
            sid,
            token,
            domain,
            result: result.into(),
        },
    ))
}

/// Connect, perform the handshake, and return the session (or a non-success
/// result encoded in `session.result`).
pub async fn login(
    ip: IpAddr,
    dev_id: u32,
    username: &str,
    password: &str,
    timeout_duration: Duration,
) -> Result<LoginSession, XvvError> {
    let random_key = crypto::random_key();
    let request = build_login_request(
        dev_id,
        username,
        password,
        chrono::Local::now(),
        &random_key,
    )?;

    let addr = std::net::SocketAddr::new(ip, MAIN_PORT);
    let mut stream = timeout(timeout_duration, TcpStream::connect(addr))
        .await
        .map_err(|_| XvvError::Network(format!("connect to {addr} timed out")))??;
    let _ = stream.set_nodelay(true);

    timeout(timeout_duration, stream.write_all(&request))
        .await
        .map_err(|_| XvvError::Network("login write timed out".to_string()))??;

    let mut buf = [0u8; PACKET_LEN];
    let n = timeout(timeout_duration, read_login_response(&mut stream, &mut buf))
        .await
        .map_err(|_| XvvError::Network("login read timed out".to_string()))??;

    let (_, mut session) = parse_login_response(&buf[..n])?;
    session.dev_id = dev_id;
    Ok(session)
}

async fn read_login_response(
    stream: &mut TcpStream,
    buf: &mut [u8; PACKET_LEN],
) -> std::io::Result<usize> {
    let mut filled = 0usize;
    while filled < PACKET_LEN {
        let n = stream.read(&mut buf[filled..]).await?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

/// Stream decryption key for a later phase: `sid` (LE) + a fixed 12-byte suffix.
/// Result is a full AES-128 key (16 bytes).
pub fn derive_stream_key(sid: u32) -> [u8; 16] {
    let mut key = [0u8; 16];
    key[..4].copy_from_slice(&sid.to_le_bytes());
    key[4..].copy_from_slice(&hex::decode("5c79142c46238161f00d8082").unwrap());
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed_now() -> chrono::DateTime<chrono::Local> {
        use chrono::TimeZone;
        chrono::Local.with_ymd_and_hms(2026, 12, 12, 10, 0, 0).unwrap()
    }

    #[test]
    fn build_request_layout() {
        let rk = *b"0123456789abcdef";
        let pkt = build_login_request(62017641, "h3cof6", "admin", fixed_now(), &rk).unwrap();
        assert_eq!(pkt.len(), 256);
        assert_eq!(u32::from_le_bytes(pkt[0..4].try_into().unwrap()), LOGIN_CMD);
        assert_eq!(u32::from_le_bytes(pkt[4..8].try_into().unwrap()), LOGIN_SUBCMD);
        assert_eq!(pkt[8], 31);
        assert_eq!(u32::from_le_bytes(pkt[9..13].try_into().unwrap()), 10);
        assert_eq!(u32::from_le_bytes(pkt[13..17].try_into().unwrap()), 62017641);
        assert_eq!(&pkt[17..36], b"2026-12-12 10:00:00");
        assert_eq!(&pkt[49..55], b"h3cof6");
        assert_eq!(&pkt[81..97], &rk);
        assert!(pkt[97..].iter().any(|&b| b != 0));
    }

    #[test]
    fn username_too_long_rejected() {
        let rk = *b"0123456789abcdef";
        let long = "a".repeat(40);
        assert!(build_login_request(1, &long, "p", fixed_now(), &rk).is_err());
    }

    #[test]
    fn parse_success() {
        let mut buf = [0u8; 256];
        buf[0..4].copy_from_slice(&1168u32.to_le_bytes());
        buf[4..8].copy_from_slice(&1001u32.to_le_bytes());
        buf[12] = 31;
        buf[13..17].copy_from_slice(&2650u32.to_le_bytes());
        buf[17..21].copy_from_slice(&7142u32.to_le_bytes());
        buf[27..40].copy_from_slice(b"62017641.nvdv");
        let (r, s) = parse_login_response(&buf).unwrap();
        assert!(r.is_success());
        assert_eq!(s.sid, 2650);
        assert_eq!(s.token, 7142);
        assert!(s.domain.starts_with("62017641"));
    }

    #[test]
    fn parse_error_codes() {
        for (code, want) in [
            (1011u32, LoginResult::NoSuchUser),
            (1012, LoginResult::WrongPassword),
            (1018, LoginResult::DeviceIdMismatch),
        ] {
            let mut buf = [0u8; 256];
            buf[0..4].copy_from_slice(&1168u32.to_le_bytes());
            buf[4..8].copy_from_slice(&code.to_le_bytes());
            let (r, _) = parse_login_response(&buf).unwrap();
            assert_eq!(r, want);
        }
    }

    #[test]
    fn parse_rejects_wrong_cmd() {
        let buf = [0u8; 256];
        assert!(parse_login_response(&buf).is_err());
    }

    #[test]
    fn parse_rejects_short() {
        assert!(parse_login_response(&[0u8; 10]).is_err());
    }

    #[test]
    fn stream_key_format() {
        let key = crate::protocol::login::derive_stream_key(2650);
        assert_eq!(key.len(), 16);
        assert_eq!(&key[..4], &2650u32.to_le_bytes());
        assert_eq!(&key[4..], &hex::decode("5c79142c46238161f00d8082").unwrap()[..]);
    }
}
