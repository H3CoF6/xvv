//! V380 PLAY handshake (cmd 301 / response 401) and stream start (cmd 303).
//!
//! All frames are fixed 256-byte little-endian buffers. The `handle` written
//! at `[14:18]` is the value the camera returned at `[13:17]` of the login
//! response (called `sid` in [`crate::protocol::login`]); writing any other
//! value makes the camera answer with result code 1018.
//!
//! PLAY request layout:
//! ```text
//! [0:4]    u32 LE = 301        command
//! [4:8]    u32 LE = dev_id
//! [8:12]   u32 LE = channel    normally 0
//! [12:14]  u16 LE = 20         protocol version (21 when login `[12] == 32`)
//! [14:18]  u32 LE = handle     login response [13:17]
//! [22:26]  u32 LE = 4096/4097  audio disabled / enabled
//! [26:30]  u32 LE = 0/1        substream (640x360) / mainstream (2304x1296)
//! [30:32]  u16 LE = 0x0101
//! [32]     u8     = 1
//! ```
//!
//! PLAY response layout (32 bytes on success):
//! ```text
//! [0:4]    u32 LE = 401        command
//! [4:8]    u32 LE = 1001       success
//! [10:14]  u32 LE = width
//! [14:18]  u32 LE = height
//! [18:22]  u32 LE = maxPackSize
//! [22]     u8     = audioFreq flag (1 = 16000 Hz, otherwise 8000 Hz)
//! [23]     u8     = bits
//! [24]     u8     = channels
//! [26]     u8     = devVersion
//! ```
//!
//! Result code `0xFFFF_FFF5` (-11) asks the caller to send cmd 302 first.
//! This camera family does not take that path, so it is surfaced as an error.

use crate::error::XvvError;

pub const PLAY_CMD: u32 = 301;
pub const PLAY_RESPONSE: u32 = 401;
pub const START_STREAM_CMD: u32 = 303;

pub const CODE_SUCCESS: u32 = 1001;
pub const CODE_NEED_VERIFY: u32 = 0xFFFF_FFF5;

/// Default protocol version byte written at `[12:14]`.
pub const PROTOCOL_VERSION: u16 = 20;

/// Stream selector written at `[26:30]`.
pub const STREAM_SUB: u8 = 0;
pub const STREAM_MAIN: u8 = 1;

const PACKET_LEN: usize = 256;
const AUDIO_OFF: u32 = 4096;
const AUDIO_ON: u32 = 4097;

/// Decoded cmd 401 response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayResponse {
    pub width: u32,
    pub height: u32,
    pub max_pack_size: u32,
    /// Sample rate in Hz: 16000 when the flag at `[22]` is 1, else 8000.
    pub audio_freq: u32,
    pub bits: u8,
    pub channels: u8,
    pub dev_version: u8,
}

/// Build a 256-byte PLAY request (cmd 301).
///
/// `stream` should be [`STREAM_SUB`] (0) or [`STREAM_MAIN`] (1); `audio`
/// toggles the media flags at `[22:26]`.
pub fn build_play_request(
    dev_id: u32,
    handle: u32,
    channel: u32,
    stream: u8,
    audio: bool,
) -> [u8; PACKET_LEN] {
    let mut buf = [0u8; PACKET_LEN];
    buf[0..4].copy_from_slice(&PLAY_CMD.to_le_bytes());
    buf[4..8].copy_from_slice(&dev_id.to_le_bytes());
    buf[8..12].copy_from_slice(&channel.to_le_bytes());
    buf[12..14].copy_from_slice(&PROTOCOL_VERSION.to_le_bytes());
    buf[14..18].copy_from_slice(&handle.to_le_bytes());
    let media = if audio { AUDIO_ON } else { AUDIO_OFF };
    buf[22..26].copy_from_slice(&media.to_le_bytes());
    buf[26..30].copy_from_slice(&u32::from(stream).to_le_bytes());
    buf[30..32].copy_from_slice(&0x0101u16.to_le_bytes());
    buf[32] = 1;
    buf
}

/// Build the fixed 256-byte start-stream command (cmd 303).
///
/// The first eight bytes are exactly `2F 01 00 00 01 00 01 00`; the rest is
/// zero. This mirrors the vendor app byte for byte.
pub fn build_start_stream() -> [u8; PACKET_LEN] {
    let mut buf = [0u8; PACKET_LEN];
    buf[0..8].copy_from_slice(&[0x2F, 0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00]);
    buf
}

/// Parse a cmd 401 response.
pub fn parse_play_response(buf: &[u8]) -> Result<PlayResponse, XvvError> {
    const MIN_LEN: usize = 27;
    if buf.len() < MIN_LEN {
        return Err(XvvError::Protocol(format!(
            "play response too short: {} bytes",
            buf.len()
        )));
    }

    let cmd = u32::from_le_bytes(buf[0..4].try_into().unwrap());
    if cmd != PLAY_RESPONSE {
        return Err(XvvError::Protocol(format!(
            "unexpected response command {cmd}, expected {PLAY_RESPONSE}"
        )));
    }

    let code = u32::from_le_bytes(buf[4..8].try_into().unwrap());
    if code == CODE_NEED_VERIFY {
        return Err(XvvError::Protocol(
            "device requires cmd 302 verification before PLAY".to_string(),
        ));
    }
    if code != CODE_SUCCESS {
        return Err(XvvError::Protocol(format!(
            "PLAY rejected: result code {code}"
        )));
    }

    Ok(PlayResponse {
        width: u32::from_le_bytes(buf[10..14].try_into().unwrap()),
        height: u32::from_le_bytes(buf[14..18].try_into().unwrap()),
        max_pack_size: u32::from_le_bytes(buf[18..22].try_into().unwrap()),
        audio_freq: if buf[22] == 1 { 16_000 } else { 8_000 },
        bits: buf[23],
        channels: buf[24],
        dev_version: buf[26],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_request_layout() {
        let buf = build_play_request(62_017_641, 2650, 0, STREAM_MAIN, false);
        assert_eq!(buf.len(), 256);
        assert_eq!(u32::from_le_bytes(buf[0..4].try_into().unwrap()), PLAY_CMD);
        assert_eq!(
            u32::from_le_bytes(buf[4..8].try_into().unwrap()),
            62_017_641
        );
        assert_eq!(u32::from_le_bytes(buf[8..12].try_into().unwrap()), 0);
        assert_eq!(u16::from_le_bytes(buf[12..14].try_into().unwrap()), 20);
        assert_eq!(u32::from_le_bytes(buf[14..18].try_into().unwrap()), 2650);
        assert_eq!(u32::from_le_bytes(buf[22..26].try_into().unwrap()), 4096);
        assert_eq!(u32::from_le_bytes(buf[26..30].try_into().unwrap()), 1);
        assert_eq!(&buf[30..32], &[0x01, 0x01]);
        assert_eq!(buf[32], 1);
        // Everything outside the documented fields stays zero.
        for (i, &b) in buf.iter().enumerate() {
            if !matches!(i, 0..=32) {
                assert_eq!(b, 0, "unexpected nonzero byte at {i}");
            }
        }
    }

    #[test]
    fn play_request_stream_and_audio_selection() {
        let sub = build_play_request(1, 2, 3, STREAM_SUB, true);
        assert_eq!(u32::from_le_bytes(sub[8..12].try_into().unwrap()), 3);
        assert_eq!(u32::from_le_bytes(sub[22..26].try_into().unwrap()), 4097);
        assert_eq!(u32::from_le_bytes(sub[26..30].try_into().unwrap()), 0);

        let main = build_play_request(1, 2, 0, STREAM_MAIN, true);
        assert_eq!(u32::from_le_bytes(main[26..30].try_into().unwrap()), 1);
    }

    #[test]
    fn start_stream_exact_prefix() {
        let buf = build_start_stream();
        assert_eq!(buf.len(), 256);
        assert_eq!(
            &buf[0..8],
            &[0x2F, 0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00]
        );
        assert!(buf[8..].iter().all(|&b| b == 0));
    }

    fn success_response() -> [u8; 32] {
        let mut buf = [0u8; 32];
        buf[0..4].copy_from_slice(&PLAY_RESPONSE.to_le_bytes());
        buf[4..8].copy_from_slice(&CODE_SUCCESS.to_le_bytes());
        buf[10..14].copy_from_slice(&2304u32.to_le_bytes());
        buf[14..18].copy_from_slice(&1296u32.to_le_bytes());
        buf[18..22].copy_from_slice(&65_536u32.to_le_bytes());
        buf[22] = 1;
        buf[23] = 4;
        buf[24] = 2;
        buf[26] = 7;
        buf
    }

    #[test]
    fn parse_success() {
        let r = parse_play_response(&success_response()).unwrap();
        assert_eq!(
            r,
            PlayResponse {
                width: 2304,
                height: 1296,
                max_pack_size: 65_536,
                audio_freq: 16_000,
                bits: 4,
                channels: 2,
                dev_version: 7,
            }
        );
    }

    #[test]
    fn parse_audio_freq_defaults_to_8000() {
        let mut buf = success_response();
        buf[22] = 0;
        assert_eq!(parse_play_response(&buf).unwrap().audio_freq, 8_000);
    }

    #[test]
    fn parse_requires_verification() {
        let mut buf = success_response();
        buf[4..8].copy_from_slice(&CODE_NEED_VERIFY.to_le_bytes());
        let err = parse_play_response(&buf).unwrap_err();
        assert!(err.to_string().contains("302"));
    }

    #[test]
    fn parse_rejects_other_codes() {
        let mut buf = success_response();
        buf[4..8].copy_from_slice(&1018u32.to_le_bytes());
        assert!(parse_play_response(&buf).is_err());
    }

    #[test]
    fn parse_rejects_wrong_command() {
        let mut buf = success_response();
        buf[0..4].copy_from_slice(&1168u32.to_le_bytes());
        assert!(parse_play_response(&buf).is_err());
    }

    #[test]
    fn parse_rejects_short() {
        assert!(parse_play_response(&[0u8; 10]).is_err());
    }
}
