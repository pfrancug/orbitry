use super::*;

pub fn collect_prisma_databases(dir: &Path, out: &mut Vec<DatabaseInfo>) {
    const CANDIDATES: &[&str] = &[
        "prisma/schema.prisma",
        "schema.prisma",
        "db/schema.prisma",
        "database/schema.prisma",
    ];
    for rel in CANDIDATES {
        let path = dir.join(rel);
        let Some(text) = crate::util::read_text_capped(&path) else {
            continue;
        };
        if let Some(mut info) = database_from_prisma(&text) {
            info.detail = Some((*rel).replace('\\', "/"));
            out.push(info);
        }
    }
}

pub fn database_from_prisma(text: &str) -> Option<DatabaseInfo> {
    // Look for: datasource db { provider = "postgresql" ... }
    let lower = text.to_ascii_lowercase();
    let Some(ds_at) = lower.find("datasource") else {
        return None;
    };
    let after = &text[ds_at..];
    let Some(brace) = after.find('{') else {
        return None;
    };
    let body = &after[brace + 1..];
    let Some(end) = body.find('}') else {
        return None;
    };
    let block = &body[..end];
    let block_lower = block.to_ascii_lowercase();
    let provider = prisma_string_field(&block_lower, block, "provider")?;
    let engine = match provider.as_str() {
        "postgresql" | "postgres" => "postgres".to_string(),
        "mysql" => "mysql".to_string(),
        "sqlite" => "sqlite".to_string(),
        "mongodb" | "mongo" => "mongodb".to_string(),
        "sqlserver" => "sqlserver".to_string(),
        "cockroachdb" => "cockroachdb".to_string(),
        other => other.to_string(),
    };
    let mut path = None;
    let mut host = None;
    let mut port = None;
    if let Some(url) = prisma_string_field(&block_lower, block, "url") {
        // url = env("DATABASE_URL") → no concrete target here; dependency on env.
        if !url.to_ascii_lowercase().starts_with("env(") {
            if let Some(parsed) = parse_connection_url(&url) {
                path = parsed.path;
                host = parsed.host;
                port = parsed.port;
            }
        }
    }
    // Non-local remote URLs in prisma should not be listed as local DBs,
    // unless sqlite (file) or provider alone with no remote host.
    if let Some(ref h) = host {
        if !is_local_host(h) {
            return None;
        }
    }
    Some(DatabaseInfo {
        engine,
        source: DatabaseSource::Prisma,
        detail: None,
        host,
        port,
        path,
        size_bytes: None,
    })
}

pub fn prisma_string_field(block_lower: &str, block: &str, field: &str) -> Option<String> {
    let needle = format!("{field}");
    let mut search = 0;
    while let Some(rel) = block_lower[search..].find(&needle) {
        let abs = search + rel;
        let after_name = abs + needle.len();
        let rest = block[after_name..].trim_start();
        if !rest.starts_with('=') {
            search = after_name;
            continue;
        }
        let rest = rest[1..].trim_start();
        // "postgresql" or env("DATABASE_URL")
        if rest.starts_with('"') || rest.starts_with('\'') {
            let quote = rest.chars().next()?;
            let inner = &rest[1..];
            let end = inner.find(quote)?;
            return Some(inner[..end].to_string());
        }
        if rest.to_ascii_lowercase().starts_with("env(") {
            let close = rest.find(')')?;
            return Some(rest[..=close].to_string());
        }
        search = after_name;
    }
    None
}
