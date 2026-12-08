use super::*;

pub fn collect_env_databases(dir: &Path, out: &mut Vec<DatabaseInfo>) {
    for name in ENV_FILES {
        let path = dir.join(name);
        let Some(text) = crate::util::read_text_capped(&path) else {
            continue;
        };
        for (key, value) in env_pairs(&text) {
            if let Some(mut info) = database_from_env_pair(&key, &value) {
                info.detail = Some((*name).to_string());
                out.push(info);
            }
        }
    }
}

pub fn env_pairs(text: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key
            .trim()
            .trim_start_matches("export ")
            .trim()
            .to_ascii_uppercase();
        if key.is_empty() {
            continue;
        }
        let value = strip_env_quotes(value.trim());
        if value.is_empty() {
            continue;
        }
        pairs.push((key, value));
    }
    pairs
}

pub fn strip_env_quotes(value: &str) -> String {
    let trimmed = value.trim();
    if (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2)
        || (trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2)
    {
        return trimmed[1..trimmed.len() - 1].to_string();
    }
    trimmed.to_string()
}

pub fn database_from_env_pair(key: &str, value: &str) -> Option<DatabaseInfo> {
    let key_l = key.to_ascii_lowercase();
    if is_url_like_db_key(&key_l) {
        return parse_connection_url(value).map(|mut info| {
            info.source = DatabaseSource::Env;
            info
        });
    }
    if key_l == "postgres_port" || key_l == "postgresql_port" || key_l == "pgport" {
        let port = parse_port(value)?;
        return Some(DatabaseInfo {
            engine: "postgres".into(),
            source: DatabaseSource::Env,
            detail: None,
            host: Some("localhost".into()),
            port: Some(port),
            path: None,
            size_bytes: None,
        });
    }
    if key_l == "mysql_port" || key_l == "mariadb_port" {
        let port = parse_port(value)?;
        let engine = if key_l.starts_with("maria") {
            "mariadb"
        } else {
            "mysql"
        };
        return Some(DatabaseInfo {
            engine: engine.into(),
            source: DatabaseSource::Env,
            detail: None,
            host: Some("localhost".into()),
            port: Some(port),
            path: None,
            size_bytes: None,
        });
    }
    if key_l == "redis_port" {
        let port = parse_port(value)?;
        return Some(DatabaseInfo {
            engine: "redis".into(),
            source: DatabaseSource::Env,
            detail: None,
            host: Some("localhost".into()),
            port: Some(port),
            path: None,
            size_bytes: None,
        });
    }
    if key_l == "mongo_port" || key_l == "mongodb_port" {
        let port = parse_port(value)?;
        return Some(DatabaseInfo {
            engine: "mongodb".into(),
            source: DatabaseSource::Env,
            detail: None,
            host: Some("localhost".into()),
            port: Some(port),
            path: None,
            size_bytes: None,
        });
    }
    if key_l == "sqlite_path"
        || key_l == "sqlite_db"
        || key_l == "sqlite_database"
        || key_l == "db_file"
        || key_l == "database_path"
    {
        if looks_remote_host(value) {
            return None;
        }
        return Some(DatabaseInfo {
            engine: "sqlite".into(),
            source: DatabaseSource::Env,
            detail: None,
            host: None,
            port: None,
            path: Some(shorten_path(value)),
            size_bytes: None,
        });
    }
    // Host-only hints that clearly point at a local DB engine.
    if matches!(
        key_l.as_str(),
        "postgres_host" | "postgresql_host" | "pghost" | "mysql_host" | "mariadb_host"
            | "redis_host" | "mongo_host" | "mongodb_host"
    ) {
        if !is_local_host(value) {
            return None;
        }
        let engine = match key_l.as_str() {
            "postgres_host" | "postgresql_host" | "pghost" => "postgres",
            "mysql_host" => "mysql",
            "mariadb_host" => "mariadb",
            "redis_host" => "redis",
            "mongo_host" | "mongodb_host" => "mongodb",
            _ => return None,
        };
        return Some(DatabaseInfo {
            engine: engine.into(),
            source: DatabaseSource::Env,
            detail: None,
            host: Some(normalize_host(value)),
            port: None,
            path: None,
            size_bytes: None,
        });
    }
    None
}

pub fn is_url_like_db_key(key: &str) -> bool {
    matches!(
        key,
        "database_url"
            | "database_uri"
            | "db_url"
            | "db_uri"
            | "postgres_url"
            | "postgresql_url"
            | "postgres_uri"
            | "postgresql_uri"
            | "mysql_url"
            | "mysql_uri"
            | "mariadb_url"
            | "mariadb_uri"
            | "mongodb_uri"
            | "mongodb_url"
            | "mongo_uri"
            | "mongo_url"
            | "redis_url"
            | "redis_uri"
            | "sqlite_url"
            | "drizzle_database_url"
            | "prisma_database_url"
            | "connection_string"
            | "connection_url"
    ) || key.ends_with("_database_url")
        || key.ends_with("_database_uri")
}

pub fn parse_connection_url(raw: &str) -> Option<DatabaseInfo> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    // file: and bare relative sqlite paths
    if let Some(path) = sqlite_path_from_url(value) {
        return Some(DatabaseInfo {
            engine: "sqlite".into(),
            source: DatabaseSource::Env,
            detail: None,
            host: None,
            port: None,
            path: Some(path),
            size_bytes: None,
        });
    }

    let (scheme, rest) = split_scheme(value)?;
    let engine = engine_from_scheme(&scheme)?;

    // redis://localhost:6379/0  or  postgres://user:pass@localhost:5432/db
    let after_auth = strip_userinfo(rest);
    let (host_port, _) = after_auth
        .split_once('/')
        .map(|(h, p)| (h, Some(p)))
        .unwrap_or((after_auth, None));
    let (host, port) = split_host_port(host_port);
    if !is_local_host(&host) {
        return None;
    }
    Some(DatabaseInfo {
        engine: engine.into(),
        source: DatabaseSource::Env,
        detail: None,
        host: Some(normalize_host(&host)),
        port,
        path: None,
        size_bytes: None,
    })
}

pub fn sqlite_path_from_url(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    if lower.starts_with("file:") {
        let rest = value[5..].trim_start_matches('/');
        // file:/absolute or file:./relative — keep a short display form
        let path = if value[5..].starts_with("///") {
            // file:///C:/... or file:///home/...
            value[7..].split('?').next().unwrap_or("").to_string()
        } else if value[5..].starts_with("//localhost/") || value[5..].starts_with("//./") {
            value
                .split_once("localhost/")
                .or_else(|| value.split_once("//./"))
                .map(|(_, p)| p.split('?').next().unwrap_or("").to_string())
                .unwrap_or_else(|| rest.split('?').next().unwrap_or("").to_string())
        } else {
            rest.split('?').next().unwrap_or("").to_string()
        };
        if path.is_empty() || looks_remote_host(&path) {
            return None;
        }
        return Some(shorten_path(&path));
    }
    if lower.starts_with("sqlite:") || lower.starts_with("sqlite3:") {
        let rest = value
            .split_once(':')
            .map(|(_, r)| r)
            .unwrap_or("")
            .trim_start_matches('/');
        let path = rest.split('?').next().unwrap_or("").to_string();
        if path.is_empty() {
            return None;
        }
        return Some(shorten_path(&path));
    }
    // Bare relative path ending in a sqlite extension.
    if !value.contains("://") && looks_like_sqlite_file(value) && !looks_remote_host(value) {
        return Some(shorten_path(value));
    }
    None
}

pub fn split_scheme(value: &str) -> Option<(String, &str)> {
    let (scheme, rest) = value.split_once("://")?;
    let scheme = scheme
        .split('+')
        .next()
        .unwrap_or(scheme)
        .trim()
        .to_ascii_lowercase();
    Some((scheme, rest))
}

pub fn engine_from_scheme(scheme: &str) -> Option<&'static str> {
    match scheme {
        "postgres" | "postgresql" | "pgsql" => Some("postgres"),
        "mysql" | "mysql2" => Some("mysql"),
        "mariadb" => Some("mariadb"),
        "mongodb" | "mongodb+srv" | "mongo" => Some("mongodb"),
        "redis" | "rediss" => Some("redis"),
        "sqlite" | "sqlite3" => Some("sqlite"),
        _ => None,
    }
}

/// Drop `user:password@` without keeping any of it.
pub fn strip_userinfo(rest: &str) -> &str {
    if let Some(at) = rest.rfind('@') {
        // Avoid treating `@` inside path segments after the host as userinfo.
        let before = &rest[..at];
        if !before.contains('/') {
            return &rest[at + 1..];
        }
    }
    rest
}

pub fn split_host_port(host_port: &str) -> (String, Option<u16>) {
    let host_port = host_port.trim().trim_matches(['[', ']']);
    if host_port.is_empty() {
        return ("localhost".into(), None);
    }
    // IPv6 [::1]:6379
    if let Some(end) = host_port.find(']') {
        let host = host_port[1..end].to_string();
        let port = host_port[end + 1..]
            .strip_prefix(':')
            .and_then(parse_port);
        return (host, port);
    }
    if let Some((host, port)) = host_port.rsplit_once(':') {
        if !host.is_empty() && port.chars().all(|c| c.is_ascii_digit()) {
            return (host.to_string(), parse_port(port));
        }
    }
    (host_port.to_string(), None)
}

pub fn parse_port(value: &str) -> Option<u16> {
    let trimmed = value.trim().trim_matches(['\'', '"']);
    let digits: String = trimmed
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let port: u16 = digits.parse().ok()?;
    if port == 0 {
        return None;
    }
    Some(port)
}

pub fn is_local_host(host: &str) -> bool {
    let h = host.trim().trim_matches(['[', ']']).to_ascii_lowercase();
    matches!(
        h.as_str(),
        "" | "localhost"
            | "127.0.0.1"
            | "0.0.0.0"
            | "::1"
            | "host.docker.internal"
            | "docker.for.mac.localhost"
            | "docker.for.win.localhost"
    )
}

pub fn normalize_host(host: &str) -> String {
    let h = host.trim().trim_matches(['[', ']']);
    if h.is_empty() {
        return "localhost".into();
    }
    h.to_string()
}

pub fn looks_remote_host(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    if lower.contains("://") {
        if let Some((_, rest)) = split_scheme(value) {
            let after = strip_userinfo(rest);
            let host = after.split('/').next().unwrap_or("");
            let (host, _) = split_host_port(host);
            return !is_local_host(&host);
        }
    }
    false
}

pub fn shorten_path(path: &str) -> String {
    let cleaned = path.replace('\\', "/");
    // Prefer a project-relative looking tail; never include credentials.
    if let Some(idx) = cleaned.rfind("/prisma/") {
        return cleaned[idx + 1..].to_string();
    }
    if cleaned.len() > 80 {
        if let Some(name) = Path::new(&cleaned).file_name().and_then(|s| s.to_str()) {
            return name.to_string();
        }
    }
    cleaned.trim_start_matches("./").to_string()
}

pub fn looks_like_sqlite_file(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    SQLITE_EXTS.iter().any(|ext| lower.ends_with(ext))
}
