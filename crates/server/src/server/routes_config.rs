use super::*;

pub(crate) async fn get_config(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ConfigResponse>, (StatusCode, String)> {
    let config = load_config_checked(&state).map_err(internal_core)?;
    Ok(Json(config_response(&state, config)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConfigBody {
    #[serde(default)]
    roots: Vec<String>,
    #[serde(default)]
    script_patterns: Vec<orbitry_core::ScriptPattern>,
    #[serde(default)]
    port_overrides: Option<Vec<PortOverride>>,
    #[serde(default)]
    config_bridge: Option<ConfigBridgeMode>,
    /// Replaces the bridge opt-in root list when present. Omitted keeps the saved list.
    #[serde(default)]
    bridge_opt_in_roots: Option<Vec<String>>,
    /// Replaces the bridge opt-in project list when present. Omitted keeps the saved list.
    #[serde(default)]
    bridge_opt_in_projects: Option<Vec<String>>,
    #[serde(default)]
    auto_check_updates: Option<bool>,
    #[serde(default)]
    log_limit_mb: Option<u32>,
    /// Applies to the OS autostart entry immediately. Omitted means leave it unchanged.
    #[serde(default)]
    start_with_system: Option<bool>,
    /// Replaces the per-app autostart list when present. Omitted keeps the saved list.
    #[serde(default)]
    autostart_apps: Option<Vec<AutostartApp>>,
    #[serde(default)]
    desktop_notifications: Option<bool>,
    /// Replaces the ignored-project list when present. Omitted keeps the saved list.
    #[serde(default)]
    ignored_projects: Option<Vec<String>>,
    /// Replaces Open-in visibility when present. Omitted keeps the saved prefs.
    #[serde(default)]
    open_in: Option<OpenInTargets>,
    /// When set, controls whether models attribution scans documentation Markdown.
    #[serde(default)]
    models_include_docs: Option<bool>,
    /// AutoHotkey plugin toggle. Omitted keeps the saved value.
    #[serde(default)]
    ahk_plugin: Option<bool>,
    /// Technology detector plugin toggles. Omitted keeps the saved values.
    #[serde(default)]
    lang_node: Option<bool>,
    #[serde(default)]
    lang_rust: Option<bool>,
    #[serde(default)]
    lang_python: Option<bool>,
    #[serde(default)]
    lang_docker: Option<bool>,
    #[serde(default)]
    lang_swift: Option<bool>,
    #[serde(default)]
    lang_go: Option<bool>,
    /// Git-only discovery gate. Omitted keeps the saved value.
    #[serde(default)]
    scan_git_only: Option<bool>,
    /// LAN access toggle. Omitted keeps the saved value. Requires a password.
    #[serde(default)]
    lan_access: Option<bool>,
    /// New LAN password (plaintext). Hashed with Argon2 before storage.
    #[serde(default)]
    lan_password: Option<String>,
    /// When true, clears the stored LAN password hash and turns LAN access off.
    #[serde(default)]
    clear_lan_password: Option<bool>,
    /// Current LAN password. Required to change or clear an existing LAN password.
    #[serde(default)]
    lan_current_password: Option<String>,
}

pub(crate) async fn put_config(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ConfigBody>,
) -> Result<Json<ConfigResponse>, (StatusCode, String)> {
    let existing = load_config_checked(&state).map_err(internal_core)?;
    let wants_password_change = body.clear_lan_password == Some(true)
        || body
            .lan_password
            .as_deref()
            .is_some_and(|password| !password.trim().is_empty());
    if existing.lan_password_set() && wants_password_change {
        let current_ok = body
            .lan_current_password
            .as_deref()
            .is_some_and(|current| verify_password(current, &existing.lan_password_hash));
        if !current_ok {
            return Err((
                StatusCode::UNAUTHORIZED,
                "Current LAN password is incorrect.".into(),
            ));
        }
    }
    let mut config = Config {
        roots: body.roots,
        script_patterns: body.script_patterns,
        port_overrides: body.port_overrides.unwrap_or_else(|| existing.port_overrides.clone()),
        config_bridge: body.config_bridge.unwrap_or(existing.config_bridge),
        bridge_opt_in_roots: body
            .bridge_opt_in_roots
            .unwrap_or_else(|| existing.bridge_opt_in_roots.clone()),
        bridge_opt_in_projects: body
            .bridge_opt_in_projects
            .unwrap_or_else(|| existing.bridge_opt_in_projects.clone()),
        auto_check_updates: body
            .auto_check_updates
            .unwrap_or(existing.auto_check_updates),
        log_limit_mb: body
            .log_limit_mb
            .map(clamp_log_limit_mb)
            .unwrap_or(existing.log_limit_mb),
        autostart_apps: body
            .autostart_apps
            .unwrap_or_else(|| existing.autostart_apps.clone()),
        desktop_notifications: body
            .desktop_notifications
            .unwrap_or(existing.desktop_notifications),
        ignored_projects: body
            .ignored_projects
            .unwrap_or_else(|| existing.ignored_projects.clone()),
        open_in: body.open_in.unwrap_or_else(|| existing.open_in.clone()),
        models_include_docs: body
            .models_include_docs
            .unwrap_or(existing.models_include_docs),
        ahk_plugin: body.ahk_plugin.unwrap_or(existing.ahk_plugin),
        lang_node: body.lang_node.unwrap_or(existing.lang_node),
        lang_rust: body.lang_rust.unwrap_or(existing.lang_rust),
        lang_python: body.lang_python.unwrap_or(existing.lang_python),
        lang_docker: body.lang_docker.unwrap_or(existing.lang_docker),
        lang_swift: body.lang_swift.unwrap_or(existing.lang_swift),
        lang_go: body.lang_go.unwrap_or(existing.lang_go),
        scan_git_only: body.scan_git_only.unwrap_or(existing.scan_git_only),
        lan_access: body.lan_access.unwrap_or(existing.lan_access),
        lan_password_hash: existing.lan_password_hash.clone(),
    };
    let mut invalidate_sessions = false;
    if body.clear_lan_password == Some(true) {
        config.lan_password_hash.clear();
        config.lan_access = false;
        invalidate_sessions = true;
    }
    if let Some(password) = body.lan_password.as_deref() {
        let trimmed = password.trim();
        if !trimmed.is_empty() {
            config.lan_password_hash = hash_password(trimmed).map_err(|err| (StatusCode::BAD_REQUEST, err))?;
            invalidate_sessions = true;
        }
    }
    if config.lan_access && !config.lan_password_set() {
        return Err((
            StatusCode::BAD_REQUEST,
            "Set a LAN password before enabling LAN access.".into(),
        ));
    }
    config.normalize_autostart_apps();
    config.normalize_ignored_projects();
    config.normalize_bridge_opt_ins();
    config.roots = config
        .roots
        .into_iter()
        .map(|root| root.trim().to_string())
        .filter(|root| !root.is_empty())
        .collect();
    config
        .script_patterns
        .retain(|pattern| !pattern.pattern.trim().is_empty());
    // Validate autostart only when the list itself changed (same comparison
    // pattern as roots/bridge below). The UI sends the full list on every
    // save, so gating on presence would re-validate — and could reject —
    // unrelated setting saves against a stale scan. Compare normalized
    // lists on both sides so trim/dedupe alone does not count as a change.
    let mut existing_normalized = existing.clone();
    existing_normalized.normalize_autostart_apps();
    let autostart_apps_changed = config.autostart_apps != existing_normalized.autostart_apps;
    if autostart_apps_changed {
        if let Err(err) = validate_autostart_apps(&state, &mut config) {
            return Err((StatusCode::BAD_REQUEST, err));
        }
    }
    let roots_or_patterns_changed =
        config.roots != existing.roots || config.script_patterns != existing.script_patterns;
    let bridge_changed = config.config_bridge != existing.config_bridge
        || config.bridge_opt_in_roots != existing.bridge_opt_in_roots
        || config.bridge_opt_in_projects != existing.bridge_opt_in_projects;
    let ahk_changed = config.ahk_plugin != existing.ahk_plugin;
    let tech_plugins_changed = config.lang_node != existing.lang_node
        || config.lang_rust != existing.lang_rust
        || config.lang_python != existing.lang_python
        || config.lang_docker != existing.lang_docker
        || config.lang_swift != existing.lang_swift
        || config.lang_go != existing.lang_go
        || config.scan_git_only != existing.scan_git_only;
    let overrides_changed = config.port_overrides != existing.port_overrides;
    let models_docs_changed = config.models_include_docs != existing.models_include_docs;
    save_config(&state.config_path, &config).map_err(internal_core)?;
    if invalidate_sessions {
        state.auth.invalidate_all();
    }
    if overrides_changed {
        state
            .manager
            .set_port_overrides(config.port_overrides.clone())
            .await;
        apply_overrides_to_inventory(&state, &config.port_overrides);
    }
    if config.log_limit_mb != existing.log_limit_mb {
        let manager = Arc::clone(&state.manager);
        let limit = config.log_limit_mb;
        tokio::spawn(async move {
            manager.set_log_limit_mb(limit).await;
        });
    }
    if config.roots != existing.roots || models_docs_changed {
        start_models_scan(Arc::clone(&state));
    }
    if roots_or_patterns_changed || bridge_changed || ahk_changed || tech_plugins_changed {
        start_scan(Arc::clone(&state));
    }
    if let Some(enabled) = body.start_with_system {
        tokio::task::spawn_blocking(move || set_autostart_enabled(enabled))
            .await
            .map_err(|err| internal(format!("autostart task: {err}")))?
            .map_err(internal_core)?;
    }

    Ok(Json(config_response(&state, config)))
}

pub(crate) fn config_response(state: &AppState, mut config: Config) -> ConfigResponse {
    let lan_password_set = config.lan_password_set();
    let lan_restart_required = config.lan_bind_enabled() != state.lan_bound;
    // Never send the hash to the client.
    config.lan_password_hash.clear();
    // Aggregated registry payload first; the legacy per-plugin fields are
    // derived from it so both shapes always agree (fallback: direct calls).
    let plugins = plugins_status(&config);
    let bridge_status = plugins
        .iter()
        .find(|entry| entry.id == "config-bridge")
        .and_then(|entry| entry.bridge.clone())
        .unwrap_or_else(|| bridge_status(&config));
    let ahk_status = plugins
        .iter()
        .find(|entry| entry.id == "ahk")
        .and_then(|entry| entry.ahk.clone())
        .unwrap_or_else(|| ahk_status(&config));
    ConfigResponse {
        bridge_status,
        ahk_status,
        plugins,
        default_patterns: orbitry_core::default_kind_patterns()
            .into_iter()
            .map(|(kind, pattern)| DefaultPattern { kind, pattern })
            .collect(),
        autostart: autostart_status(),
        lan_password_set,
        lan_urls: lan::lan_urls(state.port),
        lan_bound: state.lan_bound,
        lan_restart_required,
        config,
    }
}
