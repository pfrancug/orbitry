//! Per-app autostart after Orbitry itself starts.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::{paths_equal, AutostartApp, Config, ScriptKind};
use crate::group::{ProjectPart, RepoGroup};
use crate::ports::{
    apply_port_overrides, detect_expected_ports, Listener, ListeningSnapshot, PortInfo,
};
use crate::process::{Run, RunStatus};
use crate::scripts::{DetectedScript, ScriptSource};
use crate::util::now_ms;
use crate::warnings::{Warning, WarningSeverity};
use crate::{ProcessManager, StartError};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppAutostartState {
    #[default]
    Idle,
    Running,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppAutostartOutcome {
    Started,
    Skipped,
    Blocked,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppAutostartEvent {
    pub part_id: String,
    pub part_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    pub outcome: AppAutostartOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Stable code for a known skip/block reason. The raw `reason` text stays
    /// for older clients; the dashboard maps this code to localized text and
    /// falls back to `reason` for unknown codes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
}

/// Known backward-compatible reason codes for `AppAutostartEvent::reason_code`.
/// The strings are API values: keep them stable.
mod reason_codes {
    pub const NOT_IN_SCAN: &str = "notInScan";
    pub const ALREADY_RUNNING: &str = "alreadyRunning";
    pub const NO_RUNNABLE_SCRIPTS: &str = "noRunnableScripts";
    pub const SCRIPT_NOT_RUN_KIND: &str = "scriptNotRunKind";
    /// The name exists but the script is blocked by its plugin (for example a
    /// Python script with no interpreter).
    pub const SCRIPT_BLOCKED: &str = "scriptBlocked";
    pub const SCRIPT_NOT_FOUND: &str = "scriptNotFound";
    pub const PORT_IN_USE: &str = "portInUse";
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppAutostartReport {
    pub state: AppAutostartState,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub started: Vec<AppAutostartEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<AppAutostartEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked: Vec<AppAutostartEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<AppAutostartEvent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<i64>,
}

impl AppAutostartReport {
    pub fn running() -> Self {
        Self {
            state: AppAutostartState::Running,
            ..Self::default()
        }
    }

    fn push(&mut self, event: AppAutostartEvent) {
        match event.outcome {
            AppAutostartOutcome::Started => self.started.push(event),
            AppAutostartOutcome::Skipped => self.skipped.push(event),
            AppAutostartOutcome::Blocked => self.blocked.push(event),
            AppAutostartOutcome::Failed => self.failed.push(event),
        }
    }

    fn finish(&mut self) {
        self.state = AppAutostartState::Done;
        self.completed_at = Some(now_ms());
    }

    pub fn is_empty(&self) -> bool {
        self.started.is_empty()
            && self.skipped.is_empty()
            && self.blocked.is_empty()
            && self.failed.is_empty()
    }
}

/// First dev script, else first preview script, else first plugin-marked
/// script. Build and generic other scripts are never picked as the autostart
/// default; blocked scripts are never eligible (see
/// `DetectedScript::is_autostart_eligible`). Returns `None` when the part has
/// no autostart-eligible script.
pub fn default_autostart_script(part: &ProjectPart) -> Option<&DetectedScript> {
    part.scripts
        .iter()
        .find(|script| script.kind == ScriptKind::Dev && script.is_autostart_eligible())
        .or_else(|| {
            part.scripts
                .iter()
                .find(|script| script.kind == ScriptKind::Preview && script.is_autostart_eligible())
        })
        .or_else(|| part.scripts.iter().find(|script| script.is_autostart_eligible()))
}

enum ScriptResolution<'a> {
    Resolved(&'a DetectedScript),
    NoScripts,
    NotFound,
    /// The name exists but is not autostart-eligible: a build/generic `Other`
    /// script, or a script blocked by its plugin. The payload is that script
    /// when it could be found by name.
    NotRunKind(Option<&'a DetectedScript>),
    NoRunKindDefault,
}

fn resolve_script<'a>(
    part: &'a ProjectPart,
    script_name: &str,
    source: Option<ScriptSource>,
) -> ScriptResolution<'a> {
    if part.scripts.is_empty() {
        return ScriptResolution::NoScripts;
    }
    let wanted = script_name.trim();
    if wanted.is_empty() {
        return match default_autostart_script(part) {
            Some(script) => ScriptResolution::Resolved(script),
            None => ScriptResolution::NoRunKindDefault,
        };
    }
    // A stored source is authoritative: a same-name script from another
    // plugin is a different script, so a source-aware entry never falls back
    // to name-only resolution. Only source-less entries (older configs) do.
    // Those legacy entries resolve to the first autostart-eligible same-name
    // script in part order, i.e. the order `compose_scripts` builds: Node,
    // then AutoHotkey, then Python. Fresh resolved entries always store the
    // source, so that ordering only matters for pre-existing configs.
    if let Some(source) = source {
        return match part
            .scripts
            .iter()
            .find(|script| script.name == wanted && script.source == source)
        {
            Some(script) if script.is_autostart_eligible() => {
                ScriptResolution::Resolved(script)
            }
            Some(script) => ScriptResolution::NotRunKind(Some(script)),
            None => ScriptResolution::NotFound,
        };
    }
    if let Some(script) = part
        .scripts
        .iter()
        .find(|script| script.name == wanted && script.is_autostart_eligible())
    {
        return ScriptResolution::Resolved(script);
    }
    match part.scripts.iter().find(|script| script.name == wanted) {
        Some(script) => ScriptResolution::NotRunKind(Some(script)),
        None => ScriptResolution::NotFound,
    }
}

/// Resolve the script named in an autostart entry, or the historical default when
/// the stored script is empty (legacy bare ids). Only autostart-eligible
/// scripts resolve: run kinds (dev/preview) plus plugin-marked `Other`
/// scripts; build/generic-other/blocked scripts return `None`.
pub fn resolve_autostart_script<'a>(
    part: &'a ProjectPart,
    script_name: &str,
) -> Option<&'a DetectedScript> {
    match resolve_script(part, script_name, None) {
        ScriptResolution::Resolved(script) => Some(script),
        _ => None,
    }
}

/// Per-entry outcome of resolving autostart entries against the scanned
/// inventory. One shared resolver feeds both prune (scan side: keep the
/// resolved entry, keep a missing part as-is, drop the rest) and server-side
/// validation (turns every non-resolved outcome into an error, except that
/// an empty inventory is handled by the caller before resolving).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutostartEntryResolution {
    /// Canonical entry: scanned part id + autostart-eligible script name.
    Resolved(AutostartApp),
    /// Part id not present in the scanned groups.
    MissingPart,
    /// Part found but has no scripts at all.
    NoRunnableScripts { part_name: String },
    /// Named script is not present on the part.
    ScriptNotFound { script: String, part_name: String },
    /// Named script exists but is not autostart-eligible (build, generic
    /// other, or blocked).
    ScriptNotRunKind { script: String, part_name: String },
    /// Empty script field and the part has scripts, but none autostart-eligible.
    NoRunKindScript { part_name: String },
}

/// Resolve every autostart entry against the scanned groups, in entry order.
pub fn resolve_autostart_entries(
    entries: &[AutostartApp],
    groups: &[RepoGroup],
) -> Vec<AutostartEntryResolution> {
    entries
        .iter()
        .map(|entry| {
            let Some(part) = groups
                .iter()
                .flat_map(|group| group.parts.iter())
                .find(|part| paths_equal(&part.id, &entry.part_id))
            else {
                return AutostartEntryResolution::MissingPart;
            };
            match resolve_script(part, &entry.script, entry.source) {
                ScriptResolution::Resolved(script) => AutostartEntryResolution::Resolved(
                    AutostartApp::resolved(part.id.clone(), script.name.clone(), script.source),
                ),
                ScriptResolution::NoScripts => AutostartEntryResolution::NoRunnableScripts {
                    part_name: part.name.clone(),
                },
                ScriptResolution::NotFound => AutostartEntryResolution::ScriptNotFound {
                    script: entry.script.trim().to_string(),
                    part_name: part.name.clone(),
                },
                ScriptResolution::NotRunKind(_) => AutostartEntryResolution::ScriptNotRunKind {
                    script: entry.script.trim().to_string(),
                    part_name: part.name.clone(),
                },
                ScriptResolution::NoRunKindDefault => AutostartEntryResolution::NoRunKindScript {
                    part_name: part.name.clone(),
                },
            }
        })
        .collect()
}

/// Drop autostart entries for parts with no autostart-eligible scripts, fill
/// empty script fields with the default pick, and drop entries whose script
/// is gone or is not autostart-eligible. Entries for parts missing from the scan are
/// kept as-is. Returns true when the list changed.
pub fn prune_autostart_apps(config: &mut Config, groups: &[RepoGroup]) -> bool {
    let before = config.autostart_apps.clone();
    let mut next = Vec::new();
    for (entry, resolution) in before
        .iter()
        .zip(resolve_autostart_entries(&before, groups))
    {
        match resolution {
            AutostartEntryResolution::Resolved(app) => next.push(app),
            // Keep temporarily missing parts so a flaky scan does not wipe them.
            AutostartEntryResolution::MissingPart => next.push(entry.clone()),
            _ => {}
        }
    }
    config.autostart_apps = next;
    config.normalize_autostart_apps();
    config.autostart_apps != before
}

/// Listeners currently bound to any of the given ports (IPv4 and IPv6).
pub fn occupied_listeners<'a>(
    snapshot: &'a ListeningSnapshot,
    ports: &[PortInfo],
) -> Vec<&'a Listener> {
    let wanted: BTreeSet<u16> = ports.iter().map(|port| port.port).collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut seen: BTreeSet<(u16, u32)> = BTreeSet::new();
    let mut out = Vec::new();
    for listener in &snapshot.listeners {
        if !wanted.contains(&listener.port) {
            continue;
        }
        if seen.insert((listener.port, listener.pid)) {
            out.push(listener);
        }
    }
    out
}

pub fn format_occupant(listener: &Listener) -> String {
    let process = listener
        .process
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or("an unknown process");
    format!("{process} (pid {})", listener.pid)
}

struct PartRef<'a> {
    part: &'a ProjectPart,
    name: String,
    project: String,
}

/// Start configured apps after a fresh scan. Call only once per Orbitry process,
/// and only when the OS-level "start with the system" entry is enabled.
pub async fn run_app_autostart(
    manager: &Arc<ProcessManager>,
    groups: &[crate::RepoGroup],
    config: &Config,
    should_stop: impl Fn() -> bool,
) -> (AppAutostartReport, Vec<Warning>) {
    let mut report = AppAutostartReport::running();
    let mut warnings = Vec::new();
    let parts: Vec<PartRef<'_>> = groups
        .iter()
        .flat_map(|group| {
            group.parts.iter().map(|part| PartRef {
                part,
                name: display_name(group, part),
                project: group.name.clone(),
            })
        })
        .collect();

    let mut first = true;
    for entry in &config.autostart_apps {
        if should_stop() {
            break;
        }
        let part_id = &entry.part_id;
        let Some(item) = find_part(&parts, part_id) else {
            let reason = "not in the latest scan".to_string();
            eprintln!("orbitry: autostart: skipped {part_id} ({reason})");
            report.push(AppAutostartEvent {
                part_id: part_id.clone(),
                part_name: part_id.clone(),
                script: None,
                outcome: AppAutostartOutcome::Skipped,
                reason: Some(reason),
                reason_code: Some(reason_codes::NOT_IN_SCAN.into()),
                port: None,
                process: None,
            });
            continue;
        };
        let part = item.part;
        let name = item.name.clone();

        if !first {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        first = false;

        if already_running(manager, &part.id).await {
            let reason = "already running".to_string();
            eprintln!("orbitry: autostart: skipped {name} ({reason})");
            report.push(AppAutostartEvent {
                part_id: part.id.clone(),
                part_name: name,
                script: None,
                outcome: AppAutostartOutcome::Skipped,
                reason: Some(reason),
                reason_code: Some(reason_codes::ALREADY_RUNNING.into()),
                port: None,
                process: None,
            });
            continue;
        }

        let script = match resolve_script(part, &entry.script, entry.source) {
            ScriptResolution::Resolved(script) => script,
            resolution => {
                let (reason, reason_code) = match resolution {
                    ScriptResolution::NoScripts | ScriptResolution::NoRunKindDefault => (
                        "no runnable scripts".to_string(),
                        reason_codes::NO_RUNNABLE_SCRIPTS,
                    ),
                    ScriptResolution::NotRunKind(script) => {
                        let blocked = script
                            .and_then(|script| script.blocked_reason.as_deref())
                            .is_some_and(|reason| !reason.trim().is_empty());
                        if blocked {
                            (
                                format!("script '{}' is blocked", entry.script.trim()),
                                reason_codes::SCRIPT_BLOCKED,
                            )
                        } else {
                            (
                                format!("script '{}' is not a run script", entry.script.trim()),
                                reason_codes::SCRIPT_NOT_RUN_KIND,
                            )
                        }
                    }
                    ScriptResolution::NotFound => (
                        format!("script '{}' was not found", entry.script.trim()),
                        reason_codes::SCRIPT_NOT_FOUND,
                    ),
                    ScriptResolution::Resolved(_) => unreachable!("resolved handled above"),
                };
                eprintln!("orbitry: autostart: skipped {name} ({reason})");
                report.push(AppAutostartEvent {
                    part_id: part.id.clone(),
                    part_name: name,
                    script: (!entry.script.trim().is_empty())
                        .then(|| entry.script.trim().to_string()),
                    outcome: AppAutostartOutcome::Skipped,
                    reason: Some(reason),
                    reason_code: Some(reason_code.into()),
                    port: None,
                    process: None,
                });
                continue;
            }
        };

        let expected = expected_ports(part, script, &config.port_overrides);
        let snapshot = tokio::task::spawn_blocking(ListeningSnapshot::collect)
            .await
            .unwrap_or_else(|_| ListeningSnapshot::default());
        let occupied = occupied_listeners(&snapshot, &expected);
        if !occupied.is_empty() {
            for listener in occupied {
                let occupant = format_occupant(listener);
                let reason = format!(
                    "port {} is in use by {occupant}",
                    listener.port
                );
                eprintln!("orbitry: autostart: blocked {name} ({reason})");
                warnings.push(Warning {
                    code: "autostart_port_occupied".into(),
                    severity: WarningSeverity::Warning,
                    message: format!(
                        "Autostart skipped {name}: port {} is in use by {occupant}.",
                        listener.port
                    ),
                    hint: Some(
                        "Stop that process, or give this app a different port.".into(),
                    ),
                    port: Some(listener.port),
                    run_id: None,
                    part_id: Some(part.id.clone()),
                    part_name: Some(name.clone()),
                    project: Some(item.project.clone()),
                });
                report.push(AppAutostartEvent {
                    part_id: part.id.clone(),
                    part_name: name.clone(),
                    script: Some(script.name.clone()),
                    outcome: AppAutostartOutcome::Blocked,
                    reason: Some(reason),
                    reason_code: Some(reason_codes::PORT_IN_USE.into()),
                    port: Some(listener.port),
                    process: Some(occupant),
                });
            }
            continue;
        }

        eprintln!(
            "orbitry: autostart: starting {name} ({})",
            script.name
        );
        match manager
            .start(
                part.id.clone(),
                part.name.clone(),
                part.path.clone(),
                script.name.clone(),
                script.cwd.clone(),
                script.source,
                &part.scripts,
                Some(script.command.clone()),
            )
            .await
        {
            Ok(run) => {
                let pid = run
                    .pid
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "?".into());
                eprintln!(
                    "orbitry: autostart: started {name} ({}, pid {pid})",
                    script.name
                );
                report.push(AppAutostartEvent {
                    part_id: part.id.clone(),
                    part_name: name,
                    script: Some(script.name.clone()),
                    outcome: AppAutostartOutcome::Started,
                    reason: None,
                    reason_code: None,
                    port: None,
                    process: None,
                });
            }
            Err(StartError::AlreadyRunning) => {
                let reason = "already running".to_string();
                eprintln!("orbitry: autostart: skipped {name} ({reason})");
                report.push(AppAutostartEvent {
                    part_id: part.id.clone(),
                    part_name: name,
                    script: Some(script.name.clone()),
                    outcome: AppAutostartOutcome::Skipped,
                    reason: Some(reason),
                    reason_code: Some(reason_codes::ALREADY_RUNNING.into()),
                    port: None,
                    process: None,
                });
            }
            Err(StartError::Message(err)) => {
                eprintln!("orbitry: autostart: failed {name}: {err}");
                report.push(AppAutostartEvent {
                    part_id: part.id.clone(),
                    part_name: name,
                    script: Some(script.name.clone()),
                    outcome: AppAutostartOutcome::Failed,
                    reason: Some(err),
                    reason_code: None,
                    port: None,
                    process: None,
                });
            }
        }
    }

    report.finish();
    (report, warnings)
}

async fn already_running(manager: &ProcessManager, part_id: &str) -> bool {
    manager.list_cached().await.iter().any(|run: &Run| {
        run.status == RunStatus::Running && paths_equal(&run.part_id, part_id)
    })
}

/// Expected ports of the exact resolved script: its name plus its plugin
/// source, so a same-name script from another plugin never contributes its
/// flags or framework default. The app-level port union is deliberately not
/// merged: in a mixed Node+Python app the Node `dev` port would otherwise
/// block the Python `dev`, and the script-specific detection already covers
/// config, env and command flags.
fn expected_ports(
    part: &ProjectPart,
    script: &DetectedScript,
    overrides: &[crate::PortOverride],
) -> Vec<PortInfo> {
    let mut ports = detect_expected_ports(
        Path::new(&part.path),
        &part.scripts,
        Some(&script.name),
        part.framework.as_deref(),
        Some(script.source),
    );
    apply_port_overrides(&mut ports, &part.id, overrides);
    ports
}

fn display_name(group: &crate::RepoGroup, part: &ProjectPart) -> String {
    if part.relative_path == "."
        || (matches!(part.role, crate::PartRole::Root) && group.parts.len() == 1)
    {
        group.name.clone()
    } else if part.name.contains('/') || part.name.contains('\\') {
        part.name.clone()
    } else {
        format!("{}/{}", group.name, part.name)
    }
}

fn find_part<'a>(parts: &'a [PartRef<'a>], id: &str) -> Option<&'a PartRef<'a>> {
    parts
        .iter()
        .find(|item| paths_equal(&item.part.id, id) || paths_equal(&item.part.path, id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifacts::BuildInfo;
    use crate::group::PartRole;
    use crate::scan::ProjectKind;

    fn dev(name: &str, source: ScriptSource) -> DetectedScript {
        DetectedScript {
            name: name.into(),
            command: match source {
                ScriptSource::Python => "python -m pkg.cli".into(),
                _ => "vite".into(),
            },
            kind: crate::config::ScriptKind::Dev,
            scope: crate::config::ScriptScope::Shared,
            cwd: None,
            source,
            source_name: None,
            label: None,
            ahk_version: None,
            blocked_reason: None,
            autostart_eligible: false,
        }
    }

    fn part(scripts: Vec<DetectedScript>) -> ProjectPart {
        ProjectPart {
            id: "/tmp/app".into(),
            path: "/tmp/app".into(),
            name: "app".into(),
            version: None,
            kind: ProjectKind::Mixed,
            framework: None,
            scripts,
            git: None,
            build: BuildInfo::missing(),
            node_modules: false,
            parent: None,
            role: PartRole::Root,
            relative_path: ".".into(),
            ports: Vec::new(),
            package_manager: None,
            databases: Vec::new(),
            ai_dependencies: Vec::new(),
        }
    }

    fn resolved_source(
        part: &ProjectPart,
        script: &str,
        source: Option<ScriptSource>,
    ) -> Option<ScriptSource> {
        match resolve_script(part, script, source) {
            ScriptResolution::Resolved(script) => Some(script.source),
            _ => None,
        }
    }

    #[test]
    fn autostart_resolution_is_exact_when_the_source_is_known() {
        let app = part(vec![
            dev("dev", ScriptSource::Package),
            dev("dev", ScriptSource::Python),
        ]);
        assert_eq!(
            resolved_source(&app, "dev", Some(ScriptSource::Python)),
            Some(ScriptSource::Python)
        );
        assert_eq!(
            resolved_source(&app, "dev", Some(ScriptSource::Package)),
            Some(ScriptSource::Package)
        );
        // A stored source that no longer matches must not resolve to the
        // same-name script of another plugin.
        assert_eq!(resolved_source(&app, "dev", Some(ScriptSource::Ahk)), None);
        assert!(matches!(
            resolve_script(&app, "dev", Some(ScriptSource::Ahk)),
            ScriptResolution::NotFound
        ));
        // Legacy source-less entries keep resolving by name.
        assert_eq!(resolved_source(&app, "dev", None), Some(ScriptSource::Package));
    }

    #[test]
    fn autostart_expected_ports_use_the_resolved_script_source() {
        let dir = std::env::temp_dir().join(format!(
            "orbitry-autostart-ports-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("package.json"),
            r#"{"name":"mixed","scripts":{"dev":"vite --port 4400"},"dependencies":{"vite":"1"}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("pyproject.toml"), "[project]\nname = \"mixed\"\n").unwrap();

        let mut node = dev("dev", ScriptSource::Package);
        node.command = "vite --port 4400".into();
        let python = dev("dev", ScriptSource::Python);
        let mut app = part(vec![node, python]);
        app.id = crate::config::display_path(&dir);
        app.path = app.id.clone();
        // The app-level union carries the Node port; it must never leak into
        // the Python autostart check (a mixed Node+Python app).
        app.ports = vec![
            PortInfo::new(4400, crate::ports::PortSource::Config).expect("plausible port"),
        ];

        let node = app
            .scripts
            .iter()
            .find(|script| script.source == ScriptSource::Package)
            .expect("node dev");
        assert_eq!(
            expected_ports(&app, node, &[])
                .iter()
                .map(|port| port.port)
                .collect::<Vec<_>>(),
            vec![4400],
            "the Node dev keeps its own --port"
        );

        let python = app
            .scripts
            .iter()
            .find(|script| script.source == ScriptSource::Python)
            .expect("python dev");
        assert_eq!(
            expected_ports(&app, python, &[])
                .iter()
                .map(|port| port.port)
                .collect::<Vec<_>>(),
            vec![8000],
            "the Python dev is checked with the Python default, not the Node port"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolved_autostart_entries_store_every_source() {
        for source in [
            ScriptSource::Package,
            ScriptSource::Workspace,
            ScriptSource::Ahk,
            ScriptSource::Python,
        ] {
            let entry = AutostartApp::resolved("/tmp/app", "dev", source);
            assert_eq!(
                entry.source,
                Some(source),
                "a resolved entry is source-authoritative for {source:?}"
            );
        }
        let value = serde_json::to_value(AutostartApp::resolved(
            "/tmp/app",
            "dev",
            ScriptSource::Package,
        ))
        .expect("entry serializes");
        assert_eq!(
            value["source"], "package",
            "the package source is written, not omitted"
        );

        // Legacy entries without a source still load and stay source-less.
        let legacy: AutostartApp =
            serde_json::from_str(r#"{"partId":"/tmp/app","script":"dev"}"#).expect("legacy entry");
        assert_eq!(legacy.source, None);
    }

    #[test]
    fn known_autostart_reasons_carry_a_stable_code() {
        let event = AppAutostartEvent {
            part_id: "/tmp/app".into(),
            part_name: "app".into(),
            script: Some("dev".into()),
            outcome: AppAutostartOutcome::Skipped,
            reason: Some("script 'dev' is not a run script".into()),
            reason_code: Some(reason_codes::SCRIPT_NOT_RUN_KIND.into()),
            port: None,
            process: None,
        };
        let value = serde_json::to_value(&event).expect("event serializes");
        assert_eq!(value["reasonCode"], "scriptNotRunKind");
        assert_eq!(
            value["reason"], "script 'dev' is not a run script",
            "the raw text stays for older clients"
        );

        let mut unknown = event;
        unknown.reason_code = None;
        let value = serde_json::to_value(&unknown).expect("event serializes");
        assert!(
            value.get("reasonCode").is_none(),
            "an unknown reason omits the code and keeps the text"
        );
    }
}
