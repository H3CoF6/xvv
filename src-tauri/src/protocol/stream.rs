//! Media stream demultiplexing and AES-128-ECB decryption.
//!
//! The camera sends one continuous TCP byte stream made of fragments:
//! ```text
//! [0]      u8     = 0x7f         magic
//! [1]      u8     = marker       0x28 keyframe / 0x29 P-frame / 0x15..0x1a audio
//! [2]      u8     = flags        ignored
//! [3:5]    u16 LE = total        fragments in this frame
//! [5:7]    u16 LE = seq          fragment index, 0-based
//! [7:9]    u16 LE = payload_len  1..=500
//! [9:12]           ignored
//! [12..]           fragment payload
//! ```
//!
//! Concatenating the fragments of a frame (in `seq` order) yields:
//! ```text
//! [0:4]    u32 LE = frame id
//! [4:6]    u16 LE = type        40/41 video, 24 audio, 21/22/25/26 full-decrypt
//! [6:8]    u16 LE = fps
//! [8:16]   u64 LE = timestamp   milliseconds
//! [16..]           ciphertext payload
//! ```
//!
//! Video frames use selective decryption: out of every 80 bytes the first 64
//! are AES blocks and the following 16 bytes are stored in the clear. Audio
//! (and types 21/22/24/25/26) are decrypted in full up to the last whole
//! 16-byte block; any trailing bytes stay in the clear.
//!
//! The stream key is the one built by
//! [`crate::protocol::login::derive_stream_key`] from the login handle.

use aes::Aes128;
use cipher::{Block, BlockDecrypt, KeyInit};

pub const MAGIC: u8 = 0x7f;
pub const FRAGMENT_HEADER_LEN: usize = 12;
pub const FRAME_HEADER_LEN: usize = 16;
pub const MAX_FRAGMENT_PAYLOAD: usize = 500;
pub const MAX_FRAGMENTS: usize = 1000;

pub const MARKER_KEYFRAME: u8 = 0x28;
pub const MARKER_PFRAME: u8 = 0x29;

/// Audio fragment markers, one per audio frame type. The marker and the frame
/// type at `[4:6]` always agree (`marker + 2 == type`), and which one a camera
/// uses depends on its firmware: the 62017641 unit sends 0x16 (type 22), while
/// other builds use 0x18 (type 24). Accept the whole range.
pub const MARKER_AUDIO_21: u8 = 0x15;
pub const MARKER_AUDIO_22: u8 = 0x16;
pub const MARKER_AUDIO_24: u8 = 0x18;
pub const MARKER_AUDIO_25: u8 = 0x19;
pub const MARKER_AUDIO_26: u8 = 0x1A;

/// The type-24 marker, kept for readability where a single value is meant.
pub const MARKER_AUDIO: u8 = MARKER_AUDIO_24;

pub const TYPE_AUDIO: u16 = 24;
pub const TYPE_VIDEO_KEYFRAME: u16 = 40;
pub const TYPE_VIDEO_PFRAME: u16 = 41;

/// True for every fragment marker that carries an audio frame.
pub const fn is_audio_marker(marker: u8) -> bool {
    matches!(
        marker,
        MARKER_AUDIO_21 | MARKER_AUDIO_22 | MARKER_AUDIO_24 | MARKER_AUDIO_25 | MARKER_AUDIO_26
    )
}

/// Frame types that are decrypted in full rather than selectively.
/// The camera reports 21/22/24/25/26 for audio; 24 is the common one.
fn is_full_decrypt_type(frame_type: u16) -> bool {
    matches!(frame_type, 21 | 22 | 24 | 25 | 26)
}

/// Which elementary stream a reassembled frame belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameKind {
    Video,
    Audio,
}

/// A fully reassembled media frame.
///
/// `data` is the payload that followed the 16-byte frame header and is still
/// encrypted; pass it to [`decrypt_video`] or [`decrypt_audio`] (or the
/// matching type-based helper) with the stream key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: FrameKind,
    /// True when the fragment marker says this is a keyframe (IDR + parameter
    /// sets). Decoders need one before they can render delta frames.
    pub keyframe: bool,
    /// Presentation timestamp in milliseconds.
    pub pts_ms: u64,
    pub fps: u16,
    pub data: Vec<u8>,
}

#[derive(Debug)]
struct PendingFrame {
    total: usize,
    parts: Vec<Vec<u8>>,
}

impl PendingFrame {
    fn new(total: usize) -> Self {
        PendingFrame {
            total,
            parts: Vec::with_capacity(total),
        }
    }
}

/// Incremental fragment demultiplexer.
///
/// Feed it arbitrary `recv` chunks with [`StreamDemuxer::push`]; it buffers
/// incomplete fragments internally and returns every frame completed by the
/// newly supplied bytes. Frames with missing fragments are dropped, and
/// malformed headers trigger a byte-by-byte resynchronisation.
#[derive(Debug, Default)]
pub struct StreamDemuxer {
    buf: Vec<u8>,
    start: usize,
    pending: Option<PendingFrame>,
}

impl StreamDemuxer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append received bytes and return all frames completed so far.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Frame> {
        self.buf.extend_from_slice(bytes);
        let mut frames = Vec::new();

        loop {
            let avail = &self.buf[self.start..];
            if avail.len() < FRAGMENT_HEADER_LEN {
                break;
            }

            let Some((marker, total, seq, payload_len)) = parse_fragment_header(avail) else {
                // Not a fragment header: skip one byte and try again.
                self.start += 1;
                continue;
            };

            let consumed = FRAGMENT_HEADER_LEN + payload_len;
            if avail.len() < consumed {
                // Header is valid but the payload has not fully arrived yet.
                break;
            }

            let payload = avail[FRAGMENT_HEADER_LEN..consumed].to_vec();
            self.start += consumed;
            self.feed_fragment(marker, total, seq, payload, &mut frames);
        }

        self.compact();
        frames
    }

    fn feed_fragment(
        &mut self,
        marker: u8,
        total: u16,
        seq: u16,
        payload: Vec<u8>,
        frames: &mut Vec<Frame>,
    ) {
        let total = total as usize;
        let seq = seq as usize;

        // Fragment 0 always begins a new frame; an unfinished predecessor is
        // discarded because its remaining fragments can no longer arrive.
        if seq == 0 {
            self.pending = Some(PendingFrame::new(total));
        }

        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        // A changed fragment count or a gap in the sequence means the frame is
        // incomplete: drop it and wait for the next fragment 0.
        if pending.total != total || seq != pending.parts.len() {
            self.pending = None;
            return;
        }

        pending.parts.push(payload);
        if pending.parts.len() != pending.total {
            return;
        }

        let Some(pending) = self.pending.take() else {
            return;
        };
        let mut assembled = Vec::with_capacity(pending.parts.iter().map(Vec::len).sum::<usize>());
        for part in pending.parts {
            assembled.extend_from_slice(&part);
        }
        if let Some(frame) = parse_frame(&assembled, marker) {
            frames.push(frame);
        }
    }

    fn compact(&mut self) {
        if self.start == self.buf.len() {
            self.buf.clear();
            self.start = 0;
        } else if self.start >= 8192 {
            self.buf.drain(..self.start);
            self.start = 0;
        }
    }
}

/// Validate a fragment header and return `(marker, total, seq, payload_len)`.
fn parse_fragment_header(buf: &[u8]) -> Option<(u8, u16, u16, usize)> {
    if buf.len() < FRAGMENT_HEADER_LEN || buf[0] != MAGIC {
        return None;
    }
    // Only the documented markers are accepted; anything else is a false sync
    // inside ciphertext and must be skipped, not parsed as a frame.
    let marker = buf[1];
    if !matches!(marker, MARKER_KEYFRAME | MARKER_PFRAME) && !is_audio_marker(marker) {
        return None;
    }
    let total = u16::from_le_bytes([buf[3], buf[4]]);
    let seq = u16::from_le_bytes([buf[5], buf[6]]);
    let payload_len = u16::from_le_bytes([buf[7], buf[8]]) as usize;
    if total == 0
        || total as usize > MAX_FRAGMENTS
        || seq >= total
        || payload_len == 0
        || payload_len > MAX_FRAGMENT_PAYLOAD
    {
        return None;
    }
    Some((marker, total, seq, payload_len))
}

/// Parse a reassembled frame (16-byte header + encrypted payload).
///
/// `marker` is the fragment marker of the first fragment. It decides the
/// stream kind; the frame header `type` is only cross-checked.
///
/// Non-media status frames (types 91-95: WiFi signal, battery, PTZ cruise,
/// zoom, private mode) are dropped: they carry a tiny structured payload, not
/// an elementary stream, and decrypting them as video would corrupt the
/// output with garbage NALs.
fn parse_frame(buf: &[u8], marker: u8) -> Option<Frame> {
    if buf.len() < FRAME_HEADER_LEN {
        return None;
    }
    let frame_type = u16::from_le_bytes([buf[4], buf[5]]);
    if (91..=95).contains(&frame_type) {
        return None;
    }
    let fps = u16::from_le_bytes([buf[6], buf[7]]);
    let pts_ms = u64::from_le_bytes(buf[8..16].try_into().ok()?);
    let kind = if is_audio_marker(marker) || is_full_decrypt_type(frame_type) {
        FrameKind::Audio
    } else {
        FrameKind::Video
    };
    Some(Frame {
        kind,
        keyframe: marker == MARKER_KEYFRAME,
        pts_ms,
        fps,
        data: buf[FRAME_HEADER_LEN..].to_vec(),
    })
}

/// Decrypt whole 16-byte AES blocks and append them to `out`.
fn decrypt_blocks(cipher: &Aes128, bytes: &[u8], out: &mut Vec<u8>) {
    let (blocks, _) = bytes.as_chunks::<16>();
    for chunk in blocks {
        let mut block = Block::<Aes128>::clone_from_slice(chunk);
        cipher.decrypt_block(&mut block);
        out.extend_from_slice(&block);
    }
}

/// Selective video decryption: every 80-byte group has its first 64 bytes
/// decrypted as four AES blocks; the next 16 bytes are copied verbatim. A
/// trailing group shorter than 64 bytes is copied verbatim.
pub fn decrypt_video(payload: &[u8], key: &[u8; 16]) -> Vec<u8> {
    let cipher = Aes128::new(key.into());
    let n = payload.len();
    let mut out = Vec::with_capacity(n);
    let mut i = 0;

    while i + 64 <= n {
        decrypt_blocks(&cipher, &payload[i..i + 64], &mut out);
        i += 64;
        let j = (i + 16).min(n);
        out.extend_from_slice(&payload[i..j]);
        i = j;
    }
    out.extend_from_slice(&payload[i..]);
    out
}

/// Full decryption: decrypt every whole 16-byte block, keep trailing bytes.
pub fn decrypt_audio(payload: &[u8], key: &[u8; 16]) -> Vec<u8> {
    let cipher = Aes128::new(key.into());
    let full = payload.len() / 16 * 16;
    let mut out = Vec::with_capacity(payload.len());
    decrypt_blocks(&cipher, &payload[..full], &mut out);
    out.extend_from_slice(&payload[full..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cipher::BlockEncrypt;

    const KEY: [u8; 16] = [
        0x8a, 0x5a, 0x00, 0x00, 0x5c, 0x79, 0x14, 0x2c, 0x46, 0x23, 0x81, 0x61, 0xf0, 0x0d, 0x80,
        0x82,
    ];

    /// Encrypt whole 16-byte AES blocks and append them to `out`.
    fn encrypt_blocks(cipher: &Aes128, bytes: &[u8], out: &mut Vec<u8>) {
        let (blocks, _) = bytes.as_chunks::<16>();
        for chunk in blocks {
            let mut block = Block::<Aes128>::clone_from_slice(chunk);
            cipher.encrypt_block(&mut block);
            out.extend_from_slice(&block);
        }
    }

    /// Inverse of [`decrypt_video`]: encrypt each 64-byte group, leave the
    /// following 16 bytes and the tail in the clear.
    fn selective_encrypt(plain: &[u8], key: &[u8; 16]) -> Vec<u8> {
        let cipher = Aes128::new(key.into());
        let n = plain.len();
        let mut out = Vec::with_capacity(n);
        let mut i = 0;
        while i + 64 <= n {
            encrypt_blocks(&cipher, &plain[i..i + 64], &mut out);
            i += 64;
            let j = (i + 16).min(n);
            out.extend_from_slice(&plain[i..j]);
            i = j;
        }
        out.extend_from_slice(&plain[i..]);
        out
    }

    /// Inverse of [`decrypt_audio`].
    fn full_encrypt(plain: &[u8], key: &[u8; 16]) -> Vec<u8> {
        let cipher = Aes128::new(key.into());
        let full = plain.len() / 16 * 16;
        let mut out = Vec::with_capacity(plain.len());
        encrypt_blocks(&cipher, &plain[..full], &mut out);
        out.extend_from_slice(&plain[full..]);
        out
    }

    fn fragment(total: u16, seq: u16, payload: &[u8]) -> Vec<u8> {
        fragment_with_marker(MARKER_KEYFRAME, total, seq, payload)
    }

    fn fragment_with_marker(marker: u8, total: u16, seq: u16, payload: &[u8]) -> Vec<u8> {
        let mut v = Vec::with_capacity(FRAGMENT_HEADER_LEN + payload.len());
        v.push(MAGIC);
        v.push(marker);
        v.push(0);
        v.extend_from_slice(&total.to_le_bytes());
        v.extend_from_slice(&seq.to_le_bytes());
        v.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        v.extend_from_slice(&[0, 0, 0]);
        v.extend_from_slice(payload);
        v
    }

    fn frame_bytes(frame_type: u16, fps: u16, pts_ms: u64, payload: &[u8]) -> Vec<u8> {
        let mut v = Vec::with_capacity(FRAME_HEADER_LEN + payload.len());
        v.extend_from_slice(&0x0000_1234u32.to_le_bytes());
        v.extend_from_slice(&frame_type.to_le_bytes());
        v.extend_from_slice(&fps.to_le_bytes());
        v.extend_from_slice(&pts_ms.to_le_bytes());
        v.extend_from_slice(payload);
        v
    }

    /// Build a complete one-frame fragment sequence split at `split`.
    fn fragmented_frame(
        frame_type: u16,
        fps: u16,
        pts_ms: u64,
        ciphertext: &[u8],
        split: usize,
    ) -> Vec<u8> {
        let frame = frame_bytes(frame_type, fps, pts_ms, ciphertext);
        let (a, b) = frame.split_at(split);
        let mut stream = fragment(2, 0, a);
        stream.extend_from_slice(&fragment(2, 1, b));
        stream
    }

    #[test]
    fn aes_known_answer() {
        let cipher = Aes128::new((&[0u8; 16]).into());
        let mut block = Block::<Aes128>::clone_from_slice(&[0u8; 16]);
        cipher.encrypt_block(&mut block);
        assert_eq!(
            block.as_slice(),
            &hex::decode("66e94bd4ef8a2c3b884cfa59ca342b2e").unwrap()[..]
        );
    }

    #[test]
    fn video_selective_roundtrip() {
        let plain: Vec<u8> = (0..200u16).map(|i| (i * 7 + 3) as u8).collect();
        let wire = selective_encrypt(&plain, &KEY);
        assert_eq!(wire.len(), plain.len());
        assert_eq!(decrypt_video(&wire, &KEY), plain);
    }

    #[test]
    fn video_short_payload_is_untouched() {
        let payload = [0xAAu8; 40];
        assert_eq!(decrypt_video(&payload, &KEY), payload);
    }

    #[test]
    fn audio_roundtrip_with_tail() {
        let plain: Vec<u8> = (0..165u16).map(|i| (i * 11 + 5) as u8).collect();
        let wire = full_encrypt(&plain, &KEY);
        assert_eq!(wire.len(), plain.len());
        assert_eq!(decrypt_audio(&wire, &KEY), plain);
    }

    #[test]
    fn audio_exact_multiple_roundtrip() {
        let plain = [0x5Au8; 160];
        let wire = full_encrypt(&plain, &KEY);
        assert_eq!(decrypt_audio(&wire, &KEY), plain);
    }

    #[test]
    fn reassembles_two_fragments() {
        let ciphertext: Vec<u8> = (0..584u16).map(|i| (i % 251) as u8).collect();
        let stream = fragmented_frame(TYPE_VIDEO_KEYFRAME, 25, 123_456, &ciphertext, 500);
        let mut demux = StreamDemuxer::new();
        let frames = demux.push(&stream);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].kind, FrameKind::Video);
        assert_eq!(frames[0].fps, 25);
        assert_eq!(frames[0].pts_ms, 123_456);
        assert_eq!(frames[0].data, ciphertext);
    }

    #[test]
    fn handles_split_across_recv_calls() {
        let ciphertext = [0x42u8; 100];
        let stream = fragmented_frame(TYPE_VIDEO_PFRAME, 20, 999, &ciphertext, 40);
        let mut demux = StreamDemuxer::new();

        // Split inside the first fragment's header.
        assert!(demux.push(&stream[..6]).is_empty());
        // Then inside the first fragment's payload.
        assert!(demux.push(&stream[6..30]).is_empty());
        // Byte-by-byte for the rest.
        let mut frames = Vec::new();
        for b in &stream[30..] {
            frames.extend(demux.push(std::slice::from_ref(b)));
        }
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].data, ciphertext);
        assert_eq!(frames[0].pts_ms, 999);
    }

    #[test]
    fn drops_frame_with_missing_fragment() {
        let mut demux = StreamDemuxer::new();
        assert!(demux.push(&fragment(3, 0, &[1u8; 200])).is_empty());
        // seq 1 is skipped: the pending frame must be discarded.
        assert!(demux.push(&fragment(3, 2, &[2u8; 100])).is_empty());

        // The demuxer recovers on the next frame.
        let good = fragmented_frame(TYPE_VIDEO_KEYFRAME, 25, 7, &[9u8; 50], 20);
        let frames = demux.push(&good);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].pts_ms, 7);
        assert_eq!(frames[0].data, [9u8; 50]);
    }

    #[test]
    fn resyncs_after_garbage_and_invalid_header() {
        let mut stream = vec![0x00, 0x11, 0x22];
        // Invalid header: total = 0.
        let mut bad = vec![MAGIC, MARKER_KEYFRAME, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        bad.push(0xEE);
        stream.extend_from_slice(&bad);
        stream.extend_from_slice(&fragmented_frame(
            TYPE_VIDEO_KEYFRAME,
            25,
            42,
            &[7u8; 30],
            10,
        ));

        let mut demux = StreamDemuxer::new();
        let frames = demux.push(&stream);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].pts_ms, 42);
        assert_eq!(frames[0].data, [7u8; 30]);
    }

    #[test]
    fn audio_marker_decides_kind() {
        // Marker 0x18 is audio regardless of the frame-header type.
        let frame = frame_bytes(0x0018, 0, 5, &[3u8; 32]);
        let mut stream = fragment_with_marker(MARKER_AUDIO, 1, 0, &frame);
        let mut demux = StreamDemuxer::new();
        let frames = demux.push(&stream);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].kind, FrameKind::Audio);

        // A type-only hint (21/22/25/26) still falls back to audio when the
        // marker is not a video marker.
        let frame = frame_bytes(21, 0, 5, &[3u8; 32]);
        stream = fragment_with_marker(MARKER_AUDIO, 1, 0, &frame);
        let mut demux = StreamDemuxer::new();
        assert_eq!(demux.push(&stream)[0].kind, FrameKind::Audio);
    }

    #[test]
    fn every_audio_marker_carries_audio() {
        // Firmware differs on which marker it uses; all of them must be
        // accepted and classified as audio. 0x16 is what the 62017641 unit
        // actually sends.
        for marker in [
            MARKER_AUDIO_21,
            MARKER_AUDIO_22,
            MARKER_AUDIO_24,
            MARKER_AUDIO_25,
            MARKER_AUDIO_26,
        ] {
            let frame = frame_bytes(u16::from(marker) + 2, 0, 5, &[3u8; 64]);
            let stream = fragment_with_marker(marker, 1, 0, &frame);
            let mut demux = StreamDemuxer::new();
            let frames = demux.push(&stream);
            assert_eq!(frames.len(), 1, "marker {marker:#04x} was dropped");
            assert_eq!(frames[0].kind, FrameKind::Audio, "marker {marker:#04x}");
            assert!(!frames[0].keyframe);
        }
    }

    #[test]
    fn unknown_markers_are_still_rejected() {
        // 0x1B is one past the audio range and must not sync.
        let frame = frame_bytes(0x001B, 0, 5, &[3u8; 32]);
        let stream = fragment_with_marker(0x1B, 1, 0, &frame);
        let mut demux = StreamDemuxer::new();
        assert!(demux.push(&stream).is_empty());
    }

    #[test]
    fn keyframe_flag_follows_marker() {
        let frame = frame_bytes(TYPE_VIDEO_KEYFRAME, 0, 25, &[7u8; 64]);
        let key = fragment_with_marker(MARKER_KEYFRAME, 1, 0, &frame);
        let mut demux = StreamDemuxer::new();
        assert!(demux.push(&key)[0].keyframe);

        let frame = frame_bytes(TYPE_VIDEO_PFRAME, 0, 25, &[7u8; 64]);
        let delta = fragment_with_marker(MARKER_PFRAME, 1, 0, &frame);
        let mut demux = StreamDemuxer::new();
        assert!(!demux.push(&delta)[0].keyframe);
    }

    #[test]
    fn status_frames_are_dropped() {
        // Types 91-95 are WiFi/battery/zoom/private-mode status frames carried
        // in media-shaped fragments; they must not reach the player.
        for frame_type in [91u16, 92, 93, 94, 95] {
            let frame = frame_bytes(frame_type, 0, 5, &[3u8; 32]);
            let stream = fragment_with_marker(MARKER_KEYFRAME, 1, 0, &frame);
            let mut demux = StreamDemuxer::new();
            assert!(demux.push(&stream).is_empty(), "type {frame_type}");
        }
    }

    #[test]
    fn discards_truncated_frame_header() {
        // Two fragments reassemble to fewer than 16 bytes: no frame.
        let mut stream = fragment(2, 0, &[1u8; 8]);
        stream.extend_from_slice(&fragment(2, 1, &[2u8; 4]));
        let mut demux = StreamDemuxer::new();
        assert!(demux.push(&stream).is_empty());
    }
}
