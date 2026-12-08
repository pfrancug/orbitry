use super::*;

pub fn models_cache_path() -> PathBuf {
    config_path().with_file_name("models-cache.json")
}

pub fn models_index_path() -> PathBuf {
    config_path().with_file_name("models-index.json")
}

pub fn models_fingerprint(config: &Config) -> String {
    let mut roots: Vec<String> = config
        .roots
        .iter()
        .map(|root| normalize_path_str(root).to_ascii_lowercase())
        .collect();
    roots.sort();
    roots.dedup();
    serde_json::to_string(&serde_json::json!({
        "roots": roots,
        "includeDocs": config.models_include_docs,
    }))
    .unwrap_or_default()
}

/// `Ok(None)` means no usable cache: the file is missing, or its scanner
/// version no longer matches. `Err` means a present cache file could not
/// be read or parsed — the caller must log and surface that.
pub fn load_models_cache(path: &Path, config: &Config) -> CoreResult<Option<ModelsInventory>> {
    let raw = match fs::read(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(CoreError::read(path, err)),
    };
    let mut inventory: ModelsInventory = serde_json::from_slice(crate::config::strip_bom(&raw))
        .map_err(|err| CoreError::parse(path, err))?;
    if inventory.scanner_version != MODELS_SCANNER_VERSION {
        return Ok(None);
    }
    let current = models_fingerprint(config);
    inventory.scan.stale = inventory.fingerprint.as_deref() != Some(current.as_str());
    inventory.scan.state = ModelsScanState::Cached;
    inventory.scan.error = None;
    Ok(Some(inventory))
}

pub fn save_models_cache(path: &Path, inventory: &ModelsInventory) -> CoreResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| CoreError::message(format!("models cache dir: {err}")))?;
    }
    let json = serde_json::to_vec_pretty(inventory)
        .map_err(|err| CoreError::message(format!("models cache encode: {err}")))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)
        .map_err(|err| CoreError::message(format!("models cache write: {err}")))?;
    fs::rename(&tmp, path)
        .map_err(|err| CoreError::message(format!("models cache rename: {err}")))?;
    Ok(())
}

pub fn empty_models_inventory() -> ModelsInventory {
    ModelsInventory {
        scan: ModelsScanStatus {
            state: ModelsScanState::Idle,
            ..ModelsScanStatus::default()
        },
        scanner_version: MODELS_SCANNER_VERSION,
        ..ModelsInventory::default()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsIndex {
    #[serde(default)]
    scanner_version: u32,
    #[serde(default)]
    fingerprint: String,
    #[serde(default)]
    dirs: BTreeMap<String, IndexedDir>,
    #[serde(default)]
    pub(crate) attrib_fingerprint: Option<String>,
    #[serde(default)]
    pub(crate) attrib_files: BTreeMap<String, AttribFile>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedDir {
    #[serde(default)]
    sig: String,
    #[serde(default)]
    weights: Vec<IndexedWeight>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedWeight {
    path: String,
    size: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttribFile {
    pub(crate) size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) mtime: Option<i64>,
    #[serde(default)]
    pub(crate) hits: Vec<String>,
}

/// Load the models index. A missing file, or a scanner-version /
/// fingerprint mismatch (a designed discard), yields a fresh index with
/// no error. A present file that cannot be read or parsed also yields a
/// fresh index, but with the typed error attached so the caller can
/// surface it like the other loaders instead of degrading silently.
pub fn load_models_index(path: &Path, config: &Config) -> (ModelsIndex, Option<CoreError>) {
    let fresh = || {
        (
            ModelsIndex {
                scanner_version: MODELS_SCANNER_VERSION,
                fingerprint: models_fingerprint(config),
                ..ModelsIndex::default()
            },
            None,
        )
    };
    let raw = match fs::read(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return fresh(),
        Err(err) => {
            let core = CoreError::read(path, err);
            eprintln!("orbitry: models index: {core}");
            let (index, _) = fresh();
            return (index, Some(core));
        }
    };
    let index: ModelsIndex = match serde_json::from_slice(crate::config::strip_bom(&raw)) {
        Ok(index) => index,
        Err(err) => {
            let core = CoreError::parse(path, err);
            eprintln!("orbitry: models index: {core}");
            let (index, _) = fresh();
            return (index, Some(core));
        }
    };
    let fingerprint = models_fingerprint(config);
    if index.scanner_version != MODELS_SCANNER_VERSION || index.fingerprint != fingerprint {
        return (
            ModelsIndex {
                scanner_version: MODELS_SCANNER_VERSION,
                fingerprint,
                ..ModelsIndex::default()
            },
            None,
        );
    }
    (index, None)
}

pub fn save_models_index(path: &Path, index: &ModelsIndex) -> CoreResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| CoreError::message(format!("models index dir: {err}")))?;
    }
    let json = serde_json::to_vec_pretty(index)
        .map_err(|err| CoreError::message(format!("models index encode: {err}")))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)
        .map_err(|err| CoreError::message(format!("models index write: {err}")))?;
    fs::rename(&tmp, path)
        .map_err(|err| CoreError::message(format!("models index rename: {err}")))?;
    Ok(())
}

pub fn attrib_needle_fingerprint(needles: &[AttribNeedle]) -> String {
    let mut parts: Vec<&str> = needles.iter().map(|item| item.pattern.as_str()).collect();
    parts.sort();
    parts.dedup();
    parts.join("\n")
}

pub fn walk_weights_indexed(root: &Path, index: &mut ModelsIndex, out: &mut Vec<(PathBuf, u64)>) {
    let previous = index.clone();
    let mut next = ModelsIndex {
        scanner_version: MODELS_SCANNER_VERSION,
        fingerprint: index.fingerprint.clone(),
        attrib_fingerprint: index.attrib_fingerprint.clone(),
        attrib_files: index.attrib_files.clone(),
        dirs: BTreeMap::new(),
    };
    walk_weights_dir(root, &previous, &mut next, out);
    // Keep dirs from other roots already recorded in this scan.
    for (key, value) in next.dirs {
        index.dirs.insert(key, value);
    }
}

pub fn walk_weights_dir(
    dir: &Path,
    previous: &ModelsIndex,
    next: &mut ModelsIndex,
    out: &mut Vec<(PathBuf, u64)>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut listing: Vec<(String, bool, u64, Option<i64>)> = Vec::new();
    let mut children: Vec<(PathBuf, fs::Metadata, bool)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let is_dir = meta.is_dir();
        if is_dir && is_skipped_dir(&path, WalkMode::Weights) {
            continue;
        }
        let name = file_name(&path);
        listing.push((name, is_dir, meta.len(), meta_mtime_ms(&meta)));
        children.push((path, meta, is_dir));
    }
    listing.sort();
    let sig = dir_signature(&listing);
    let key = display_path(dir);
    if let Some(cached) = previous.dirs.get(&key) {
        if cached.sig == sig {
            for file in &cached.weights {
                out.push((PathBuf::from(&file.path), file.size));
            }
            next.dirs.insert(key, cached.clone());
            return;
        }
    }
    let start = out.len();
    for (path, meta, is_dir) in children {
        if is_dir {
            walk_weights_dir(&path, previous, next, out);
            continue;
        }
        if meta.is_file() {
            let size = meta.len();
            if is_weight_file(&path, size) {
                out.push((path, size));
            }
        }
    }
    let weights = out[start..]
        .iter()
        .map(|(path, size)| IndexedWeight {
            path: display_path(path),
            size: *size,
        })
        .collect();
    next.dirs.insert(key, IndexedDir { sig, weights });
}

pub fn dir_signature(listing: &[(String, bool, u64, Option<i64>)]) -> String {
    let mut parts = Vec::with_capacity(listing.len());
    for (name, is_dir, size, mtime) in listing {
        parts.push(format!(
            "{name}|{}|{size}|{}",
            if *is_dir { "d" } else { "f" },
            mtime.unwrap_or(0)
        ));
    }
    parts.join("\n")
}
