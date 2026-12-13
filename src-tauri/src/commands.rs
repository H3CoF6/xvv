//! Tauri command surface (thin wrappers over the tested core).

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_store::StoreExt;

use crate::auth;
use crate::credentials::{self, CredentialView, StoredCredential};
use crate::error::XvvError;
use crate::net::discover_svc::{self, DeviceSnapshot, DiscoveryConfig};
use crate::net::stream_svc::{
    self, ControlCommand, FrameSink, StreamConfig, StreamEvent, StreamInfo as StreamInfoCore,
};
use crate::net::talk_svc::{self, TalkConfig, TalkInfo as TalkInfoCore};
use crate::protocol::control::{self, PtzDir};
use crate::protocol::login::{self, LoginSession};
use crate::state::{ActiveStream, ActiveTalk, AppState};

/// Start (or restart) the background discovery service.
#[tauri::command]
pub async fn start_discovery(app: AppHandle, state: State<'_, AppState>) -> Result<(), XvvError> {
    let mut guard = state
        .discovery
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))?;
    if guard.is_some() {
        return Ok(());
    }

    let sink_app = app.clone();
    let sink: discover_svc::EventSink = Arc::new(move |delta| {
        let _ = sink_app.emit("discovery://changed", &delta);
    });

    let handle = discover_svc::spawn(DiscoveryConfig::default(), sink)?;
    *guard = Some(handle);
    Ok(())
}

/// Stop the background discovery service.
#[tauri::command]
pub fn stop_discovery(state: State<'_, AppState>) -> Result<(), XvvError> {
    let mut guard = state
        .discovery
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))?;
    if let Some(handle) = guard.take() {
        handle.stop();
    }
    Ok(())
}

/// Snapshot of the current device table.
#[tauri::command]
pub async fn list_devices(state: State<'_, AppState>) -> Result<Vec<DeviceSnapshot>, XvvError> {
    let guard = state
        .discovery
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))?;
    Ok(guard.as_ref().map(|h| h.snapshot()).unwrap_or_default())
}

/// Perform a login handshake against a device.
#[tauri::command]
pub async fn login(
    ip: String,
    dev_id: u32,
    username: String,
    password: String,
) -> Result<LoginSession, XvvError> {
    let ip: std::net::IpAddr = ip
        .parse()
        .map_err(|_| XvvError::Network(format!("invalid ip: {ip}")))?;
    login::login(ip, dev_id, &username, &password, Duration::from_secs(5)).await
}

// ---------------------------------------------------------------------------
// Application password / vault
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    /// A password has been configured.
    pub initialized: bool,
    /// The vault key is present in memory.
    pub unlocked: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordPolicyCheck {
    pub ok: bool,
    pub violations: Vec<String>,
}

#[tauri::command]
pub fn app_status(app: AppHandle, state: State<'_, AppState>) -> Result<AppStatus, XvvError> {
    let initialized = auth::load_record(&app)?.is_some();
    let unlocked = state.vault_key.lock().map(|g| g.is_some()).unwrap_or(false);
    Ok(AppStatus {
        initialized,
        unlocked,
    })
}

#[tauri::command]
pub fn check_password_policy(password: String) -> PasswordPolicyCheck {
    let violations = auth::policy_violations(&password);
    PasswordPolicyCheck {
        ok: violations.is_empty(),
        violations: violations.into_iter().map(String::from).collect(),
    }
}

async fn password_work<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, XvvError> + Send + 'static,
) -> Result<T, XvvError> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| XvvError::Crypto(format!("password worker: {e}")))?
}

/// First-run setup: validate the policy, persist the hash, unlock the vault.
#[tauri::command]
pub async fn setup_app_password(
    app: AppHandle,
    state: State<'_, AppState>,
    password: String,
    confirm: String,
) -> Result<(), XvvError> {
    let _operation = state.auth_operation.lock().await;
    if auth::load_record(&app)?.is_some() {
        return Err(XvvError::Config("password already configured".into()));
    }
    if password != confirm {
        return Err(XvvError::Config("passwords do not match".into()));
    }
    let violations = auth::policy_violations(&password);
    if !violations.is_empty() {
        return Err(XvvError::Config(format!(
            "password policy: {}",
            violations.join(",")
        )));
    }
    let (record, key) = password_work(move || {
        let record = auth::create_record(&password)?;
        let key = auth::derive_key(&record, &password)?;
        Ok((record, key))
    })
    .await?;
    auth::write_record(&app, &record)?;
    *state
        .vault_key
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))? = Some(key);
    Ok(())
}

/// Verify the app password. On success the vault key stays in memory.
#[tauri::command]
pub async fn unlock(
    app: AppHandle,
    state: State<'_, AppState>,
    password: String,
) -> Result<bool, XvvError> {
    let _operation = state.auth_operation.lock().await;
    let Some(record) = auth::load_record(&app)? else {
        return Err(XvvError::Config("no password configured".into()));
    };
    let key = password_work(move || {
        if !auth::verify_record(&record, &password) {
            return Ok(None);
        }
        auth::derive_key(&record, &password).map(Some)
    })
    .await?;
    let Some(key) = key else {
        return Ok(false);
    };
    *state
        .vault_key
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))? = Some(key);
    Ok(true)
}

/// Drop the vault key. Credentials stay on disk but cannot be read.
#[tauri::command]
pub async fn lock_app(state: State<'_, AppState>) -> Result<(), XvvError> {
    let _operation = state.auth_operation.lock().await;
    *state
        .vault_key
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))? = None;
    Ok(())
}

/// Change the app password and re-encrypt stored camera credentials.
#[tauri::command]
pub async fn change_app_password(
    app: AppHandle,
    state: State<'_, AppState>,
    current: String,
    password: String,
    confirm: String,
) -> Result<(), XvvError> {
    let _operation = state.auth_operation.lock().await;
    let Some(record) = auth::load_record(&app)? else {
        return Err(XvvError::Config("no password configured".into()));
    };
    if password != confirm {
        return Err(XvvError::Config("passwords do not match".into()));
    }
    let violations = auth::policy_violations(&password);
    if !violations.is_empty() {
        return Err(XvvError::Config(format!(
            "password policy: {}",
            violations.join(",")
        )));
    }

    let (old_key, new_record, new_key) = password_work(move || {
        if !auth::verify_record(&record, &current) {
            return Err(XvvError::Config("current password is wrong".into()));
        }
        let old_key = auth::derive_key(&record, &current)?;
        let new_record = auth::create_record(&password)?;
        let new_key = auth::derive_key(&new_record, &password)?;
        Ok((old_key, new_record, new_key))
    })
    .await?;

    credentials::reencrypt_all(&app, &old_key, &new_key)?;
    auth::write_record(&app, &new_record)?;
    *state
        .vault_key
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))? = Some(new_key);
    Ok(())
}

/// Danger zone: delete every stored setting and credential.
#[tauri::command]
pub async fn reset_app_configuration(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), XvvError> {
    let _operation = state.auth_operation.lock().await;
    *state
        .vault_key
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))? = None;
    let store = app
        .store(auth::STORE_FILE)
        .map_err(|e| XvvError::Config(format!("open store: {e}")))?;
    store.clear();
    store
        .save()
        .map_err(|e| XvvError::Config(format!("save store: {e}")))
}

// ---------------------------------------------------------------------------
// Camera credentials (encrypted at rest)
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn save_credential(
    app: AppHandle,
    state: State<'_, AppState>,
    dev_id: u32,
    username: String,
    password: String,
) -> Result<(), XvvError> {
    let key = state.key()?;
    credentials::save_credential(&app, &key, dev_id, &username, &password)
}

#[tauri::command]
pub fn load_credential(
    app: AppHandle,
    state: State<'_, AppState>,
    dev_id: u32,
) -> Result<Option<CredentialView>, XvvError> {
    let key = state.key()?;
    credentials::load_credential(&app, &key, dev_id)
}

#[tauri::command]
pub fn list_credentials(app: AppHandle) -> Result<Vec<StoredCredential>, XvvError> {
    credentials::list_credentials(&app)
}

#[tauri::command]
pub fn delete_credential(app: AppHandle, dev_id: u32) -> Result<(), XvvError> {
    credentials::delete_credential(&app, dev_id)
}

// ---------------------------------------------------------------------------
// Live stream (PLAY)
// ---------------------------------------------------------------------------

/// Wire shape of a media frame: binary payload travels as base64 so the
/// JSON event does not degrade into a `Vec<u8>` number array.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamFrameWire {
    pub kind: String,
    pub pts_ms: u64,
    pub fps: u16,
    /// True for a keyframe; a decoder must (re)start on one of these.
    pub keyframe: bool,
    /// Id of the `start_stream` call that produced the frame. The UI drops
    /// frames from a session it has already replaced.
    pub session: u64,
    pub data_b64: String,
}

/// Wire shape of an audio chunk: 16-bit little-endian PCM, mono, at
/// `sample_rate`, already decoded from the camera's ADPCM blocks.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioFrameWire {
    pub pts_ms: u64,
    pub session: u64,
    pub sample_rate: u32,
    pub data_b64: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamStatusWire {
    pub state: String,
    /// Id of the `start_stream` call this transition belongs to.
    pub session: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamInfoWire {
    pub width: u32,
    pub height: u32,
    pub fps: u16,
    pub audio: bool,
    pub running: bool,
    pub receiving: bool,
}

impl From<StreamInfoCore> for StreamInfoWire {
    fn from(info: StreamInfoCore) -> Self {
        Self {
            width: info.width,
            height: info.height,
            fps: info.fps,
            audio: info.audio,
            running: info.running,
            receiving: info.receiving,
        }
    }
}

fn encode_frame(
    kind: &str,
    pts_ms: u64,
    fps: u16,
    keyframe: bool,
    session: u64,
    data: &[u8],
) -> StreamFrameWire {
    StreamFrameWire {
        kind: kind.to_string(),
        pts_ms,
        fps,
        keyframe,
        session,
        data_b64: base64::engine::general_purpose::STANDARD.encode(data),
    }
}

/// Start a live stream, replacing any session that is already running.
///
/// `session` is chosen by the caller so it can tag and later stop exactly its
/// own stream; see [`stop_stream`].
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn start_stream(
    app: AppHandle,
    state: State<'_, AppState>,
    ip: String,
    dev_id: u32,
    handle: u32,
    stream: u8,
    audio: bool,
    session: u64,
) -> Result<(), XvvError> {
    let ip: std::net::IpAddr = ip
        .parse()
        .map_err(|_| XvvError::Network(format!("invalid ip: {ip}")))?;

    // Stop the previous session first; dropping the handle signals its task.
    // A late `stopped` from it is dropped by the UI because it carries the
    // older session id.
    {
        let mut guard = state
            .stream
            .lock()
            .map_err(|_| XvvError::Config("state poisoned".into()))?;
        if let Some(previous) = guard.take() {
            previous.handle.stop();
        }
    }

    let sink_app = app.clone();
    let sink: FrameSink = Arc::new(move |event| match event {
        StreamEvent::Started(info) => {
            let _ = sink_app.emit(
                "stream://status",
                StreamStatusWire {
                    state: "started".into(),
                    session,
                    message: None,
                    width: Some(info.width),
                    height: Some(info.height),
                },
            );
        }
        StreamEvent::Video(chunk) => {
            let _ = sink_app.emit(
                "stream://video",
                encode_frame(
                    "video",
                    chunk.pts_ms,
                    chunk.fps,
                    chunk.keyframe,
                    session,
                    &chunk.data,
                ),
            );
        }
        StreamEvent::Audio(chunk) => {
            let _ = sink_app.emit(
                "stream://audio",
                AudioFrameWire {
                    pts_ms: chunk.pts_ms,
                    session,
                    sample_rate: chunk.sample_rate,
                    data_b64: base64::engine::general_purpose::STANDARD.encode(&chunk.pcm),
                },
            );
        }
        StreamEvent::Stopped => {
            let _ = sink_app.emit(
                "stream://status",
                StreamStatusWire {
                    state: "stopped".into(),
                    session,
                    message: None,
                    width: None,
                    height: None,
                },
            );
        }
        StreamEvent::Error(message) => {
            let _ = sink_app.emit(
                "stream://status",
                StreamStatusWire {
                    state: "error".into(),
                    session,
                    message: Some(message),
                    width: None,
                    height: None,
                },
            );
        }
    });

    let config = StreamConfig {
        ip,
        dev_id,
        handle,
        stream,
        audio,
    };
    let handle = stream_svc::spawn(config, sink)?;

    let mut guard = state
        .stream
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))?;
    *guard = Some(ActiveStream { session, handle });
    Ok(())
}

/// Stop the stream owned by `session`, if it is still the current one.
///
/// Passing the caller's own id makes this safe against races: a stale cleanup
/// cannot tear down a stream that replaced it. Omit `session` to stop whatever
/// is running (used on app exit).
#[tauri::command]
pub fn stop_stream(state: State<'_, AppState>, session: Option<u64>) -> Result<(), XvvError> {
    let mut guard = state
        .stream
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))?;
    let owned = match (guard.as_ref(), session) {
        (Some(active), Some(id)) => active.session == id,
        (Some(_), None) => true,
        (None, _) => false,
    };
    if owned && let Some(active) = guard.take() {
        active.handle.stop();
    }
    Ok(())
}

/// Snapshot of the current stream, if one has been started.
#[tauri::command]
pub fn stream_status(state: State<'_, AppState>) -> Result<Option<StreamInfoWire>, XvvError> {
    let guard = state
        .stream
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))?;
    Ok(guard.as_ref().map(|active| active.handle.info().into()))
}

/// One PTZ nudge.
///
/// Control frames share the live socket, so this is only meaningful while a
/// stream is running; without one the camera simply receives nothing.
#[tauri::command]
pub fn ptz_move(
    state: State<'_, AppState>,
    left: bool,
    right: bool,
    up: bool,
    down: bool,
    step: Option<u16>,
) -> Result<bool, XvvError> {
    let dir = PtzDir {
        left,
        right,
        up,
        down,
    };
    let frame = control::build_ptz(dir, 0, step.unwrap_or(0));
    send_control(&state, frame)
}

/// Switch the camera's white light: `on` 1001 / `off` 1002 / `auto` 1003.
///
/// `save` asks the camera to persist the choice across power cycles; the
/// vendor app always sets it, so callers normally pass `true`.
#[tauri::command]
pub fn set_light(
    state: State<'_, AppState>,
    action: u32,
    intensity: Option<u8>,
    save: Option<bool>,
) -> Result<bool, XvvError> {
    let frame = control::build_light(action, intensity.unwrap_or(0), save.unwrap_or(true));
    send_control(&state, frame)
}

/// Switch night vision and optionally the star-light mode on cmd 197.
///
/// `action` is the night-vision mode (1001/1002/1003) and `star` the star-light
/// mode with the same values; an existing `star` of 0 leaves that field at 0.
#[tauri::command]
pub fn set_night_vision(
    state: State<'_, AppState>,
    action: u32,
    star: Option<u32>,
    save: Option<bool>,
) -> Result<bool, XvvError> {
    let frame = control::build_night_vision(action, star.unwrap_or(0), save.unwrap_or(true));
    send_control(&state, frame)
}

/// Snapshot of the talk session, if one was started.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TalkInfoWire {
    pub running: bool,
    pub linked: bool,
    pub blocks_sent: u64,
}

impl From<TalkInfoCore> for TalkInfoWire {
    fn from(info: TalkInfoCore) -> Self {
        TalkInfoWire {
            running: info.running,
            linked: info.linked,
            blocks_sent: info.blocks_sent,
        }
    }
}

/// Start a talk (speaker) session and begin capturing the microphone.
///
/// Talk uses its own connection to the camera and its own handshake, so it is
/// independent of [`start_stream`]: the picture can keep running, and talk can
/// run without one. It still needs the login `handle`.
/// `async` on purpose: the talk task is spawned onto a tokio runtime, and a
/// synchronous command would run on the main thread where there is none.
#[tauri::command]
pub async fn start_talk(
    state: State<'_, AppState>,
    ip: String,
    dev_id: u32,
    handle: u32,
) -> Result<TalkInfoWire, XvvError> {
    stop_talk_session(&state)?;

    let address = ip
        .parse()
        .map_err(|_| XvvError::Config(format!("invalid camera address: {ip}")))?;
    // Open the microphone first: if it cannot be opened there is no point
    // holding a camera connection open.
    let mic = crate::mic::start()?;
    let talk = talk_svc::spawn(
        TalkConfig {
            ip: address,
            dev_id,
            handle,
        },
        mic,
    )?;

    let info = talk.info().into();
    *state
        .talk
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))? =
        Some(ActiveTalk { handle: talk });
    Ok(info)
}

/// Snapshot of the talk session.
#[tauri::command]
pub fn talk_status(state: State<'_, AppState>) -> Result<Option<TalkInfoWire>, XvvError> {
    let guard = state
        .talk
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))?;
    Ok(guard.as_ref().map(|active| active.handle.info().into()))
}

/// Stop talking: flush the last block, release the microphone, close the
/// connection. Safe to call when nothing is running.
#[tauri::command]
pub fn stop_talk(state: State<'_, AppState>) -> Result<(), XvvError> {
    stop_talk_session(&state)
}

fn stop_talk_session(state: &State<'_, AppState>) -> Result<(), XvvError> {
    let mut guard = state
        .talk
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))?;
    if let Some(active) = guard.take() {
        active.handle.stop();
    }
    Ok(())
}

fn send_control(
    state: &State<'_, AppState>,
    frame: [u8; control::CONTROL_LEN],
) -> Result<bool, XvvError> {
    let guard = state
        .stream
        .lock()
        .map_err(|_| XvvError::Config("state poisoned".into()))?;
    let Some(active) = guard.as_ref() else {
        return Ok(false);
    };
    Ok(active.handle.control(ControlCommand(frame)))
}
