//! Long-lived LAN discovery service.
//!
//! A single tokio task owns both UDP sockets and a device table:
//! - every `poll_interval` it broadcasts `NVDEVSEARCH^100` to all targets
//! - replies on :10009 are parsed and stamped into the table
//! - a device unseen for `offline_after` is marked offline
//! - changes are coalesced and pushed through the sink every `flush_interval`
//!
//! Replies arrive in bursts, so events are debounced rather than emitted per
//! datagram.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio::net::UdpSocket;
use tokio::sync::oneshot;
use tokio::time::interval;

use crate::error::XvvError;
use crate::net::iface;
use crate::protocol::discovery::{self, DiscoveredDevice};

fn epoch_ms(now: SystemTime) -> i64 {
    now.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub struct DiscoveryConfig {
    pub poll_interval: Duration,
    pub offline_after: Duration,
    pub flush_interval: Duration,
}

impl Default for DiscoveryConfig {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_secs(2),
            offline_after: Duration::from_secs(6),
            flush_interval: Duration::from_millis(200),
        }
    }
}

/// Snapshot of a device with liveness metadata, safe to serialize to the UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSnapshot {
    pub dev_id: u32,
    pub mac: String,
    pub ip: String,
    pub netmask: String,
    pub gateway: String,
    pub main_port: u16,
    pub online: bool,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
}

/// Incremental change set pushed to the frontend.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryDelta {
    pub added: Vec<DeviceSnapshot>,
    pub updated: Vec<DeviceSnapshot>,
    /// Device ids that went offline or disappeared.
    pub removed: Vec<u32>,
}

impl DiscoveryDelta {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.updated.is_empty() && self.removed.is_empty()
    }
}

/// Sink invoked on every non-empty delta.
pub type EventSink = Arc<dyn Fn(DiscoveryDelta) + Send + Sync>;

#[derive(Debug, Clone)]
struct DeviceRecord {
    device: DiscoveredDevice,
    first_seen_ms: i64,
    last_seen_ms: i64,
    last_seen: Instant,
    online: bool,
    dirty: bool,
}

impl DeviceRecord {
    fn snapshot(&self, last_seen_ms: i64) -> DeviceSnapshot {
        DeviceSnapshot {
            dev_id: self.device.dev_id,
            mac: self.device.mac.clone(),
            ip: self.device.ip.to_string(),
            netmask: self.device.netmask.clone(),
            gateway: self.device.gateway.clone(),
            main_port: self.device.main_port,
            online: self.online,
            first_seen_ms: self.first_seen_ms,
            last_seen_ms,
        }
    }
}

type Table = Arc<Mutex<HashMap<u32, DeviceRecord>>>;

/// Handle returned to callers: holds the snapshot table and a shutdown switch.
pub struct DiscoveryHandle {
    table: Table,
    stop_tx: Option<oneshot::Sender<()>>,
}

impl DiscoveryHandle {
    /// Current device list, online devices first.
    pub fn snapshot(&self) -> Vec<DeviceSnapshot> {
        let guard = match self.table.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let mut out: Vec<DeviceSnapshot> = guard
            .values()
            .map(|r| r.snapshot(r.last_seen_ms))
            .collect();
        out.sort_by(|a, b| b.online.cmp(&a.online).then(a.dev_id.cmp(&b.dev_id)));
        out
    }

    /// Stop the background task.
    pub fn stop(mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for DiscoveryHandle {
    fn drop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
    }
}

fn build_tx_socket() -> Result<std::net::UdpSocket, XvvError> {
    use socket2::{Domain, Protocol, Socket, Type};
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;
    sock.set_broadcast(true)?;
    // Prefer the canonical send port; fall back to an ephemeral one.
    let canonical: SocketAddr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, discovery::SEND_PORT));
    if sock.bind(&canonical.into()).is_err() {
        sock.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)).into())?;
    }
    sock.set_nonblocking(true)?;
    Ok(sock.into())
}

fn build_rx_socket() -> Result<std::net::UdpSocket, XvvError> {
    use socket2::{Domain, Protocol, Socket, Type};
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;
    let addr: SocketAddr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, discovery::RECV_PORT));
    sock.bind(&addr.into())?;
    sock.set_nonblocking(true)?;
    Ok(sock.into())
}

/// Spawn the discovery loop. Returns a handle for snapshots and shutdown.
pub fn spawn(config: DiscoveryConfig, sink: EventSink) -> Result<DiscoveryHandle, XvvError> {
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let table: Table = Arc::new(Mutex::new(HashMap::new()));
    let table_task = Arc::clone(&table);

    tokio::spawn(async move {
        if let Err(e) = run_loop(config, sink, table_task, stop_rx).await {
            eprintln!("discovery loop exited: {e}");
        }
    });

    Ok(DiscoveryHandle {
        table,
        stop_tx: Some(stop_tx),
    })
}

async fn run_loop(
    config: DiscoveryConfig,
    sink: EventSink,
    table: Table,
    mut stop_rx: oneshot::Receiver<()>,
) -> Result<(), XvvError> {
    // Bind the receive socket first so replies cannot be missed while the
    // send socket is being set up.
    let rx = UdpSocket::from_std(build_rx_socket()?)?;
    let tx = UdpSocket::from_std(build_tx_socket()?)?;

    let mut poll = interval(config.poll_interval);
    let mut flush = interval(config.flush_interval);
    let mut buf = vec![0u8; 2048];

    loop {
        tokio::select! {
            _ = &mut stop_rx => break,

            _ = poll.tick() => {
                let targets = iface::broadcast_targets();
                for addr in targets {
                    let dst = SocketAddr::from((addr, discovery::SEND_PORT));
                    let _ = tx.send_to(discovery::SEARCH_MSG, dst).await;
                }
                reap_offline(&table, config.offline_after, &sink);
            }

            res = rx.recv_from(&mut buf) => {
                if let Ok((n, src)) = res
                    && let Some(dev) = discovery::parse_device_result(&buf[..n], src)
                {
                    ingest(&table, dev);
                }
            }

            _ = flush.tick() => {
                let delta = take_delta(&table);
                if !delta.is_empty() {
                    sink(delta);
                }
            }
        }
    }

    Ok(())
}

fn ingest(table: &Table, device: DiscoveredDevice) {
    let now = Instant::now();
    let now_ms = epoch_ms(SystemTime::now());
    let key = device.dev_id;
    let mut guard = match table.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    match guard.get_mut(&key) {
        Some(rec) => {
            let changed = rec.device.ip != device.ip || rec.device.main_port != device.main_port;
            rec.device = device;
            rec.last_seen = now;
            rec.last_seen_ms = now_ms;
            if !rec.online {
                rec.online = true;
                rec.dirty = true;
            } else if changed {
                rec.dirty = true;
            }
        }
        None => {
            guard.insert(
                key,
                DeviceRecord {
                    device,
                    first_seen_ms: now_ms,
                    last_seen_ms: now_ms,
                    last_seen: now,
                    online: true,
                    dirty: true,
                },
            );
        }
    }
}

fn reap_offline(table: &Table, offline_after: Duration, _sink: &EventSink) {
    let now = Instant::now();
    let mut guard = match table.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    for rec in guard.values_mut() {
        if rec.online && now.duration_since(rec.last_seen) > offline_after {
            rec.online = false;
            rec.dirty = true;
        }
    }
}

fn take_delta(table: &Table) -> DiscoveryDelta {
    let mut delta = DiscoveryDelta::default();
    let mut guard = match table.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    for rec in guard.values_mut() {
        if !rec.dirty {
            continue;
        }
        rec.dirty = false;
        let snap = rec.snapshot(rec.last_seen_ms);
        if rec.online {
            delta.added.push(snap);
        } else {
            delta.removed.push(rec.device.dev_id);
        }
    }
    delta
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn sample(dev_id: u32, ip: &str) -> DiscoveredDevice {
        DiscoveredDevice {
            dev_id,
            mac: "aa:bb:cc:dd:ee:ff".into(),
            ip: ip.parse::<Ipv4Addr>().unwrap(),
            netmask: "255.255.255.0".into(),
            gateway: "192.168.1.1".into(),
            main_port: 8800,
            port_10008: 5040,
            port_10009: 5050,
            raw: String::new(),
        }
    }

    #[test]
    fn ingest_marks_dirty_once() {
        let table: Table = Arc::new(Mutex::new(HashMap::new()));
        ingest(&table, sample(1, "192.168.1.10"));
        let delta = take_delta(&table);
        assert_eq!(delta.added.len(), 1);
        assert!(delta.removed.is_empty());

        // A second flush with no new data yields nothing.
        let delta2 = take_delta(&table);
        assert!(delta2.is_empty());
    }

    #[test]
    fn reap_marks_offline() {
        let table: Table = Arc::new(Mutex::new(HashMap::new()));
        ingest(&table, sample(7, "192.168.1.20"));
        let _ = take_delta(&table); // clear dirty
        let sink: EventSink = Arc::new(|_| {});
        reap_offline(&table, Duration::from_secs(0), &sink);
        // Force-offline should now produce a removal on the next flush.
        std::thread::sleep(Duration::from_millis(5));
        reap_offline(&table, Duration::from_millis(1), &sink);
        let delta = take_delta(&table);
        assert!(delta.removed.contains(&7));
    }
}
