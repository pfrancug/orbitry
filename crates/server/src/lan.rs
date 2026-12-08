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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    const PORT: u16 = 8377;

    fn allowed_ips() -> Vec<IpAddr> {
        vec![
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)),
            IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)),
        ]
    }

    fn headers(name: axum::http::HeaderName, value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(name, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn host_allowed_matrix() {
        let allowed = allowed_ips();
        for host in [
            "localhost",
            "localhost:8377",
            "LOCALHOST:8377",
            "localhost.:8377",
            "127.0.0.1",
            "127.0.0.1:8377",
            "[::1]",
            "[::1]:8377",
            "192.168.1.20",
            "192.168.1.20:8377",
            "10.0.0.5:8377",
        ] {
            assert!(host_allowed(host, PORT, &allowed), "expected allowed: {host}");
        }
        for host in [
            "localhost:9999",
            "127.0.0.1:9999",
            "192.168.1.20:9999",
            // Private but not a bound interface: still blocked.
            "192.168.1.99:8377",
            "8.8.8.8:8377",
            "203.0.113.10",
            "example.com:8377",
            "evil.localhost:8377",
            "127.0.0.1:abc",
            "127.0.0.1:99999",
            "[::1]:abc",
            "",
        ] {
            assert!(!host_allowed(host, PORT, &allowed), "expected blocked: {host}");
        }
    }

    #[test]
    fn origin_allowed_matrix() {
        let allowed = allowed_ips();
        for origin in [
            "http://localhost:8377",
            "http://127.0.0.1:8377",
            "http://192.168.1.20:8377",
            "http://192.168.1.20:8377/dashboard",
            "http://[::1]:8377",
            "http://10.0.0.5:8377",
        ] {
            assert!(origin_allowed(origin, PORT, &allowed), "expected allowed: {origin}");
        }
        for origin in [
            "http://8.8.8.8:8377",
            "http://192.168.1.99:8377",
            "http://evil.example:8377",
            "http://localhost:9999",
            "localhost:8377",
            "",
        ] {
            assert!(!origin_allowed(origin, PORT, &allowed), "expected blocked: {origin}");
        }
    }

    #[test]
    fn header_wrappers_missing_and_present() {
        let allowed = allowed_ips();
        // Host is required; Origin is optional (non-browser clients).
        assert!(!host_header_allowed(&HeaderMap::new(), PORT, &allowed));
        assert!(origin_header_allowed(&HeaderMap::new(), PORT, &allowed));

        assert!(host_header_allowed(
            &headers(HOST, "127.0.0.1:8377"),
            PORT,
            &allowed
        ));
        assert!(!host_header_allowed(
            &headers(HOST, "8.8.8.8:8377"),
            PORT,
            &allowed
        ));
        assert!(!host_header_allowed(
            &headers(HOST, "127.0.0.1:9999"),
            PORT,
            &allowed
        ));

        assert!(origin_header_allowed(
            &headers(ORIGIN, "http://127.0.0.1:8377"),
            PORT,
            &allowed
        ));
        assert!(!origin_header_allowed(
            &headers(ORIGIN, "http://8.8.8.8:8377"),
            PORT,
            &allowed
        ));
    }
}
