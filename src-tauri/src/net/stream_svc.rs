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
use tokio::sync::oneshot;
use tokio::time::timeout;

use crate::error::XvvError;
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

#[derive(Debug, Clone)]
pub struct AudioChunk {
    pub pts_ms: u64,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub enum StreamEvent {
    Started(StreamInfo),
    Video(VideoChunk),
    Audio(AudioChunk),
    Stopped,
    Error(String),
}

/// Callback invoked for every event. Must be cheap: it runs on the stream task.
pub type FrameSink = Arc<dyn Fn(StreamEvent) + Send + Sync>;

/// Handle to a running stream task.
pub struct StreamHandle {
    info: Arc<Mutex<StreamInfo>>,
    stop_tx: Option<oneshot::Sender<()>>,
}

impl StreamHandle {
    /// Current snapshot (running flips to `false` once the task exits).
    pub fn info(&self) -> StreamInfo {
        lock_info(&self.info).clone()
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
        let outcome = run_session(config, &task_sink, task_info.as_ref(), stop_rx).await;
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
        stop_tx: Some(stop_tx),
    })
}

async fn run_session(
    config: StreamConfig,
    sink: &FrameSink,
    info: &Mutex<StreamInfo>,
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

    // `handle` doubles as the stream AES key seed (see `derive_stream_key`).
    let key = derive_stream_key(config.handle);
    let mut demuxer = StreamDemuxer::new();
    let mut buf = vec![0u8; READ_BUF_LEN];

    loop {
        tokio::select! {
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
                                FrameKind::Audio => sink(StreamEvent::Audio(AudioChunk {
                                    pts_ms: frame.pts_ms,
                                    data: decrypt_audio(&frame.data, &key),
                                })),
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
