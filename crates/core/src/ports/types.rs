use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PortSource {
    Default,
    Config,
    Env,
    Flag,
    Bridge,
    Log,
    Process,
}

impl PortSource {
    pub(crate) fn rank(self) -> u8 {
        match self {
            PortSource::Default => 0,
            PortSource::Config => 1,
            PortSource::Env => 2,
            PortSource::Flag => 3,
            PortSource::Bridge => 4,
            PortSource::Log => 5,
            PortSource::Process => 6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortInfo {
    pub port: u16,
    pub source: PortSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub binds: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_url: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignored: bool,
}

impl PortInfo {
    pub fn new(port: u16, source: PortSource) -> Option<Self> {
        Self::named(port, source, None)
    }

    pub fn named(port: u16, source: PortSource, name: Option<String>) -> Option<Self> {
        if is_plausible_port(port) {
            Some(Self {
                port,
                source,
                name,
                binds: Vec::new(),
                pid: None,
                process: None,
                url: Some(localhost_url(port, None)),
                health_url: None,
                ignored: false,
            })
        } else {
            None
        }
    }

    pub fn is_explicit(&self) -> bool {
        matches!(
            self.source,
            PortSource::Config | PortSource::Env | PortSource::Flag | PortSource::Bridge
        )
    }

    pub fn is_live(&self) -> bool {
        self.source == PortSource::Process
    }
}

/// A TCP listener observed on the machine, including bind address and owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listener {
    pub port: u16,
    pub address: String,
    pub pid: u32,
    pub process: Option<String>,
}

/// Snapshot of every listening TCP port on this machine.
#[derive(Debug, Clone, Default)]
pub struct ListeningSnapshot {
    pub listeners: Vec<Listener>,
}

impl ListeningSnapshot {
    pub fn collect() -> Self {
        Self {
            listeners: collect_listeners(),
        }
    }

    pub fn ports_for(&self, root_pid: u32) -> Vec<PortInfo> {
        let tree: BTreeSet<u32> = process_tree(root_pid).into_iter().collect();
        if tree.is_empty() {
            return Vec::new();
        }
        let mut by_port: BTreeMap<u16, PortInfo> = BTreeMap::new();
        for listener in &self.listeners {
            if !tree.contains(&listener.pid) || !is_plausible_port(listener.port) {
                continue;
            }
            let entry = by_port.entry(listener.port).or_insert_with(|| PortInfo {
                port: listener.port,
                source: PortSource::Process,
                name: None,
                binds: Vec::new(),
                pid: Some(listener.pid),
                process: listener.process.clone(),
                url: Some(localhost_url(listener.port, None)),
                health_url: None,
                ignored: false,
            });
            if !entry.binds.iter().any(|bind| bind == &listener.address) {
                entry.binds.push(listener.address.clone());
            }
            if entry.pid.is_none() {
                entry.pid = Some(listener.pid);
                entry.process = listener.process.clone();
            }
        }
        by_port.into_values().collect()
    }
}

pub fn localhost_url(port: u16, path: Option<&str>) -> String {
    match path {
        Some(value) if !value.is_empty() && value != "/" => {
            format!("http://localhost:{port}{value}")
        }
        _ => format!("http://localhost:{port}"),
    }
}

pub fn normalize_bind(address: &str) -> String {
    let trimmed = address.trim().trim_matches(|c| c == '[' || c == ']');
    if trimmed.is_empty() || trimmed == "*" || trimmed == "0.0.0.0" {
        return "0.0.0.0".into();
    }
    if trimmed == "::" || trimmed == "::0" || trimmed == "::ffff:0.0.0.0" {
        return "::".into();
    }
    trimmed.to_string()
}

pub fn is_wildcard_bind(address: &str) -> bool {
    matches!(normalize_bind(address).as_str(), "0.0.0.0" | "::")
}

pub fn is_loopback_bind(address: &str) -> bool {
    matches!(normalize_bind(address).as_str(), "127.0.0.1" | "::1")
}

pub fn is_ipv6_only(binds: &[String]) -> bool {
    !binds.is_empty() && binds.iter().all(|bind| normalize_bind(bind) == "::1")
}

pub fn is_all_interfaces(binds: &[String]) -> bool {
    binds.iter().any(|bind| is_wildcard_bind(bind))
}

pub fn is_lan_only(binds: &[String]) -> bool {
    !binds.is_empty()
        && !binds
            .iter()
            .any(|bind| is_wildcard_bind(bind) || is_loopback_bind(bind))
}

/// Hosts to probe for a live port, in preference order.
pub fn probe_hosts(binds: &[String]) -> Vec<String> {
    let mut hosts = Vec::new();
    let mut push = |host: &str| {
        if !hosts.iter().any(|existing| existing == host) {
            hosts.push(host.to_string());
        }
    };
    if binds.is_empty() {
        push("127.0.0.1");
        push("::1");
        return hosts;
    }
    let has_v4 = binds.iter().any(|bind| {
        let normalized = normalize_bind(bind);
        normalized == "127.0.0.1" || normalized == "0.0.0.0"
    });
    let has_v6 = binds.iter().any(|bind| {
        let normalized = normalize_bind(bind);
        normalized == "::1" || normalized == "::"
    });
    if has_v4 {
        push("127.0.0.1");
    }
    if has_v6 {
        push("::1");
    }
    for bind in binds {
        let normalized = normalize_bind(bind);
        if !matches!(normalized.as_str(), "0.0.0.0" | "::" | "127.0.0.1" | "::1") {
            push(&normalized);
        }
    }
    drop(push);
    if hosts.is_empty() {
        hosts.push("127.0.0.1".into());
        hosts.push("::1".into());
    }
    hosts
}
