//! Background talk (speaker) service.
//!
//! Speaking to the camera uses a **separate** connection to `:8800`, not the
//! media socket. The vendor library's `sendSpeakAudioToDevice` opens it, sends
//! a 256-byte cmd 377 handshake, waits for a 16-byte cmd 477 / result 1001
//! reply, and only then starts pushing cmd 180 audio. Frames sent without the
//! handshake are accepted by TCP and silently ignored by the camera, which is
//! exactly what happened the first time this was tried against real hardware.
//!
//! One tokio task owns that socket for the lifetime of a talk session:
//!
//! 1. connect and run the handshake
//! 2. buffer inbound PCM into 505-sample blocks, since the camera takes whole
//!    ADPCM blocks and nothing else
//! 3. encode, encrypt and pace one block every 63 ms (the block duration), so
//!    the camera never runs dry and we never flood it
//! 4. send cmd 188 every 3 s to keep the session alive
//! 5. on stop, pad and flush whatever is left, close the socket

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use aes::Aes128;
use cipher::{BlockEncrypt, KeyInit, generic_array::GenericArray};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio::time::timeout;

use crate::error::XvvError;
use crate::mic::{self, MicCapture};
use crate::protocol::adpcm::{self, SAMPLES_PER_BLOCK};
use crate::protocol::control::{
    SPEAK_FRAME_LEN, build_speak_alive, build_speak_audio, build_speak_handshake,
    parse_speak_handshake_reply,
};
use crate::protocol::login::{MAIN_PORT, derive_stream_key};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// One block of 8 kHz audio, in milliseconds.
const BLOCK_MS: u64 = 63;
const ALIVE_INTERVAL: Duration = Duration::from_secs(3);
/// Bound on the PCM queue. A stuck camera must not grow this without limit;
/// dropping old audio is better than leaking memory or lagging minutes behind.
const MAX_QUEUED_SAMPLES: usize = SAMPLES_PER_BLOCK * 160; // ~10 s

/// Sample rate the camera expects for talk audio.
pub const TALK_SAMPLE_RATE: u32 = 8_000;

/// Parameters for one talk session.
#[derive(Debug, Clone)]
pub struct TalkConfig {
    pub ip: IpAddr,
    pub dev_id: u32,
    /// Login session id (`LoginSession.sid`), the same value the media stream
    /// uses as its PLAY handle.
    pub handle: u32,
}

/// Snapshot of a talk session.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TalkInfo {
    pub running: bool,
    /// True once the camera acknowledged the handshake.
    pub linked: bool,
    /// Blocks handed to the camera since the session started.
    pub blocks_sent: u64,
    pub error: Option<String>,
}

/// Cheap handle to the running talk task.
pub struct TalkHandle {
    info: Arc<Mutex<TalkInfo>>,
    stop_tx: Option<oneshot::Sender<()>>,
}

impl TalkHandle {
    pub fn info(&self) -> TalkInfo {
        lock_info(&self.info).clone()
    }

    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        lock_info(&self.info).running = false;
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for TalkHandle {
    fn drop(&mut self) {
        self.halt();
    }
}

fn lock_info(info: &Mutex<TalkInfo>) -> MutexGuard<'_, TalkInfo> {
    info.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Spawn a talk session around an already-open microphone.
///
/// The microphone is owned by the task: it is polled on the same cadence that
/// paces the outgoing blocks, so capture and transmission cannot drift apart.
/// Returns as soon as the task is scheduled; handshake failures surface
/// through [`TalkInfo::running`] going false.
pub fn spawn(config: TalkConfig, mic: MicCapture) -> Result<TalkHandle, XvvError> {
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let info = Arc::new(Mutex::new(TalkInfo {
        running: true,
        linked: false,
        blocks_sent: 0,
        error: None,
    }));

    let task_info = Arc::clone(&info);
    tokio::spawn(async move {
        let outcome = run(config, task_info.as_ref(), mic, stop_rx).await;
        {
            let mut guard = lock_info(&task_info);
            guard.running = false;
            guard.linked = false;
            guard.error = outcome.as_ref().err().map(ToString::to_string);
        }
        if let Err(e) = outcome {
            eprintln!("talk session ended: {e}");
        }
    });

    Ok(TalkHandle {
        info,
        stop_tx: Some(stop_tx),
    })
}

/// Encrypt one ADPCM block with the stream key.
fn encrypt_block(cipher: &Aes128, block: &[u8; adpcm::BLOCK_LEN]) -> [u8; adpcm::BLOCK_LEN] {
    let mut out = [0u8; adpcm::BLOCK_LEN];
    for (dst, src) in out.as_chunks_mut::<16>().0.iter_mut().zip(block.as_chunks::<16>().0) {
        let mut chunk = GenericArray::clone_from_slice(src);
        cipher.encrypt_block(&mut chunk);
        dst.copy_from_slice(&chunk);
    }
    out
}

/// Encode, encrypt and send one queued block. `Ok(false)` means there was not
/// a whole block to send yet.
async fn send_block(
    socket: &mut TcpStream,
    cipher: &Aes128,
    pending: &mut Vec<i16>,
    counter: &mut u32,
) -> Result<bool, XvvError> {
    if pending.len() < SAMPLES_PER_BLOCK {
        return Ok(false);
    }
    let samples: Vec<i16> = pending.drain(..SAMPLES_PER_BLOCK).collect();
    let (block, _) = adpcm::encode_block(&samples, 0)
        .ok_or_else(|| XvvError::Protocol("adpcm encode rejected a full block".into()))?;
    let encrypted = encrypt_block(cipher, &block);
    let frame = build_speak_audio(&encrypted, *counter);
    *counter = counter.wrapping_add(1);
    socket
        .write_all(&frame)
        .await
        .map_err(|e| XvvError::Network(format!("talk write failed: {e}")))?;
    Ok(true)
}

async fn run(
    config: TalkConfig,
    info: &Mutex<TalkInfo>,
    mic: MicCapture,
    mut stop_rx: oneshot::Receiver<()>,
) -> Result<(), XvvError> {
    let socket = tokio::select! {
        _ = &mut stop_rx => return Ok(()),
        result = connect(&config) => result?,
    };
    lock_info(info).linked = true;
    transmit(socket, config.handle, info, mic, stop_rx).await
}

async fn connect(config: &TalkConfig) -> Result<TcpStream, XvvError> {
    let addr = SocketAddr::new(config.ip, MAIN_PORT);
    let mut socket = timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| XvvError::Network(format!("talk connect to {addr} timed out")))??;
    let _ = socket.set_nodelay(true);

    // Handshake. Without it the camera takes the connection and drops every
    // audio frame without a word.
    timeout(
        IO_TIMEOUT,
        socket.write_all(&build_speak_handshake(config.dev_id, config.handle, 0)),
    )
    .await
    .map_err(|_| XvvError::Network("talk handshake write timed out".to_string()))??;

    let mut reply = [0u8; 16];
    timeout(IO_TIMEOUT, socket.read_exact(&mut reply))
        .await
        .map_err(|_| XvvError::Network("talk handshake reply timed out".to_string()))??;
    match parse_speak_handshake_reply(&reply) {
        Some(1001) => {}
        Some(code) => {
            return Err(XvvError::Protocol(format!(
                "talk handshake rejected: result code {code}"
            )));
        }
        None => {
            return Err(XvvError::Protocol(format!(
                "unexpected talk handshake reply: {}",
                hex::encode(reply)
            )));
        }
    }
    Ok(socket)
}

async fn transmit(
    mut socket: TcpStream,
    handle: u32,
    info: &Mutex<TalkInfo>,
    mic: MicCapture,
    mut stop_rx: oneshot::Receiver<()>,
) -> Result<(), XvvError> {
    let cipher = Aes128::new(GenericArray::from_slice(&derive_stream_key(handle)));
    let mut pending: Vec<i16> = Vec::with_capacity(MAX_QUEUED_SAMPLES);
    let mut counter: u32 = 1;
    let mut block_timer = tokio::time::interval(Duration::from_millis(BLOCK_MS));
    let mut alive_timer = tokio::time::interval(ALIVE_INTERVAL);
    // The first tick of each interval fires immediately; consume them so the
    // cadence starts from "now".
    block_timer.tick().await;
    alive_timer.tick().await;
    block_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    // Unused alias to keep the constant meaningful for readers of the type.
    const _: usize = SPEAK_FRAME_LEN;

    loop {
        tokio::select! {
            biased;

            _ = &mut stop_rx => {
                // Flush what is queued, padded with silence, so the last word
                // is not cut off.
                while pending.len() >= SAMPLES_PER_BLOCK {
                    if !send_block(&mut socket, &cipher, &mut pending, &mut counter).await? {
                        break;
                    }
                }
                if !pending.is_empty() {
                    pending.resize(SAMPLES_PER_BLOCK, 0);
                    let (block, _) = adpcm::encode_block(&pending, 0)
                        .ok_or_else(|| XvvError::Protocol("adpcm encode failed on flush".into()))?;
                    let encrypted = encrypt_block(&cipher, &block);
                    let frame = build_speak_audio(&encrypted, counter);
                    let _ = socket.write_all(&frame).await;
                }
                let _ = socket.shutdown().await;
                return Ok(());
            }

            _ = alive_timer.tick() => {
                socket
                    .write_all(&build_speak_alive())
                    .await
                    .map_err(|e| XvvError::Network(format!("talk alive write failed: {e}")))?;
            }

            _ = block_timer.tick() => {
                if !mic.is_running() {
                    return Err(XvvError::Config("麦克风采集中断".into()));
                }
                // Pull whatever the driver captured in the last tick. Doing this
                // on the same cadence that paces the socket keeps capture and
                // transmission locked together, and avoids the gaps a separate
                // timer would introduce.
                pending.extend_from_slice(&mic::drain(&mic));
                if pending.len() > MAX_QUEUED_SAMPLES {
                    let excess = pending.len() - MAX_QUEUED_SAMPLES;
                    pending.drain(..excess);
                }
                if send_block(&mut socket, &cipher, &mut pending, &mut counter).await? {
                    lock_info(info).blocks_sent += 1;
                }
                // Nothing queued means the caller is simply not speaking yet.
                // The vendor app also sends nothing between utterances and
                // keeps the session with cmd 188, so do the same rather than
                // flooding the speaker with silent blocks.
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn talk_sample_rate_matches_the_block_duration() {
        // A block is 505 samples; 505 / 8000 = 63.125 ms.
        let ms = SAMPLES_PER_BLOCK * 1000 / TALK_SAMPLE_RATE as usize;
        assert_eq!(ms as u64, BLOCK_MS);
    }

    #[test]
    fn silence_block_encodes_and_encrypts() {
        let cipher = Aes128::new(GenericArray::from_slice(&derive_stream_key(55_176)));
        let silence = vec![0i16; SAMPLES_PER_BLOCK];
        let (block, _) = adpcm::encode_block(&silence, 0).expect("encodes");
        let encrypted = encrypt_block(&cipher, &block);
        // A zero block does not encrypt to zeros; the cipher is real.
        assert!(encrypted.iter().any(|&b| b != 0));
        assert_eq!(encrypted.len(), adpcm::BLOCK_LEN);
    }

    #[test]
    fn speak_frame_len_covers_header_and_block() {
        // A const assertion would be nicer, but the values come from two
        // modules and a test documents the relationship more readably.
        const FRAME: usize = SPEAK_FRAME_LEN;
        const BLOCK: usize = adpcm::BLOCK_LEN;
        assert_eq!(FRAME, 16 + BLOCK);
    }
}
