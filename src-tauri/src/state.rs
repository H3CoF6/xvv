//! Shared application state.
//!
//! The discovery handle is kept behind a mutex so commands can restart it and
//! the window can query snapshots. The handle owns the shutdown channel, so
//! dropping it (e.g. on exit) stops the background task.

use std::sync::Mutex;

use crate::net::discover_svc::DiscoveryHandle;

#[derive(Default)]
pub struct AppState {
    pub discovery: Mutex<Option<DiscoveryHandle>>,
}
