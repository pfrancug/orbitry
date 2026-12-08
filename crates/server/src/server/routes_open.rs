use super::*;

#[derive(Serialize)]
pub(crate) struct PickFolderResponse {
    path: String,
}

#[derive(Deserialize)]
pub(crate) struct OpenRequest {
    kind: String,
    path: String,
}

pub(crate) async fn post_pick_folder() -> Result<impl IntoResponse, (StatusCode, String)> {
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

pub(crate) async fn post_open(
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
    if let Ok(inventory) = state.scan.inventory.lock() {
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

pub(crate) fn project_is_ignored(config: &Config, groups: &[RepoGroup], part_id: &str) -> bool {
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
