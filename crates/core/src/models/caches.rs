use super::*;

pub fn scan_caches() -> Vec<CacheSource> {
    vec![
        scan_hf_hub(),
        scan_named_cache(
            "torch",
            "torch hub",
            unix_cache_home().map(|home| home.join("torch").join("hub")),
            CacheListMode::WeightFiles,
        ),
        scan_named_cache(
            "insightface",
            "InsightFace",
            home_dir().map(|home| home.join(".insightface").join("models")),
            CacheListMode::Packs,
        ),
        scan_named_cache(
            "whisper",
            "Whisper",
            whisper_cache_dir(),
            CacheListMode::WeightFiles,
        ),
    ]
}

pub enum CacheListMode {
    WeightFiles,
    Packs,
}

pub fn scan_hf_hub() -> CacheSource {
    let path = hf_hub_dir();
    let mut source = CacheSource {
        id: "huggingface".into(),
        label: "Hugging Face".into(),
        path: path
            .as_ref()
            .map(|item| display_path(item))
            .unwrap_or_default(),
        present: path.as_ref().is_some_and(|item| item.is_dir()),
        total_bytes: 0,
        models: Vec::new(),
    };
    let Some(root) = path.filter(|item| item.is_dir()) else {
        return source;
    };
    source.total_bytes = dir_size(&root);
    let Ok(entries) = fs::read_dir(&root) else {
        return source;
    };
    for entry in entries.flatten() {
        let child = entry.path();
        let Ok(meta) = fs::symlink_metadata(&child) else {
            continue;
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            continue;
        }
        let Some(folder) = child.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(name) = hf_repo_from_dir(folder) else {
            continue;
        };
        source.models.push(CachedModel {
            name,
            path: display_path(&child),
            size_bytes: dir_size(&child),
            used_by: Vec::new(),
        });
    }
    source
        .models
        .sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes).then_with(|| a.name.cmp(&b.name)));
    source
}

pub fn hf_repo_from_dir(folder: &str) -> Option<String> {
    let rest = folder.strip_prefix("models--")?;
    if rest.is_empty() {
        return None;
    }
    Some(rest.replace("--", "/"))
}

pub fn hf_hub_dir() -> Option<PathBuf> {
    if let Some(path) = env_path("HF_HUB_CACHE") {
        return Some(path);
    }
    if let Some(home) = env_path("HF_HOME") {
        return Some(home.join("hub"));
    }
    unix_cache_home().map(|home| home.join("huggingface").join("hub"))
}

pub fn whisper_cache_dir() -> Option<PathBuf> {
    if let Some(path) = env_path("WHISPER_CACHE_DIR") {
        return Some(path);
    }
    unix_cache_home().map(|home| home.join("whisper"))
}

pub fn scan_named_cache(
    id: &str,
    label: &str,
    path: Option<PathBuf>,
    mode: CacheListMode,
) -> CacheSource {
    let mut source = CacheSource {
        id: id.into(),
        label: label.into(),
        path: path
            .as_ref()
            .map(|item| display_path(item))
            .unwrap_or_default(),
        present: path.as_ref().is_some_and(|item| item.is_dir()),
        total_bytes: 0,
        models: Vec::new(),
    };
    let Some(root) = path.filter(|item| item.is_dir()) else {
        return source;
    };
    source.total_bytes = dir_size(&root);
    match mode {
        CacheListMode::Packs => {
            let Ok(entries) = fs::read_dir(&root) else {
                return source;
            };
            for entry in entries.flatten() {
                let child = entry.path();
                let Ok(meta) = fs::symlink_metadata(&child) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                let name = file_name(&child);
                if name.starts_with('.') {
                    continue;
                }
                let size = if meta.is_dir() {
                    dir_size(&child)
                } else {
                    meta.len()
                };
                source.models.push(CachedModel {
                    name,
                    path: display_path(&child),
                    size_bytes: size,
                    used_by: Vec::new(),
                });
            }
        }
        CacheListMode::WeightFiles => {
            let mut files = Vec::new();
            walk_files(&root, WalkMode::Weights, &mut files);
            for (path, size) in files {
                if !is_cache_listable(&path, size) {
                    continue;
                }
                source.models.push(CachedModel {
                    name: rel_name(&root, &path),
                    path: display_path(&path),
                    size_bytes: size,
                    used_by: Vec::new(),
                });
            }
        }
    }
    source
        .models
        .sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes).then_with(|| a.name.cmp(&b.name)));
    source
}

pub fn is_cache_listable(path: &Path, size: u64) -> bool {
    if is_false_positive(path) {
        return false;
    }
    if has_ext(path, WEIGHT_EXTS) || (has_ext(path, LARGE_ONLY_EXTS) && size > BIN_MIN_BYTES) {
        return true;
    }
    size >= 1024 * 1024
}
