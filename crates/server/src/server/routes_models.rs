use super::*;

pub(crate) fn models_snapshot(state: &AppState) -> ModelsInventory {
    state
        .models
        .inventory
        .lock()
        .map(|inventory| inventory.clone())
        .unwrap_or_else(|_| empty_models_inventory())
}

pub(crate) async fn get_models(State(state): State<Arc<AppState>>) -> Json<ModelsInventory> {
    Json(models_snapshot(&state))
}

pub(crate) async fn post_models_scan(State(state): State<Arc<AppState>>) -> Json<ModelsInventory> {
    start_models_scan(state.clone());
    Json(models_snapshot(&state))
}

pub(crate) fn start_models_scan(state: Arc<AppState>) {
    if state.models.scanning.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Ok(mut inventory) = state.models.inventory.lock() {
        inventory.scan.state = ModelsScanState::Scanning;
        inventory.scan.started_at = Some(now_ms());
        inventory.scan.error = None;
        inventory.scan.stale = inventory.scan.scanned_at.is_some();
    }
    tokio::spawn(async move {
        // On corrupt config the checked load already recorded the warning;
        // the scan runs on defaults in memory, never silently.
        let config = load_config_checked(&state).unwrap_or_default();
        let groups = state
            .scan
            .inventory
            .lock()
            .map(|inventory| inventory.groups.clone())
            .unwrap_or_default();
        let cache_path = state.models.cache_path.clone();
        let models = Arc::clone(&state.models.inventory);
        let result = tokio::task::spawn_blocking(move || {
            let inventory = scan_models_with_sink(&config, &groups, |partial| {
                if let Ok(mut slot) = models.lock() {
                    let started_at = slot.scan.started_at;
                    let previous_scanned = slot.scan.scanned_at;
                    *slot = partial.clone();
                    slot.scan.state = ModelsScanState::Scanning;
                    slot.scan.started_at = started_at.or(slot.scan.started_at);
                    slot.scan.scanned_at = previous_scanned;
                    slot.scan.stale = previous_scanned.is_some();
                }
            });
            let saved = match save_models_cache(&cache_path, &inventory) {
                Ok(()) => true,
                Err(err) => {
                    eprintln!("orbitry: models cache: {err}");
                    false
                }
            };
            (inventory, saved)
        })
        .await;
        match result {
            Ok((inventory, saved)) => {
                if saved {
                    // The fresh models scan just replaced any corrupt cache.
                    clear_data_warning(&state, "corrupt_models_cache");
                }
                if let Ok(mut slot) = state.models.inventory.lock() {
                    *slot = inventory;
                }
            }
            Err(err) => {
                if let Ok(mut inventory) = state.models.inventory.lock() {
                    inventory.scan.state = if inventory.scan.scanned_at.is_some() {
                        ModelsScanState::Cached
                    } else {
                        ModelsScanState::Idle
                    };
                    eprintln!("orbitry: models scan failed: {err}");
                    inventory.scan.error =
                        Some(strip_absolute_paths(&format!("models scan: {err}")));
                }
            }
        }
        state.models.scanning.store(false, Ordering::SeqCst);
    });
}
