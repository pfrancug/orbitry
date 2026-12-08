use super::*;

pub(crate) fn spawn_update_checker(state: Arc<AppState>) {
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

pub(crate) fn version_payload(state: &AppState, auto_check: bool) -> VersionInfo {
    state.update.snapshot(auto_check)
}

pub(crate) async fn auto_check_flag(state: &AppState) -> bool {
    match load_config_checked(state) {
        Ok(config) => config.auto_check_updates,
        Err(_) => true,
    }
}

pub(crate) async fn get_version(
    State(state): State<Arc<AppState>>,
) -> Result<Json<VersionInfo>, (StatusCode, String)> {
    let auto_check = auto_check_flag(&state).await;
    Ok(Json(version_payload(&state, auto_check)))
}

pub(crate) async fn get_update_status(
    State(state): State<Arc<AppState>>,
) -> Result<Json<VersionInfo>, (StatusCode, String)> {
    get_version(State(state)).await
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ToolsInfo {
    vscode_installed: bool,
    /// Present from 0.11.0. Older servers omit it; the UI treats missing as unknown/absent.
    #[serde(default)]
    cursor_installed: bool,
}

pub(crate) async fn get_metrics(State(state): State<Arc<AppState>>) -> Json<MetricsSnapshot> {
    Json(state.metrics.snapshot())
}

pub(crate) async fn get_tools() -> Json<ToolsInfo> {
    Json(ToolsInfo {
        vscode_installed: crate::open::vscode_installed(),
        cursor_installed: crate::open::cursor_installed(),
    })
}

pub(crate) async fn post_update_check(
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
pub(crate) struct UpdateRequest {
    #[serde(default)]
    confirm: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateResponse {
    started: bool,
    needs_confirm: bool,
    running: usize,
    #[serde(flatten)]
    version: VersionInfo,
}

pub(crate) async fn running_count(state: &AppState) -> usize {
    state
        .manager
        .list_cached()
        .await
        .iter()
        .filter(|run| run.status == RunStatus::Running)
        .count()
}

pub(crate) async fn post_update(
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
