use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeStatus {
    pub mode: ConfigBridgeMode,
    pub available: bool,
    pub node: bool,
    pub plugin: bool,
    pub label: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NodeInfo {
    pub path: PathBuf,
    pub version: Option<String>,
}

pub fn bridge_status(config: &Config) -> BridgeStatus {
    let mode = config.config_bridge;
    let plugin_path = verified_plugin();
    let plugin_error = if mode.is_off() {
        None
    } else if !embedded_verified() {
        Some(HASH_MISMATCH_ERROR.to_string())
    } else if plugin_path.is_none() {
        unverified_plugin_error().or_else(|| {
            ensure_plugin().err().map(|err| {
                format!("The config-bridge plugin could not be written: {err}")
            })
        })
    } else {
        None
    };
    let info = probe_node();
    let node = info.is_some();
    let plugin = plugin_path.is_some();
    let opted_in = config.has_bridge_opt_ins();
    let node_version = info.as_ref().and_then(|item| item.version.clone());
    let node_path = info.as_ref().map(|item| display_path(&item.path));
    let (state, label, error) = if matches!(mode, ConfigBridgeMode::Off) {
        ("disabled", "disabled".to_string(), None)
    } else if let Some(err) = plugin_error.clone().filter(|_| !plugin) {
        ("error", format!("error: {err}"), Some(err))
    } else if !node {
        ("node-missing", "Node missing".to_string(), None)
    } else if !plugin {
        ("plugin-missing", "plugin missing".to_string(), None)
    } else if !opted_in {
        (
            "opt-in-required",
            "opt-in required per root/project".to_string(),
            None,
        )
    } else if let Some(version) = &node_version {
        ("available", format!("available · Node {version}"), None)
    } else {
        ("available", "available".to_string(), None)
    };
    BridgeStatus {
        mode,
        available: node && plugin && opted_in && !matches!(mode, ConfigBridgeMode::Off),
        node,
        plugin,
        label,
        state: state.to_string(),
        node_version,
        node_path,
        error,
    }
}

pub fn plugin_dir() -> PathBuf {
    config_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("plugins")
        .join("config-bridge")
}

pub fn cache_path() -> PathBuf {
    config_path().with_file_name("bridge-cache.json")
}
