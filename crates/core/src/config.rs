use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::scripts::ScriptSource;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptKind {
    Dev,
    Preview,
    Build,
    Other,
}

impl ScriptKind {
    /// Run kinds are the scripts that start the app (dev/preview). Build and
    /// other scripts are listed so the user can run them manually, and are
    /// never eligible as the default run action. Autostart eligibility is
    /// decided per script (`DetectedScript::is_autostart_eligible`): run
    /// kinds, plus `Other` scripts a plugin marked autostart-eligible at
    /// registration — never `Build`.
    pub fn is_run_kind(self) -> bool {
        matches!(self, Self::Dev | Self::Preview)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptScope {
    Fe,
    Be,
    Shared,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptPattern {
    pub kind: ScriptKind,
    pub scope: ScriptScope,
    pub pattern: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortOverride {
    pub part_id: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_url: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ignore: bool,
}

impl PortOverride {
    pub fn matches_part(&self, part_id: &str) -> bool {
        paths_equal(&self.part_id, part_id)
    }
}

/// Node.js plugin toggle. Plain on/off; the default is Off. Even when On,
/// the bridge runs for a root/project only when that root or project is
/// explicitly listed in `bridge_opt_in_roots` / `bridge_opt_in_projects`.
/// Older `"auto"` values parse as Off (see the migration in `load_config`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfigBridgeMode {
    On,
    #[default]
    Off,
}

impl ConfigBridgeMode {
    pub fn is_off(self) -> bool {
        matches!(self, Self::Off)
    }
}

impl<'de> Deserialize<'de> for ConfigBridgeMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        match raw.trim().to_ascii_lowercase().as_str() {
            "on" => Ok(Self::On),
            // "auto"/"" are accepted so older configs parse; they mean Off —
            // the bridge is opt-in per root/project, never automatic.
            "off" | "auto" | "" => Ok(Self::Off),
            other => Err(serde::de::Error::unknown_variant(
                other,
                &["on", "off"],
            )),
        }
    }
}

fn default_true() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_true(value: &bool) -> bool {
    *value
}

/// Which "Open in …" actions appear in the details panel.
/// Missing fields (and missing `openIn` entirely) default to visible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenInTargets {
    #[serde(default = "default_true")]
    pub terminal: bool,
    #[serde(default = "default_true")]
    pub vscode: bool,
    #[serde(default = "default_true")]
    pub cursor: bool,
    #[serde(default = "default_true")]
    pub explorer: bool,
}

impl Default for OpenInTargets {
    fn default() -> Self {
        Self {
            terminal: true,
            vscode: true,
            cursor: true,
            explorer: true,
        }
    }
}

impl OpenInTargets {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn any_enabled(&self) -> bool {
        self.terminal || self.vscode || self.cursor || self.explorer
    }
}

fn default_log_limit_mb() -> u32 {
    crate::logs::DEFAULT_LOG_LIMIT_MB
}

/// Per-app autostart entry. `script` is the package/AHK/Python script name to
/// run; `source` disambiguates a name shared by different plugins and stays
/// optional so older configs keep resolving by name alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutostartApp {
    #[serde(rename = "partId")]
    pub part_id: String,
    pub script: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ScriptSource>,
}

impl<'de> Deserialize<'de> for AutostartApp {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Legacy(String),
            Entry {
                #[serde(rename = "partId", alias = "part_id")]
                part_id: String,
                #[serde(default)]
                script: String,
                #[serde(default)]
                source: Option<ScriptSource>,
            },
        }
        match Raw::deserialize(deserializer)? {
            Raw::Legacy(part_id) => Ok(Self {
                part_id,
                script: String::new(),
                source: None,
            }),
            Raw::Entry {
                part_id,
                script,
                source,
            } => Ok(Self {
                part_id,
                script,
                source,
            }),
        }
    }
}

impl AutostartApp {
    pub fn new(part_id: impl Into<String>, script: impl Into<String>) -> Self {
        Self {
            part_id: part_id.into(),
            script: script.into(),
            source: None,
        }
    }

    /// Resolved entry that stores the exact script source for every source
    /// (including `Package`), so a same-name script from another plugin can
    /// never be picked after a rescan. `source` stays optional on the wire so
    /// older configs (which omit it) keep loading.
    pub fn resolved(
        part_id: impl Into<String>,
        script: impl Into<String>,
        source: ScriptSource,
    ) -> Self {
        Self {
            part_id: part_id.into(),
            script: script.into(),
            source: Some(source),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default)]
    pub roots: Vec<String>,
    #[serde(default)]
    pub script_patterns: Vec<ScriptPattern>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub port_overrides: Vec<PortOverride>,
    #[serde(default)]
    pub config_bridge: ConfigBridgeMode,
    /// Roots explicitly opted in to bridge execution. Empty (the default for
    /// older configs) means the bridge never runs for any root. A project
    /// under one of these roots (canonical prefix) is opted in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bridge_opt_in_roots: Vec<String>,
    /// Individual project directories explicitly opted in to bridge
    /// execution, independent of their root. Empty by default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bridge_opt_in_projects: Vec<String>,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub auto_check_updates: bool,
    #[serde(default = "default_log_limit_mb")]
    pub log_limit_mb: u32,
    /// Apps to start when Orbitry starts. Present from 0.15.1 as
    /// `{ partId, script }` objects. Legacy bare id strings still deserialize
    /// (script empty) and are resolved or pruned against the inventory.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub autostart_apps: Vec<AutostartApp>,
    /// Desktop notifications for app crashes and red health. Off by default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub desktop_notifications: bool,
    /// Project ids (canonical group ids / display paths) that should produce
    /// no notices or warnings in the dashboard or as desktop notifications.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignored_projects: Vec<String>,
    /// Which Open-in actions are shown in the details panel. Defaults keep
    /// every target visible so older configs and first runs look unchanged.
    #[serde(default, skip_serializing_if = "OpenInTargets::is_default")]
    pub open_in: OpenInTargets,
    /// When true, models attribution also scans documentation Markdown
    /// (`README*.md`, `docs/**/*.md`). Default false so docs mentions do not
    /// attribute models. Older configs omit the field and keep the default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub models_include_docs: bool,
    /// AutoHotkey plugin (Windows). Default on; older configs omit it and keep
    /// the default. On non-Windows hosts the plugin stays unavailable.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub ahk_plugin: bool,
    /// Technology detector plugins (`plugins/<id>/`). Each defaults to
    /// enabled; older configs omit them and keep the defaults. Disabling a
    /// detector means its classifier does not run during scan (see
    /// `plugins/mod.rs` for the exact fallback semantics).
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub lang_node: bool,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub lang_rust: bool,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub lang_python: bool,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub lang_docker: bool,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub lang_swift: bool,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub lang_go: bool,
    /// Git-only discovery gate. Default true; older configs omit it and load
    /// as true (only directories with a `.git` entry under a root are
    /// candidates). Setting it false restores marker-based discovery.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub scan_git_only: bool,
    /// When true, the HTTP server should bind on all interfaces so the LAN can
    /// reach the dashboard. Requires a LAN password. Older configs omit it
    /// (treated as false — loopback only). Present from 0.16.0.
    #[serde(default, skip_serializing_if = "is_false")]
    pub lan_access: bool,
    /// Argon2 password hash for LAN access. Never send this to the UI; the API
    /// clears it before responding and exposes `lanPasswordSet` instead.
    /// Older configs omit it (empty — LAN cannot be enabled). Present from 0.16.0.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub lan_password_hash: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            script_patterns: Vec::new(),
            port_overrides: Vec::new(),
            config_bridge: ConfigBridgeMode::Off,
            bridge_opt_in_roots: Vec::new(),
            bridge_opt_in_projects: Vec::new(),
            auto_check_updates: true,
            log_limit_mb: default_log_limit_mb(),
            autostart_apps: Vec::new(),
            desktop_notifications: false,
            ignored_projects: Vec::new(),
            open_in: OpenInTargets::default(),
            models_include_docs: false,
            ahk_plugin: true,
            lang_node: true,
            lang_rust: true,
            lang_python: true,
            lang_docker: true,
            lang_swift: true,
            lang_go: true,
            scan_git_only: true,
            lan_access: false,
            lan_password_hash: String::new(),
        }
    }
}

impl Config {
    pub fn lan_password_set(&self) -> bool {
        !self.lan_password_hash.trim().is_empty()
    }

    /// LAN bind is only effective when access is on and a password exists.
    pub fn lan_bind_enabled(&self) -> bool {
        self.lan_access && self.lan_password_set()
    }

    pub fn with_root(mut self, root: impl Into<String>) -> Self {
        let root = root.into();
        if !self
            .roots
            .iter()
            .any(|existing| paths_equal(existing, &root))
        {
            self.roots.push(root);
        }
        self
    }

    pub fn normalize_autostart_apps(&mut self) {
        let mut unique: Vec<AutostartApp> = Vec::new();
        for mut entry in self.autostart_apps.drain(..) {
            entry.part_id = entry.part_id.trim().to_string();
            entry.script = entry.script.trim().to_string();
            if entry.part_id.is_empty() {
                continue;
            }
            if let Some(existing) = unique
                .iter_mut()
                .find(|item| paths_equal(&item.part_id, &entry.part_id))
            {
                // Last write wins for the script when the same part appears twice.
                if !entry.script.is_empty() {
                    existing.script = entry.script;
                    // A later duplicate without a source is a legacy row: keep
                    // the source already resolved for this app instead of
                    // clearing it. Mirrors `appAutostartEntries` in the UI.
                    if let Some(source) = entry.source {
                        existing.source = Some(source);
                    }
                }
                continue;
            }
            unique.push(entry);
        }
        self.autostart_apps = unique;
    }

    pub fn normalize_ignored_projects(&mut self) {
        normalize_id_list(&mut self.ignored_projects);
    }

    pub fn ignores_project(&self, group_id: &str, path: &str, name: &str) -> bool {
        self.ignored_projects.iter().any(|id| {
            paths_equal(id, group_id) || paths_equal(id, path) || id == name
        })
    }

    pub fn normalize_bridge_opt_ins(&mut self) {
        normalize_id_list(&mut self.bridge_opt_in_roots);
        normalize_id_list(&mut self.bridge_opt_in_projects);
    }

    /// True when any root or project was explicitly opted in to bridge execution.
    pub fn has_bridge_opt_ins(&self) -> bool {
        !self.bridge_opt_in_roots.is_empty() || !self.bridge_opt_in_projects.is_empty()
    }
}

fn normalize_id_list(ids: &mut Vec<String>) {
    let mut unique: Vec<String> = Vec::new();
    for id in ids.drain(..) {
        let id = id.trim().to_string();
        if id.is_empty() {
            continue;
        }
        if !unique.iter().any(|existing| paths_equal(existing, &id)) {
            unique.push(id);
        }
    }
    *ids = unique;
}

pub fn config_path() -> PathBuf {
    let dir = dirs::config_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".orbitry")
        })
        .join("orbitry");
    dir.join("config.json")
}

/// Runtime file used to tell a second Orbitry instance which port is live.
pub fn instance_path() -> PathBuf {
    config_path().with_file_name("instance.json")
}

/// Missing file (first run) is an `Ok` default config. A present file that
/// cannot be read or parsed is an `Err` — callers must not silently treat
/// it as defaults; the server logs it and surfaces a warning instead.
pub fn load_config(path: &Path) -> CoreResult<Config> {
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Config::default());
        }
        Err(err) => return Err(CoreError::read(path, err)),
    };
    let data = strip_bom(&data);
    let mut value: serde_json::Value =
        serde_json::from_slice(data).map_err(|err| CoreError::parse(path, err))?;
    let migrated = migrate_config_value(&mut value);
    let config: Config =
        serde_json::from_value(value).map_err(|err| CoreError::parse(path, err))?;
    let mut config = config;
    config.normalize_bridge_opt_ins();
    if migrated {
        // Persist on/off so older "auto" does not linger on disk.
        if let Err(err) = save_config(path, &config) {
            eprintln!("orbitry: config: saving migrated config failed: {err}");
        }
    }
    Ok(config)
}

/// Rewrite legacy plugin values in a parsed config JSON object.
/// Returns true when the value was changed and should be saved.
fn migrate_config_value(value: &mut serde_json::Value) -> bool {
    let Some(obj) = value.as_object_mut() else {
        return false;
    };
    let mut changed = false;
    let bridge = obj
        .get("configBridge")
        .and_then(|item| item.as_str())
        .unwrap_or("");
    if bridge.eq_ignore_ascii_case("auto") {
        // Legacy "auto" no longer enables the bridge: execution requires an
        // explicit opt-in per root/project. Rewrite to plain "off" on load.
        obj.insert(
            "configBridge".to_string(),
            serde_json::Value::String("off".to_string()),
        );
        changed = true;
    }
    changed
}

pub fn save_config(path: &Path, config: &Config) -> CoreResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| CoreError::io("create", parent.to_path_buf(), err))?;
    }
    let json = serde_json::to_string_pretty(config)?;
    // Atomic replace (same tmp+rename pattern as the scan cache): a
    // crash mid-write leaves the previous config intact instead of a
    // truncated file.
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json + "\n")
        .map_err(|err| CoreError::io("write", tmp.clone(), err))?;
    if path.exists() {
        if let Err(err) = fs::remove_file(path) {
            let _ = fs::remove_file(&tmp);
            return Err(CoreError::io("replace", path.to_path_buf(), err));
        }
    }
    fs::rename(&tmp, path).map_err(|err| {
        let _ = fs::remove_file(&tmp);
        CoreError::io("rename", path.to_path_buf(), err)
    })
}

pub fn default_kind_patterns() -> Vec<(ScriptKind, &'static str)> {
    vec![
        (ScriptKind::Dev, "dev"),
        (ScriptKind::Dev, "dev:*"),
        (ScriptKind::Preview, "preview"),
        (ScriptKind::Preview, "preview:*"),
        (ScriptKind::Preview, "start"),
        (ScriptKind::Preview, "start:*"),
        (ScriptKind::Build, "build"),
        (ScriptKind::Build, "build:*"),
    ]
}

pub fn pattern_matches(pattern: &str, name: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    if let Some(prefix) = pattern.strip_suffix('*') {
        if prefix.is_empty() {
            return true;
        }
        name.starts_with(prefix)
    } else {
        name.eq_ignore_ascii_case(pattern)
    }
}

pub fn display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_string()
}

pub fn paths_equal(a: &str, b: &str) -> bool {
    let na = normalize_path_str(a);
    let nb = normalize_path_str(b);
    if cfg!(windows) {
        na.eq_ignore_ascii_case(&nb)
    } else {
        na == nb
    }
}

pub fn normalize_path_str(path: &str) -> String {
    path.strip_prefix(r"\\?\")
        .unwrap_or(path)
        .replace('/', r"\")
        .trim_end_matches(['\\', '/'])
        .to_string()
}

pub fn strip_bom(data: &[u8]) -> &[u8] {
    if data.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &data[3..]
    } else {
        data
    }
}

pub fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_autostart_without_a_source_keeps_the_known_source() {
        let mut config = Config {
            autostart_apps: vec![
                AutostartApp::resolved("/tmp/app", "dev", ScriptSource::Python),
                AutostartApp::new("/tmp/app", "dev"),
            ],
            ..Config::default()
        };
        config.normalize_autostart_apps();
        assert_eq!(config.autostart_apps.len(), 1);
        assert_eq!(config.autostart_apps[0].script, "dev");
        assert_eq!(
            config.autostart_apps[0].source,
            Some(ScriptSource::Python),
            "a later legacy duplicate must not clear the resolved source"
        );
    }

    #[test]
    fn duplicate_autostart_with_a_source_updates_the_source() {
        let mut config = Config {
            autostart_apps: vec![
                AutostartApp::resolved("/tmp/app", "dev", ScriptSource::Python),
                AutostartApp::resolved("/tmp/app", "dev", ScriptSource::Package),
            ],
            ..Config::default()
        };
        config.normalize_autostart_apps();
        assert_eq!(config.autostart_apps.len(), 1);
        assert_eq!(config.autostart_apps[0].script, "dev");
        assert_eq!(config.autostart_apps[0].source, Some(ScriptSource::Package));
    }
}
