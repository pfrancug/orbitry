use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunRequest {
    part_id: String,
    script: String,
    /// Optional plugin source. Older clients omit it; resolution then falls
    /// back to the first script with that name.
    #[serde(default)]
    source: Option<ScriptSource>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StopRequest {
    /// Preferred: stop this exact run id (same path Stop all uses per id).
    #[serde(default)]
    run_id: Option<String>,
    /// Fallback: find a running run by part + script (matches Stop all discovery).
    #[serde(default)]
    part_id: Option<String>,
    #[serde(default)]
    script: Option<String>,
    /// Optional plugin source used with `script` to disambiguate a shared name.
    #[serde(default)]
    source: Option<ScriptSource>,
}

pub(crate) async fn post_run(
    State(state): State<Arc<AppState>>,
    Json(body): Json<RunRequest>,
) -> Result<Json<Run>, (StatusCode, String)> {
    let groups = {
        let inventory = state
            .scan
            .inventory
            .lock()
            .map_err(|_| internal("inventory lock"))?;
        if inventory.scan.state != orbitry_core::ScanState::Fresh {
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
    let script = find_script_by_name(&part.scripts, &body.script, body.source).ok_or((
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
            &part.scripts,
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
pub(crate) struct InstallRequest {
    part_id: String,
}

pub(crate) async fn post_install(
    State(state): State<Arc<AppState>>,
    Json(body): Json<InstallRequest>,
) -> Result<Json<Run>, (StatusCode, String)> {
    let groups = {
        let inventory = state
            .scan
            .inventory
            .lock()
            .map_err(|_| internal("inventory lock"))?;
        if inventory.scan.state != orbitry_core::ScanState::Fresh {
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

pub(crate) async fn post_stop(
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
            .running_id_for(part_id, script, body.source)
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

pub(crate) async fn post_stop_all(State(state): State<Arc<AppState>>) -> Json<RunsResponse> {
    state.manager.stop_all().await;
    let runs = state.manager.list().await;
    let (runs, warnings) = annotate_runs(&state, runs).await;
    Json(RunsResponse {
        runs,
        warnings,
        app_autostart: app_autostart_report(&state),
    })
}

pub(crate) async fn get_runs(State(state): State<Arc<AppState>>) -> Json<RunsResponse> {
    cached_runs_response(&state).await
}

pub(crate) async fn logs_ws(
    ws: WebSocketUpgrade,
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    match state.manager.subscribe(&id).await {
        Some(sub) => ws.on_upgrade(move |socket| handle_logs(socket, sub)),
        None => (StatusCode::NOT_FOUND, "run not found").into_response(),
    }
}

pub(crate) async fn handle_logs(mut socket: WebSocket, sub: Subscription) {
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
