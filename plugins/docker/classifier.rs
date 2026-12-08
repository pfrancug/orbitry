// Docker Compose detection and actions. Orbitry works without Docker:
// compose files are still listed, and actions are disabled with an explanation
// when the Docker CLI is missing or not responding.
//
// This file is the Docker plugin implementation and lives in
// `plugins/docker/`; it is included into `crates/core/src/plugins/docker.rs`
// with `include!`, the same embedding pattern the AutoHotkey plugin uses.
// Detection, service/port extraction, and the compose actions below are the
// former `crates/core/src/docker.rs` moved verbatim, plus the compose
// service-details parser formerly in `databases/compose.rs` (raw
// name/image/ports; the core databases service still owns engine mapping).
// The scan detector entry point is `classify` at the end of this file.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::time::timeout;

use crate::compose_parse::{
    is_known_compose_field as is_compose_field, line_indent, looks_like_yaml_key as looks_like_service_key,
    yaml_key as service_key,
};
use crate::config::display_path;
use crate::error::{CoreError, CoreResult};
use crate::group::RepoGroup;
#[cfg(windows)]
use crate::logpump::create_no_window_flags;

use std::sync::Mutex;

static DOCKER_CLI: Mutex<Option<(std::time::Instant, Result<DockerCliProbe, CoreError>)>> =
    Mutex::new(None);

const CLI_TIMEOUT: Duration = Duration::from_secs(2);
const ACTION_TIMEOUT: Duration = Duration::from_secs(120);
const LOG_TIMEOUT: Duration = Duration::from_secs(15);
const LOG_TAIL: u32 = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeService {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeProject {
    pub project_id: String,
    pub project_name: String,
    pub workdir: String,
    pub file: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<ComposeService>,
    pub docker_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComposeAction {
    Up,
    Down,
    Restart,
}

pub fn compose_file_in(dir: &Path) -> Option<PathBuf> {
    const NAMES: &[&str] = &[
        "compose.yaml",
        "compose.yml",
        "docker-compose.yaml",
        "docker-compose.yml",
    ];
    for name in NAMES {
        let path = dir.join(name);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

/// Service names from a compose file, without calling Docker.
pub fn parse_compose_services(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut in_services = false;
    let mut services_indent: Option<usize> = None;
    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line_indent(raw);
        if !in_services {
            if trimmed == "services:" || trimmed.starts_with("services:") {
                in_services = true;
                services_indent = Some(indent);
            }
            continue;
        }
        if let Some(base) = services_indent {
            if indent <= base && trimmed.ends_with(':') && !trimmed.starts_with("services:") {
                break;
            }
            if indent > base && looks_like_service_key(trimmed) && !is_compose_field(trimmed) {
                if let Some(name) = service_key(trimmed) {
                    if !names.iter().any(|existing| existing == &name) {
                        names.push(name);
                    }
                }
            }
        }
    }
    names
}

pub fn static_compose_projects(groups: &[RepoGroup]) -> Vec<ComposeProject> {
    let mut out = Vec::new();
    for group in groups {
        let dir = PathBuf::from(&group.path);
        let Some(file) = compose_file_in(&dir) else {
            continue;
        };
        let text = crate::util::read_text_capped(&file).unwrap_or_default();
        let names = parse_compose_services(&text);
        let services = names
            .into_iter()
            .map(|name| ComposeService {
                name,
                ..ComposeService::default()
            })
            .collect();
        out.push(ComposeProject {
            project_id: group.id.clone(),
            project_name: group.name.clone(),
            workdir: display_path(&dir),
            file: display_path(&file),
            services,
            docker_available: false,
            docker_command: None,
            error: None,
        });
    }
    out
}

/// Detect the Docker CLI and fill live service state. Safe when Docker is missing.
pub async fn refresh_compose(projects: &mut [ComposeProject]) {
    let cli = detect_docker_cli().await;
    match &cli {
        Ok(command) => {
            for project in projects.iter_mut() {
                project.docker_available = true;
                project.docker_command = Some(command.clone());
                project.error = None;
                if let Err(err) = fill_live_state(project, command).await {
                    project.error = Some(err.client_message());
                }
            }
        }
        Err(err) => {
            for project in projects.iter_mut() {
                project.docker_available = false;
                project.docker_command = None;
                project.error = Some(err.client_message());
            }
        }
    }
}

/// Reject service names that are empty, start with `-` (option injection),
/// or contain anything other than letters, digits, dot, underscore, and dash.
pub fn validate_compose_service(service: &str) -> CoreResult<()> {
    if service.is_empty() {
        return Err(CoreError::message("docker service name must not be empty"));
    }
    if service.starts_with('-') {
        return Err(CoreError::message(
            "docker service name must not start with '-'",
        ));
    }
    if !service
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        return Err(CoreError::message(
            "docker service name may only contain letters, digits, dot, underscore, and dash",
        ));
    }
    Ok(())
}

pub async fn run_compose_action(
    project: &ComposeProject,
    action: ComposeAction,
    service: Option<&str>,
) -> CoreResult<String> {
    if let Some(service) = service {
        validate_compose_service(service)?;
    }
    let command = detect_docker_cli().await?;
    let mut args = compose_args(&command, project);
    match action {
        ComposeAction::Up => {
            args.extend(["up".into(), "-d".into(), "--remove-orphans".into()]);
        }
        ComposeAction::Down => {
            if service.is_some() {
                args.push("stop".into());
            } else {
                args.push("down".into());
            }
        }
        ComposeAction::Restart => args.push("restart".into()),
    }
    if let Some(service) = service {
        validate_compose_service(service)?;
        args.push(service.to_string());
    }
    run_docker(&command, &args, ACTION_TIMEOUT).await
}

pub async fn compose_logs(
    project: &ComposeProject,
    service: Option<&str>,
) -> CoreResult<String> {
    if let Some(service) = service {
        validate_compose_service(service)?;
    }
    let command = detect_docker_cli().await?;
    let mut args = compose_args(&command, project);
    args.extend([
        "logs".into(),
        "--no-color".into(),
        "--timestamps".into(),
        "--tail".into(),
        LOG_TAIL.to_string(),
    ]);
    if let Some(service) = service {
        validate_compose_service(service)?;
        args.push(service.to_string());
    }
    // Streamed straight to the dashboard: scrub secrets like other logs.
    run_docker(&command, &args, LOG_TIMEOUT)
        .await
        .map(|text| crate::logs::redact_secrets(&text))
}

fn compose_args(command: &str, project: &ComposeProject) -> Vec<String> {
    let mut args = Vec::new();
    if command != "docker-compose" {
        args.push("compose".into());
    }
    args.extend([
        "--project-directory".into(),
        project.workdir.clone(),
        "-f".into(),
        project.file.clone(),
    ]);
    args
}

async fn fill_live_state(project: &mut ComposeProject, command: &str) -> CoreResult<()> {
    let mut args = compose_args(command, project);
    args.extend(["ps".into(), "-a".into(), "--format".into(), "json".into()]);
    let raw = run_docker(command, &args, CLI_TIMEOUT).await?;
    let live = parse_ps_json(&raw);
    for item in live {
        if let Some(slot) = project
            .services
            .iter_mut()
            .find(|service| service.name == item.name)
        {
            *slot = item;
        } else {
            project.services.push(item);
        }
    }
    Ok(())
}

fn parse_ps_json(raw: &str) -> Vec<ComposeService> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.starts_with('[') {
        if let Ok(rows) = serde_json::from_str::<Vec<serde_json::Value>>(trimmed) {
            return rows.into_iter().filter_map(service_from_ps).collect();
        }
    }
    let mut out = Vec::new();
    for line in trimmed.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(line) {
            if let Some(service) = service_from_ps(value) {
                out.push(service);
            }
        }
    }
    out
}

fn service_from_ps(value: serde_json::Value) -> Option<ComposeService> {
    let name = value
        .get("Service")
        .or_else(|| value.get("service"))
        .or_else(|| value.get("Name"))
        .and_then(|item| item.as_str())
        .map(str::to_string)?;
    let state = value
        .get("State")
        .or_else(|| value.get("state"))
        .and_then(|item| item.as_str())
        .unwrap_or("")
        .to_string();
    let status = value
        .get("Status")
        .or_else(|| value.get("status"))
        .and_then(|item| item.as_str())
        .map(str::to_string);
    let container = value
        .get("ID")
        .or_else(|| value.get("Id"))
        .or_else(|| value.get("Container"))
        .and_then(|item| item.as_str())
        .map(str::to_string);
    Some(ComposeService {
        name,
        state,
        status,
        ports: extract_ports(&value),
        container,
    })
}

fn extract_ports(value: &serde_json::Value) -> Vec<String> {
    if let Some(text) = value.get("Publishers").and_then(|item| item.as_str()) {
        return split_ports(text);
    }
    if let Some(rows) = value
        .get("Publishers")
        .or_else(|| value.get("Ports"))
        .and_then(|item| item.as_array())
    {
        let mut out = Vec::new();
        for row in rows {
            if let Some(text) = row.as_str() {
                if !text.is_empty() {
                    out.push(text.to_string());
                }
                continue;
            }
            let published = row
                .get("PublishedPort")
                .or_else(|| row.get("publishedPort"))
                .and_then(|item| item.as_u64());
            let target = row
                .get("TargetPort")
                .or_else(|| row.get("targetPort"))
                .and_then(|item| item.as_u64());
            let ip = row
                .get("URL")
                .or_else(|| row.get("url"))
                .and_then(|item| item.as_str())
                .unwrap_or("");
            if let (Some(published), Some(target)) = (published, target) {
                if ip.is_empty() {
                    out.push(format!("{published}->{target}"));
                } else {
                    out.push(format!("{ip}:{published}->{target}"));
                }
            }
        }
        return out;
    }
    if let Some(text) = value.get("Ports").and_then(|item| item.as_str()) {
        return split_ports(text);
    }
    Vec::new()
}

fn split_ports(text: &str) -> Vec<String> {
    text.split(',')
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

/// One probed Docker CLI result, cached with the compose version and the
/// daemon-reachability outcome so the synchronous plugins payload can
/// read it without spawning anything itself.
#[derive(Debug, Clone)]
struct DockerCliProbe {
    /// Detected command name: `docker` or `docker-compose`.
    command: String,
    version: Option<String>,
    path: Option<String>,
    daemon_reachable: bool,
}

fn cached_docker_probe() -> Option<Result<DockerCliProbe, CoreError>> {
    let Ok(guard) = DOCKER_CLI.lock() else {
        return None;
    };
    let (at, result) = guard.as_ref()?;
    let ttl = if result.is_ok() {
        Duration::from_secs(30)
    } else {
        Duration::from_secs(60)
    };
    if at.elapsed() < ttl {
        Some(result.clone())
    } else {
        None
    }
}

fn store_docker_probe(result: Result<DockerCliProbe, CoreError>) -> Result<DockerCliProbe, CoreError> {
    if let Ok(mut guard) = DOCKER_CLI.lock() {
        *guard = Some((std::time::Instant::now(), result.clone()));
    }
    result
}

async fn docker_daemon_reachable() -> bool {
    // Only ever called after a CLI was found; 2 s timeout (CLI_TIMEOUT).
    run_docker("docker", &["info".into()], CLI_TIMEOUT)
        .await
        .is_ok()
}

fn docker_probe(command: &str, version_output: &str, daemon_reachable: bool) -> DockerCliProbe {
    DockerCliProbe {
        command: command.to_string(),
        version: crate::plugins::runtime::parse_docker_compose_version(version_output),
        path: crate::process::resolve_tool(command).map(|path| display_path(&path)),
        daemon_reachable,
    }
}

async fn detect_docker_probe() -> CoreResult<DockerCliProbe> {
    if let Some(cached) = cached_docker_probe() {
        return cached;
    }
    if let Ok(stdout) = run_docker("docker", &["compose".into(), "version".into()], CLI_TIMEOUT).await {
        let daemon_reachable = docker_daemon_reachable().await;
        return store_docker_probe(Ok(docker_probe("docker", &stdout, daemon_reachable)));
    }
    match run_docker("docker-compose", &["version".into()], CLI_TIMEOUT).await {
        Ok(stdout) => {
            let daemon_reachable = docker_daemon_reachable().await;
            store_docker_probe(Ok(docker_probe("docker-compose", &stdout, daemon_reachable)))
        }
        Err(_) => store_docker_probe(Err(CoreError::message("Docker is not available"))),
    }
}

async fn detect_docker_cli() -> CoreResult<String> {
    detect_docker_probe().await.map(|probe| probe.command)
}

/// Synchronous runtime entry for the plugins payload: reads only the
/// refresher-warmed cache. A fresh cached probe yields the runtime
/// (daemon failure → `detail: "daemon-unreachable"`); a cache miss or
/// expired entry yields `None` — the payload then carries no `runtime`
/// for docker, which the UI reads as "unknown", never as not detected.
pub fn docker_runtime_cached() -> Option<crate::plugins::runtime::PluginRuntimeStatus> {
    use crate::plugins::runtime::{docker_daemon_detail, PluginRuntimeStatus};
    match cached_docker_probe()? {
        Ok(probe) => Some(PluginRuntimeStatus {
            tool: probe.command,
            version: probe.version,
            found: true,
            path: probe.path,
            detail: docker_daemon_detail(probe.daemon_reachable),
        }),
        Err(_) => Some(PluginRuntimeStatus {
            tool: "docker".to_string(),
            version: None,
            found: false,
            path: None,
            detail: None,
        }),
    }
}

async fn run_docker(program: &str, args: &[String], max: Duration) -> CoreResult<String> {
    let mut cmd = hidden_command(program);
    cmd.args(args);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    cmd.kill_on_drop(true);
    match timeout(max, cmd.output()).await {
        Ok(Ok(output)) => {
            let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            if output.status.success() {
                Ok(stdout)
            } else {
                let detail = stderr.trim();
                if detail.is_empty() {
                    Err(CoreError::message(format!(
                        "{program} exited with {}",
                        output.status
                    )))
                } else {
                    Err(CoreError::message(detail.to_string()))
                }
            }
        }
        Ok(Err(err)) => Err(CoreError::message(format!("{program}: {err}"))),
        Err(_) => Err(CoreError::message(format!("{program} timed out"))),
    }
}

fn hidden_command(program: &str) -> Command {
    // Resolve both `cmd` and the Docker program to absolute paths first,
    // so a bare name can never resolve inside a project cwd; unresolved
    // tools fail closed on a bogus absolute path (see `resolve_tool_or_bogus`).
    let program = crate::process::resolve_tool_or_bogus(program);
    let mut cmd = if cfg!(windows) {
        let mut command = Command::new(crate::process::resolve_tool_or_bogus("cmd.exe"));
        command.arg("/C").arg(&program);
        #[cfg(windows)]
        {
            command.creation_flags(create_no_window_flags());
        }
        command
    } else {
        Command::new(program)
    };
    cmd.stdin(Stdio::null());
    cmd
}

/// Raw compose service detail produced by this plugin for the core
/// databases service (engine mapping stays in core).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposeServiceDetail {
    pub name: String,
    pub image: Option<String>,
    pub ports: Vec<u16>,
}

/// Everything the core scan needs from a compose file.
#[derive(Debug, Clone)]
pub struct DockerExtract {
    pub file: Option<PathBuf>,
    pub file_name: String,
    /// Framework value produced by this classifier (never a core literal).
    pub framework: Option<String>,
    pub service_details: Vec<ComposeServiceDetail>,
}

/// Classify one candidate directory (uniform detector entry point). Called
/// by the generic core scan only when this plugin is enabled and a registry
/// marker matched.
pub fn classify(dir: &Path) -> Option<DockerExtract> {
    let file = compose_file_in(dir);
    let Some(file) = file else {
        return Some(DockerExtract {
            file: None,
            file_name: String::new(),
            framework: Some("docker".to_string()),
            service_details: Vec::new(),
        });
    };
    let file_name = file
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("compose.yml")
        .to_string();
    let text = crate::util::read_text_capped(&file).unwrap_or_default();
    Some(DockerExtract {
        service_details: parse_compose_service_details(&text),
        file: Some(file),
        file_name,
        framework: Some("docker".to_string()),
    })
}

/// Compose file name + raw service details under `dir`, if a compose file
/// is present and readable (former `databases::compose` collection input).
pub fn compose_service_details_in(dir: &Path) -> Option<(String, Vec<ComposeServiceDetail>)> {
    let file = compose_file_in(dir)?;
    let text = crate::util::read_text_capped(&file)?;
    let file_name = file
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("compose.yml")
        .to_string();
    Some((file_name, parse_compose_service_details(&text)))
}

/// Raw service details (name/image/host ports) from compose text. The
/// parser logic is the former `databases::compose::parse_compose_db_services`
/// moved verbatim, minus the engine mapping (now core databases).
pub fn parse_compose_service_details(text: &str) -> Vec<ComposeServiceDetail> {
    let mut services = Vec::new();
    let mut in_services = false;
    let mut services_indent: Option<usize> = None;
    let mut current: Option<ComposeServiceScratch> = None;

    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line_indent(raw);
        if !in_services {
            if trimmed == "services:" || trimmed.starts_with("services:") {
                in_services = true;
                services_indent = Some(indent);
            }
            continue;
        }
        let Some(base) = services_indent else {
            continue;
        };
        if indent <= base && trimmed.ends_with(':') && !trimmed.starts_with("services:") {
            break;
        }
        // New service key
        if indent > base
            && looks_like_service_key(trimmed)
            && !is_compose_field(trimmed)
            && trimmed.contains(':')
            && !trimmed.starts_with('-')
        {
            if let Some(done) = current.take().map(finish_compose_detail) {
                services.push(done);
            }
            if let Some(name) = service_key(trimmed) {
                current = Some(ComposeServiceScratch {
                    name,
                    image: None,
                    ports: Vec::new(),
                    collecting_ports: false,
                });
            }
            continue;
        }
        let Some(scratch) = current.as_mut() else {
            continue;
        };
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("image:") {
            let value = trimmed.split_once(':').map(|(_, v)| v.trim()).unwrap_or("");
            scratch.image = Some(value.trim_matches(['\'', '"']).to_string());
        } else if lower.starts_with("- ") && scratch.collecting_ports {
            if let Some(port) = host_port_from_compose_mapping(&trimmed[2..]) {
                scratch.ports.push(port);
            }
        } else if lower.starts_with("ports:") {
            scratch.collecting_ports = true;
            // Inline: ports: ["5432:5432"]
            if let Some(rest) = trimmed.split_once(':').map(|(_, v)| v.trim()) {
                if rest.starts_with('[') {
                    for part in rest.trim_matches(['[', ']']).split(',') {
                        if let Some(port) = host_port_from_compose_mapping(part) {
                            scratch.ports.push(port);
                        }
                    }
                    scratch.collecting_ports = false;
                } else if !rest.is_empty() {
                    if let Some(port) = host_port_from_compose_mapping(rest) {
                        scratch.ports.push(port);
                    }
                    scratch.collecting_ports = false;
                }
            }
        } else if scratch.collecting_ports && !trimmed.starts_with('-') {
            scratch.collecting_ports = false;
        }
    }
    if let Some(done) = current.take().map(finish_compose_detail) {
        services.push(done);
    }
    services
}

struct ComposeServiceScratch {
    name: String,
    image: Option<String>,
    ports: Vec<u16>,
    collecting_ports: bool,
}

fn finish_compose_detail(scratch: ComposeServiceScratch) -> ComposeServiceDetail {
    ComposeServiceDetail {
        name: scratch.name,
        image: scratch.image,
        ports: scratch.ports,
    }
}

pub fn host_port_from_compose_mapping(raw: &str) -> Option<u16> {
    let value = raw.trim().trim_matches(['\'', '"']);
    // Long syntax: target: 5432 / published: 5432
    if value.to_ascii_lowercase().starts_with("target:")
        || value.to_ascii_lowercase().starts_with("published:")
    {
        return None;
    }
    // "5432:5432", "127.0.0.1:5432:5432", "5432"
    let parts: Vec<&str> = value.split(':').collect();
    match parts.as_slice() {
        // host:hostPort:containerPort
        [host, host_port, _container] => {
            if is_local_host(host) || *host == "0.0.0.0" {
                parse_compose_port(host_port)
            } else {
                None
            }
        }
        // hostPort:containerPort
        [host_port, _container]
            if host_port.chars().all(|c| c.is_ascii_digit()) =>
        {
            parse_compose_port(host_port)
        }
        // host:hostPort (unusual but seen)
        [host, host_port] if is_local_host(host) => parse_compose_port(host_port),
        [port] => parse_compose_port(port),
        _ => None,
    }
}

fn parse_compose_port(value: &str) -> Option<u16> {
    let trimmed = value.trim().trim_matches(['\'', '"']);
    let digits: String = trimmed
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let port: u16 = digits.parse().ok()?;
    if port == 0 {
        return None;
    }
    Some(port)
}

fn is_local_host(host: &str) -> bool {
    let h = host.trim().trim_matches(['[', ']']).to_ascii_lowercase();
    matches!(
        h.as_str(),
        "" | "localhost"
            | "127.0.0.1"
            | "0.0.0.0"
            | "::1"
            | "host.docker.internal"
            | "docker.for.mac.localhost"
            | "docker.for.win.localhost"
    )
}
