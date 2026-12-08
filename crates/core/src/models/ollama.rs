use super::*;

pub fn scan_ollama() -> OllamaInventory {
    let models_path = ollama_models_dir();
    let models_dir = display_path(&models_path);
    let models_dir_bytes = if models_path.is_dir() {
        dir_size(&models_path)
    } else {
        0
    };
    let (installed, install_path) = detect_ollama_install();
    let mut version = version_from_metadata(&models_path);
    let mut inventory = OllamaInventory {
        installed: installed || models_path.is_dir(),
        version: version.clone(),
        install_path,
        service_url: format!("http://127.0.0.1:{OLLAMA_PORT}"),
        service_reachable: false,
        models_dir,
        models_dir_bytes,
        source: "manifests".into(),
        models: Vec::new(),
    };

    if let Some(api) = query_ollama_api() {
        inventory.service_reachable = true;
        inventory.source = "api".into();
        if let Some(api_version) = api.version {
            version = Some(api_version);
            inventory.version = version;
        }
        inventory.models = api.models;
        return inventory;
    }

    inventory.models = read_ollama_manifests(&models_path);
    inventory
}

pub struct OllamaApi {
    version: Option<String>,
    models: Vec<OllamaModel>,
}

pub fn query_ollama_api() -> Option<OllamaApi> {
    let version = http_get_json("/api/version")
        .ok()
        .and_then(|value| {
            value
                .get("version")
                .and_then(|item| item.as_str())
                .map(|item| item.to_string())
        });
    let tags = http_get_json("/api/tags").ok()?;
    let models = tags
        .get("models")
        .and_then(|item| item.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(ollama_model_from_api)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    // A successful /api/tags (even with an empty list) counts as reachable.
    Some(OllamaApi { version, models })
}

pub fn ollama_model_from_api(value: &serde_json::Value) -> Option<OllamaModel> {
    let name = value
        .get("name")
        .or_else(|| value.get("model"))
        .and_then(|item| item.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() {
        return None;
    }
    let digest = value
        .get("digest")
        .and_then(|item| item.as_str())
        .and_then(short_digest);
    let size_bytes = value.get("size").and_then(|item| item.as_u64()).unwrap_or(0);
    let modified_at = value
        .get("modified_at")
        .or_else(|| value.get("modifiedAt"))
        .and_then(|item| item.as_str())
        .and_then(parse_rfc3339_ms);
    Some(OllamaModel {
        name,
        id: digest,
        size_bytes,
        modified_at,
        used_by: Vec::new(),
    })
}

pub fn read_ollama_manifests(models_dir: &Path) -> Vec<OllamaModel> {
    let mut by_name: BTreeMap<String, OllamaModel> = BTreeMap::new();
    // Prefer the v1 manifests tree: it carries layer sizes and the short id.
    collect_manifest_tree(models_dir.join("manifests"), &mut by_name, true);
    collect_manifest_tree(models_dir.join("manifests-v2"), &mut by_name, false);
    by_name.into_values().collect()
}

pub fn collect_manifest_tree(root: PathBuf, into: &mut BTreeMap<String, OllamaModel>, overwrite: bool) {
    if !root.is_dir() {
        return;
    }
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let Some(name) = ollama_name_from_manifest_path(&root, &path) else {
                continue;
            };
            if !overwrite && into.contains_key(&name) {
                continue;
            }
            let Some(parsed) = parse_ollama_manifest(&path, &name, meta_mtime_ms(&meta)) else {
                continue;
            };
            if let Some(existing) = into.get(&name) {
                // Keep the entry that actually has a size / id if the new one does not.
                if existing.size_bytes > 0 && parsed.size_bytes == 0 {
                    continue;
                }
            }
            into.insert(name, parsed);
        }
    }
}

pub fn ollama_name_from_manifest_path(root: &Path, file: &Path) -> Option<String> {
    let rel = file.strip_prefix(root).ok()?;
    let mut parts: Vec<String> = rel
        .iter()
        .map(|comp| comp.to_string_lossy().to_string())
        .collect();
    if parts.is_empty() {
        return None;
    }
    // First component is the registry host (registry.ollama.ai / ollama.com).
    if parts.len() < 3 {
        return None;
    }
    parts.remove(0);
    let tag = parts.pop()?;
    if parts.is_empty() {
        return None;
    }
    let library = parts[0].eq_ignore_ascii_case("library");
    let model = if library {
        parts[1..].join("/")
    } else {
        parts.join("/")
    };
    if model.is_empty() || tag.is_empty() {
        return None;
    }
    Some(format!("{model}:{tag}"))
}

pub fn parse_ollama_manifest(path: &Path, name: &str, modified_at: Option<i64>) -> Option<OllamaModel> {
    let raw = fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let mut size_bytes = 0_u64;
    let mut id = None;
    if let Some(layers) = value.get("layers").and_then(|item| item.as_array()) {
        for layer in layers {
            let media = layer
                .get("mediaType")
                .and_then(|item| item.as_str())
                .unwrap_or("");
            let digest = layer.get("digest").and_then(|item| item.as_str());
            if media == "application/vnd.docker.distribution.manifest.v2+json" {
                if id.is_none() {
                    id = digest.and_then(short_digest);
                }
                continue;
            }
            if media.contains("manifest") {
                continue;
            }
            size_bytes += layer.get("size").and_then(|item| item.as_u64()).unwrap_or(0);
        }
    }
    if let Some(manifests) = value.get("manifests").and_then(|item| item.as_array()) {
        // v2 list: pick the llamacpp digest as the public id; sizes live in the v1 tree.
        if id.is_none() {
            let preferred = manifests.iter().find(|item| {
                item.get("runner")
                    .and_then(|runner| runner.as_str())
                    .is_some_and(|runner| runner.eq_ignore_ascii_case("llamacpp"))
            });
            let digest = preferred
                .or_else(|| manifests.first())
                .and_then(|item| item.get("digest"))
                .and_then(|item| item.as_str());
            id = digest.and_then(short_digest);
        }
    }
    if id.is_none() {
        id = value
            .pointer("/config/digest")
            .and_then(|item| item.as_str())
            .and_then(short_digest);
    }
    Some(OllamaModel {
        name: name.to_string(),
        id,
        size_bytes,
        modified_at,
        used_by: Vec::new(),
    })
}

pub fn short_digest(digest: &str) -> Option<String> {
    let hex = digest
        .strip_prefix("sha256:")
        .or_else(|| digest.strip_prefix("SHA256:"))
        .unwrap_or(digest)
        .trim();
    if hex.len() < 12 {
        return None;
    }
    Some(hex[..12].to_string())
}

pub fn version_from_metadata(models_dir: &Path) -> Option<String> {
    let dir = models_dir.join("metadata");
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        if let Some(version) = value
            .get("ollama_version")
            .and_then(|item| item.as_str())
            .filter(|item| !item.is_empty())
        {
            return Some(version.to_string());
        }
    }
    None
}

pub fn ollama_models_dir() -> PathBuf {
    if let Some(path) = env_path("OLLAMA_MODELS") {
        return path;
    }
    if let Some(home) = env_path("OLLAMA_HOME") {
        return home.join("models");
    }
    home_dir()
        .map(|home| home.join(".ollama").join("models"))
        .unwrap_or_else(|| PathBuf::from(".ollama/models"))
}

pub fn detect_ollama_install() -> (bool, Option<String>) {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(PathBuf::from(local).join("Programs").join("Ollama").join("ollama.exe"));
        }
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            candidates.push(PathBuf::from(program_files).join("Ollama").join("ollama.exe"));
        }
        if let Some(home) = home_dir() {
            candidates.push(
                home.join("AppData")
                    .join("Local")
                    .join("Programs")
                    .join("Ollama")
                    .join("ollama.exe"),
            );
        }
    } else if cfg!(target_os = "macos") {
        candidates.push(PathBuf::from("/Applications/Ollama.app"));
        candidates.push(PathBuf::from("/usr/local/bin/ollama"));
        candidates.push(PathBuf::from("/opt/homebrew/bin/ollama"));
    } else {
        candidates.push(PathBuf::from("/usr/local/bin/ollama"));
        candidates.push(PathBuf::from("/usr/bin/ollama"));
        if let Some(home) = home_dir() {
            candidates.push(home.join(".local").join("bin").join("ollama"));
        }
    }
    for dir in path_dirs() {
        if cfg!(windows) {
            candidates.push(dir.join("ollama.exe"));
        } else {
            candidates.push(dir.join("ollama"));
        }
    }
    for path in candidates {
        if path.exists() {
            return (true, Some(display_path(&path)));
        }
    }
    (false, None)
}
