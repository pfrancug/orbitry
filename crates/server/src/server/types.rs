use super::*;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectsResponse {
    pub(crate) groups: Vec<RepoGroup>,
    pub(crate) projects: Vec<Project>,
    pub(crate) warnings: Vec<Warning>,
    pub(crate) scan: ScanStatus,
    pub(crate) app_autostart: AppAutostartReport,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) compose: Vec<ComposeProject>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConfigResponse {
    #[serde(flatten)]
    pub(crate) config: Config,
    pub(crate) default_patterns: Vec<DefaultPattern>,
    pub(crate) bridge_status: BridgeStatus,
    pub(crate) ahk_status: AhkStatus,
    /// Aggregated plugin statuses (single `plugins` registry payload).
    /// Additive: the legacy `bridgeStatus`/`ahkStatus` fields above stay.
    pub(crate) plugins: Vec<PluginStatus>,
    pub(crate) autostart: AutostartStatus,
    /// True when a LAN password hash is stored (hash itself is never sent).
    pub(crate) lan_password_set: bool,
    /// Private IPv4 dashboard URLs for this machine.
    pub(crate) lan_urls: Vec<String>,
    /// Whether this process is currently bound to private LAN addresses.
    pub(crate) lan_bound: bool,
    /// True when saved LAN preference differs from the live bind — restart Orbitry.
    pub(crate) lan_restart_required: bool,
}

#[derive(Serialize)]
pub(crate) struct DefaultPattern {
    pub(crate) kind: orbitry_core::ScriptKind,
    pub(crate) pattern: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunsResponse {
    pub(crate) runs: Vec<Run>,
    pub(crate) warnings: Vec<Warning>,
    pub(crate) app_autostart: AppAutostartReport,
}
