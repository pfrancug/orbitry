use super::*;

/// Full inventory. Intended for a background thread, never the request path.
pub fn scan_models(config: &Config, groups: &[RepoGroup]) -> ModelsInventory {
    scan_models_with_sink(config, groups, |_| {})
}

/// Same as [`scan_models`], but publishes partial inventories (Ollama and caches
/// first, then project weights) so the UI is not empty for the whole walk.
pub fn scan_models_with_sink<F>(config: &Config, groups: &[RepoGroup], mut sink: F) -> ModelsInventory
where
    F: FnMut(&ModelsInventory),
{
    let started_at = now_ms();
    let ollama = scan_ollama();
    let caches = scan_caches();
    let partial = assemble_inventory(
        config,
        ollama.clone(),
        caches.clone(),
        Vec::new(),
        ModelsScanState::Scanning,
        None,
        Some(started_at),
        None,
    );
    sink(&partial);

    let (mut index, index_error) = load_models_index(&models_index_path(), config);
    let mut ollama = ollama;
    let mut caches = caches;
    let mut project_files = scan_project_weights(&config.roots, groups, &mut index);
    let mid = assemble_inventory(
        config,
        ollama.clone(),
        caches.clone(),
        project_files.clone(),
        ModelsScanState::Scanning,
        None,
        Some(started_at),
        None,
    );
    sink(&mid);

    attribute_usages(
        &mut ollama,
        &mut caches,
        &mut project_files,
        &config.roots,
        groups,
        &mut index,
        config.models_include_docs,
    );
    let _ = save_models_index(&models_index_path(), &index);
    // Surface a corrupt index through the existing scan-error state
    // (the Models page already renders `scan.error`); the full typed
    // error was logged at load, the client message drops the path.
    let index_error_message = index_error.as_ref().map(|err| {
        format!(
            "Models index could not be loaded and was rebuilt: {}",
            err.client_message()
        )
    });
    assemble_inventory(
        config,
        ollama,
        caches,
        project_files,
        ModelsScanState::Fresh,
        Some(now_ms()),
        Some(started_at),
        index_error_message,
    )
}

pub fn assemble_inventory(
    config: &Config,
    ollama: OllamaInventory,
    caches: Vec<CacheSource>,
    project_files: Vec<ProjectWeights>,
    state: ModelsScanState,
    scanned_at: Option<i64>,
    started_at: Option<i64>,
    error: Option<String>,
) -> ModelsInventory {
    let mut totals = Vec::new();
    if !ollama.models_dir.is_empty() || ollama.installed || !ollama.models.is_empty() {
        totals.push(SourceTotal {
            id: "ollama".into(),
            label: "Ollama".into(),
            path: Some(ollama.models_dir.clone()),
            bytes: ollama.models_dir_bytes,
        });
    }
    for cache in &caches {
        if cache.present || cache.total_bytes > 0 {
            totals.push(SourceTotal {
                id: cache.id.clone(),
                label: cache.label.clone(),
                path: Some(cache.path.clone()),
                bytes: cache.total_bytes,
            });
        }
    }
    for project in &project_files {
        totals.push(SourceTotal {
            id: format!("project:{}", project.project_id),
            label: project.project_name.clone(),
            path: Some(project.project_path.clone()),
            bytes: project.total_bytes,
        });
    }
    let grand_total_bytes = totals.iter().map(|item| item.bytes).sum();
    ModelsInventory {
        scan: ModelsScanStatus {
            state,
            scanned_at,
            started_at,
            error,
            stale: false,
        },
        ollama,
        caches,
        project_files,
        totals,
        grand_total_bytes,
        fingerprint: Some(models_fingerprint(config)),
        scanner_version: MODELS_SCANNER_VERSION,
    }
}
