//! Private LAN address helpers for the Network settings panel.

use std::net::{IpAddr, Ipv4Addr};

use axum::http::header::{HOST, ORIGIN};
use axum::http::HeaderMap;

/// Return this machine's private IPv4 addresses suitable for LAN URLs.
pub fn private_ipv4_addrs() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return out;
    };
    for iface in ifaces {
        if iface.is_loopback() {
            continue;
        }
        let IpAddr::V4(ip) = iface.ip() else {
            continue;
        };
        if !ip.is_private() {
            continue;
        }
        if out.iter().any(|existing| existing == &ip) {
            continue;
        }
        out.push(ip);
    }
    out.sort();
    out
}

/// Dashboard URLs for each private IPv4 on the given port.
pub fn lan_urls(port: u16) -> Vec<String> {
    private_ipv4_addrs()
        .into_iter()
        .map(|ip| format!("http://{ip}:{port}"))
        .collect()
}

/// Allowlist check for the `Host` header: `localhost`, any loopback IP, or a
/// bound address (loopback + private LAN interfaces bound at startup). An
/// explicit port must equal the bound port. Missing/malformed values fail.
pub fn host_header_allowed(headers: &HeaderMap, port: u16, allowed_ips: &[IpAddr]) -> bool {
    let Some(value) = headers.get(HOST).and_then(|value| value.to_str().ok()) else {
        return false;
    };
    host_allowed(value, port, allowed_ips)
}

/// Allowlist check for the `Origin` header, present on browser fetches and
/// WebSocket upgrades. Absent Origin (non-browser clients) passes; a present
/// Origin must carry an allowlisted authority.
pub fn origin_header_allowed(headers: &HeaderMap, port: u16, allowed_ips: &[IpAddr]) -> bool {
    match headers.get(ORIGIN) {
        None => true,
        Some(value) => value
            .to_str()
            .is_ok_and(|value| origin_allowed(value, port, allowed_ips)),
    }
}

fn origin_allowed(value: &str, port: u16, allowed_ips: &[IpAddr]) -> bool {
    let Some((_, authority)) = value.trim().split_once("://") else {
        return false;
    };
    let authority = authority.split('/').next().unwrap_or("");
    host_allowed(authority, port, allowed_ips)
}

fn host_allowed(value: &str, port: u16, allowed_ips: &[IpAddr]) -> bool {
    let Some((host, host_port)) = split_host_port(value.trim()) else {
        return false;
    };
    if let Some(host_port) = host_port {
        if host_port != port {
            return false;
        }
    }
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host == "localhost" {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(ip) => ip.is_loopback() || allowed_ips.iter().any(|allowed| *allowed == ip),
        Err(_) => false,
    }
}

/// Split `host[:port]` / `[ipv6][:port]`; `None` on a malformed port.
fn split_host_port(value: &str) -> Option<(&str, Option<u16>)> {
    if let Some(rest) = value.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = &rest[..end];
        return match rest[end + 1..].strip_prefix(':') {
            None => Some((host, None)),
            Some(port) => Some((host, Some(port.parse().ok()?))),
        };
    }
    match value.rsplit_once(':') {
        None => Some((value, None)),
        Some((host, port)) => Some((host, Some(port.parse().ok()?))),
    }
}
