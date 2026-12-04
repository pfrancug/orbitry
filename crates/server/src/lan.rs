//! Private LAN address helpers for the Network settings panel.

use std::net::{IpAddr, Ipv4Addr};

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
