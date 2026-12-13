//! Background live-stream (PLAY) service.
//!
//! One tokio task owns the camera TCP session for the lifetime of a stream:
//!
//! 1. connect to `:8800` (5 s timeout)
//! 2. send the PLAY request and read the 32-byte response header
//! 3. emit [`StreamEvent::Started`] with the announced resolution
//! 4. send the start-stream command and demux frames from the socket
//! 5. on shutdown / EOF / error, close the socket and emit
//!    [`StreamEvent::Stopped`] or [`StreamEvent::Error`]
//!
//! The returned [`StreamHandle`] is cheap to move into shared state; dropping
//! it (or calling [`StreamHandle::stop`]) signals the task and closes the
//! connection.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use crate::error::XvvError;
use crate::protocol::adpcm;
use crate::protocol::control::build_sound;
use crate::protocol::login::{MAIN_PORT, derive_stream_key};
use crate::protocol::play::{build_play_request, build_start_stream, parse_play_response};
use crate::protocol::stream::{FrameKind, StreamDemuxer, decrypt_audio, decrypt_video};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// Successful PLAY responses carry a 32-byte header; media follows only after
/// the start-stream command, so never wait for a longer packet here.
const PLAY_RESPONSE_LEN: usize = 32;
const READ_BUF_LEN: usize = 64 * 1024;

/// Parameters for one playback session.
#[derive(Debug, Clone)]
pub struct StreamConfig {
    pub ip: IpAddr,
    pub dev_id: u32,
    /// Login session id (`LoginSession.sid`), used as the PLAY handle.
    pub handle: u32,
    /// 0 = sub stream, 1 = main stream.
    pub stream: u8,
    pub audio: bool,
}

/// Snapshot of the current stream.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamInfo {
    pub width: u32,
    pub height: u32,
    pub fps: u16,
    pub audio: bool,
    pub running: bool,
    /// True once a keyframe has arrived, i.e. the picture can be decoded.
    pub receiving: bool,
}

#[derive(Debug, Clone)]
pub struct VideoChunk {
    pub pts_ms: u64,
    pub fps: u16,
    /// True for an IDR frame carrying parameter sets; a decoder must start here.
    pub keyframe: bool,
    /// Annex-B NAL data, already AES-decrypted.
    pub data: Vec<u8>,
}

/// One decoded audio block: 16-bit little-endian mono PCM.
///
/// The camera sends IMA ADPCM blocks (see [`crate::protocol::adpcm`]); they are
/// decoded here so the UI only has to hand raw samples to Web Audio.
#[derive(Debug, Clone)]
pub struct AudioChunk {
    pub pts_ms: u64,
    pub sample_rate: u32,
    pub pcm: Vec<u8>,
}

#[derive(Debug, Clone)]
pub enum StreamEvent {
    Started(StreamInfo),
    Video(VideoChunk),
    Audio(AudioChunk),
    Stopped,
    Error(String),
}

/// A control frame destined for the live socket, as a raw 16-byte buffer.
///
/// The buffer is built in [`crate::protocol::control`]; keeping the transport
/// generic means a new command only touches that module.
#[derive(Debug, Clone, Copy)]
pub struct ControlCommand(pub [u8; crate::protocol::control::CONTROL_LEN]);

/// Callback invoked for every event. Must be cheap: it runs on the stream task.
pub type FrameSink = Arc<dyn Fn(StreamEvent) + Send + Sync>;

/// Handle to a running stream task.
///
/// Doubles as the control-channel entry point: the vendor library sends
/// control commands on the very same TCP socket as the media stream, so the
/// only way to address the camera's PTZ/light functions is through the task
/// that owns it.
pub struct StreamHandle {
    info: Arc<Mutex<StreamInfo>>,
    control_tx: mpsc::UnboundedSender<ControlCommand>,
    stop_tx: Option<oneshot::Sender<()>>,
}

impl StreamHandle {
    /// Current snapshot (running flips to `false` once the task exits).
    pub fn info(&self) -> StreamInfo {
        lock_info(&self.info).clone()
    }

    /// Send a 16-byte control frame on the live socket.
    ///
    /// Returns `false` if the session has already ended; the command is
    /// silently dropped rather than queued for a socket that no longer exists.
    pub fn control(&self, command: ControlCommand) -> bool {
        self.control_tx.send(command).is_ok()
    }

    /// Stop the background task.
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

impl Drop for StreamHandle {
    fn drop(&mut self) {
        self.halt();
    }
}

fn lock_info(info: &Mutex<StreamInfo>) -> MutexGuard<'_, StreamInfo> {
    info.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Spawn the PLAY session. Returns as soon as the task is scheduled; connection
/// and handshake failures surface as [`StreamEvent::Error`].
pub fn spawn(config: StreamConfig, sink: FrameSink) -> Result<StreamHandle, XvvError> {
    let (control_tx, control_rx) = mpsc::unbounded_channel::<ControlCommand>();
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let info = Arc::new(Mutex::new(StreamInfo {
        width: 0,
        height: 0,
        fps: 0,
        audio: config.audio,
        running: true,
        receiving: false,
    }));

    let task_info = Arc::clone(&info);
    let task_sink = Arc::clone(&sink);
    tokio::spawn(async move {
        let outcome = run_session(config, &task_sink, task_info.as_ref(), control_rx, stop_rx).await;
        lock_info(&task_info).running = false;
        match outcome {
            Ok(()) => task_sink(StreamEvent::Stopped),
            Err(e) => {
                eprintln!("stream session ended: {e}");
                task_sink(StreamEvent::Error(e.to_string()));
            }
        }
    });

    Ok(StreamHandle {
        info,
        control_tx,
        stop_tx: Some(stop_tx),
    })
}

async fn run_session(
    config: StreamConfig,
    sink: &FrameSink,
    info: &Mutex<StreamInfo>,
    mut control_rx: mpsc::UnboundedReceiver<ControlCommand>,
    mut stop_rx: oneshot::Receiver<()>,
) -> Result<(), XvvError> {
    let addr = SocketAddr::new(config.ip, MAIN_PORT);
    let mut socket = timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| XvvError::Network(format!("connect to {addr} timed out")))??;
    let _ = socket.set_nodelay(true);

    let request = build_play_request(config.dev_id, config.handle, 0, config.stream, config.audio);
    timeout(IO_TIMEOUT, socket.write_all(&request))
        .await
        .map_err(|_| XvvError::Network("play request write timed out".to_string()))??;

    let mut header = [0u8; PLAY_RESPONSE_LEN];
    timeout(IO_TIMEOUT, socket.read_exact(&mut header))
        .await
        .map_err(|_| XvvError::Network("play response timed out".to_string()))??;

    let response = parse_play_response(&header)?;
    // 8 kHz unless the camera announces 16 kHz in its PLAY reply.
    let audio_rate = response.audio_freq;

    let started = StreamInfo {
        width: response.width,
        height: response.height,
        fps: 0,
        audio: config.audio,
        running: true,
        receiving: false,
    };
    *lock_info(info) = started.clone();
    sink(StreamEvent::Started(started));

    timeout(IO_TIMEOUT, socket.write_all(&build_start_stream()))
        .await
        .map_err(|_| XvvError::Network("start stream write timed out".to_string()))??;

    // Some firmware starts audio even when PLAY requested video only.
    timeout(IO_TIMEOUT, socket.write_all(&build_sound(0, config.audio)))
        .await
        .map_err(|_| XvvError::Network("sound switch timed out".into()))??;

    // `handle` doubles as the stream AES key seed (see `derive_stream_key`).
    let key = derive_stream_key(config.handle);
    let mut demuxer = StreamDemuxer::new();
    let mut buf = vec![0u8; READ_BUF_LEN];

    loop {
        tokio::select! {
            // Frames are written on the same socket the camera streams from,
            // exactly like the vendor's actionCtrlThreadFunc.
            Some(command) = control_rx.recv() => {
                if let Err(e) = socket.write_all(&command.0).await {
                    return Err(XvvError::Network(format!("control write failed: {e}")));
                }
                if command.0 == build_sound(0, true) {
                    lock_info(info).audio = true;
                } else if command.0 == build_sound(0, false) {
                    lock_info(info).audio = false;
                }
            }

            _ = &mut stop_rx => {
                let _ = socket.shutdown().await;
                return Ok(());
            }

            read = socket.read(&mut buf) => {
                match read {
                    Ok(0) => return Ok(()),
                    Ok(n) => {
                        for frame in demuxer.push(&buf[..n]) {
                            match frame.kind {
                                FrameKind::Video => {
                                    let keyframe = frame.keyframe;
                                    {
                                        let mut guard = lock_info(info);
                                        if frame.fps > 0 {
                                            guard.fps = frame.fps;
                                        }
                                        if keyframe {
                                            guard.receiving = true;
                                        }
                                    }
                                    sink(StreamEvent::Video(VideoChunk {
                                        pts_ms: frame.pts_ms,
                                        fps: frame.fps,
                                        keyframe: frame.keyframe,
                                        data: decrypt_video(&frame.data, &key),
                                    }));
                                }
                                FrameKind::Audio => {
                                    let block = decrypt_audio(&frame.data, &key);
                                    // A corrupt block carries an impossible step
                                    // index; skip it instead of playing noise.
                                    if let Some(decoded) = adpcm::decode_block(&block) {
                                        let mut pcm = Vec::with_capacity(decoded.samples.len() * 2);
                                        for sample in decoded.samples {
                                            pcm.extend_from_slice(&sample.to_le_bytes());
                                        }
                                        sink(StreamEvent::Audio(AudioChunk {
                                            pts_ms: frame.pts_ms,
                                            sample_rate: audio_rate,
                                            pcm,
                                        }));
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => {
                        return Err(XvvError::Network(format!("stream read failed: {e}")));
                    }
                }
            }
        }
    }
}
