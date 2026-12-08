use super::*;

pub fn collect_compose_databases(dir: &Path, out: &mut Vec<DatabaseInfo>) {
    let Some(file) = compose_file_in(dir) else {
        return;
    };
    let Some(text) = crate::util::read_text_capped(&file) else {
        return;
    };
    let file_name = file
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("compose.yml");
    for service in parse_compose_db_services(&text) {
        out.push(DatabaseInfo {
            engine: service.engine,
            source: DatabaseSource::Compose,
            detail: Some(format!("{file_name}:{}", service.name)),
            host: Some("localhost".into()),
            port: service.port,
            path: None,
            size_bytes: None,
        });
    }
}

pub struct ComposeDbService {
    name: String,
    engine: String,
    port: Option<u16>,
}

pub fn parse_compose_db_services(text: &str) -> Vec<ComposeDbService> {
    let mut services = Vec::new();
    let mut in_services = false;
    let mut services_indent: Option<usize> = None;
    let mut current: Option<ComposeServiceScratch> = None;

    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line_indent(raw);
        if !in_services {
            if trimmed == "services:" || trimmed.starts_with("services:") {
                in_services = true;
                services_indent = Some(indent);
            }
            continue;
        }
        let Some(base) = services_indent else {
            continue;
        };
        if indent <= base && trimmed.ends_with(':') && !trimmed.starts_with("services:") {
            break;
        }
        // New service key
        if indent > base
            && looks_like_yaml_key(trimmed)
            && !is_known_compose_field(trimmed)
            && trimmed.contains(':')
            && !trimmed.starts_with('-')
        {
            if let Some(done) = current.take().and_then(finish_compose_service) {
                services.push(done);
            }
            if let Some(name) = yaml_key(trimmed) {
                current = Some(ComposeServiceScratch {
                    name,
                    image: None,
                    ports: Vec::new(),
                    collecting_ports: false,
                });
            }
            continue;
        }
        let Some(scratch) = current.as_mut() else {
            continue;
        };
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("image:") {
            let value = trimmed.split_once(':').map(|(_, v)| v.trim()).unwrap_or("");
            scratch.image = Some(value.trim_matches(['\'', '"']).to_string());
        } else if lower.starts_with("- ") && scratch.collecting_ports {
            if let Some(port) = host_port_from_compose_mapping(&trimmed[2..]) {
                scratch.ports.push(port);
            }
        } else if lower.starts_with("ports:") {
            scratch.collecting_ports = true;
            // Inline: ports: ["5432:5432"]
            if let Some(rest) = trimmed.split_once(':').map(|(_, v)| v.trim()) {
                if rest.starts_with('[') {
                    for part in rest.trim_matches(['[', ']']).split(',') {
                        if let Some(port) = host_port_from_compose_mapping(part) {
                            scratch.ports.push(port);
                        }
                    }
                    scratch.collecting_ports = false;
                } else if !rest.is_empty() {
                    if let Some(port) = host_port_from_compose_mapping(rest) {
                        scratch.ports.push(port);
                    }
                    scratch.collecting_ports = false;
                }
            }
        } else if scratch.collecting_ports && !trimmed.starts_with('-') {
            scratch.collecting_ports = false;
        }
    }
    if let Some(done) = current.take().and_then(finish_compose_service) {
        services.push(done);
    }
    services
}

pub struct ComposeServiceScratch {
    name: String,
    image: Option<String>,
    ports: Vec<u16>,
    collecting_ports: bool,
}

pub fn finish_compose_service(scratch: ComposeServiceScratch) -> Option<ComposeDbService> {
    let engine = engine_from_compose(&scratch.name, scratch.image.as_deref())?;
    let port = scratch
        .ports
        .first()
        .copied()
        .or_else(|| default_port_for_engine(engine));
    Some(ComposeDbService {
        name: scratch.name,
        engine: engine.to_string(),
        port,
    })
}

pub fn engine_from_compose(name: &str, image: Option<&str>) -> Option<&'static str> {
    let blob = format!("{} {}", name, image.unwrap_or(""))
        .to_ascii_lowercase()
        .replace(['_', '-'], "");
    if blob.contains("postgres") || blob.contains("pgsql") {
        return Some("postgres");
    }
    if blob.contains("mariadb") {
        return Some("mariadb");
    }
    if blob.contains("mysql") {
        return Some("mysql");
    }
    if blob.contains("mongo") {
        return Some("mongodb");
    }
    if blob.contains("redis") || blob.contains("valkey") {
        return Some("redis");
    }
    if blob.contains("sqlite") {
        return Some("sqlite");
    }
    if blob.contains("cockroach") {
        return Some("cockroachdb");
    }
    if blob.contains("clickhouse") {
        return Some("clickhouse");
    }
    if blob.contains("elasticsearch") || blob.contains("opensearch") {
        return Some("elasticsearch");
    }
    None
}

pub fn default_port_for_engine(engine: &str) -> Option<u16> {
    match engine {
        "postgres" | "cockroachdb" => Some(5432),
        "mysql" | "mariadb" => Some(3306),
        "mongodb" => Some(27017),
        "redis" => Some(6379),
        "elasticsearch" => Some(9200),
        "clickhouse" => Some(8123),
        "sqlserver" => Some(1433),
        _ => None,
    }
}

pub fn host_port_from_compose_mapping(raw: &str) -> Option<u16> {
    let value = raw.trim().trim_matches(['\'', '"']);
    // Long syntax: target: 5432 / published: 5432
    if value.to_ascii_lowercase().starts_with("target:")
        || value.to_ascii_lowercase().starts_with("published:")
    {
        return None;
    }
    // "5432:5432", "127.0.0.1:5432:5432", "5432"
    let parts: Vec<&str> = value.split(':').collect();
    match parts.as_slice() {
        // host:hostPort:containerPort
        [host, host_port, _container] => {
            if is_local_host(host) || *host == "0.0.0.0" {
                parse_port(host_port)
            } else {
                None
            }
        }
        // hostPort:containerPort
        [host_port, _container]
            if host_port.chars().all(|c| c.is_ascii_digit()) =>
        {
            parse_port(host_port)
        }
        // host:hostPort (unusual but seen)
        [host, host_port] if is_local_host(host) => parse_port(host_port),
        [port] => parse_port(port),
        _ => None,
    }
}
