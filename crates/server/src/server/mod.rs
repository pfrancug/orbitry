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
    plugins_status,
    clamp_log_limit_mb, config_fingerprint, diff_groups,
    evaluate_warnings, export_cache, find_script_by_name, group_projects, load_config, paths_equal,
    empty_models_inventory, load_models_cache, load_scan_cache, models_cache_path, now_ms,
    prune_autostart_apps, refresh_compose, resolve_autostart_entries, run_app_autostart,
    run_compose_action, compose_logs, save_config, save_models_cache, save_scan_cache,
    scan_cache_path, scan_models_with_sink, scan_with_progress, set_autostart_enabled,
    static_compose_projects, validate_compose_service,
    AhkStatus, AppAutostartReport, AutostartApp, AutostartEntryResolution, AutostartStatus,
    PluginStatus,
    BridgeStatus, ComposeAction, ComposeProject, Config, ConfigBridgeMode,
    CoreError, CoreResult, ListeningSnapshot, strip_absolute_paths,
    MetricsHub, MetricsSnapshot, ModelsInventory, ModelsScanState, OpenInTargets, PortOverride,
    ProcessManager, Project,
    RepoGroup, Run, RunStatus, ScanAreaState, ScanProgress, SCANNER_VERSION, ScanCache,
    ScanDiff, ScanStatus, ScriptSource, StartError, Subscription, Warning, WarningSeverity,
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

mod state;
mod types;
mod scan;
mod routes_config;
mod runs;
mod routes_open;
mod routes_auth;
mod routes_update;
mod routes_models;
mod routes_docker;

pub(crate) use state::*;
pub(crate) use types::*;
pub(crate) use scan::*;
pub(crate) use routes_config::*;
pub(crate) use runs::*;
pub(crate) use routes_open::*;
pub(crate) use routes_auth::*;
pub(crate) use routes_update::*;
pub(crate) use routes_models::*;
pub(crate) use routes_docker::*;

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
        // Friendly message only: the load error can carry raw Serde parse
        // detail, which stays in the log above and must not reach the UI.
        startup_warnings.push(corrupt_warning_friendly(
            "corrupt_sessions",
            "Saved sign-in sessions could not be loaded; you may need to sign in again.",
        ));
    }
    let (scan_progress_tx, _) = broadcast::channel(64);
    let state = Arc::new(AppState {
        config_path,
        manager: Arc::clone(&manager),
        scan: ScanState {
            cache_path,
            inventory: StdMutex::new(inventory),
            scanning: AtomicBool::new(false),
            scan_progress: Arc::new(StdMutex::new(None)),
            scan_progress_tx,
        },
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
        models: ModelsState {
            inventory: Arc::new(StdMutex::new(models_inventory)),
            scanning: AtomicBool::new(false),
            cache_path: models_cache_path,
        },
        compose: ComposeState {
            projects: Arc::new(StdMutex::new(Vec::new())),
        },
        notify_seen: StdMutex::new(NotifySeen::default()),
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
    let mut warning = corrupt_warning_friendly(code, message);
    warning.hint = Some(err.client_message());
    warning
}

/// Build the dashboard warning for a present-but-unreadable data file
/// without any error-detail hint. Used where the underlying error can
/// carry raw parse detail that must stay in the server log only.
fn corrupt_warning_friendly(code: &str, message: &str) -> Warning {
    Warning {
        code: code.to_string(),
        severity: WarningSeverity::Error,
        message: message.to_string(),
        hint: None,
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
