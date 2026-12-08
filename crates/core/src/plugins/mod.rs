//! Plugin registry: the single `plugins/` layout for built-in plugins.
//!
//! `plugins/registry.toml` at the repo root is the one registry index.
//! This module embeds and parses it, owns the plugin implementations
//! (`bridge` — the optional Node config-bridge, `ahk` — the native
//! AutoHotkey plugin, and the native technology detectors `node`, `rust`,
//! `python`, `docker`, `swift`, `go` under `plugins/<id>/classifier.rs`, each
//! embedded into core the ahk way via `include!`), and builds the
//! aggregated status payload the server exposes as `plugins` in
//! `/api/config`.
//!
//! Uniform detector contract (technology plugins): one registry entry per
//! plugin carrying a detection declaration (`markers`, `projectKind`); the
//! generic core scan asks each ENABLED detector in registry order whether
//! it matches a candidate directory (markers gate the dispatch, the
//! per-plugin classifier verifies and extracts name/version/framework/
//! scripts/dependency lists/compose services). Disabling a plugin means
//! its detector does not run: the candidate falls back to the next matching
//! plugin, or — when no enabled detector matches — to the core generic
//! git fallback (`ProjectKind::Generic` is core, not a plugin).
//!
//! Boundary: local-database detection stays a core cross-technology
//! service. It consumes the dependency lists and compose services the
//! enabled plugin classifiers produce (plus core env/Prisma/SQLite-file
//! signals) and owns the engine mapping; plugins never decide databases.
//!
//! Runtime semantics of the pre-existing plugins are unchanged: toggles in
//! `Config`, the hash-verified embedded bridge script, the AHK classifier
//! embedding, LAN-only exposure, no MCP/no public API.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::{Config, ConfigBridgeMode};

pub mod ahk;
pub mod bridge;
pub mod docker;
pub mod go;
pub mod node;
pub mod python;
pub mod runtime;
pub mod rust;
pub mod swift;

pub use runtime::PluginRuntimeStatus;

/// The single plugin registry (`plugins/registry.toml` at the repo root),
/// embedded at build time like the per-plugin files in `ahk.rs`/`bridge`.
const REGISTRY_TOML: &str = include_str!("../../../../plugins/registry.toml");

#[derive(Debug, Clone, Deserialize)]
struct RegistryFile {
    plugin: Vec<PluginDefinition>,
}

/// One registry entry from `plugins/registry.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginDefinition {
    /// Stable plugin id used by the aggregated payload (`config-bridge`, `ahk`).
    pub id: String,
    /// Settings plugin-card id (`data-plugin` in the UI).
    pub ui_id: String,
    /// i18n key for the plugin name.
    pub label_key: String,
    /// `external-node` or `native`.
    pub kind: String,
    /// `Config` field that toggles this plugin.
    pub config_key: String,
    pub windows_only: bool,
    /// Plugin folder under the repo-root `plugins/` directory.
    pub directory: String,
    /// `ProjectKind` this detector yields when it matches alone (empty for
    /// non-detector plugins such as `config-bridge`).
    #[serde(default)]
    pub project_kind: String,
    /// Detection declaration consumed by the generic core scan: plain file
    /// names that must exist in a candidate directory, or `*.ext` globs
    /// matched against directory entries. Empty for non-detector plugins.
    #[serde(default)]
    pub markers: Vec<String>,
}

/// Parse the embedded registry. A malformed embedded registry yields an
/// empty list (callers fall back to the legacy per-plugin status fields);
/// the file is compile-time controlled, so this is only a safety net.
pub fn plugin_registry() -> Vec<PluginDefinition> {
    toml::from_str::<RegistryFile>(REGISTRY_TOML)
        .map(|file| file.plugin)
        .unwrap_or_default()
}

/// Whether the registry entry's `configKey` toggle is on in `config`.
pub fn plugin_enabled(config: &Config, definition: &PluginDefinition) -> bool {
    match definition.config_key.as_str() {
        "configBridge" => !matches!(config.config_bridge, ConfigBridgeMode::Off),
        "ahkPlugin" => config.ahk_plugin,
        "langNode" => config.lang_node,
        "langRust" => config.lang_rust,
        "langPython" => config.lang_python,
        "langDocker" => config.lang_docker,
        "langSwift" => config.lang_swift,
        "langGo" => config.lang_go,
        _ => false,
    }
}

/// Generic scan dispatch gate: true when any declared marker is present in
/// `dir` — a plain name that exists, or a `*.ext` glob matching a directory
/// entry name. The plugin classifier still verifies the match (e.g. a lone
/// `project.yml` only counts when it is an XcodeGen spec).
pub fn markers_match(dir: &Path, markers: &[String]) -> bool {
    for marker in markers {
        if let Some(suffix) = marker.strip_prefix('*') {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    if let Some(name) = entry.file_name().to_str() {
                        if name.to_ascii_lowercase().ends_with(&suffix.to_ascii_lowercase()) {
                            return true;
                        }
                    }
                }
            }
        } else if dir.join(marker).exists() {
            return true;
        }
    }
    false
}

/// Extracts collected from the enabled plugin detectors for one candidate
/// directory, plus the matched registry definitions in registry order.
/// The generic core scan consumes this uniformly; it contains no
/// per-technology dispatch of its own.
#[derive(Default)]
pub struct DetectorOutcomes {
    /// Matched registry definitions, in registry order (classifier returned
    /// `Some`). Their declared `projectKind` values drive kind resolution.
    pub matched: Vec<PluginDefinition>,
    pub node: Option<node::NodeExtract>,
    pub rust: Option<rust::RustExtract>,
    pub python: Option<python::PythonExtract>,
    pub docker: Option<docker::DockerExtract>,
    pub swift: Option<swift::SwiftExtract>,
    pub go: Option<go::GoExtract>,
    pub ahk: Option<ahk::AhkExtract>,
}

impl DetectorOutcomes {
    pub fn matched_count(&self) -> usize {
        self.matched.len()
    }
}

/// One classifier result, internal to the dispatch table below.
enum DetectorExtract {
    Node(node::NodeExtract),
    Rust(rust::RustExtract),
    Python(python::PythonExtract),
    Docker(docker::DockerExtract),
    Swift(swift::SwiftExtract),
    Go(go::GoExtract),
    Ahk(ahk::AhkExtract),
}

/// The uniform dispatch table, keyed by registry plugin id. This is the
/// single place that maps a registry entry to its classifier: registry
/// markers gate the call (when the entry declares any), and the classifier
/// itself keeps its deeper verify/extract checks (e.g. a lone
/// non-XcodeGen `project.yml` does not classify as Swift). Disabled
/// detectors never reach a classifier.
fn classify_detector(
    definition: &PluginDefinition,
    dir: &Path,
    config: &Config,
) -> Option<DetectorExtract> {
    if !definition.markers.is_empty() && !markers_match(dir, &definition.markers) {
        return None;
    }
    match definition.id.as_str() {
        "node" => node::classify(dir, config).map(DetectorExtract::Node),
        "rust" => rust::classify(dir).map(DetectorExtract::Rust),
        "python" => python::classify(dir).map(DetectorExtract::Python),
        "docker" => docker::classify(dir).map(DetectorExtract::Docker),
        "swift" => swift::classify(dir).map(DetectorExtract::Swift),
        "go" => go::classify(dir).map(DetectorExtract::Go),
        "ahk" => ahk::classify(dir, config).map(DetectorExtract::Ahk),
        _ => None,
    }
}

/// Registry-driven detector dispatch: iterate the enabled plugin
/// definitions in registry order and invoke each classifier through the
/// table above. The matched definitions (registry order) are retained so
/// the scan can resolve the project kind from their declared
/// `projectKind` values instead of any hardcoded precedence.
pub fn dispatch_detectors(
    definitions: &[PluginDefinition],
    dir: &Path,
    config: &Config,
) -> DetectorOutcomes {
    let mut outcomes = DetectorOutcomes::default();
    for definition in definitions {
        if !plugin_enabled(config, definition) {
            continue;
        }
        let Some(extract) = classify_detector(definition, dir, config) else {
            continue;
        };
        match extract {
            DetectorExtract::Node(value) => outcomes.node = Some(value),
            DetectorExtract::Rust(value) => outcomes.rust = Some(value),
            DetectorExtract::Python(value) => outcomes.python = Some(value),
            DetectorExtract::Docker(value) => outcomes.docker = Some(value),
            DetectorExtract::Swift(value) => outcomes.swift = Some(value),
            DetectorExtract::Go(value) => outcomes.go = Some(value),
            DetectorExtract::Ahk(value) => outcomes.ahk = Some(value),
        }
        outcomes.matched.push(definition.clone());
    }
    outcomes
}

/// Lightweight enabled-detector match check for discovery predicates:
/// the same uniform rule as [`dispatch_detectors`] (enabled + registry
/// markers + classifier `Some`), stopping at the first match. Every
/// detector — Swift included — matches through its registry markers here;
/// deeper checks stay inside the classifiers.
pub fn any_detector_matches(
    definitions: &[PluginDefinition],
    dir: &Path,
    config: &Config,
) -> bool {
    definitions
        .iter()
        .filter(|definition| plugin_enabled(config, definition))
        .any(|definition| classify_detector(definition, dir, config).is_some())
}

/// Map a registry `projectKind` declaration to the core kind enum. This
/// mapping lives with the registry-side dispatch, not in the generic
/// scan, so the scan resolves kinds purely from registry data.
pub fn project_kind_from_registry(project_kind: &str) -> Option<crate::scan::ProjectKind> {
    match project_kind {
        "javascript" => Some(crate::scan::ProjectKind::Javascript),
        "rust" => Some(crate::scan::ProjectKind::Rust),
        "python" => Some(crate::scan::ProjectKind::Python),
        "go" => Some(crate::scan::ProjectKind::Go),
        "docker" => Some(crate::scan::ProjectKind::Docker),
        "swift" => Some(crate::scan::ProjectKind::Swift),
        "ahk" => Some(crate::scan::ProjectKind::Ahk),
        _ => None,
    }
}

/// Status of one native technology detector plugin. Same derivations the
/// aggregated payload exposes at the top level (`enabled`/`available`/
/// `state`/`label`): in-process detectors are available exactly when
/// enabled (no external runtime is required).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TechPluginStatus {
    pub enabled: bool,
    pub available: bool,
    pub state: String,
    pub label: String,
}

pub fn tech_status(enabled: bool) -> TechPluginStatus {
    if enabled {
        TechPluginStatus {
            enabled,
            available: true,
            state: "available".to_string(),
            label: "available".to_string(),
        }
    } else {
        TechPluginStatus {
            enabled,
            available: false,
            state: "disabled".to_string(),
            label: "disabled".to_string(),
        }
    }
}

/// Aggregated status for one registry plugin: the registry metadata plus
/// the live toggle/availability state and the plugin's detailed status
/// object (same shape as the legacy `bridgeStatus`/`ahkStatus` fields).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginStatus {
    pub id: String,
    pub ui_id: String,
    pub label_key: String,
    pub kind: String,
    pub config_key: String,
    pub windows_only: bool,
    pub directory: String,
    /// Whether the plugin toggle is on in config.
    pub enabled: bool,
    /// Whether the plugin can actually be used right now.
    pub available: bool,
    pub state: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge: Option<bridge::BridgeStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ahk: Option<ahk::AhkStatus>,
    /// Additive runtime probe (tool presence + version). Absent means
    /// "unknown" (older server, or the docker cache was never warmed) —
    /// never read absence as not-installed. Absent for plugins without a
    /// probe (currently `go`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<runtime::PluginRuntimeStatus>,
}

/// Build the aggregated plugin status payload in registry order.
///
/// Each known registry id maps to its existing status function, so the
/// aggregated entries always agree with the legacy `bridgeStatus` /
/// `ahkStatus` response fields. Unknown ids are skipped.
pub fn plugins_status(config: &Config) -> Vec<PluginStatus> {
    let bridge = bridge::bridge_status(config);
    let ahk = ahk::ahk_status(config);
    // Runtime probes (additive `runtime` field): node probe is shared by
    // the config-bridge and node cards (60 s cache); rust/python/swift
    // probes are cached sync spawns; docker only reads the
    // refresher-warmed cache here, so a cold/expired docker cache yields
    // `runtime: None` ("unknown"), never a false not-detected.
    let node_runtime = runtime::node_runtime();
    let ahk_runtime = runtime::ahk_runtime(&ahk);
    let rust_runtime = runtime::rust_runtime();
    let python_runtime = runtime::python_runtime();
    let docker_runtime = docker::docker_runtime_cached();
    let swift_runtime = runtime::swift_runtime();
    let tech: Vec<(&str, TechPluginStatus)> = vec![
        ("node", node::status(config)),
        ("rust", rust::status(config)),
        ("python", python::status(config)),
        ("docker", docker::status(config)),
        ("swift", swift::status(config)),
        ("go", go::status(config)),
    ];
    plugin_registry()
        .into_iter()
        .filter_map(|definition| {
            let id = definition.id.clone();
            let mut status = PluginStatus {
                enabled: false,
                available: false,
                state: String::new(),
                label: String::new(),
                bridge: None,
                ahk: None,
                runtime: None,
                id: definition.id,
                ui_id: definition.ui_id,
                label_key: definition.label_key,
                kind: definition.kind,
                config_key: definition.config_key,
                windows_only: definition.windows_only,
                directory: definition.directory,
            };
            match id.as_str() {
                "config-bridge" => {
                    status.enabled = !matches!(config.config_bridge, ConfigBridgeMode::Off);
                    status.available = bridge.available;
                    status.state = bridge.state.clone();
                    status.label = bridge.label.clone();
                    status.bridge = Some(bridge.clone());
                    status.runtime = Some(node_runtime.clone());
                    Some(status)
                }
                "ahk" => {
                    status.enabled = ahk.enabled;
                    status.available = ahk.available;
                    status.state = ahk.state.clone();
                    status.label = ahk.label.clone();
                    status.ahk = Some(ahk.clone());
                    status.runtime = Some(ahk_runtime.clone());
                    Some(status)
                }
                _ => tech.iter().find(|(tech_id, _)| *tech_id == id).map(|(_, tech)| {
                    status.enabled = tech.enabled;
                    status.available = tech.available;
                    status.state = tech.state.clone();
                    status.label = tech.label.clone();
                    status.runtime = match id.as_str() {
                        "node" => Some(node_runtime.clone()),
                        "rust" => Some(rust_runtime.clone()),
                        "python" => Some(python_runtime.clone()),
                        "docker" => docker_runtime.clone(),
                        "swift" => Some(swift_runtime.clone()),
                        // No runtime probe for go (out of scope): absent
                        // `runtime` reads as "unknown", not "missing".
                        _ => None,
                    };
                    status
                }),
            }
        })
        .collect()
}
