use super::*;

pub const ENV_FILES: &[&str] = &[
    ".env",
    ".env.local",
    ".env.development",
    ".env.development.local",
    ".env.dev",
];

pub const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "dist",
    "build",
    "target",
    ".git",
    ".next",
    "out",
    "__pycache__",
    ".venv",
    "venv",
    ".idea",
    ".vscode",
    "coverage",
    "vendor",
    ".turbo",
    ".cache",
];

pub const SQLITE_EXTS: &[&str] = &[".db", ".sqlite", ".sqlite3"];

pub const MAX_SQLITE_DEPTH: usize = 3;

pub const MAX_SQLITE_FILES: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DatabaseSource {
    Env,
    Prisma,
    Compose,
    Dependency,
    File,
}

impl DatabaseSource {
    fn as_str(self) -> &'static str {
        match self {
            DatabaseSource::Env => "env",
            DatabaseSource::Prisma => "prisma",
            DatabaseSource::Compose => "compose",
            DatabaseSource::Dependency => "dependency",
            DatabaseSource::File => "file",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseInfo {
    /// Engine id: postgres, mysql, mariadb, mongodb, redis, sqlite, …
    pub engine: String,
    pub source: DatabaseSource,
    /// Where the signal came from, e.g. `.env`, `prisma/schema.prisma`, `docker-compose.yml:db`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Host only when it looks local (localhost / 127.0.0.1 / ::1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Published or configured port when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Relative SQLite (or other file) path when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// File size in bytes for on-disk databases. Omitted for server DBs
    /// (compose/env) — Orbitry never connects to measure them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
}

impl DatabaseInfo {
    fn key(&self) -> (String, Option<u16>, Option<String>) {
        (
            self.engine.to_ascii_lowercase(),
            self.port,
            self.path
                .as_ref()
                .map(|p| p.replace('\\', "/").to_ascii_lowercase()),
        )
    }
}

/// Inputs produced by the enabled technology plugins for one project.
/// The databases service is a core cross-technology service: it consumes
/// these plugin-produced dependency lists / swift tokens / compose
/// services and owns the engine mapping. Core env/Prisma/SQLite-file
/// signals are read directly and are not part of this struct.
#[derive(Debug, Clone, Default)]
pub struct DatabaseInputs {
    pub js_dep_names: Option<Vec<String>>,
    pub cargo_dep_names: Option<Vec<String>>,
    pub python_dep_names: Option<Vec<String>>,
    pub go_dep_names: Option<Vec<String>>,
    pub swift_dep_tokens: Vec<String>,
    pub swift_model_paths: Vec<PathBuf>,
    pub compose: Option<(String, Vec<crate::plugins::docker::ComposeServiceDetail>)>,
}

impl DatabaseInputs {
    /// HEAD-equivalent collection straight from disk via the plugin
    /// classifiers (legacy `detect_databases` path).
    pub fn from_dir(dir: &Path) -> Self {
        Self {
            js_dep_names: crate::plugins::node::all_dep_names_in(dir),
            cargo_dep_names: crate::plugins::rust::dep_names_in(dir),
            python_dep_names: crate::plugins::python::dep_names_in(dir),
            go_dep_names: crate::plugins::go::dep_names_in(dir),
            swift_dep_tokens: crate::plugins::swift::read_swift_dep_tokens(dir),
            swift_model_paths: crate::plugins::swift::find_xcdatamodeld(dir),
            compose: crate::plugins::docker::compose_service_details_in(dir),
        }
    }
}

/// Detect local databases under a project directory. Fast and side-effect free.
pub fn detect_databases(dir: &Path) -> Vec<DatabaseInfo> {
    detect_databases_with_inputs(dir, &DatabaseInputs::from_dir(dir))
}

/// Same as [`detect_databases`] but consuming plugin-produced inputs
/// (the scan path: disabled plugins contribute nothing).
pub fn detect_databases_with_inputs(dir: &Path, inputs: &DatabaseInputs) -> Vec<DatabaseInfo> {
    let mut found = Vec::new();
    collect_env_databases(dir, &mut found);
    collect_prisma_databases(dir, &mut found);
    collect_compose_databases_from_inputs(&inputs.compose, &mut found);
    collect_dependency_databases_from_inputs(inputs, &mut found);
    collect_sqlite_files(dir, &mut found);
    collect_coredata_models_from_paths(dir, &inputs.swift_model_paths, &mut found);
    let mut merged = merge_databases(found);
    attach_file_sizes(dir, &mut merged);
    merged
}

/// Fill `size_bytes` for on-disk DB files when the path resolves under the project.
/// Server DBs (compose/env without a file) stay without a size — we never connect.
pub fn attach_file_sizes(dir: &Path, dbs: &mut [DatabaseInfo]) {
    for db in dbs {
        if db.size_bytes.is_some() {
            continue;
        }
        let Some(rel) = db.path.as_ref() else {
            continue;
        };
        let candidate = {
            let path = Path::new(rel);
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                dir.join(path)
            }
        };
        if let Ok(meta) = fs::metadata(&candidate) {
            if meta.is_file() {
                db.size_bytes = Some(meta.len());
            }
        }
    }
}

pub fn merge_databases(items: Vec<DatabaseInfo>) -> Vec<DatabaseInfo> {
    let mut out: Vec<DatabaseInfo> = Vec::new();
    for item in items {
        if let Some(existing) = out.iter_mut().find(|other| other.key() == item.key()) {
            enrich(existing, &item);
            continue;
        }
        // Fold a weak same-engine hint (no port/path) into a richer entry.
        if is_weak_db(&item) {
            if let Some(existing) = out
                .iter_mut()
                .find(|other| other.engine.eq_ignore_ascii_case(&item.engine) && !is_weak_db(other))
            {
                enrich(existing, &item);
                continue;
            }
        } else if let Some(existing) = out
            .iter_mut()
            .find(|other| other.engine.eq_ignore_ascii_case(&item.engine) && is_weak_db(other))
        {
            let mut merged = item.clone();
            enrich(&mut merged, existing);
            *existing = merged;
            continue;
        }
        out.push(item);
    }
    out.sort_by(|a, b| {
        a.engine
            .to_ascii_lowercase()
            .cmp(&b.engine.to_ascii_lowercase())
            .then_with(|| a.port.cmp(&b.port))
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.source.as_str().cmp(b.source.as_str()))
    });
    out
}

pub fn is_weak_db(item: &DatabaseInfo) -> bool {
    item.port.is_none() && item.path.is_none()
}

pub fn enrich(target: &mut DatabaseInfo, other: &DatabaseInfo) {
    if target.host.is_none() {
        target.host = other.host.clone();
    }
    if target.port.is_none() {
        target.port = other.port;
    }
    if target.path.is_none() {
        target.path = other.path.clone();
    }
    if target.size_bytes.is_none() {
        target.size_bytes = other.size_bytes;
    }
    // Prefer a more specific source when the existing one is only a weak hint.
    let weak_sources = [DatabaseSource::Dependency, DatabaseSource::Prisma];
    if weak_sources.contains(&target.source) && !weak_sources.contains(&other.source) {
        target.source = other.source;
        if other.detail.is_some() {
            target.detail = other.detail.clone();
        }
    } else if target.detail.is_none() {
        target.detail = other.detail.clone();
    }
}
