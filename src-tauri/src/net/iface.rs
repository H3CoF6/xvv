//! Broadcast target enumeration.
//!
//! Only real, connected IPv4 interfaces are used. Virtual adapters (Clash TUN,
//! Tailscale, Docker bridges, libvirt/veth) are filtered out so we never spray
//! discovery traffic into fake-ip ranges or container networks.
//!
//! Filtering is name-based (cross-platform) plus an IP-range sanity check:
//! CGNAT (100.64.0.0/10, used by Tailscale) and link-local are rejected.

use std::collections::BTreeSet;
use std::net::Ipv4Addr;

use if_addrs::{IfAddr, Ifv4Addr};

/// Interface name prefixes that are never physical.
const VIRTUAL_PREFIXES: &[&str] = &[
    "docker", "br-", "veth", "virbr", "vboxnet", "vmnet", "tailscale", "utun", "Meta", "tun",
    "tap", "clash", "wg", "zt", "ham", "nordlynx", "proton", "lo",
];

/// Whether an interface name looks virtual.
pub fn is_virtual_iface(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    VIRTUAL_PREFIXES
        .iter()
        .any(|p| lower.starts_with(&p.to_ascii_lowercase()))
}

/// Whether an IPv4 address is usable as a LAN source (not loopback/link-local/CGNAT).
pub fn is_lan_ipv4(ip: Ipv4Addr) -> bool {
    if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || ip.is_broadcast() {
        return false;
    }
    // 100.64.0.0/10  (CGNAT, Tailscale)
    let octets = ip.octets();
    if octets[0] == 100 && (64..=127).contains(&octets[1]) {
        return false;
    }
    true
}

/// Compute the directed broadcast address for an interface.
fn broadcast_of(iface: &Ifv4Addr) -> Option<Ipv4Addr> {
    if let Some(b) = iface.broadcast {
        return Some(b);
    }
    let ip = u32::from(iface.ip);
    let mask = u32::from(iface.netmask);
    if mask == 0 {
        return None;
    }
    Some(Ipv4Addr::from(ip | !mask))
}

/// All candidate broadcast addresses: the limited broadcast `255.255.255.255`
/// plus each physical interface's directed broadcast.
pub fn broadcast_targets() -> Vec<Ipv4Addr> {
    let mut set: BTreeSet<Ipv4Addr> = BTreeSet::new();
    set.insert(Ipv4Addr::BROADCAST);

    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if is_virtual_iface(&iface.name) {
                continue;
            }
            let IfAddr::V4(v4) = iface.addr else {
                continue;
            };
            if !is_lan_ipv4(v4.ip) {
                continue;
            }
            if let Some(bcast) = broadcast_of(&v4)
                && bcast != Ipv4Addr::UNSPECIFIED
            {
                set.insert(bcast);
            }
        }
    }

    set.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_virtual_names() {
        for n in [
            "docker0",
            "br-bbd873fe0028",
            "veth6c6a878",
            "virbr0",
            "tailscale0",
            "utun3",
            "Meta",
            "tun0",
            "tap0",
            "clash0",
            "lo",
        ] {
            assert!(is_virtual_iface(n), "{n} should be virtual");
        }
        for n in ["wlan0", "eth0", "enp2s0f0", "enp5s0", "wlp3s0"] {
            assert!(!is_virtual_iface(n), "{n} should be physical");
        }
    }

    #[test]
    fn filters_non_lan_ips() {
        assert!(!is_lan_ipv4(Ipv4Addr::new(127, 0, 0, 1)));
        assert!(!is_lan_ipv4(Ipv4Addr::new(169, 254, 1, 1)));
        assert!(!is_lan_ipv4(Ipv4Addr::new(100, 100, 1, 1))); // CGNAT
        assert!(is_lan_ipv4(Ipv4Addr::new(192, 168, 1, 108)));
        assert!(is_lan_ipv4(Ipv4Addr::new(10, 0, 0, 5)));
    }

    #[test]
    fn broadcast_calc() {
        let iface = Ifv4Addr {
            ip: Ipv4Addr::new(192, 168, 1, 108),
            netmask: Ipv4Addr::new(255, 255, 255, 0),
            prefixlen: 24,
            broadcast: None,
        };
        assert_eq!(broadcast_of(&iface), Some(Ipv4Addr::new(192, 168, 1, 255)));
    }

    #[test]
    fn always_has_limited_broadcast() {
        let t = broadcast_targets();
        assert!(t.contains(&Ipv4Addr::BROADCAST));
    }
}
