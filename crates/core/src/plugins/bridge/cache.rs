use super::*;

pub fn export_cache() -> BTreeMap<String, BridgeCacheEntry> {
    CURRENT
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|session| session.export()))
        .unwrap_or_else(load_cache)
}

pub fn load_cache() -> BTreeMap<String, BridgeCacheEntry> {
    let path = cache_path();
    let data = match fs::read(&path) {
        Ok(data) => data,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return BTreeMap::new();
        }
        Err(err) => {
            eprintln!(
                "orbitry: config-bridge: cache read {}: {err}",
                path.display()
            );
            return BTreeMap::new();
        }
    };
    match serde_json::from_slice(&data) {
        Ok(entries) => entries,
        Err(err) => {
            eprintln!(
                "orbitry: config-bridge: cache parse {}: {err}",
                path.display()
            );
            BTreeMap::new()
        }
    }
}

pub fn cache_key(dir: &Path) -> String {
    display_path(&crate::config::canonical(dir)).to_ascii_lowercase()
}

pub fn dir_fingerprint(dir: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for name in CONFIG_FILES {
        let path = dir.join(name);
        if let Some(mark) = file_fingerprint(&path) {
            parts.push(format!("{name}:{mark}"));
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("|"))
    }
}

pub fn file_fingerprint(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let bytes = crate::util::read_bytes_capped(path)?;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in &bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    Some(format!("{mtime}:{}:{hash:016x}", bytes.len()))
}

pub fn find_candidate_dirs(roots: &[String]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for root in roots {
        let root = PathBuf::from(root);
        if !root.exists() {
            continue;
        }
        walk_candidates(&root, 0, &mut found, &mut seen);
    }
    found
}

pub fn walk_candidates(
    dir: &Path,
    depth: usize,
    found: &mut Vec<PathBuf>,
    seen: &mut std::collections::HashSet<String>,
) {
    if depth > MAX_WALK_DEPTH || should_skip(dir) {
        return;
    }
    if dir_fingerprint(dir).is_some() {
        let key = cache_key(dir);
        if seen.insert(key) {
            found.push(dir.to_path_buf());
        }
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    children.sort();
    for child in children {
        walk_candidates(&child, depth + 1, found, seen);
    }
}

pub fn should_skip(path: &Path) -> bool {
    const SKIP: &[&str] = &[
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
    ];
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| SKIP.iter().any(|skip| name.eq_ignore_ascii_case(skip)))
}
