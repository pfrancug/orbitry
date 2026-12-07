use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::header::{LOCATION, SET_COOKIE};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use axum::Router;
use orbitry_core::{
    ahk_status, apply_port_overrides, attach_run_warnings, autostart_status, bridge_status,
    clamp_log_limit_mb, config_fingerprint, diff_groups,
    evaluate_warnings, export_cache, group_projects, load_config, paths_equal,
    empty_models_inventory, load_models_cache, load_scan_cache, models_cache_path, now_ms,
    prune_autostart_apps, refresh_compose, resolve_autostart_entries, run_app_autostart,
    run_compose_action, compose_logs, save_config, save_models_cache, save_scan_cache,
    scan_cache_path, scan_models_with_sink, scan_with_progress, set_autostart_enabled,
    static_compose_projects, validate_compose_service,
    AhkStatus, AppAutostartReport, AutostartApp, AutostartEntryResolution, AutostartStatus,
    BridgeStatus, ComposeAction, ComposeProject, Config, ConfigBridgeMode,
    CoreError, CoreResult, ListeningSnapshot, strip_absolute_paths,
    MetricsHub, MetricsSnapshot, ModelsInventory, ModelsScanState, OpenInTargets, PortOverride,
    ProcessManager, Project,
    RepoGroup, Run, RunStatus, ScanAreaState, ScanProgress, SCANNER_VERSION, ScanCache,
    ScanDiff, ScanState, ScanStatus, StartError, Subscription, Warning, WarningSeverity,
};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tokio::sync::mpsc::UnboundedSender;

use crate::auth::{
    clear_session_cookie, client_authenticated, cookie_value, hash_password, is_loopback,
    login_redirect_location, path_is_public, set_session_cookie, verify_password, AuthState,
    AuthStatus, LoginBody,
};
use crate::instance;
use crate::lan;
use crate::shutdown::Shutdown;
use crate::ui;
use crate::update::{is_dev_build, UpdateService, VersionInfo};

#[derive(Clone)]
struct Inventory {
    groups: Vec<RepoGroup>,
    projects: Vec<Project>,
    scan: ScanStatus,
    warnings: Vec<Warning>,
}

#[derive(Default)]
struct NotifySeen {
    failed_runs: std::collections::HashSet<String>,
    unhealthy: std::collections::HashSet<String>,
}

struct AppState {
    config_path: PathBuf,
    cache_path: PathBuf,
    manager: Arc<ProcessManager>,
    inventory: StdMutex<Inventory>,
    scanning: AtomicBool,
    update: UpdateService,
    shutdown: Shutdown,
    port: u16,
    /// True when this process bound private LAN addresses (plus loopback).
    /// Bind changes need a restart.
    lan_bound: bool,
    /// Bound addresses accepted as Host/Origin (loopback + private LAN).
    allowed_ips: Vec<IpAddr>,
    auth: Arc<AuthState>,
    metrics: MetricsHub,
    startup_autostart: AtomicBool,
    app_autostart: StdMutex<AppAutostartReport>,
    autostart_warnings: StdMutex<Vec<Warning>>,
    /// Present-but-corrupt local data files (config, caches, sessions, run
    /// registry). Merged into the dashboard warnings on every live refresh.
    data_warnings: StdMutex<Vec<Warning>>,
    models: Arc<StdMutex<ModelsInventory>>,
    models_scanning: AtomicBool,
    models_cache_path: PathBuf,
    compose: Arc<StdMutex<Vec<ComposeProject>>>,
    notify_seen: StdMutex<NotifySeen>,
    /// Latest scan-progress snapshot (also mirrored into `inventory.scan.progress`).
    scan_progress: Arc<StdMutex<Option<ScanProgress>>>,
    scan_progress_tx: broadcast::Sender<ScanProgress>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectsResponse {
    groups: Vec<RepoGroup>,
    projects: Vec<Project>,
    warnings: Vec<Warning>,
    scan: ScanStatus,
    app_autostart: AppAutostartReport,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    compose: Vec<ComposeProject>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConfigResponse {
    #[serde(flatten)]
    config: Config,
    default_patterns: Vec<DefaultPattern>,
    bridge_status: BridgeStatus,
    ahk_status: AhkStatus,
    autostart: AutostartStatus,
    /// True when a LAN password hash is stored (hash itself is never sent).
    lan_password_set: bool,
    /// Private IPv4 dashboard URLs for this machine.
    lan_urls: Vec<String>,
    /// Whether this process is currently bound to private LAN addresses.
    lan_bound: bool,
    /// True when saved LAN preference differs from the live bind — restart Orbitry.
    lan_restart_required: bool,
}

#[derive(Serialize)]
struct DefaultPattern {
    kind: orbitry_core::ScriptKind,
    pattern: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunsResponse {
    runs: Vec<Run>,
    warnings: Vec<Warning>,
    app_autostart: AppAutostartReport,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunRequest {
    part_id: String,
    script: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StopRequest {
    /// Preferred: stop this exact run id (same path Stop all uses per id).
    #[serde(default)]
    run_id: Option<String>,
    /// Fallback: find a running run by part + script (matches Stop all discovery).
    #[serde(default)]
    part_id: Option<String>,
    #[serde(default)]
    script: Option<String>,
}

pub fn run_blocking(
    config_path: PathBuf,
    port: u16,
    shutdown: Shutdown,
    update: UpdateService,
    ready: UnboundedSender<Result<u16, String>>,
) {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            let _ = ready.send(Err(format!("tokio runtime: {err}")));
            return;
        }
    };
    runtime.block_on(async move {
        if let Err(err) = serve(config_path, port, shutdown, update, ready).await {
            eprintln!("orbitry: {err}");
        }
    });
}

async fn serve(
    config_path: PathBuf,
    port: u16,
    shutdown: Shutdown,
    update: UpdateService,
    ready: UnboundedSender<Result<u16, String>>,
) -> Result<(), String> {
    let manager = ProcessManager::new();
    // Missing config = defaults, silently (first run). Present-but-corrupt
    // config: log it, keep the file untouched, and seed the dashboard
    // warning below; in-memory defaults only run alongside that warning.
    let mut startup_warnings: Vec<Warning> = Vec::new();
    let config = match load_config(&config_path) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("orbitry: config: {err}");
            startup_warnings.push(corrupt_warning(
                "corrupt_config",
                CORRUPT_CONFIG_MESSAGE,
                &err,
            ));
            Config::default()
        }
    };
    manager
        .set_log_limit_mb(config.log_limit_mb)
        .await;
    manager.restore().await;
    if let Some(err) = manager.restore_error().await {
        eprintln!("orbitry: run history: {err}");
        startup_warnings.push(corrupt_warning(
            "corrupt_runs",
            "Run history could not be loaded; it was left unchanged.",
            &err,
        ));
    }
    let metrics = MetricsHub::start(manager.pid_index().clone());
    manager
        .set_port_overrides(config.port_overrides.clone())
        .await;
    let cache_path = scan_cache_path();
    let models_cache_path = models_cache_path();
    let inventory = match load_scan_cache(&cache_path, &config) {
        Ok(Some(cache)) => Inventory {
            groups: cache.groups,
            projects: Vec::new(),
            scan: ScanStatus::from_cache(cache.scanned_at),
            warnings: startup_warnings.clone(),
        },
        Ok(None) => Inventory {
            groups: Vec::new(),
            projects: Vec::new(),
            scan: ScanStatus::empty_scanning(),
            warnings: startup_warnings.clone(),
        },
        Err(err) => {
            eprintln!("orbitry: scan cache: {err}");
            startup_warnings.push(corrupt_warning(
                "corrupt_scan_cache",
                "Scan cache could not be loaded. A fresh scan will rebuild it.",
                &err,
            ));
            Inventory {
                groups: Vec::new(),
                projects: Vec::new(),
                scan: ScanStatus::empty_scanning(),
                warnings: startup_warnings.clone(),
            }
        }
    };
    // Bind loopback always; when LAN access is enabled, also bind each
    // private (RFC1918) interface address. Never bind 0.0.0.0: public
    // interfaces stay unbound, and LAN access with no private interface
    // falls back to loopback only with a clear log line.
    let lan_pref = config.lan_bind_enabled();
    let private_addrs = if lan_pref {
        lan::private_ipv4_addrs()
    } else {
        Vec::new()
    };
    if lan_pref && private_addrs.is_empty() {
        eprintln!(
            "orbitry: LAN access is enabled but no private IPv4 interface address was found; \
             refusing to bind non-private interfaces - listening on loopback only"
        );
    }
    let mut listeners: Vec<(Ipv4Addr, tokio::net::TcpListener)> = Vec::new();
    let loopback_addr = SocketAddr::from(([127, 0, 0, 1], port));
    match tokio::net::TcpListener::bind(loopback_addr).await {
        Ok(listener) => listeners.push((Ipv4Addr::LOCALHOST, listener)),
        Err(err) => {
            let message = if err.kind() == std::io::ErrorKind::AddrInUse {
                "already-bound".to_string()
            } else {
                format!("bind {loopback_addr}: {err}")
            };
            let _ = ready.send(Err(message));
            return Err(format!("bind {loopback_addr}: {err}"));
        }
    }
    for ip in &private_addrs {
        let addr = SocketAddr::from((*ip, port));
        match tokio::net::TcpListener::bind(addr).await {
            Ok(listener) => listeners.push((*ip, listener)),
            Err(err) => {
                eprintln!("orbitry: LAN bind {addr} failed: {err} (skipping this address)");
            }
        }
    }
    let lan_bound = listeners.len() > 1;
    let mut allowed_ips: Vec<IpAddr> = listeners
        .iter()
        .map(|(ip, _)| IpAddr::V4(*ip))
        .collect();
    allowed_ips.push(IpAddr::V6(std::net::Ipv6Addr::LOCALHOST));
    let auth = Arc::new(AuthState::new(&config_path));
    let models_inventory = match load_models_cache(&models_cache_path, &config) {
        Ok(Some(inventory)) => inventory,
        Ok(None) => empty_models_inventory(),
        Err(err) => {
            eprintln!("orbitry: models cache: {err}");
            startup_warnings.push(corrupt_warning(
                "corrupt_models_cache",
                "Models cache could not be loaded. A fresh scan will rebuild it.",
                &err,
            ));
            empty_models_inventory()
        }
    };
    if let Some(err) = auth.load_error() {
        eprintln!("orbitry: sessions: {err}");
        startup_warnings.push(corrupt_warning(
            "corrupt_sessions",
            "Saved sign-in sessions could not be loaded; you may need to sign in again.",
            err,
        ));
    }
    let (scan_progress_tx, _) = broadcast::channel(64);
    let state = Arc::new(AppState {
        config_path,
        cache_path,
        manager: Arc::clone(&manager),
        inventory: StdMutex::new(inventory),
        scanning: AtomicBool::new(false),
        update: update.clone(),
        shutdown: shutdown.clone(),
        port,
        lan_bound,
        allowed_ips,
        auth,
        metrics,
        startup_autostart: AtomicBool::new(true),
        app_autostart: StdMutex::new(AppAutostartReport::default()),
        autostart_warnings: StdMutex::new(Vec::new()),
        data_warnings: StdMutex::new(startup_warnings),
        models: Arc::new(StdMutex::new(models_inventory)),
        models_scanning: AtomicBool::new(false),
        models_cache_path,
        compose: Arc::new(StdMutex::new(Vec::new())),
        notify_seen: StdMutex::new(NotifySeen::default()),
        scan_progress: Arc::new(StdMutex::new(None)),
        scan_progress_tx,
    });

    let router = Router::new()
        .route("/api/projects", get(get_projects))
        .route("/api/scan", post(post_scan))
        .route("/api/config", get(get_config).put(put_config))
        .route("/api/run", post(post_run))
        .route("/api/install", post(post_install))
        .route("/api/stop", post(post_stop))
        .route("/api/stop-all", post(post_stop_all))
        .route("/api/runs", get(get_runs))
        .route("/api/runs/{id}/logs", get(logs_ws))
        .route("/api/scan/events", get(scan_progress_ws))
        .route("/api/pick-folder", post(post_pick_folder))
        .route("/api/open", post(post_open))
        .route("/api/version", get(get_version))
        .route("/api/update/check", post(post_update_check))
        .route("/api/update/status", get(get_update_status))
        .route("/api/update", post(post_update))
        .route("/api/tools", get(get_tools))
        .route("/api/metrics", get(get_metrics))
        .route("/api/models", get(get_models).post(post_models_scan))
        .route("/api/docker", get(get_docker).post(post_docker))
        .route("/api/docker/logs", get(get_docker_logs))
        .route("/api/auth/login", post(post_auth_login))
        .route("/api/auth/logout", post(post_auth_logout))
        .route("/api/auth/status", get(get_auth_status))
        .fallback(ui::serve_ui)
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(&state),
            auth_middleware,
        ))
        .with_state(state.clone());

    if let Err(err) = instance::write(port) {
        let _ = ready.send(Err(err.clone()));
        return Err(err);
    }
    let _ = ready.send(Ok(port));
    println!("Orbitry is running at {}", instance::dashboard_url(port));
    for (ip, _) in listeners.iter().filter(|(ip, _)| !ip.is_loopback()) {
        println!("Orbitry LAN: http://{ip}:{port}");
    }
    start_scan(Arc::clone(&state));
    start_models_scan(Arc::clone(&state));
    spawn_compose_refresher(Arc::clone(&state));
    spawn_update_checker(Arc::clone(&state));
    spawn_live_refresh(Arc::clone(&state));

    // One shutdown trigger for every bound listener; the cleanup (stop apps
    // or leave them for an update, clear the instance file) runs exactly once.
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let trigger_flag = shutdown.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = trigger_flag.wait() => {}
            _ = os_shutdown_signal() => {
                trigger_flag.request_quit();
            }
        }
        let _ = shutdown_tx.send(true);
    });
    let cleanup_done = Arc::new(AtomicBool::new(false));
    let mut server_handles = Vec::new();
    for (_ip, listener) in listeners {
        let mut shutdown_rx = shutdown_rx.clone();
        let cleanup_done = Arc::clone(&cleanup_done);
        let shutdown_flag = shutdown.clone();
        let shutdown_manager = Arc::clone(&manager);
        let service = router
            .clone()
            .into_make_service_with_connect_info::<SocketAddr>();
        server_handles.push(tokio::spawn(async move {
            axum::serve(listener, service)
                .with_graceful_shutdown(async move {
                    loop {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                        if shutdown_rx.changed().await.is_err() {
                            break;
                        }
                    }
                    if !cleanup_done.swap(true, Ordering::SeqCst) {
                        if shutdown_flag.stops_apps() {
                            eprintln!("orbitry: shutting down, stopping child processes");
                            shutdown_manager.stop_all().await;
                        } else {
                            eprintln!(
                                "orbitry: restarting for update, leaving managed apps running"
                            );
                        }
                        instance::clear();
                    }
                })
                .await
        }));
    }
    let mut first_err: Option<String> = None;
    for handle in server_handles {
        match handle.await {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                if first_err.is_none() {
                    first_err = Some(format!("server: {err}"));
                }
            }
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(format!("server task: {err}"));
                }
            }
        }
    }
    match first_err {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

async fn os_shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(windows)]
    {
        let mut close = tokio::signal::windows::ctrl_close().ok();
        let mut shutdown = tokio::signal::windows::ctrl_shutdown().ok();
        tokio::select! {
            _ = ctrl_c => {}
            _ = async {
                if let Some(signal) = close.as_mut() {
                    signal.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
            _ = async {
                if let Some(signal) = shutdown.as_mut() {
                    signal.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(windows))]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = ctrl_c => {}
            _ = async {
                if let Some(signal) = terminate.as_mut() {
                    signal.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
}

async fn get_projects(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ProjectsResponse>, (StatusCode, String)> {
    Ok(Json(snapshot_response(&state).await))
}

async fn post_scan(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ProjectsResponse>, (StatusCode, String)> {
    start_scan(Arc::clone(&state));
    Ok(Json(snapshot_response(&state).await))
}

async fn get_config(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ConfigResponse>, (StatusCode, String)> {
    let config = load_config_checked(&state).map_err(internal_core)?;
    Ok(Json(config_response(&state, config)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfigBody {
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

async fn put_config(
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
    if roots_or_patterns_changed || bridge_changed || ahk_changed {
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

async fn post_run(
    State(state): State<Arc<AppState>>,
    Json(body): Json<RunRequest>,
) -> Result<Json<Run>, (StatusCode, String)> {
    let groups = {
        let inventory = state
            .inventory
            .lock()
            .map_err(|_| internal("inventory lock"))?;
        if inventory.scan.state != ScanState::Fresh {
            return Err((
                StatusCode::CONFLICT,
                "Verifying… waiting for rescan".into(),
            ));
        }
        inventory.groups.clone()
    };
    let part = groups
        .iter()
        .flat_map(|group| group.parts.iter())
        .find(|item| item.id == body.part_id || item.path == body.part_id)
        .ok_or((StatusCode::NOT_FOUND, "part not found".into()))?;
    let script = part
        .scripts
        .iter()
        .find(|script| script.name == body.script)
        .ok_or((
            StatusCode::NOT_FOUND,
            format!("script '{}' not found on this part", body.script),
        ))?;
    match state
        .manager
        .start(
            part.id.clone(),
            part.name.clone(),
            part.path.clone(),
            body.script.clone(),
            script.cwd.clone(),
            script.source,
            Some(script.command.clone()),
        )
        .await
    {
        Ok(run) => Ok(Json(run)),
        Err(StartError::AlreadyRunning) => Err((
            StatusCode::CONFLICT,
            "This script is already running.".into(),
        )),
        Err(StartError::Message(err)) => Err(internal(err)),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallRequest {
    part_id: String,
}

async fn post_install(
    State(state): State<Arc<AppState>>,
    Json(body): Json<InstallRequest>,
) -> Result<Json<Run>, (StatusCode, String)> {
    let groups = {
        let inventory = state
            .inventory
            .lock()
            .map_err(|_| internal("inventory lock"))?;
        if inventory.scan.state != ScanState::Fresh {
            return Err((
                StatusCode::CONFLICT,
                "Verifying… waiting for rescan".into(),
            ));
        }
        inventory.groups.clone()
    };
    let part = groups
        .iter()
        .flat_map(|group| group.parts.iter())
        .find(|item| item.id == body.part_id || item.path == body.part_id)
        .ok_or((StatusCode::NOT_FOUND, "part not found".into()))?;
    match state
        .manager
        .start_install(part.id.clone(), part.name.clone(), part.path.clone())
        .await
    {
        Ok(run) => Ok(Json(run)),
        Err(StartError::AlreadyRunning) => Err((
            StatusCode::CONFLICT,
            "Dependencies are already being installed.".into(),
        )),
        Err(StartError::Message(err)) => Err(internal(err)),
    }
}

async fn post_stop(
    State(state): State<Arc<AppState>>,
    Json(body): Json<StopRequest>,
) -> Result<Json<Run>, (StatusCode, String)> {
    let run_id = if let Some(id) = body.run_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        id.to_string()
    } else {
        let part_id = body
            .part_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or((StatusCode::BAD_REQUEST, "runId or partId required".into()))?;
        let script = body
            .script
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or((StatusCode::BAD_REQUEST, "script required when stopping by partId".into()))?;
        // Same discovery model as stop_all: ask the manager for the live run.
        state
            .manager
            .running_id_for(part_id, script)
            .await
            .ok_or((StatusCode::NOT_FOUND, "run not found".into()))?
    };
    match state.manager.stop(&run_id).await {
        Ok(run) => Ok(Json(run)),
        Err(err) if err.to_string() == "run not found" => {
            Err((StatusCode::NOT_FOUND, "run not found".into()))
        }
        Err(err) => Err(internal(err)),
    }
}

async fn post_stop_all(State(state): State<Arc<AppState>>) -> Json<RunsResponse> {
    state.manager.stop_all().await;
    let runs = state.manager.list().await;
    let (runs, warnings) = annotate_runs(&state, runs).await;
    Json(RunsResponse {
        runs,
        warnings,
        app_autostart: app_autostart_report(&state),
    })
}

async fn get_runs(State(state): State<Arc<AppState>>) -> Json<RunsResponse> {
    cached_runs_response(&state).await
}

async fn logs_ws(
    ws: WebSocketUpgrade,
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.manager.subscribe(&id).await {
        Some(sub) => ws.on_upgrade(move |socket| handle_logs(socket, sub)),
        None => (StatusCode::NOT_FOUND, "run not found").into_response(),
    }
}

async fn handle_logs(mut socket: WebSocket, sub: Subscription) {
    let replay = serde_json::json!({
        "type": "replay",
        "run": sub.run,
        "lines": sub.lines,
    });
    if socket
        .send(Message::Text(replay.to_string().into()))
        .await
        .is_err()
    {
        return;
    }

    let mut rx = sub.rx;
    loop {
        tokio::select! {
            event = rx.recv() => {
                match event {
                    Ok(event) => {
                        let Ok(payload) = serde_json::to_string(&event) else { continue };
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

/// Store the latest snapshot, mirror it into the polled `scan.progress`
/// field, and broadcast it. Called from the blocking scan thread.
fn publish_scan_progress(state: &AppState, progress: &ScanProgress) {
    if let Ok(mut slot) = state.scan_progress.lock() {
        *slot = Some(progress.clone());
    }
    if let Ok(mut inventory) = state.inventory.lock() {
        inventory.scan.progress = Some(progress.clone());
    }
    let _ = state.scan_progress_tx.send(progress.clone());
}

fn latest_scan_progress(state: &AppState) -> Option<ScanProgress> {
    state
        .scan_progress
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
}

/// Whole-scan abort: mark the running areas (all three run interleaved per
/// catalog) as error, or `applications` when still in the catalogs phase.
/// A completed snapshot is left untouched.
fn emit_scan_progress_error(state: &AppState, message: String) {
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

fn scan_progress_payload(progress: &ScanProgress) -> String {
    let mut value = serde_json::to_value(progress).unwrap_or(serde_json::Value::Null);
    if let Some(object) = value.as_object_mut() {
        object.insert("type".to_string(), serde_json::json!("scanProgress"));
    }
    value.to_string()
}

async fn scan_progress_ws(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    let rx = state.scan_progress_tx.subscribe();
    let latest = latest_scan_progress(&state);
    ws.on_upgrade(move |socket| handle_scan_progress(socket, rx, latest))
}

async fn handle_scan_progress(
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

async fn annotate_runs(state: &AppState, mut runs: Vec<Run>) -> (Vec<Run>, Vec<Warning>) {
    let groups = state
        .inventory
        .lock()
        .map(|inventory| inventory.groups.clone())
        .unwrap_or_default();
    let warnings = collect_warnings(&groups, &runs).await;
    let warnings = merged_warnings(state, warnings);
    attach_run_warnings(&mut runs, &warnings);
    (runs, warnings)
}

async fn collect_warnings(groups: &[RepoGroup], runs: &[Run]) -> Vec<Warning> {
    let snapshot = tokio::task::spawn_blocking(ListeningSnapshot::collect)
        .await
        .unwrap_or_default();
    evaluate_warnings(groups, runs, &snapshot.listeners)
}

#[derive(Serialize)]
struct PickFolderResponse {
    path: String,
}

#[derive(Deserialize)]
struct OpenRequest {
    kind: String,
    path: String,
}

async fn post_pick_folder() -> Result<impl IntoResponse, (StatusCode, String)> {
    let picked = tokio::task::spawn_blocking(crate::open::pick_folder)
        .await
        .map_err(|err| internal(format!("folder dialog: {err}")))?
        .map_err(internal)?;
    match picked {
        Some(path) => Ok(Json(PickFolderResponse {
            path: path.to_string_lossy().to_string(),
        })
        .into_response()),
        None => Ok(StatusCode::NO_CONTENT.into_response()),
    }
}

async fn post_open(
    State(state): State<Arc<AppState>>,
    Json(body): Json<OpenRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    // Kind check first (no state change), then the path allowlist: only
    // canonical configured roots and scanned project directories may be
    // opened; anything else is a 403 before any process is spawned.
    match body.kind.as_str() {
        "terminal" | "vscode" | "cursor" | "explorer" => {}
        other => {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("unknown open kind: {other}"),
            ))
        }
    }
    let requested = PathBuf::from(body.path.trim());
    let canonical_path = std::fs::canonicalize(&requested).map_err(|_| {
        (
            StatusCode::NOT_FOUND,
            "folder not found".to_string(),
        )
    })?;
    if !canonical_path.is_dir() {
        return Err((
            StatusCode::NOT_FOUND,
            "folder not found".to_string(),
        ));
    }
    let mut allowed: Vec<PathBuf> = Vec::new();
    if let Ok(config) = load_config_checked(&state) {
        for root in &config.roots {
            if let Ok(canonical_root) = std::fs::canonicalize(root) {
                allowed.push(canonical_root);
            }
        }
    }
    if let Ok(inventory) = state.inventory.lock() {
        for project in &inventory.projects {
            if let Ok(canonical_project) = std::fs::canonicalize(&project.path) {
                allowed.push(canonical_project);
            }
        }
        for group in &inventory.groups {
            if let Ok(canonical_group) = std::fs::canonicalize(&group.path) {
                allowed.push(canonical_group);
            }
            for part in &group.parts {
                if let Ok(canonical_part) = std::fs::canonicalize(&part.path) {
                    allowed.push(canonical_part);
                }
            }
        }
    }
    if !allowed.iter().any(|base| canonical_path.starts_with(base)) {
        return Err((
            StatusCode::FORBIDDEN,
            "path is outside the configured roots and scanned projects".to_string(),
        ));
    }
    let kind = body.kind.clone();
    let result = tokio::task::spawn_blocking(move || match kind.as_str() {
        "terminal" => crate::open::open_in_terminal(&canonical_path),
        "vscode" => crate::open::open_in_vscode(&canonical_path),
        "cursor" => crate::open::open_in_cursor(&canonical_path),
        "explorer" => crate::open::open_in_explorer(&canonical_path),
        other => Err(format!("unknown open kind: {other}")),
    })
    .await
    .map_err(|err| internal(format!("open: {err}")))?;
    match result {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(err) if err.starts_with("folder not found") => {
            Err((StatusCode::NOT_FOUND, "folder not found".to_string()))
        }
        Err(err) if err.starts_with("unknown open kind") => Err((StatusCode::BAD_REQUEST, err)),
        Err(err) => {
            eprintln!("orbitry: open failed: {err}");
            Err((StatusCode::BAD_REQUEST, strip_absolute_paths(&err)))
        }
    }
}

fn start_scan(state: Arc<AppState>) {
    if state.scanning.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Ok(mut inventory) = state.inventory.lock() {
        inventory.scan.state = ScanState::Scanning;
        inventory.scan.started_at = Some(now_ms());
        inventory.scan.stale = !inventory.groups.is_empty();
        inventory.scan.diff = None;
        inventory.scan.error = None;
        inventory.scan.progress = Some(ScanProgress::initial());
    }
    if let Ok(mut slot) = state.scan_progress.lock() {
        *slot = Some(ScanProgress::initial());
    }
    let _ = state
        .scan_progress_tx
        .send(ScanProgress::initial());
    tokio::spawn(async move {
        let result = run_scan(Arc::clone(&state)).await;
        state.scanning.store(false, Ordering::SeqCst);
        refresh_live_state(&state).await;
        maybe_send_notifications(&state).await;
        if result.is_ok() {
            refresh_compose_state(&state).await;
            prune_autostart_after_scan(&state);
            maybe_run_app_autostart(&state).await;
        }
        if let Err(err) = result {
            if let Ok(mut inventory) = state.inventory.lock() {
                inventory.scan.error = Some(err.client_message());
                inventory.scan.stale = !inventory.groups.is_empty();
                inventory.scan.state = if inventory.groups.is_empty() {
                    ScanState::Scanning
                } else {
                    ScanState::Cached
                };
            }
        }
    });
}

async fn run_scan(state: Arc<AppState>) -> CoreResult<()> {
    let result = run_scan_inner(Arc::clone(&state)).await;
    if let Err(err) = &result {
        eprintln!("orbitry: scan failed: {err}");
        emit_scan_progress_error(&state, err.client_message());
    }
    result
}

async fn run_scan_inner(state: Arc<AppState>) -> CoreResult<()> {
    let config = load_config_checked(&state)?;
    state
        .manager
        .set_port_overrides(config.port_overrides.clone())
        .await;
    let cache_path = state.cache_path.clone();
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
    if let Ok(mut inventory) = state.inventory.lock() {
        let diff = if inventory.groups.is_empty() {
            ScanDiff::default()
        } else {
            diff_groups(&inventory.groups, &groups)
        };
        inventory.groups = groups;
        inventory.projects = projects;
        inventory.scan = ScanStatus {
            state: ScanState::Fresh,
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

async fn snapshot_response(state: &AppState) -> ProjectsResponse {
    let app_autostart = app_autostart_report(state);
    match state.inventory.lock() {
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

async fn cached_runs_response(state: &AppState) -> Json<RunsResponse> {
    let mut runs = state.manager.list_cached().await;
    let warnings = merged_warnings(
        state,
        state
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

fn apply_overrides_to_inventory(state: &AppState, overrides: &[PortOverride]) {
    let Ok(mut inventory) = state.inventory.lock() else {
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

fn spawn_live_refresh(state: Arc<AppState>) {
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

async fn refresh_live_state(state: &AppState) {
    state.manager.refresh_live().await;
    let groups = state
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
    if let Ok(mut inventory) = state.inventory.lock() {
        inventory.warnings = warnings;
    }
    maybe_send_notifications(state).await;
}

fn app_autostart_report(state: &AppState) -> AppAutostartReport {
    state
        .app_autostart
        .lock()
        .map(|report| report.clone())
        .unwrap_or_default()
}

fn prune_autostart_after_scan(state: &AppState) {
    let groups = match state.inventory.lock() {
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

fn validate_autostart_apps(state: &AppState, config: &mut Config) -> Result<(), String> {
    let groups = state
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

async fn maybe_run_app_autostart(state: &AppState) {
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
    let (fresh, groups) = match state.inventory.lock() {
        Ok(inventory) => (
            inventory.scan.state == ScanState::Fresh,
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

fn config_response(state: &AppState, mut config: Config) -> ConfigResponse {
    let lan_password_set = config.lan_password_set();
    let lan_restart_required = config.lan_bind_enabled() != state.lan_bound;
    // Never send the hash to the client.
    config.lan_password_hash.clear();
    ConfigResponse {
        bridge_status: bridge_status(&config),
        ahk_status: ahk_status(&config),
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

async fn auth_middleware(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    // Host/Origin allowlist first (also for loopback peers): only loopback,
    // localhost, and bound private addresses pass; anything else is a 403
    // with no state change. Covers HTTP and WebSocket upgrades alike.
    if !lan::host_header_allowed(req.headers(), state.port, &state.allowed_ips) {
        return (StatusCode::FORBIDDEN, "Forbidden host.").into_response();
    }
    if !lan::origin_header_allowed(req.headers(), state.port, &state.allowed_ips) {
        return (StatusCode::FORBIDDEN, "Forbidden origin.").into_response();
    }
    if is_loopback(&addr) {
        return next.run(req).await;
    }
    let path = req.uri().path().to_string();
    if path_is_public(&path) {
        return next.run(req).await;
    }
    if client_authenticated(&state.auth, req.headers()) {
        return next.run(req).await;
    }
    if path.starts_with("/api/") {
        return (StatusCode::UNAUTHORIZED, "Authentication required.").into_response();
    }
    (
        StatusCode::TEMPORARY_REDIRECT,
        [(LOCATION, login_redirect_location(&path))],
        Body::empty(),
    )
        .into_response()
}

async fn get_auth_status(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
) -> Json<AuthStatus> {
    let loopback = is_loopback(&addr);
    let authenticated = loopback || client_authenticated(&state.auth, &headers);
    Json(AuthStatus {
        authenticated,
        loopback,
        lan_required: !loopback,
    })
}

async fn post_auth_login(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(body): Json<LoginBody>,
) -> Result<Response, (StatusCode, String)> {
    let ip = addr.ip().to_string();
    state.auth.begin_login_attempt(&ip).map_err(|err| (StatusCode::TOO_MANY_REQUESTS, err))?;
    let config = load_config_checked(&state).map_err(internal_core)?;
    if !config.lan_password_set() {
        return Err((
            StatusCode::BAD_REQUEST,
            "LAN password is not configured.".into(),
        ));
    }
    if !verify_password(&body.password, &config.lan_password_hash) {
        return Err((StatusCode::UNAUTHORIZED, "Incorrect password.".into()));
    }
    state.auth.clear_failures(&ip);
    let token = state.auth.create_session().map_err(internal)?;
    let mut response = Json(serde_json::json!({ "ok": true })).into_response();
    response.headers_mut().insert(SET_COOKIE, set_session_cookie(&token));
    Ok(response)
}

async fn post_auth_logout(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> Response {
    if let Some(token) = cookie_value(&headers) {
        state.auth.revoke_session(&token);
    }
    let mut response = Json(serde_json::json!({ "ok": true })).into_response();
    response
        .headers_mut()
        .insert(SET_COOKIE, clear_session_cookie());
    response
}


fn spawn_update_checker(state: Arc<AppState>) {
    if is_dev_build() {
        return;
    }
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(45)).await;
        loop {
            let auto = match load_config_checked(&state) {
                Ok(config) => config.auto_check_updates,
                Err(_) => true,
            };
            if auto {
                if let Err(err) = state.update.check().await {
                    eprintln!("orbitry: update check: {err}");
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(6 * 60 * 60)).await;
        }
    });
}

fn version_payload(state: &AppState, auto_check: bool) -> VersionInfo {
    state.update.snapshot(auto_check)
}

async fn auto_check_flag(state: &AppState) -> bool {
    match load_config_checked(state) {
        Ok(config) => config.auto_check_updates,
        Err(_) => true,
    }
}

async fn get_version(
    State(state): State<Arc<AppState>>,
) -> Result<Json<VersionInfo>, (StatusCode, String)> {
    let auto_check = auto_check_flag(&state).await;
    Ok(Json(version_payload(&state, auto_check)))
}

async fn get_update_status(
    State(state): State<Arc<AppState>>,
) -> Result<Json<VersionInfo>, (StatusCode, String)> {
    get_version(State(state)).await
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolsInfo {
    vscode_installed: bool,
    /// Present from 0.11.0. Older servers omit it; the UI treats missing as unknown/absent.
    #[serde(default)]
    cursor_installed: bool,
}

async fn get_metrics(State(state): State<Arc<AppState>>) -> Json<MetricsSnapshot> {
    Json(state.metrics.snapshot())
}

fn models_snapshot(state: &AppState) -> ModelsInventory {
    state
        .models
        .lock()
        .map(|inventory| inventory.clone())
        .unwrap_or_else(|_| empty_models_inventory())
}

async fn get_models(State(state): State<Arc<AppState>>) -> Json<ModelsInventory> {
    Json(models_snapshot(&state))
}

async fn post_models_scan(State(state): State<Arc<AppState>>) -> Json<ModelsInventory> {
    start_models_scan(state.clone());
    Json(models_snapshot(&state))
}

fn start_models_scan(state: Arc<AppState>) {
    if state.models_scanning.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Ok(mut inventory) = state.models.lock() {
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
            .inventory
            .lock()
            .map(|inventory| inventory.groups.clone())
            .unwrap_or_default();
        let cache_path = state.models_cache_path.clone();
        let models = Arc::clone(&state.models);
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
                if let Ok(mut slot) = state.models.lock() {
                    *slot = inventory;
                }
            }
            Err(err) => {
                if let Ok(mut inventory) = state.models.lock() {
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
        state.models_scanning.store(false, Ordering::SeqCst);
    });
}


async fn get_tools() -> Json<ToolsInfo> {
    Json(ToolsInfo {
        vscode_installed: crate::open::vscode_installed(),
        cursor_installed: crate::open::cursor_installed(),
    })
}

async fn post_update_check(
    State(state): State<Arc<AppState>>,
) -> Result<Json<VersionInfo>, (StatusCode, String)> {
    let auto_check = auto_check_flag(&state).await;
    if is_dev_build() {
        return Ok(Json(version_payload(&state, auto_check)));
    }
    match state.update.check().await {
        Ok(info) => {
            let mut info = info;
            info.auto_check = auto_check;
            Ok(Json(info))
        }
        Err(err) => {
            eprintln!("orbitry: update check failed: {err}");
            Err((StatusCode::BAD_GATEWAY, strip_absolute_paths(&err)))
        }
    }
}

#[derive(Deserialize)]
struct UpdateRequest {
    #[serde(default)]
    confirm: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateResponse {
    started: bool,
    needs_confirm: bool,
    running: usize,
    #[serde(flatten)]
    version: VersionInfo,
}

async fn running_count(state: &AppState) -> usize {
    state
        .manager
        .list_cached()
        .await
        .iter()
        .filter(|run| run.status == RunStatus::Running)
        .count()
}

async fn post_update(
    State(state): State<Arc<AppState>>,
    body: Option<Json<UpdateRequest>>,
) -> Result<Json<UpdateResponse>, (StatusCode, String)> {
    let auto_check = auto_check_flag(&state).await;
    let version = version_payload(&state, auto_check);
    if is_dev_build() {
        return Err((
            StatusCode::BAD_REQUEST,
            "Updates are disabled in development builds.".into(),
        ));
    }
    let confirm = body.map(|Json(body)| body.confirm).unwrap_or(false);
    let running = running_count(&state).await;
    if running > 0 && !confirm {
        return Ok(Json(UpdateResponse {
            started: false,
            needs_confirm: true,
            running,
            version,
        }));
    }
    let update = state.update.clone();
    let shutdown = state.shutdown.clone();
    let port = state.port;
    tokio::spawn(async move {
        if let Err(err) = update.install(shutdown, port).await {
            eprintln!("orbitry: update failed: {err}");
        }
    });
    Ok(Json(UpdateResponse {
        started: true,
        needs_confirm: false,
        running,
        version,
    }))
}

fn internal<E: std::fmt::Display>(err: E) -> (StatusCode, String) {
    let text = err.to_string();
    eprintln!("orbitry: request failed: {text}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        strip_absolute_paths(&text),
    )
}

/// Like `internal`, but for typed core errors: the path carried by the
/// `Io`/`Parse` variants is dropped structurally (not just scrubbed
/// textually), and the full error is logged server-side.
fn internal_core(err: CoreError) -> (StatusCode, String) {
    eprintln!("orbitry: request failed: {err}");
    (StatusCode::INTERNAL_SERVER_ERROR, err.client_message())
}

const CORRUPT_CONFIG_MESSAGE: &str = "Config file could not be loaded. Orbitry is using \
    default settings in memory; your file was left unchanged.";

/// Build the dashboard warning for a present-but-unreadable data file. The
/// hint carries the typed error's client-safe text (`client_message`):
/// the read/parse failure without the absolute file path, which would
/// otherwise leak through the API. The full error is logged server-side
/// at the load sites.
fn corrupt_warning(code: &str, message: &str, err: &CoreError) -> Warning {
    Warning {
        code: code.to_string(),
        severity: WarningSeverity::Error,
        message: message.to_string(),
        hint: Some(err.client_message()),
        port: None,
        run_id: None,
        part_id: None,
        part_name: None,
        project: None,
    }
}

/// Insert a data warning once (by code + message + hint) and log it the
/// first time. Repeated loads of a still-corrupt file stay quiet.
fn record_data_warning(state: &AppState, warning: Warning) -> bool {
    if let Ok(mut slot) = state.data_warnings.lock() {
        let duplicate = slot.iter().any(|existing| {
            existing.code == warning.code
                && existing.message == warning.message
                && existing.hint == warning.hint
        });
        if duplicate {
            return false;
        }
        eprintln!(
            "orbitry: {}: {} ({})",
            warning.code,
            warning.message,
            warning.hint.as_deref().unwrap_or("")
        );
        slot.push(warning);
        return true;
    }
    false
}

fn clear_data_warning(state: &AppState, code: &str) {
    if let Ok(mut slot) = state.data_warnings.lock() {
        slot.retain(|warning| warning.code != code);
    }
}

/// Load config for a request/background path: a missing file is the `Ok`
/// default (silent, as before); a present-but-corrupt file records the
/// dashboard warning (once) and still errors, so callers surface the
/// failure instead of silently running on defaults. A later successful
/// load clears the warning.
fn load_config_checked(state: &AppState) -> CoreResult<Config> {
    match load_config(&state.config_path) {
        Ok(config) => {
            clear_data_warning(state, "corrupt_config");
            Ok(config)
        }
        Err(err) => {
            if record_data_warning(
                state,
                corrupt_warning("corrupt_config", CORRUPT_CONFIG_MESSAGE, &err),
            ) {
                eprintln!("orbitry: corrupt_config detail: {err}");
            }
            Err(err)
        }
    }
}

/// `base` warnings plus any recorded data-file warnings not already there.
/// Used by the response builders so a corrupt-file warning is visible even
/// before the next live refresh merges it into the inventory.
fn merged_warnings(state: &AppState, mut base: Vec<Warning>) -> Vec<Warning> {
    if let Ok(extra) = state.data_warnings.lock() {
        for warning in extra.iter() {
            push_unique_warning(&mut base, warning);
        }
    }
    base
}

fn push_unique_warning(warnings: &mut Vec<Warning>, warning: &Warning) {
    let already = warnings.iter().any(|existing| {
        existing.code == warning.code
            && existing.port == warning.port
            && existing.part_id == warning.part_id
            && existing.message == warning.message
    });
    if !already {
        warnings.push(warning.clone());
    }
}

fn compose_snapshot(state: &AppState) -> Vec<ComposeProject> {
    state
        .compose
        .lock()
        .map(|items| items.clone())
        .unwrap_or_default()
}

async fn refresh_compose_state(state: &AppState) {
    let groups = state
        .inventory
        .lock()
        .map(|inventory| inventory.groups.clone())
        .unwrap_or_default();
    let mut projects = static_compose_projects(&groups);
    refresh_compose(&mut projects).await;
    if let Ok(mut slot) = state.compose.lock() {
        *slot = projects;
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DockerBody {
    action: ComposeAction,
    project_id: String,
    #[serde(default)]
    service: Option<String>,
}

async fn get_docker(State(state): State<Arc<AppState>>) -> Json<Vec<ComposeProject>> {
    refresh_compose_state(&state).await;
    Json(compose_snapshot(&state))
}

async fn post_docker(
    State(state): State<Arc<AppState>>,
    Json(body): Json<DockerBody>,
) -> Result<Json<Vec<ComposeProject>>, (StatusCode, String)> {
    if let Some(service) = body.service.as_deref() {
        validate_compose_service(service)
            .map_err(|err| (StatusCode::BAD_REQUEST, err.to_string()))?;
    }
    let project = compose_snapshot(&state)
        .into_iter()
        .find(|item| item.project_id == body.project_id)
        .ok_or_else(|| (StatusCode::NOT_FOUND, "compose project not found".into()))?;
    run_compose_action(&project, body.action, body.service.as_deref())
        .await
        .map_err(internal_core)?;
    refresh_compose_state(&state).await;
    Ok(Json(compose_snapshot(&state)))
}

async fn get_docker_logs(
    State(state): State<Arc<AppState>>,
    axum::extract::Query(query): axum::extract::Query<DockerLogQuery>,
) -> Result<Json<DockerLogs>, (StatusCode, String)> {
    if let Some(service) = query.service.as_deref() {
        validate_compose_service(service)
            .map_err(|err| (StatusCode::BAD_REQUEST, err.to_string()))?;
    }
    let project = compose_snapshot(&state)
        .into_iter()
        .find(|item| item.project_id == query.project_id)
        .ok_or_else(|| (StatusCode::NOT_FOUND, "compose project not found".into()))?;
    let text = compose_logs(&project, query.service.as_deref())
        .await
        .map_err(internal_core)?;
    Ok(Json(DockerLogs { text }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DockerLogQuery {
    project_id: String,
    #[serde(default)]
    service: Option<String>,
}

#[derive(Serialize)]
struct DockerLogs {
    text: String,
}

fn project_is_ignored(config: &Config, groups: &[RepoGroup], part_id: &str) -> bool {
    groups
        .iter()
        .find(|group| {
            group
                .parts
                .iter()
                .any(|part| paths_equal(&part.id, part_id))
        })
        .is_some_and(|group| config.ignores_project(&group.id, &group.path, &group.name))
}

async fn maybe_send_notifications(state: &AppState) {
    let config = match load_config_checked(state) {
        Ok(config) => config,
        Err(_) => return,
    };
    if !config.desktop_notifications {
        return;
    }
    let groups = state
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

fn spawn_compose_refresher(state: Arc<AppState>) {
    tokio::spawn(async move {
        // First fill from the cached inventory, then ask Docker if it is present.
        refresh_compose_state(&state).await;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            refresh_compose_state(&state).await;
        }
    });
}
