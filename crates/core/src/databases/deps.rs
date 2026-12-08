use super::*;

/// Dependency-signal databases from plugin-produced lists. Engine mapping
/// stays here in core; the lists come from the enabled classifiers.
pub fn collect_dependency_databases_from_inputs(inputs: &DatabaseInputs, out: &mut Vec<DatabaseInfo>) {
    let mut engines = BTreeSet::new();
    if let Some(names) = &inputs.js_dep_names {
        for name in names.iter() {
            if let Some(engine) = engine_from_js_dep(name) {
                engines.insert(engine.to_string());
            }
        }
    }
    if let Some(names) = &inputs.cargo_dep_names {
        for name in names.iter() {
            if let Some(engine) = engine_from_rust_dep(name) {
                engines.insert(engine.to_string());
            }
        }
    }
    if let Some(names) = &inputs.python_dep_names {
        for name in names.iter() {
            if let Some(engine) = engine_from_python_dep(name) {
                engines.insert(engine.to_string());
            }
        }
    }
    if let Some(names) = &inputs.go_dep_names {
        for name in names.iter() {
            if let Some(engine) = engine_from_go_dep(name) {
                engines.insert(engine.to_string());
            }
        }
    }
    for name in &inputs.swift_dep_tokens {
        if let Some(engine) = engine_from_swift_dep(name) {
            engines.insert(engine.to_string());
        }
    }
    for engine in engines {
        out.push(DatabaseInfo {
            engine,
            source: DatabaseSource::Dependency,
            detail: Some("package manifest".into()),
            host: None,
            port: None,
            path: None,
            size_bytes: None,
        });
    }
}

pub fn engine_from_js_dep(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    match n.as_str() {
        "better-sqlite3" | "sqlite3" | "sql.js" | "sqlite" => Some("sqlite"),
        "pg" | "postgres" | "postgresql" | "@neondatabase/serverless" | "pg-native" => {
            Some("postgres")
        }
        "mysql" | "mysql2" => Some("mysql"),
        "mariadb" => Some("mariadb"),
        "mongodb" | "mongoose" => Some("mongodb"),
        "ioredis" | "redis" | "@redis/client" => Some("redis"),
        "drizzle-orm" | "prisma" | "@prisma/client" | "typeorm" | "sequelize" | "knex"
        | "mikro-orm" | "@mikro-orm/core" => None, // ORM without a concrete engine
        _ => {
            if n.contains("sqlite") {
                Some("sqlite")
            } else if n.starts_with("@prisma/") && n.contains("sqlite") {
                Some("sqlite")
            } else {
                None
            }
        }
    }
}

pub fn engine_from_rust_dep(name: &str) -> Option<&'static str> {
    match name {
        "sqlx" | "diesel" | "sea-orm" | "rusqlite" | "sqlite" => {
            // sqlx/diesel are multi-engine; rusqlite is sqlite. Prefer concrete ones.
            if name == "rusqlite" || name == "sqlite" {
                Some("sqlite")
            } else {
                None
            }
        }
        "tokio-postgres" | "postgres" | "deadpool-postgres" => Some("postgres"),
        "mysql" | "mysql_async" | "sqlx-mysql" => Some("mysql"),
        "mongodb" => Some("mongodb"),
        "redis" | "fred" => Some("redis"),
        _ => None,
    }
}

pub fn engine_from_python_dep(name: &str) -> Option<&'static str> {
    match name {
        "psycopg" | "psycopg2" | "psycopg2-binary" | "asyncpg" => Some("postgres"),
        "mysqlclient" | "pymysql" | "mysql-connector-python" | "aiomysql" => Some("mysql"),
        "mariadb" => Some("mariadb"),
        "pymongo" | "motor" => Some("mongodb"),
        "redis" | "aioredis" => Some("redis"),
        "aiosqlite" => Some("sqlite"),
        _ => None,
    }
}

pub fn engine_from_go_dep(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    if n.contains("lib/pq") || n.contains("jackc/pgx") || n.contains("go-pg/pg") {
        return Some("postgres");
    }
    if n.contains("go-sql-driver/mysql") {
        return Some("mysql");
    }
    if n.contains("go-redis") || n.contains("redis/go-redis") {
        return Some("redis");
    }
    if n.contains("mongo-driver") {
        return Some("mongodb");
    }
    if n.contains("mattn/go-sqlite3") || n.contains("modernc.org/sqlite") {
        return Some("sqlite");
    }
    None
}

pub fn engine_from_swift_dep(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    if n.contains("sqlite") || n == "grdb" || n.contains("grdb") {
        return Some("sqlite");
    }
    if n.contains("swiftdata") || n.contains("coredata") {
        return Some("coredata");
    }
    if n.contains("postgres") || n.contains("postgresql") || n.contains("postgresnio") {
        return Some("postgres");
    }
    if n.contains("mysql") || n.contains("mariadb") {
        return Some("mysql");
    }
    if n.contains("mongodb") || n.contains("mongokitten") {
        return Some("mongodb");
    }
    if n.contains("redis") || n.contains("rediskit") {
        return Some("redis");
    }
    None
}

pub fn collect_coredata_models_from_paths(dir: &Path, model_paths: &[PathBuf], out: &mut Vec<DatabaseInfo>) {
    for path in model_paths {
        let rel = path
            .strip_prefix(dir)
            .map(|p| display_path(p))
            .unwrap_or_else(|_| display_path(path))
            .replace('\\', "/");
        if out.iter().any(|item| {
            item.engine == "coredata" && item.path.as_deref() == Some(rel.as_str())
        }) {
            continue;
        }
        out.push(DatabaseInfo {
            engine: "coredata".into(),
            source: DatabaseSource::File,
            detail: Some("Core Data model".into()),
            host: None,
            port: None,
            path: Some(rel),
            size_bytes: None,
        });
    }
}
