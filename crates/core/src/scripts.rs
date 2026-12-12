use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::{
    default_kind_patterns, display_path, pattern_matches, ScriptKind, ScriptPattern, ScriptScope,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptSource {
    #[default]
    Package,
    /// Legacy: older scans moved root `-w` / `--filter` scripts onto workspace
    /// parts with this source. Kept so old `scan-cache.json` / `runs.json`
    /// still deserialize; new scans no longer produce it.
    Workspace,
    /// Top-level `.ahk` script from the AutoHotkey plugin. Present from 0.14.0.
    Ahk,
    /// Runnable script produced by the Python plugin. Its `command` is the
    /// exact interpreter line and is spawned directly, not through a package
    /// manager. Present from Unreleased.
    Python,
}

impl ScriptSource {
    /// Stable short identifier for internal keys (log-retention buckets and
    /// caches). Matches the serialized lowercase value; it is not an API.
    pub fn key(self) -> &'static str {
        match self {
            ScriptSource::Package => "package",
            ScriptSource::Workspace => "workspace",
            ScriptSource::Ahk => "ahk",
            ScriptSource::Python => "python",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedScript {
    pub name: String,
    pub command: String,
    pub kind: ScriptKind,
    pub scope: ScriptScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default)]
    pub source: ScriptSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Required AutoHotkey major (`v1` / `v2`) when `source` is Ahk. Present from 0.14.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ahk_version: Option<String>,
    /// Why this script cannot be started. Present from 0.14.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    /// Generic autostart-eligibility marker set by a plugin at registration
    /// time (see `plugins/`). Core and the UI only read this flag; they do
    /// not know which plugin declared it. Default false so older payloads
    /// and caches load unchanged.
    #[serde(default, skip_serializing_if = "is_false")]
    pub autostart_eligible: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl DetectedScript {
    /// Autostart eligibility: run kinds (dev/preview), plus `Other` scripts a
    /// plugin marked autostart-eligible at registration (`autostart_eligible`,
    /// see `plugins/`). Build and generic `Other` scripts stay ineligible,
    /// and a blocked script is never picked. Mirrored exactly by
    /// `isAutostartEligible` in the UI.
    pub fn is_autostart_eligible(&self) -> bool {
        if self
            .blocked_reason
            .as_deref()
            .is_some_and(|reason| !reason.trim().is_empty())
        {
            return false;
        }
        self.kind.is_run_kind() || (self.kind == ScriptKind::Other && self.autostart_eligible)
    }

    pub fn display_label(&self) -> String {
        if let Some(label) = &self.label {
            if !label.is_empty() {
                return label.clone();
            }
        }
        self.name.clone()
    }
}

const FE_DEPS: &[&str] = &[
    "vite",
    "next",
    "nuxt",
    "react",
    "react-dom",
    "vue",
    "svelte",
    "sveltekit",
    "@remix-run/react",
    "@sveltejs/kit",
    "@angular/core",
    "gatsby",
    "astro",
    "preact",
    "solid-js",
    "@vitejs/plugin-react",
];

const BE_DEPS: &[&str] = &[
    "hono",
    "express",
    "fastify",
    "koa",
    "@nestjs/core",
    "fastapi",
    "elysia",
    "oak",
    "polka",
    "restify",
    "socket.io",
];

const FE_NAME_HINTS: &[&str] = &["web", "ui", "frontend", "client", "site", "app-web"];
const BE_NAME_HINTS: &[&str] = &["api", "server", "backend", "svc", "service", "worker"];
const SHARED_NAME_HINTS: &[&str] = &["all", "full", "stack", "monorepo"];
const FE_FOLDERS: &[&str] = &[
    "web",
    "frontend",
    "ui",
    "client",
    "site",
    "app",
    "apps/web",
    "apps/frontend",
    "apps/ui",
];
const BE_FOLDERS: &[&str] = &[
    "server",
    "api",
    "backend",
    "svc",
    "service",
    "apps/api",
    "apps/server",
    "apps/backend",
];

pub fn detect_scripts(
    scripts: &[(String, String)],
    custom: &[ScriptPattern],
    package_dir: &Path,
    dep_names: &BTreeSet<String>,
) -> Vec<DetectedScript> {
    let mut detected = Vec::new();
    for (name, command) in scripts {
        let (matched_kind, custom_scope) =
            match_script(name, custom).unwrap_or((ScriptKind::Other, None));
        // Name patterns map bare `start` to preview (for `next start` and friends).
        // Plain `node server.js` / similar is a live server, not a build preview.
        let kind = refine_script_kind(name, command, matched_kind, custom_scope.is_some());
        let scope =
            custom_scope.unwrap_or_else(|| classify_scope(name, package_dir, dep_names));
        detected.push(DetectedScript {
            name: name.clone(),
            command: command.clone(),
            kind,
            scope,
            cwd: Some(display_path(package_dir)),
            source: ScriptSource::Package,
            source_name: None,
            label: None,
            ahk_version: None,
            blocked_reason: None,
            autostart_eligible: false,
        });
    }
    detected
}

/// Reclassify name-matched preview scripts that are really live servers.
/// Custom patterns are left alone so Settings overrides stay authoritative.
fn refine_script_kind(
    name: &str,
    command: &str,
    kind: ScriptKind,
    from_custom: bool,
) -> ScriptKind {
    if from_custom || kind != ScriptKind::Preview {
        return kind;
    }
    let lower_name = name.to_ascii_lowercase();
    if lower_name == "preview" || lower_name.starts_with("preview:") || lower_name.starts_with("preview-")
    {
        return ScriptKind::Preview;
    }
    if is_framework_preview_command(command) {
        ScriptKind::Preview
    } else {
        // `start` / `start:*` that is not a framework preview → treat as dev/serve.
        ScriptKind::Dev
    }
}

fn is_framework_preview_command(command: &str) -> bool {
    let c = command.to_ascii_lowercase();
    let tokens = split_command_tokens(&c);
    if tokens.iter().any(|t| *t == "vite") && tokens.iter().any(|t| *t == "preview") {
        return true;
    }
    if tokens.iter().any(|t| *t == "astro") && tokens.iter().any(|t| *t == "preview") {
        return true;
    }
    if tokens.iter().any(|t| *t == "next") && tokens.iter().any(|t| *t == "start") {
        return true;
    }
    if tokens.iter().any(|t| *t == "nuxt") && tokens.iter().any(|t| *t == "start") {
        return true;
    }
    if tokens.iter().any(|t| *t == "remix-serve" || t.ends_with("/remix-serve")) {
        return true;
    }
    c.contains("vite preview")
        || c.contains("astro preview")
        || c.contains("next start")
        || c.contains("nuxt start")
        || c.contains("remix-serve")
}

fn split_command_tokens(command: &str) -> Vec<&str> {
    command
        .split(|ch: char| ch.is_whitespace() || matches!(ch, '&' | '|' | ';' | '='))
        .filter(|part| !part.is_empty())
        .collect()
}

fn match_script(name: &str, custom: &[ScriptPattern]) -> Option<(ScriptKind, Option<ScriptScope>)> {
    for pattern in custom {
        if pattern_matches(&pattern.pattern, name) {
            return Some((pattern.kind, Some(pattern.scope)));
        }
    }
    for (kind, pattern) in default_kind_patterns() {
        if pattern_matches(pattern, name) {
            return Some((kind, None));
        }
    }
    None
}

pub fn classify_scope(
    script_name: &str,
    package_dir: &Path,
    dep_names: &BTreeSet<String>,
) -> ScriptScope {
    let lower = script_name.to_ascii_lowercase();
    let token_source = lower.replace(':', " ").replace(['_', '-', '/'], " ");
    let tokens: Vec<&str> = token_source.split_whitespace().collect();

    if tokens.iter().any(|token| SHARED_NAME_HINTS.contains(token)) {
        return ScriptScope::Shared;
    }
    if tokens.iter().any(|token| FE_NAME_HINTS.contains(token)) {
        return ScriptScope::Fe;
    }
    if tokens.iter().any(|token| BE_NAME_HINTS.contains(token)) {
        return ScriptScope::Be;
    }

    if let Some(folder) = folder_scope(package_dir) {
        return folder;
    }

    let has_fe = has_any_dep(dep_names, FE_DEPS);
    let has_be = has_any_dep(dep_names, BE_DEPS);
    match (has_fe, has_be) {
        (true, true) => ScriptScope::Shared,
        (true, false) => ScriptScope::Fe,
        (false, true) => ScriptScope::Be,
        (false, false) => ScriptScope::Shared,
    }
}

fn folder_scope(package_dir: &Path) -> Option<ScriptScope> {
    let name = package_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if FE_FOLDERS.iter().any(|folder| *folder == name) {
        return Some(ScriptScope::Fe);
    }
    if BE_FOLDERS.iter().any(|folder| *folder == name) {
        return Some(ScriptScope::Be);
    }

    let rendered = package_dir
        .iter()
        .rev()
        .take(3)
        .filter_map(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .collect::<Vec<_>>();
    let suffix = rendered.iter().rev().cloned().collect::<Vec<_>>().join("/");
    if FE_FOLDERS.iter().any(|folder| suffix.ends_with(folder)) {
        return Some(ScriptScope::Fe);
    }
    if BE_FOLDERS.iter().any(|folder| suffix.ends_with(folder)) {
        return Some(ScriptScope::Be);
    }
    None
}

pub fn has_any_dep(dep_names: &BTreeSet<String>, candidates: &[&str]) -> bool {
    candidates.iter().any(|dep| dep_names.contains(*dep))
}

/// If `command` targets a workspace package (`-w`, `--workspace`, `--filter`,
/// or `yarn workspace`), return that package name or relative path.
/// Kept for callers that inspect commands; root scripts are no longer moved
/// onto workspace parts based on this.
#[allow(dead_code)]
pub fn workspace_target(command: &str) -> Option<String> {
    let tokens = split_command(command);
    if tokens.is_empty() {
        return None;
    }
    let mut i = 0;
    while i < tokens.len() {
        let token = tokens[i].as_str();
        if token == "-w" || token == "--workspace" || token == "--filter" {
            if let Some(value) = tokens.get(i + 1) {
                return Some(clean_workspace_name(value));
            }
        }
        if let Some(value) = token
            .strip_prefix("--workspace=")
            .or_else(|| token.strip_prefix("--filter="))
            .or_else(|| token.strip_prefix("-w="))
        {
            return Some(clean_workspace_name(value));
        }
        if token == "workspace" && i > 0 {
            let prev = tokens[i - 1].as_str();
            let prev_name = prev.rsplit(['/', '\\']).next().unwrap_or(prev).to_ascii_lowercase();
            if prev_name == "yarn" || prev_name == "yarn.cmd" || prev_name == "yarn.exe" {
                if let Some(value) = tokens.get(i + 1) {
                    return Some(clean_workspace_name(value));
                }
            }
        }
        i += 1;
    }
    None
}

#[allow(dead_code)]
fn clean_workspace_name(value: &str) -> String {
    let trimmed = value.trim().trim_matches('"').trim_matches('\'');
    let trimmed = trimmed.strip_prefix("./").unwrap_or(trimmed);
    trimmed.replace('\\', "/").trim_matches('/').to_string()
}

#[allow(dead_code)]
fn split_command(command: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in command.chars() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            continue;
        }
        if ch.is_whitespace() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.push(ch);
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Find a script by name. When the caller knows the plugin source, the match
/// must be exact: a same-name script from another plugin is a different
/// script, so there is no name-only fallback (which would start or stop the
/// wrong process). Only a source-less caller (older API payloads and stored
/// autostart entries) resolves by name alone.
pub fn find_script_by_name<'a>(
    scripts: &'a [DetectedScript],
    name: &str,
    source: Option<ScriptSource>,
) -> Option<&'a DetectedScript> {
    match source {
        Some(source) => scripts
            .iter()
            .find(|script| script.name == name && script.source == source),
        None => scripts.iter().find(|script| script.name == name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(name: &str, source: ScriptSource) -> DetectedScript {
        DetectedScript {
            name: name.into(),
            command: "cmd".into(),
            kind: ScriptKind::Dev,
            scope: ScriptScope::Shared,
            cwd: None,
            source,
            source_name: None,
            label: None,
            ahk_version: None,
            blocked_reason: None,
            autostart_eligible: false,
        }
    }

    #[test]
    fn script_lookup_is_exact_for_source_aware_callers() {
        // A Node `dev` and a Python `dev` are different scripts.
        let scripts = vec![
            script("dev", ScriptSource::Package),
            script("dev", ScriptSource::Python),
        ];
        assert_eq!(
            find_script_by_name(&scripts, "dev", Some(ScriptSource::Python))
                .map(|item| item.source),
            Some(ScriptSource::Python)
        );
        assert_eq!(
            find_script_by_name(&scripts, "dev", Some(ScriptSource::Package))
                .map(|item| item.source),
            Some(ScriptSource::Package)
        );
        // No exact source match: never fall back to another plugin's script.
        assert_eq!(find_script_by_name(&scripts, "dev", Some(ScriptSource::Ahk)), None);
        // Source-less callers (older payloads/configs) resolve by name alone.
        assert_eq!(
            find_script_by_name(&scripts, "dev", None).map(|item| item.source),
            Some(ScriptSource::Package)
        );
        assert_eq!(find_script_by_name(&scripts, "missing", None), None);
    }

    #[test]
    fn script_source_keys_are_distinct() {
        // Retained-log buckets and other internal keys must not collide when
        // two plugins expose the same script name.
        let keys: Vec<&str> = [
            ScriptSource::Package,
            ScriptSource::Workspace,
            ScriptSource::Ahk,
            ScriptSource::Python,
        ]
        .iter()
        .map(|source| source.key())
        .collect();
        assert_eq!(keys, ["package", "workspace", "ahk", "python"]);
    }
}
