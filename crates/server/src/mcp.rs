//! Built-in MCP server (Streamable HTTP) at `/mcp`.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use orbitry_core::{
    load_config, now_ms, paths_equal, read_last_lines, run_log_path, run_log_rotated_path,
    run_system_log_path, RunStatus, StartError,
};
use serde_json::{json, Value};

use crate::auth::{is_loopback, verify_password};
use crate::server::AppState;

const PROTOCOL_VERSION: &str = "2025-06-18";

pub async fn handle_mcp(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if let Err(response) = authorize_mcp(&state, &addr, &headers) {
        return response;
    }
    let Json(message) = match body {
        Ok(value) => value,
        Err(err) => {
            return json_rpc_error(None, -32700, format!("Parse error: {err}")).into_response();
        }
    };
    dispatch(&state, message).await.into_response()
}

pub async fn handle_mcp_get() -> Response {
    // Optional SSE listen is not required; advertise that GET is unused.
    StatusCode::METHOD_NOT_ALLOWED.into_response()
}

fn authorize_mcp(
    state: &AppState,
    addr: &SocketAddr,
    headers: &HeaderMap,
) -> Result<(), Response> {
    let config = load_config(&state.config_path).unwrap_or_default();
    if !config.mcp_enabled {
        return Err((StatusCode::NOT_FOUND, "MCP is disabled.").into_response());
    }
    if is_loopback(addr) {
        return Ok(());
    }
    // Cookie sessions must not authorize MCP.
    let Some(token) = bearer_token(headers) else {
        return Err((
            StatusCode::UNAUTHORIZED,
            "MCP requires a bearer token from a non-loopback client.",
        )
            .into_response());
    };
    if !config.mcp_token_set() || !verify_password(&token, &config.mcp_token_hash) {
        return Err((StatusCode::UNAUTHORIZED, "Invalid MCP token.").into_response());
    }
    Ok(())
}

fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(axum::http::header::AUTHORIZATION)?.to_str().ok()?;
    let token = raw
        .strip_prefix("Bearer ")
        .or_else(|| raw.strip_prefix("bearer "))?
        .trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

async fn dispatch(state: &Arc<AppState>, message: Value) -> Response {
    let method = message.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let id = message.get("id").cloned();
    // Notifications (no id) — accept and return 202.
    if id.is_none() {
        if method == "notifications/initialized" || method.starts_with("notifications/") {
            return StatusCode::ACCEPTED.into_response();
        }
        return StatusCode::ACCEPTED.into_response();
    }

    let result = match method {
        "initialize" => Ok(initialize_result()),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(tools_list()),
        "tools/call" => {
            let params = message.get("params").cloned().unwrap_or(json!({}));
            call_tool(state, params).await
        }
        "" => Err((-32600, "Invalid Request".into())),
        _ => Err((-32601, format!("Method not found: {method}"))),
    };

    match result {
        Ok(value) => json_rpc_result(id, value).into_response(),
        Err((code, msg)) => json_rpc_error(id, code, msg).into_response(),
    }
}

fn initialize_result() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {
            "tools": {}
        },
        "serverInfo": {
            "name": "orbitry",
            "title": "Orbitry",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": "Orbitry local project command center. Use tools to inspect projects, runs, databases, models, and logs, or to start/stop/restart detected scripts."
    })
}

fn tools_list() -> Value {
    json!({
        "tools": [
            tool("list_projects", "List scanned projects and their parts (scripts, ports, git, build, databases, tags).", object_schema(&[])),
            tool("get_project", "Get one project by id or path, including parts and scripts.", object_schema(&[("projectId", "string", "Project id or path")])),
            tool("list_running", "List currently running apps with pid, ports, resources, and uptime.", object_schema(&[])),
            tool("list_recently_used", "List recently used project+script pairs derived from run history (newest first, capped).", object_schema(&[])),
            tool("list_databases", "List detected local databases across projects.", object_schema(&[])),
            tool("list_models", "Return the models inventory (Ollama and project weights).", object_schema(&[])),
            tool("get_logs", "Tail log lines for a run id or a running/recent part+script.", object_schema(&[
                ("runId", "string", "Exact run id (optional if partId+script given)"),
                ("partId", "string", "Part id when runId is omitted"),
                ("script", "string", "Script name when runId is omitted"),
                ("limit", "integer", "Max lines to return (default 200, max 2000)"),
                ("offset", "integer", "Skip this many lines from the start of the combined log (optional)"),
            ])),
            tool("get_settings", "Return safe settings (roots, toggles, LAN/MCP flags). Secrets are redacted.", object_schema(&[])),
            tool("start_script", "Start a detected script on a project part (same as the UI Start action).", object_schema(&[
                ("partId", "string", "Part id"),
                ("script", "string", "Detected script name"),
            ])),
            tool("stop_script", "Stop a running script on a project part (same as the UI Stop action).", object_schema(&[
                ("partId", "string", "Part id"),
                ("script", "string", "Script name"),
            ])),
            tool("restart_script", "Restart a detected script (stop if needed, then start).", object_schema(&[
                ("partId", "string", "Part id"),
                ("script", "string", "Detected script name"),
            ])),
        ]
    })
}

fn tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
        "annotations": {
            "readOnlyHint": !matches!(name, "start_script" | "stop_script" | "restart_script"),
            "destructiveHint": matches!(name, "stop_script" | "restart_script"),
            "openWorldHint": false
        }
    })
}

fn object_schema(props: &[(&str, &str, &str)]) -> Value {
    let mut properties = serde_json::Map::new();
    let mut required = Vec::new();
    for (name, ty, description) in props {
        properties.insert(
            (*name).into(),
            json!({ "type": ty, "description": description }),
        );
    }
    if properties.contains_key("partId")
        && properties.contains_key("script")
        && !properties.contains_key("runId")
    {
        required.push("partId");
        required.push("script");
    }
    if properties.contains_key("projectId") && properties.len() == 1 {
        required.push("projectId");
    }
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    })
}

async fn call_tool(state: &Arc<AppState>, params: Value) -> Result<Value, (i64, String)> {
    let name = params
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or((-32602, "Missing tool name".into()))?;
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    let outcome = match name {
        "list_projects" => list_projects(state),
        "get_project" => get_project(state, &args),
        "list_running" => list_running(state).await,
        "list_recently_used" => list_recently_used(state).await,
        "list_databases" => list_databases(state),
        "list_models" => list_models(state),
        "get_logs" => get_logs(state, &args).await,
        "get_settings" => get_settings(state),
        "start_script" => start_script(state, &args).await,
        "stop_script" => stop_script(state, &args).await,
        "restart_script" => restart_script(state, &args).await,
        _ => return Err((-32602, format!("Unknown tool: {name}"))),
    };
    Ok(match outcome {
        Ok(value) => tool_result(value, false),
        Err(err) => tool_result(json!({ "error": err }), true),
    })
}

fn tool_result(value: Value, is_error: bool) -> Value {
    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": value,
        "isError": is_error
    })
}

fn list_projects(state: &AppState) -> Result<Value, String> {
    let inventory = state
        .inventory
        .lock()
        .map_err(|_| "inventory lock failed".to_string())?;
    let groups: Vec<Value> = inventory
        .groups
        .iter()
        .map(|group| {
            json!({
                "id": group.id,
                "name": group.name,
                "path": group.path,
                "kind": group.kind,
                "framework": group.framework,
                "version": group.version,
                "git": group.git,
                "build": group.build,
                "parts": group.parts.iter().map(|part| json!({
                    "id": part.id,
                    "name": part.name,
                    "path": part.path,
                    "role": part.role,
                    "kind": part.kind,
                    "framework": part.framework,
                    "version": part.version,
                    "scripts": part.scripts,
                    "ports": part.ports,
                    "databases": part.databases,
                    "git": part.git,
                    "build": part.build,
                    "aiDependencies": part.ai_dependencies,
                    "nodeModules": part.node_modules,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({
        "scan": inventory.scan,
        "projects": groups
    }))
}

fn get_project(state: &AppState, args: &Value) -> Result<Value, String> {
    let project_id = args
        .get("projectId")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "projectId is required".to_string())?;
    let inventory = state
        .inventory
        .lock()
        .map_err(|_| "inventory lock failed".to_string())?;
    let group = inventory
        .groups
        .iter()
        .find(|group| paths_equal(&group.id, project_id) || paths_equal(&group.path, project_id) || group.name == project_id)
        .ok_or_else(|| format!("project not found: {project_id}"))?;
    Ok(json!(group))
}

async fn list_running(state: &AppState) -> Result<Value, String> {
    let runs = state.manager.list_cached().await;
    let running: Vec<_> = runs
        .into_iter()
        .filter(|run| run.status == RunStatus::Running)
        .collect();
    let snapshot = state.metrics.snapshot();
    let items: Vec<Value> = running
        .into_iter()
        .map(|run| {
            let usage = snapshot.runs.get(&run.id);
            let uptime_ms = (now_ms() - run.started_at).max(0);
            json!({
                "id": run.id,
                "partId": run.part_id,
                "partName": run.part_name,
                "script": run.script,
                "pid": run.pid,
                "startedAt": run.started_at,
                "uptimeMs": uptime_ms,
                "ports": run.ports,
                "health": run.health,
                "cpuPct": usage.map(|u| u.cpu_pct),
                "memBytes": usage.map(|u| u.mem_bytes),
            })
        })
        .collect();
    Ok(json!({ "runs": items }))
}

async fn list_recently_used(state: &AppState) -> Result<Value, String> {
    let runs = state.manager.list_cached().await;
    let mut best: BTreeMap<(String, String), (i64, String, String)> = BTreeMap::new();
    for run in runs {
        let key = (run.part_id.clone(), run.script.clone());
        let at = run.started_at;
        let entry = best.entry(key).or_insert((at, run.part_name.clone(), run.part_path.clone()));
        if at >= entry.0 {
            *entry = (at, run.part_name, run.part_path);
        }
    }
    let mut items: Vec<_> = best
        .into_iter()
        .map(|((part_id, script), (at, part_name, part_path))| {
            json!({
                "partId": part_id,
                "partName": part_name,
                "partPath": part_path,
                "script": script,
                "at": at,
            })
        })
        .collect();
    items.sort_by(|a, b| {
        b.get("at")
            .and_then(|v| v.as_i64())
            .cmp(&a.get("at").and_then(|v| v.as_i64()))
    });
    items.truncate(10);
    Ok(json!({ "recent": items }))
}

fn list_databases(state: &AppState) -> Result<Value, String> {
    let inventory = state
        .inventory
        .lock()
        .map_err(|_| "inventory lock failed".to_string())?;
    let mut items = Vec::new();
    for group in &inventory.groups {
        for part in &group.parts {
            for db in &part.databases {
                items.push(json!({
                    "projectId": group.id,
                    "projectName": group.name,
                    "partId": part.id,
                    "partName": part.name,
                    "engine": db.engine,
                    "source": db.source,
                    "path": db.path,
                    "host": db.host,
                    "port": db.port,
                    "detail": db.detail,
                }));
            }
        }
    }
    Ok(json!({ "databases": items }))
}

fn list_models(state: &AppState) -> Result<Value, String> {
    let models = state
        .models
        .lock()
        .map_err(|_| "models lock failed".to_string())?;
    Ok(serde_json::to_value(&*models).map_err(|err| err.to_string())?)
}

async fn get_logs(state: &AppState, args: &Value) -> Result<Value, String> {
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(200)
        .clamp(1, 2000) as usize;
    let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let run_id = if let Some(id) = args.get("runId").and_then(|v| v.as_str()) {
        id.to_string()
    } else {
        let part_id = args
            .get("partId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "runId or partId+script is required".to_string())?;
        let script = args
            .get("script")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "script is required when runId is omitted".to_string())?;
        let runs = state.manager.list_cached().await;
        runs.iter()
            .filter(|run| paths_equal(&run.part_id, part_id) && run.script == script)
            .max_by_key(|run| run.started_at)
            .map(|run| run.id.clone())
            .ok_or_else(|| format!("no run found for {part_id} / {script}"))?
    };
    let live = run_log_path(&run_id);
    let rotated = run_log_rotated_path(&run_id);
    let system = run_system_log_path(&run_id);
    let paths = [rotated.as_path(), live.as_path(), system.as_path()];
    let mut lines = read_last_lines(&paths, limit.saturating_add(offset));
    if offset > 0 {
        if offset >= lines.len() {
            lines.clear();
        } else {
            lines = lines.split_off(offset.min(lines.len()));
        }
    }
    if lines.len() > limit {
        lines = lines.split_off(lines.len() - limit);
    }
    Ok(json!({
        "runId": run_id,
        "lines": lines,
        "count": lines.len(),
    }))
}

fn get_settings(state: &AppState) -> Result<Value, String> {
    let config = load_config(&state.config_path)?;
    Ok(json!({
        "roots": config.roots,
        "scriptPatterns": config.script_patterns,
        "configBridge": config.config_bridge,
        "autoCheckUpdates": config.auto_check_updates,
        "logLimitMb": config.log_limit_mb,
        "desktopNotifications": config.desktop_notifications,
        "ignoredProjects": config.ignored_projects,
        "openIn": config.open_in,
        "modelsIncludeDocs": config.models_include_docs,
        "ahkPlugin": config.ahk_plugin,
        "lanAccess": config.lan_access,
        "lanPasswordSet": config.lan_password_set(),
        "mcpEnabled": config.mcp_enabled,
        "mcpTokenSet": config.mcp_token_set(),
        "lanBound": state.lan_bound,
        "port": state.port,
        "mcpUrl": format!("http://127.0.0.1:{}/mcp", state.port),
        // Explicitly omit password hashes, session tokens, and MCP token secrets.
        "redacted": ["lanPasswordHash", "mcpTokenHash", "sessions", "env"],
    }))
}

async fn start_script(state: &AppState, args: &Value) -> Result<Value, String> {
    let part_id = arg_str(args, "partId")?;
    let script_name = arg_str(args, "script")?;
    let groups = {
        let inventory = state
            .inventory
            .lock()
            .map_err(|_| "inventory lock failed".to_string())?;
        inventory.groups.clone()
    };
    let part = groups
        .iter()
        .flat_map(|group| group.parts.iter())
        .find(|part| paths_equal(&part.id, &part_id) || paths_equal(&part.path, &part_id))
        .ok_or_else(|| format!("part not found: {part_id}"))?;
    let script = part
        .scripts
        .iter()
        .find(|script| script.name == script_name)
        .ok_or_else(|| format!("script '{script_name}' was not found on this part"))?;
    match state
        .manager
        .start(
            part.id.clone(),
            part.name.clone(),
            part.path.clone(),
            script.name.clone(),
            script.cwd.clone(),
            script.source,
            Some(script.command.clone()),
        )
        .await
    {
        Ok(run) => Ok(json!({ "started": true, "run": run })),
        Err(StartError::AlreadyRunning) => Err("This script is already running.".into()),
        Err(StartError::Message(err)) => Err(err),
    }
}

async fn stop_script(state: &AppState, args: &Value) -> Result<Value, String> {
    let part_id = arg_str(args, "partId")?;
    let script_name = arg_str(args, "script")?;
    let runs = state.manager.list_cached().await;
    let run = runs
        .iter()
        .find(|run| {
            run.status == RunStatus::Running
                && paths_equal(&run.part_id, &part_id)
                && run.script == script_name
        })
        .ok_or_else(|| format!("no running script for {part_id} / {script_name}"))?;
    let stopped = state.manager.stop(&run.id).await?;
    Ok(json!({ "stopped": true, "run": stopped }))
}

async fn restart_script(state: &AppState, args: &Value) -> Result<Value, String> {
    let part_id = arg_str(args, "partId")?;
    let script_name = arg_str(args, "script")?;
    let runs = state.manager.list_cached().await;
    if let Some(run) = runs.iter().find(|run| {
        run.status == RunStatus::Running
            && paths_equal(&run.part_id, &part_id)
            && run.script == script_name
    }) {
        let _ = state.manager.stop(&run.id).await?;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
    start_script(
        state,
        &json!({ "partId": part_id, "script": script_name }),
    )
    .await
}

fn arg_str(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{key} is required"))
}

fn json_rpc_result(id: Option<Value>, result: Value) -> Json<Value> {
    Json(json!({
        "jsonrpc": "2.0",
        "id": id.unwrap_or(Value::Null),
        "result": result,
    }))
}

fn json_rpc_error(id: Option<Value>, code: i64, message: String) -> (StatusCode, Json<Value>) {
    (
        StatusCode::OK,
        Json(json!({
            "jsonrpc": "2.0",
            "id": id.unwrap_or(Value::Null),
            "error": { "code": code, "message": message },
        })),
    )
}

/// Stdio MCP proxy: forwards newline-delimited JSON-RPC to the running Orbitry `/mcp`.
pub fn run_stdio_proxy() -> Result<(), String> {
    let port = crate::instance::read_port().ok_or_else(|| {
        "Orbitry is not running. Start the Orbitry app first, then use `orbitry mcp`.".to_string()
    })?;
    let url = format!("http://127.0.0.1:{port}/mcp");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("tokio runtime: {err}"))?;
    runtime.block_on(async move {
        use std::io::{BufRead, Write};
        let client = reqwest::Client::new();
        let stdin = std::io::stdin();
        let mut stdout = std::io::stdout();
        for line in stdin.lock().lines() {
            let line = line.map_err(|err| format!("read stdin: {err}"))?;
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let response = client
                .post(&url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header(reqwest::header::ACCEPT, "application/json, text/event-stream")
                .body(line.to_string())
                .send()
                .await
                .map_err(|err| format!("MCP request failed: {err}"))?;
            let status = response.status();
            let body = response
                .text()
                .await
                .map_err(|err| format!("MCP response body: {err}"))?;
            if status == reqwest::StatusCode::ACCEPTED || body.trim().is_empty() {
                continue;
            }
            if status == reqwest::StatusCode::NOT_FOUND {
                return Err(
                    "MCP is disabled. Enable it in Orbitry Settings → Plugins.".into(),
                );
            }
            if !status.is_success() {
                return Err(format!("MCP HTTP {status}: {body}"));
            }
            writeln!(stdout, "{body}").map_err(|err| format!("write stdout: {err}"))?;
            stdout.flush().map_err(|err| format!("flush stdout: {err}"))?;
        }
        Ok(())
    })
}
