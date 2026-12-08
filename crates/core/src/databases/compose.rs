use super::*;

/// Compose-signal databases from raw service details produced by the
/// docker plugin classifier. Engine/port mapping stays here in core.
pub fn collect_compose_databases_from_inputs(
    compose: &Option<(String, Vec<crate::plugins::docker::ComposeServiceDetail>)>,
    out: &mut Vec<DatabaseInfo>,
) {
    let Some((file_name, services)) = compose else {
        return;
    };
    for service in services {
        let Some(engine) = engine_from_compose(&service.name, service.image.as_deref()) else {
            continue;
        };
        let port = service
            .ports
            .first()
            .copied()
            .or_else(|| default_port_for_engine(engine));
        out.push(DatabaseInfo {
            engine: engine.to_string(),
            source: DatabaseSource::Compose,
            detail: Some(format!("{file_name}:{}", service.name)),
            host: Some("localhost".into()),
            port,
            path: None,
            size_bytes: None,
        });
    }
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
