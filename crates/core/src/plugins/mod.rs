//! Plugin registry: the single `plugins/` layout for built-in plugins.
//!
//! `plugins/registry.toml` at the repo root is the one registry index.
//! This module embeds and parses it, owns the two plugin implementations
//! (`bridge` — the optional Node config-bridge, `ahk` — the native
//! AutoHotkey plugin), and builds the aggregated status payload the
//! server exposes as `plugins` in `/api/config`.
//!
//! The registry is descriptive only: runtime semantics (opt-in/out
//! toggles in `Config`, the hash-verified embedded bridge script, the
//! AHK classifier embedding, LAN-only exposure, no MCP/no public API)
//! are unchanged by this consolidation.

use serde::{Deserialize, Serialize};

use crate::config::{Config, ConfigBridgeMode};

pub mod ahk;
pub mod bridge;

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
}

/// Parse the embedded registry. A malformed embedded registry yields an
/// empty list (callers fall back to the legacy per-plugin status fields);
/// the file is compile-time controlled, so this is only a safety net.
pub fn plugin_registry() -> Vec<PluginDefinition> {
    toml::from_str::<RegistryFile>(REGISTRY_TOML)
        .map(|file| file.plugin)
        .unwrap_or_default()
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
}

/// Build the aggregated plugin status payload in registry order.
///
/// Each known registry id maps to its existing status function, so the
/// aggregated entries always agree with the legacy `bridgeStatus` /
/// `ahkStatus` response fields. Unknown ids are skipped.
pub fn plugins_status(config: &Config) -> Vec<PluginStatus> {
    let bridge = bridge::bridge_status(config);
    let ahk = ahk::ahk_status(config);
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
                    Some(status)
                }
                "ahk" => {
                    status.enabled = ahk.enabled;
                    status.available = ahk.available;
                    status.state = ahk.state.clone();
                    status.label = ahk.label.clone();
                    status.ahk = Some(ahk.clone());
                    Some(status)
                }
                _ => None,
            }
        })
        .collect()
}
