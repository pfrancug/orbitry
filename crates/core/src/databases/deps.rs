use super::*;

pub fn collect_dependency_databases(dir: &Path, out: &mut Vec<DatabaseInfo>) {
    let mut engines = BTreeSet::new();
    if let Some(names) = read_js_dep_names(dir) {
        for name in names {
            if let Some(engine) = engine_from_js_dep(&name) {
                engines.insert(engine.to_string());
            }
        }
    }
    if let Some(names) = read_cargo_dep_names(dir) {
        for name in names {
            if let Some(engine) = engine_from_rust_dep(&name) {
                engines.insert(engine.to_string());
            }
        }
    }
    if let Some(names) = read_python_dep_names(dir) {
        for name in names {
            if let Some(engine) = engine_from_python_dep(&name) {
                engines.insert(engine.to_string());
            }
        }
    }
    if let Some(names) = read_go_dep_names(dir) {
        for name in names {
            if let Some(engine) = engine_from_go_dep(&name) {
                engines.insert(engine.to_string());
            }
        }
    }
    for name in crate::swift::read_swift_dep_tokens(dir) {
        if let Some(engine) = engine_from_swift_dep(&name) {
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

pub fn read_js_dep_names(dir: &Path) -> Option<Vec<String>> {
    let data = crate::util::read_bytes_capped(dir.join("package.json"))?;
    let data = crate::config::strip_bom(&data);
    let value: serde_json::Value = serde_json::from_slice(data).ok()?;
    let mut names = Vec::new();
    for key in ["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"] {
        if let Some(map) = value.get(key).and_then(|v| v.as_object()) {
            names.extend(map.keys().cloned());
        }
    }
    Some(names)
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

pub fn read_cargo_dep_names(dir: &Path) -> Option<Vec<String>> {
    let text = crate::util::read_text_capped(dir.join("Cargo.toml"))?;
    let value: toml::Value = text.parse().ok()?;
    let mut names = Vec::new();
    for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(table) = value.get(section).and_then(|v| v.as_table()) {
            names.extend(table.keys().cloned());
        }
    }
    Some(names)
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

pub fn read_python_dep_names(dir: &Path) -> Option<Vec<String>> {
    let mut names = Vec::new();
    if let Some(text) = crate::util::read_text_capped(dir.join("pyproject.toml")) {
        if let Ok(value) = text.parse::<toml::Value>() {
            if let Some(project) = value.get("project") {
                if let Some(deps) = project.get("dependencies").and_then(|v| v.as_array()) {
                    for dep in deps {
                        if let Some(s) = dep.as_str() {
                            names.push(python_dep_name(s));
                        }
                    }
                }
            }
            if let Some(poetry) = value.get("tool").and_then(|t| t.get("poetry")) {
                if let Some(deps) = poetry.get("dependencies").and_then(|v| v.as_table()) {
                    names.extend(deps.keys().cloned());
                }
            }
        }
    }
    if let Some(text) = crate::util::read_text_capped(dir.join("requirements.txt")) {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('-') {
                continue;
            }
            names.push(python_dep_name(line));
        }
    }
    if names.is_empty() {
        None
    } else {
        Some(names)
    }
}

pub fn python_dep_name(spec: &str) -> String {
    let base = spec
        .split(['=', '<', '>', '!', '~', ';', '['])
        .next()
        .unwrap_or(spec)
        .trim();
    base.to_ascii_lowercase()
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

pub fn read_go_dep_names(dir: &Path) -> Option<Vec<String>> {
    let text = crate::util::read_text_capped(dir.join("go.mod"))?;
    let mut names = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("require ") && !line.contains('(') {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2 {
                names.push(parts[1].to_string());
            }
        } else if line.contains('/') && !line.starts_with("module ") && !line.starts_with("go ") {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if !parts.is_empty() && parts[0].contains('/') {
                names.push(parts[0].to_string());
            }
        }
    }
    Some(names)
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

pub fn collect_coredata_models(dir: &Path, out: &mut Vec<DatabaseInfo>) {
    for path in crate::swift::find_xcdatamodeld(dir) {
        let rel = path
            .strip_prefix(dir)
            .map(|p| display_path(p))
            .unwrap_or_else(|_| display_path(&path))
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
