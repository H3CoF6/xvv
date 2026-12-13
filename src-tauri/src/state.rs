//! Shared application state.
//!
//! The discovery handle is kept behind a mutex so commands can restart it and
//! the window can query snapshots. The vault key exists only while the app is
//! unlocked; locking drops it so credentials cannot be decrypted.

use std::sync::Mutex;

use crate::auth::KEY_LEN;
use crate::net::discover_svc::DiscoveryHandle;
use crate::net::stream_svc::StreamHandle;
use crate::net::talk_svc::TalkHandle;

/// The currently running stream and the UI session that owns it.
///
/// The session id is chosen by the frontend *before* it starts the stream, so
/// it can tag every event and stop exactly its own stream: a cleanup from a
/// superseded component can no longer kill the replacement session.
pub struct ActiveStream {
    pub session: u64,
    pub handle: StreamHandle,
}

/// The running talk (speaker) session and the microphone feeding it.
///
/// Talk has its own connection to the camera, independent of the media stream,
/// but it still needs the login handle, so the UI can only start it after a
/// successful login.
pub struct ActiveTalk {
    pub handle: TalkHandle,
}

#[derive(Default)]
pub struct AppState {
    /// Serialize password changes and unlocks with lock/reset across worker awaits.
    pub auth_operation: tokio::sync::Mutex<()>,
    pub discovery: Mutex<Option<DiscoveryHandle>>,
    pub stream: Mutex<Option<ActiveStream>>,
    pub talk: Mutex<Option<ActiveTalk>>,
    pub vault_key: Mutex<Option<[u8; KEY_LEN]>>,
}

impl AppState {
    /// Current vault key, if the app is unlocked.
    pub fn key(&self) -> Result<[u8; KEY_LEN], crate::error::XvvError> {
        self.vault_key
            .lock()
            .ok()
            .and_then(|g| *g)
            .ok_or_else(|| crate::error::XvvError::Config("app is locked".into()))
    }
}
