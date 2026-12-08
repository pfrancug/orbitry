use super::*;

pub(crate) async fn get_projects(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ProjectsResponse>, (StatusCode, String)> {
    Ok(Json(snapshot_response(&state).await))
}

pub(crate) async fn post_scan(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ProjectsResponse>, (StatusCode, String)> {
    start_scan(Arc::clone(&state));
    Ok(Json(snapshot_response(&state).await))
}

/// Store the latest snapshot, mirror it into the polled `scan.progress`
/// field, and broadcast it. Called from the blocking scan thread.
pub(crate) fn publish_scan_progress(state: &AppState, progress: &ScanProgress) {
    if let Ok(mut slot) = state.scan.scan_progress.lock() {
        *slot = Some(progress.clone());
    }
    if let Ok(mut inventory) = state.scan.inventory.lock() {
        inventory.scan.progress = Some(progress.clone());
    }
    let _ = state.scan.scan_progress_tx.send(progress.clone());
}

pub(crate) fn latest_scan_progress(state: &AppState) -> Option<ScanProgress> {
    state
        .scan
        .scan_progress
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
}

/// Whole-scan abort: mark the running areas (all three run interleaved per
/// catalog) as error, or `applications` when still in the catalogs phase.
/// A completed snapshot is left untouched.
pub(crate) fn emit_scan_progress_error(state: &AppState, message: String) {
    let mut progress = latest_scan_progress(state).unwrap_or_else(ScanProgress::initial);
    if progress.scan_complete {
        return;
    }
    let mut marked = false;
    for area in &mut progress.areas {
        if area.state == ScanAreaState::Running {
            area.state = ScanAreaState::Error;
            area.error = Some(message.clone());
            marked = true;
        }
    }
    if !marked {
        if let Some(area) = progress.areas.first_mut() {
            area.state = ScanAreaState::Error;
            area.error = Some(message);
        }
    }
    publish_scan_progress(state, &progress);
}

pub(crate) fn scan_progress_payload(progress: &ScanProgress) -> String {
    let mut value = serde_json::to_value(progress).unwrap_or(serde_json::Value::Null);
    if let Some(object) = value.as_object_mut() {
        object.insert("type".to_string(), serde_json::json!("scanProgress"));
    }
    value.to_string()
}

pub(crate) async fn scan_progress_ws(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    let rx = state.scan.scan_progress_tx.subscribe();
    let latest = latest_scan_progress(&state);
    ws.on_upgrade(move |socket| handle_scan_progress(socket, rx, latest))
}

pub(crate) async fn handle_scan_progress(
    mut socket: WebSocket,
    mut rx: broadcast::Receiver<ScanProgress>,
    latest: Option<ScanProgress>,
) {
    if let Some(progress) = latest {
        let payload = scan_progress_payload(&progress);
        if socket.send(Message::Text(payload.into())).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            event = rx.recv() => {
                match event {
                    Ok(progress) => {
                        let payload = scan_progress_payload(&progress);
                        if socket.send(Message::Text(payload.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(payload))) => {
                        if socket.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }
}

pub(crate) async fn annotate_runs(state: &AppState, mut runs: Vec<Run>) -> (Vec<Run>, Vec<Warning>) {
    let groups = state
        .scan
        .inventory
        .lock()
        .map(|inventory| inventory.groups.clone())
        .unwrap_or_default();
    let warnings = collect_warnings(&groups, &runs).await;
    let warnings = merged_warnings(state, warnings);
    attach_run_warnings(&mut runs, &warnings);
    (runs, warnings)
}

pub(crate) async fn collect_warnings(groups: &[RepoGroup], runs: &[Run]) -> Vec<Warning> {
    let snapshot = tokio::task::spawn_blocking(ListeningSnapshot::collect)
        .await
        .unwrap_or_default();
    evaluate_warnings(groups, runs, &snapshot.listeners)
}

pub(crate) fn start_scan(state: Arc<AppState>) {
    if state.scan.scanning.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Ok(mut inventory) = state.scan.inventory.lock() {
        inventory.scan.state = orbitry_core::ScanState::Scanning;
        inventory.scan.started_at = Some(now_ms());
        inventory.scan.stale = !inventory.groups.is_empty();
        inventory.scan.diff = None;
        inventory.scan.error = None;
        inventory.scan.progress = Some(ScanProgress::initial());
    }
    if let Ok(mut slot) = state.scan.scan_progress.lock() {
        *slot = Some(ScanProgress::initial());
    }
    let _ = state
        .scan
        .scan_progress_tx
        .send(ScanProgress::initial());
    tokio::spawn(async move {
        let result = run_scan(Arc::clone(&state)).await;
        state.scan.scanning.store(false, Ordering::SeqCst);
        refresh_live_state(&state).await;
        maybe_send_notifications(&state).await;
        if result.is_ok() {
            refresh_compose_state(&state).await;
            prune_autostart_after_scan(&state);
            maybe_run_app_autostart(&state).await;
        }
        if let Err(err) = result {
            if let Ok(mut inventory) = state.scan.inventory.lock() {
                inventory.scan.error = Some(err.client_message());
                inventory.scan.stale = !inventory.groups.is_empty();
                inventory.scan.state = if inventory.groups.is_empty() {
                    orbitry_core::ScanState::Scanning
                } else {
                    orbitry_core::ScanState::Cached
                };
            }
        }
    });
}

pub(crate) async fn run_scan(state: Arc<AppState>) -> CoreResult<()> {
    let result = run_scan_inner(Arc::clone(&state)).await;
    if let Err(err) = &result {
        eprintln!("orbitry: scan failed: {err}");
        emit_scan_progress_error(&state, err.client_message());
    }
    result
}

pub(crate) async fn run_scan_inner(state: Arc<AppState>) -> CoreResult<()> {
    let config = load_config_checked(&state)?;
    state
        .manager
        .set_port_overrides(config.port_overrides.clone())
        .await;
    let cache_path = state.scan.cache_path.clone();
    let fingerprint = config_fingerprint(&config);
    // The sink runs on the blocking thread and publishes through locks plus
    // the broadcast channel; it owns its own `Arc<AppState>` handle.
    let sink_state = Arc::clone(&state);
    let (projects, groups) = tokio::task::spawn_blocking(move || {
        let roots = config.roots.clone();
        let projects = scan_with_progress(&config, |progress| {
            publish_scan_progress(&sink_state, progress);
        });
        let groups = group_projects(projects.clone(), &roots);
        (projects, groups)
    })
    .await
    .map_err(|err| CoreError::message(format!("scan task: {err}")))?;

    let scanned_at = now_ms();
    let cache = ScanCache {
        scanner_version: SCANNER_VERSION,
        fingerprint,
        scanned_at,
        groups: groups.clone(),
        bridge: export_cache(),
    };
    save_scan_cache(&cache_path, &cache)?;
    // The fresh scan just replaced any corrupt cache that was on disk.
    clear_data_warning(&state, "corrupt_scan_cache");

    let final_progress = latest_scan_progress(&state);
    if let Ok(mut inventory) = state.scan.inventory.lock() {
        let diff = if inventory.groups.is_empty() {
            ScanDiff::default()
        } else {
            diff_groups(&inventory.groups, &groups)
        };
        inventory.groups = groups;
        inventory.projects = projects;
        inventory.scan = ScanStatus {
            state: orbitry_core::ScanState::Fresh,
            stale: false,
            scanned_at: Some(scanned_at),
            started_at: inventory.scan.started_at,
            diff: if diff.is_empty() { None } else { Some(diff) },
            error: None,
            progress: final_progress,
        };
    }
    Ok(())
}

pub(crate) async fn snapshot_response(state: &AppState) -> ProjectsResponse {
    let app_autostart = app_autostart_report(state);
    match state.scan.inventory.lock() {
        Ok(inventory) => ProjectsResponse {
            groups: inventory.groups.clone(),
            projects: inventory.projects.clone(),
            warnings: merged_warnings(state, inventory.warnings.clone()),
            scan: inventory.scan.clone(),
            app_autostart,
            compose: compose_snapshot(state),
        },
        Err(_) => ProjectsResponse {
            groups: Vec::new(),
            projects: Vec::new(),
            warnings: merged_warnings(state, Vec::new()),
            scan: ScanStatus::empty_scanning(),
            app_autostart,
            compose: compose_snapshot(state),
        },
    }
}

pub(crate) async fn cached_runs_response(state: &AppState) -> Json<RunsResponse> {
    let mut runs = state.manager.list_cached().await;
    let warnings = merged_warnings(
        state,
        state
            .scan
            .inventory
            .lock()
            .map(|inventory| inventory.warnings.clone())
            .unwrap_or_default(),
    );
    attach_run_warnings(&mut runs, &warnings);
    Json(RunsResponse {
        runs,
        warnings,
        app_autostart: app_autostart_report(state),
    })
}

pub(crate) fn apply_overrides_to_inventory(state: &AppState, overrides: &[PortOverride]) {
    let Ok(mut inventory) = state.scan.inventory.lock() else {
        return;
    };
    for group in &mut inventory.groups {
        for part in &mut group.parts {
            apply_port_overrides(&mut part.ports, &part.id, overrides);
        }
    }
    for project in &mut inventory.projects {
        apply_port_overrides(&mut project.ports, &project.id, overrides);
    }
}

pub(crate) fn spawn_live_refresh(state: Arc<AppState>) {
    tokio::spawn(async move {
        let mut first = true;
        loop {
            if !first {
                tokio::select! {
                    _ = state.shutdown.wait() => break,
                    _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => {}
                }
            }
            first = false;
            refresh_live_state(&state).await;
        }
    });
}

pub(crate) async fn refresh_live_state(state: &AppState) {
    // Retire sticky corrupt-data warnings once the underlying store has
    // been rewritten successfully since startup: the manager clears its
    // restore error on the first successful run-registry persist, and
    // AuthState clears its load error on the first successful sessions
    // save. While either error is still recorded, its warning stays.
    if state.manager.restore_error().await.is_none() {
        clear_data_warning(state, "corrupt_runs");
    }
    if state.auth.load_error().is_none() {
        clear_data_warning(state, "corrupt_sessions");
    }
    state.manager.refresh_live().await;
    let groups = state
        .scan
        .inventory
        .lock()
        .map(|inventory| inventory.groups.clone())
        .unwrap_or_default();
    let runs = state.manager.list_cached().await;
    let mut warnings = collect_warnings(&groups, &runs).await;
    if let Ok(extra) = state.autostart_warnings.lock() {
        for warning in extra.iter() {
            push_unique_warning(&mut warnings, warning);
        }
    }
    if let Ok(extra) = state.data_warnings.lock() {
        for warning in extra.iter() {
            push_unique_warning(&mut warnings, warning);
        }
    }
    if let Ok(mut inventory) = state.scan.inventory.lock() {
        inventory.warnings = warnings;
    }
    maybe_send_notifications(state).await;
}

pub(crate) fn app_autostart_report(state: &AppState) -> AppAutostartReport {
    state
        .app_autostart
        .lock()
        .map(|report| report.clone())
        .unwrap_or_default()
}

pub(crate) fn prune_autostart_after_scan(state: &AppState) {
    let groups = match state.scan.inventory.lock() {
        Ok(inventory) => inventory.groups.clone(),
        Err(_) => return,
    };
    let Ok(mut config) = load_config_checked(state) else {
        return;
    };
    if prune_autostart_apps(&mut config, &groups) {
        let _ = save_config(&state.config_path, &config);
    }
}

pub(crate) fn validate_autostart_apps(state: &AppState, config: &mut Config) -> Result<(), String> {
    let groups = state
        .scan
        .inventory
        .lock()
        .ok()
        .map(|inventory| inventory.groups.clone())
        .unwrap_or_default();
    if groups.is_empty() {
        // No inventory to verify against: keep the historical policy —
        // bare entries need an explicit script, named entries pass unverified.
        for entry in &config.autostart_apps {
            if entry.script.trim().is_empty() {
                return Err(
                    "Autostart needs an explicit script. Pick a script, or turn the option off."
                        .into(),
                );
            }
        }
        return Ok(());
    }
    let mut resolved = Vec::new();
    for (entry, resolution) in config
        .autostart_apps
        .iter()
        .zip(resolve_autostart_entries(&config.autostart_apps, &groups))
    {
        match resolution {
            AutostartEntryResolution::Resolved(app) => resolved.push(app),
            AutostartEntryResolution::MissingPart => {
                return Err(format!(
                    "Autostart app was not found in the latest scan: {}",
                    entry.part_id
                ));
            }
            AutostartEntryResolution::NoRunnableScripts { part_name } => {
                return Err(format!(
                    "Autostart is not available for '{part_name}' — it has no runnable scripts."
                ));
            }
            AutostartEntryResolution::NoRunKindScript { part_name } => {
                return Err(format!(
                    "Autostart is not available for '{part_name}' — it has no run scripts."
                ));
            }
            AutostartEntryResolution::ScriptNotFound { script, part_name } => {
                return Err(format!(
                    "Autostart script '{script}' was not found on '{part_name}'."
                ));
            }
            AutostartEntryResolution::ScriptNotRunKind { script, part_name } => {
                return Err(format!(
                    "Autostart script '{script}' on '{part_name}' is not a run script."
                ));
            }
        }
    }
    config.autostart_apps = resolved;
    config.normalize_autostart_apps();
    Ok(())
}

pub(crate) async fn maybe_run_app_autostart(state: &AppState) {
    if !state.startup_autostart.swap(false, Ordering::SeqCst) {
        return;
    }
    if !autostart_status().enabled {
        eprintln!(
            "orbitry: autostart: app autostart skipped (Orbitry is not set to start with the system)"
        );
        return;
    }
    let mut config = match load_config_checked(state) {
        Ok(config) => config,
        Err(_) => return,
    };
    let (fresh, groups) = match state.scan.inventory.lock() {
        Ok(inventory) => (
            inventory.scan.state == orbitry_core::ScanState::Fresh,
            inventory.groups.clone(),
        ),
        Err(_) => {
            eprintln!("orbitry: autostart: inventory lock failed");
            return;
        }
    };
    if !fresh {
        eprintln!("orbitry: autostart: skipped (scan is not fresh)");
        return;
    }
    if prune_autostart_apps(&mut config, &groups) {
        let _ = save_config(&state.config_path, &config);
    }
    if config.autostart_apps.is_empty() {
        return;
    }
    if let Ok(mut report) = state.app_autostart.lock() {
        *report = AppAutostartReport::running();
    }
    let shutdown = state.shutdown.clone();
    let (report, warnings) =
        run_app_autostart(&state.manager, &groups, &config, || shutdown.is_requested()).await;
    if let Ok(mut slot) = state.app_autostart.lock() {
        *slot = report;
    }
    if let Ok(mut slot) = state.autostart_warnings.lock() {
        *slot = warnings;
    }
    refresh_live_state(state).await;
}

pub(crate) async fn maybe_send_notifications(state: &AppState) {
    let config = match load_config_checked(state) {
        Ok(config) => config,
        Err(_) => return,
    };
    if !config.desktop_notifications {
        return;
    }
    let groups = state
        .scan
        .inventory
        .lock()
        .ok()
        .map(|inventory| inventory.groups.clone())
        .unwrap_or_default();
    let runs = state.manager.list_cached().await;
    let mut seen = match state.notify_seen.lock() {
        Ok(guard) => guard,
        Err(_) => return,
    };
    for run in &runs {
        if project_is_ignored(&config, &groups, &run.part_id) {
            continue;
        }
        if run.status == RunStatus::Failed && seen.failed_runs.insert(run.id.clone()) {
            crate::notify::show(
                "Orbitry",
                &format!("{} exited unexpectedly", run.part_name),
            );
        }
        if run.status == RunStatus::Running
            && run.health.status == orbitry_core::HealthStatus::Fail
            && seen.unhealthy.insert(run.id.clone())
        {
            crate::notify::show(
                "Orbitry",
                &format!("{} health check failed", run.part_name),
            );
        }
        if run.status != RunStatus::Failed {
            seen.failed_runs.remove(&run.id);
        }
        if run.health.status != orbitry_core::HealthStatus::Fail {
            seen.unhealthy.remove(&run.id);
        }
    }
}
