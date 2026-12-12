//! LAN discovery: `NVDEVSEARCH^100` broadcast out on :10008, cameras reply
//! with `NVDEVRESULT^200^...` to :10009.
//!
//! Sample reply (real hardware):
//! `NVDEVRESULT^200^a4:ef:15:92:5c:50^192.168.1.103^255.255.255.0^192.168.1.1^5040^5050^5051^8800^7050^5040^62017641^0^1`

use std::net::{Ipv4Addr, SocketAddr};

use serde::{Deserialize, Serialize};

pub const SEARCH_MSG: &[u8] = b"NVDEVSEARCH^100";
pub const SEND_PORT: u16 = 10008;
pub const RECV_PORT: u16 = 10009;
pub const RESULT_PREFIX: &str = "NVDEVRESULT^";

/// A device as reported by the UDP discovery response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredDevice {
    pub dev_id: u32,
    pub mac: String,
    pub ip: Ipv4Addr,
    pub netmask: String,
    pub gateway: String,
    pub main_port: u16,
    pub port_10008: u16,
    pub port_10009: u16,
    pub raw: String,
}

/// Parse a discovery datagram. Returns `None` for anything that is not a
/// well-formed `NVDEVRESULT^200` response.
pub fn parse_device_result(buf: &[u8], src: SocketAddr) -> Option<DiscoveredDevice> {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let text = String::from_utf8_lossy(&buf[..end]);
    let text = text.trim();
    if !text.starts_with(RESULT_PREFIX) {
        return None;
    }

    let parts: Vec<&str> = text.split('^').collect();
    // Need at least through the device id field (index 12).
    if parts.len() < 13 {
        return None;
    }
    if parts.first() != Some(&"NVDEVRESULT") {
        return None;
    }

    let ip: Ipv4Addr = parts
        .get(3)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| match src.ip() {
            std::net::IpAddr::V4(v4) => v4,
            std::net::IpAddr::V6(_) => Ipv4Addr::UNSPECIFIED,
        });

    Some(DiscoveredDevice {
        dev_id: parts.get(12).and_then(|s| s.parse().ok()).unwrap_or(0),
        mac: parts.get(2).copied().unwrap_or("").to_string(),
        ip,
        netmask: parts.get(4).copied().unwrap_or("").to_string(),
        gateway: parts.get(5).copied().unwrap_or("").to_string(),
        main_port: parts
            .get(9)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(8800),
        port_10008: parts
            .get(6)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(SEND_PORT),
        port_10009: parts
            .get(7)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(RECV_PORT),
        raw: text.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &[u8] = b"NVDEVRESULT^200^a4:ef:15:92:5c:50^192.168.1.103^255.255.255.0^192.168.1.1^5040^5050^5051^8800^7050^5040^62017641^0^1";

    fn src() -> SocketAddr {
        "192.168.1.108:10009".parse().unwrap()
    }

    #[test]
    fn parses_real_sample() {
        let d = parse_device_result(SAMPLE, src()).expect("should parse");
        assert_eq!(d.dev_id, 62017641);
        assert_eq!(d.ip, Ipv4Addr::new(192, 168, 1, 103));
        assert_eq!(d.mac, "a4:ef:15:92:5c:50");
        assert_eq!(d.main_port, 8800);
        assert_eq!(d.port_10008, 5040);
        assert_eq!(d.port_10009, 5050);
        assert_eq!(d.gateway, "192.168.1.1");
    }

    #[test]
    fn tolerates_nul_termination() {
        let mut buf = SAMPLE.to_vec();
        buf.push(0);
        buf.extend_from_slice(b"garbage");
        let d = parse_device_result(&buf, src()).unwrap();
        assert_eq!(d.dev_id, 62017641);
    }

    #[test]
    fn rejects_wrong_prefix() {
        assert!(parse_device_result(b"XVVSEARCH^100", src()).is_none());
    }

    #[test]
    fn rejects_short() {
        assert!(parse_device_result(b"NVDEVRESULT^200^aa", src()).is_none());
    }
}
