use super::*;

pub(crate) fn compose_snapshot(state: &AppState) -> Vec<ComposeProject> {
    state
        .compose
        .projects
        .lock()
        .map(|items| items.clone())
        .unwrap_or_default()
}

pub(crate) async fn refresh_compose_state(state: &AppState) {
    let groups = state
        .scan
        .inventory
        .lock()
        .map(|inventory| inventory.groups.clone())
        .unwrap_or_default();
    let mut projects = static_compose_projects(&groups);
    refresh_compose(&mut projects).await;
    if let Ok(mut slot) = state.compose.projects.lock() {
        *slot = projects;
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DockerBody {
    action: ComposeAction,
    project_id: String,
    #[serde(default)]
    service: Option<String>,
}

pub(crate) async fn get_docker(State(state): State<Arc<AppState>>) -> Json<Vec<ComposeProject>> {
    refresh_compose_state(&state).await;
    Json(compose_snapshot(&state))
}

pub(crate) async fn post_docker(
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

pub(crate) async fn get_docker_logs(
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
pub(crate) struct DockerLogQuery {
    project_id: String,
    #[serde(default)]
    service: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct DockerLogs {
    text: String,
}

pub(crate) fn spawn_compose_refresher(state: Arc<AppState>) {
    tokio::spawn(async move {
        // First fill from the cached inventory, then ask Docker if it is present.
        refresh_compose_state(&state).await;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            refresh_compose_state(&state).await;
        }
    });
}
