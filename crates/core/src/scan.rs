use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::artifacts::{detect_build, has_node_modules, BuildInfo};
use crate::config::{canonical, display_path, Config};
use crate::ai::detect_ai_dependencies;
use crate::databases::{detect_databases, DatabaseInfo};
use crate::git::{detect_git, GitInfo};
use crate::ports::{apply_port_overrides, detect_static_ports, PortInfo};
use crate::plugins::ahk::{ahk_active, apply_autostart_markers, detect_ahk_scripts, dir_has_ahk};
use crate::scripts::{detect_scripts, guess_js_framework, DetectedScript};
use crate::swift::{self, is_swift_project};

const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "dist",
    "build",
    "target",
    ".git",
    ".next",
    "out",
    "__pycache__",
    ".venv",
    "venv",
    ".idea",
    ".vscode",
    "coverage",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectKind {
    Javascript,
    Rust,
    Python,
    Go,
    Docker,
    /// Folder with top-level `.ahk` scripts (AutoHotkey plugin). Present from 0.14.0.
    Ahk,
    /// Swift / Apple (SPM, Xcode, or XcodeGen). Present from 0.15.0.
    Swift,
    /// Bare git checkout with no language manifest. Present from 0.15.0.
    Generic,
    Mixed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub path: String,
    pub name: String,
    pub version: Option<String>,
    pub kind: ProjectKind,
    pub framework: Option<String>,
    pub scripts: Vec<DetectedScript>,
    pub git: Option<GitInfo>,
    pub build: BuildInfo,
    pub node_modules: bool,
    pub parent: Option<String>,
    pub ports: Vec<PortInfo>,
    /// Local databases detected for this package (optional; empty when none).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub databases: Vec<DatabaseInfo>,
    /// AI SDKs / tooling detected from manifests (optional; empty when none).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ai_dependencies: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct PackageJson {
    name: Option<String>,
    version: Option<String>,
    scripts: Option<BTreeMap<String, String>>,
    workspaces: Option<Workspaces>,
    dependencies: Option<BTreeMap<String, Value>>,
    #[serde(rename = "devDependencies")]
    dev_dependencies: Option<BTreeMap<String, Value>>,
    #[serde(rename = "peerDependencies")]
    peer_dependencies: Option<BTreeMap<String, Value>>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Workspaces {
    List(Vec<String>),
    Object { packages: Option<Vec<String>> },
}

impl Workspaces {
    fn patterns(&self) -> Vec<String> {
        match self {
            Workspaces::List(list) => list.clone(),
            Workspaces::Object { packages } => packages.clone().unwrap_or_default(),
        }
    }
}

/// Two-phase scan progress, reported through a sink while [`scan`] runs.
/// Detection is unchanged; this is reporting only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanProgressPhase {
    Catalogs,
    Contents,
}

/// Scan areas in scanner order. `applications` counts projects pushed during
/// the contents pass; `databases` counts `DatabaseInfo` entries detected;
/// `models` counts AI dependency signals (`detect_ai_dependencies`) — the
/// separate models inventory scan is not part of this pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanAreaKey {
    Applications,
    Databases,
    Models,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanAreaState {
    Pending,
    Running,
    Done,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgressArea {
    pub key: ScanAreaKey,
    pub state: ScanAreaState,
    pub found: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub phase: ScanProgressPhase,
    pub catalogs_found: usize,
    pub catalogs_total: Option<usize>,
    pub catalogs_done: Option<usize>,
    pub areas: Vec<ScanProgressArea>,
    pub scan_complete: bool,
}

impl ScanProgress {
    pub fn initial() -> Self {
        Self {
            phase: ScanProgressPhase::Catalogs,
            catalogs_found: 0,
            catalogs_total: None,
            catalogs_done: None,
            areas: scan_areas_pending(),
            scan_complete: false,
        }
    }
}

fn scan_areas_pending() -> Vec<ScanProgressArea> {
    [
        ScanAreaKey::Applications,
        ScanAreaKey::Databases,
        ScanAreaKey::Models,
    ]
    .into_iter()
    .map(|key| ScanProgressArea {
        key,
        state: ScanAreaState::Pending,
        found: 0,
        error: None,
    })
    .collect()
}

/// Minimum interval between counter-only progress emissions. Phase/state
/// changes and the final emit of each phase always emit immediately.
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(150);

struct ScanProgressReporter<F> {
    sink: F,
    phase: ScanProgressPhase,
    catalogs_found: usize,
    catalogs_total: Option<usize>,
    catalogs_done: usize,
    areas: Vec<ScanProgressArea>,
    scan_complete: bool,
    last_emit: Option<Instant>,
}

impl<F: FnMut(&ScanProgress)> ScanProgressReporter<F> {
    fn new(sink: F) -> Self {
        Self {
            sink,
            phase: ScanProgressPhase::Catalogs,
            catalogs_found: 0,
            catalogs_total: None,
            catalogs_done: 0,
            areas: scan_areas_pending(),
            scan_complete: false,
            last_emit: None,
        }
    }

    fn snapshot(&self) -> ScanProgress {
        ScanProgress {
            phase: self.phase,
            catalogs_found: self.catalogs_found,
            catalogs_total: self.catalogs_total,
            catalogs_done: match self.phase {
                ScanProgressPhase::Catalogs => None,
                ScanProgressPhase::Contents => Some(self.catalogs_done),
            },
            areas: self.areas.clone(),
            scan_complete: self.scan_complete,
        }
    }

    fn emit(&mut self, force: bool) {
        if !force {
            if let Some(last) = self.last_emit {
                if last.elapsed() < PROGRESS_EMIT_INTERVAL {
                    return;
                }
            }
        }
        let snapshot = self.snapshot();
        (self.sink)(&snapshot);
        self.last_emit = Some(Instant::now());
    }

    fn catalog_found(&mut self) {
        self.catalogs_found += 1;
        self.emit(false);
    }

    fn finish_catalogs(&mut self) {
        self.emit(true);
    }

    fn begin_contents(&mut self, total: usize) {
        self.phase = ScanProgressPhase::Contents;
        self.catalogs_total = Some(total);
        self.catalogs_done = 0;
        for area in &mut self.areas {
            area.state = ScanAreaState::Running;
        }
        self.emit(true);
    }

    /// `counted` is `(databases, models)` when the catalog produced a new
    /// project, `None` when it was a duplicate or inspected to nothing.
    fn catalog_processed(&mut self, counted: Option<(usize, usize)>) {
        self.catalogs_done += 1;
        if let Some((databases, models)) = counted {
            self.areas[0].found += 1;
            self.areas[1].found += databases as u64;
            self.areas[2].found += models as u64;
        }
        self.emit(false);
    }

    fn finish(&mut self) {
        for area in &mut self.areas {
            if area.state != ScanAreaState::Error {
                area.state = ScanAreaState::Done;
            }
        }
        self.scan_complete = true;
        self.emit(true);
    }
}

pub fn scan(config: &Config) -> Vec<Project> {
    scan_with_progress(config, |_| {})
}

/// Same result as [`scan`], reporting two-phase progress to `sink`:
/// continuous `catalogs` emissions while catalog directories are discovered,
/// then `contents` emissions per fully processed catalog. The discovery pass
/// mirrors the previous interleaved traversal (root / sorted children /
/// lang-only workspace members, depth-first; bare-git root only when a root
/// contributed no new project), and the contents pass calls the unchanged
/// `inspect_project` in discovery order.
pub fn scan_with_progress<F>(config: &Config, sink: F) -> Vec<Project>
where
    F: FnMut(&ScanProgress),
{
    crate::git::clear_git_cache();
    let _bridge = crate::plugins::bridge::begin(config);
    let mut reporter = ScanProgressReporter::new(sink);
    reporter.emit(true);

    let catalogs = discover_catalogs(config, &mut reporter);
    reporter.finish_catalogs();
    reporter.begin_contents(catalogs.len());

    let mut seen = HashSet::new();
    let mut projects = Vec::new();
    for entry in &catalogs {
        let parent = entry
            .parent
            .as_ref()
            .map(|dir| display_path(&canonical(dir)));
        let counted = collect_one(&entry.dir, parent, config, &mut seen, &mut projects);
        reporter.catalog_processed(counted);
    }

    projects.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    for project in &mut projects {
        apply_port_overrides(&mut project.ports, &project.id, &config.port_overrides);
    }
    reporter.finish();
    projects
}

struct CatalogEntry {
    dir: PathBuf,
    parent: Option<PathBuf>,
}

fn discover_catalogs<F: FnMut(&ScanProgress)>(
    config: &Config,
    reporter: &mut ScanProgressReporter<F>,
) -> Vec<CatalogEntry> {
    let mut entries = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for root in &config.roots {
        let root = PathBuf::from(root);
        if !root.exists() {
            continue;
        }
        // Language / manifest projects at the root win and keep the existing
        // nesting rules (workspace members only). A bare `.git` at the root
        // must not block scanning children of a monorepo folder.
        if is_language_project(&root, config) {
            discover_into(&root, None, config, &mut seen, &mut entries, reporter);
            continue;
        }
        let Ok(entries_dir) = fs::read_dir(&root) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries_dir
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir() && !should_skip(path))
            .collect();
        children.sort();
        // Mirror the old gate: the root falls back to a bare-git project only
        // when nothing under it produced a new project (`seen` grows by one
        // per pushed project in the contents pass).
        let before = seen.len();
        for child in children {
            if is_project(&child, config) {
                discover_into(&child, None, config, &mut seen, &mut entries, reporter);
            }
        }
        if seen.len() == before && is_git_only_project(&root, config) {
            discover_into(&root, None, config, &mut seen, &mut entries, reporter);
        }
    }
    entries
}

fn discover_into<F: FnMut(&ScanProgress)>(
    dir: &Path,
    parent: Option<PathBuf>,
    config: &Config,
    seen: &mut HashSet<String>,
    entries: &mut Vec<CatalogEntry>,
    reporter: &mut ScanProgressReporter<F>,
) {
    entries.push(CatalogEntry {
        dir: dir.to_path_buf(),
        parent,
    });
    reporter.catalog_found();
    // A duplicate catalog never expands its workspace members, matching the
    // old early return in `collect_project`.
    if !seen.insert(display_path(&canonical(dir))) {
        return;
    }
    let package_path = dir.join("package.json");
    if package_path.exists() {
        let members = workspace_members(dir, &package_path);
        for member in members {
            if member == dir {
                continue;
            }
            // Workspace members must be language packages — never bare-git fillers.
            if is_language_project(&member, config) {
                discover_into(
                    &member,
                    Some(dir.to_path_buf()),
                    config,
                    seen,
                    entries,
                    reporter,
                );
            }
        }
    }
}

/// Inspect one discovered catalog and push it when new. Returns the
/// `(databases, ai_dependencies)` counts when a project was pushed.
fn collect_one(
    dir: &Path,
    parent: Option<String>,
    config: &Config,
    seen: &mut HashSet<String>,
    projects: &mut Vec<Project>,
) -> Option<(usize, usize)> {
    let project = inspect_project(dir, parent, config)?;
    if !seen.insert(project.id.clone()) {
        return None;
    }
    let counted = (project.databases.len(), project.ai_dependencies.len());
    projects.push(project);
    Some(counted)
}

fn inspect_project(dir: &Path, parent: Option<String>, config: &Config) -> Option<Project> {
    let path = display_path(&canonical(dir));
    let package_path = dir.join("package.json");
    let has_js = package_path.exists();
    let has_rust = dir.join("Cargo.toml").exists();
    let has_python = dir.join("pyproject.toml").exists() || dir.join("requirements.txt").exists();
    let has_go = dir.join("go.mod").exists();
    let has_docker = dir.join("docker-compose.yml").exists()
        || dir.join("docker-compose.yaml").exists()
        || dir.join("compose.yml").exists()
        || dir.join("compose.yaml").exists();
    let has_ahk = ahk_active(config) && dir_has_ahk(dir);
    let has_swift = is_swift_project(dir);
    let has_git_only = is_git_only_project(dir, config);

    if !has_js
        && !has_rust
        && !has_python
        && !has_go
        && !has_docker
        && !has_ahk
        && !has_swift
        && !has_git_only
    {
        return None;
    }

    let mut name = folder_name(dir);
    let mut version = None;
    let mut scripts = Vec::new();
    let mut framework = None;
    let language_count = [
        has_js, has_rust, has_python, has_go, has_docker, has_ahk, has_swift,
    ]
    .into_iter()
    .filter(|v| *v)
    .count();
    let mut kind = if language_count > 1 {
        ProjectKind::Mixed
    } else if has_js {
        ProjectKind::Javascript
    } else if has_rust {
        ProjectKind::Rust
    } else if has_python {
        ProjectKind::Python
    } else if has_go {
        ProjectKind::Go
    } else if has_docker {
        ProjectKind::Docker
    } else if has_ahk {
        ProjectKind::Ahk
    } else if has_swift {
        ProjectKind::Swift
    } else {
        ProjectKind::Generic
    };

    if has_js {
        if let Some(pkg) = read_package(&package_path) {
            if let Some(pkg_name) = pkg.name.filter(|s| !s.is_empty()) {
                name = pkg_name;
            }
            version = pkg.version;
            let mut dep_names = BTreeSet::new();
            for source in [
                pkg.dependencies.as_ref(),
                pkg.dev_dependencies.as_ref(),
                pkg.peer_dependencies.as_ref(),
            ]
            .into_iter()
            .flatten()
            {
                dep_names.extend(source.keys().cloned());
            }
            let script_pairs: Vec<(String, String)> =
                pkg.scripts.unwrap_or_default().into_iter().collect();
            scripts = detect_scripts(&script_pairs, &config.script_patterns, dir, &dep_names);
            framework = guess_js_framework(&dep_names);
        }
    }

    if has_ahk {
        let existing: Vec<String> = scripts.iter().map(|script| script.name.clone()).collect();
        scripts.extend(detect_ahk_scripts(dir, &existing));
        if framework.is_none() {
            framework = Some("autohotkey".to_string());
        }
        if has_js || has_rust || has_python || has_go || has_swift {
            kind = ProjectKind::Mixed;
        }
    }

    // Plugin registration: when the AutoHotkey plugin toggle is on, its
    // classifier (plugins/ahk/) marks the scripts it recognizes with the
    // generic autostart marker. When off, no marker is applied, so those
    // scripts stay listed without autostart eligibility.
    if config.ahk_plugin {
        apply_autostart_markers(&mut scripts);
    }

    if has_swift {
        if let Some(pkg_name) = swift::read_package_swift_name(dir) {
            if !has_js {
                name = pkg_name;
            }
        }
        if framework.is_none() {
            framework = Some(swift::swift_framework(dir).to_string());
        } else {
            kind = ProjectKind::Mixed;
        }
    }

    if framework.is_none() {
        if has_rust {
            if let Some((cargo_name, cargo_version)) = read_cargo_package(dir) {
                if !has_js {
                    name = cargo_name;
                    version = cargo_version.or(version);
                }
                framework = Some("rust".to_string());
            } else if !has_js {
                framework = Some("rust".to_string());
            }
        } else if has_python {
            if let Some((py_name, py_version)) = read_pyproject(dir) {
                name = py_name;
                version = py_version.or(version);
            }
            framework = Some("python".to_string());
        } else if has_go {
            if let Some(module) = read_go_module(dir) {
                name = module.rsplit('/').next().unwrap_or(&module).to_string();
            }
            framework = Some("go".to_string());
        } else if has_docker {
            framework = Some("docker".to_string());
        }
    } else if has_rust || has_python || has_go {
        // Swift mixing is handled above when a JS framework was already set.
        kind = ProjectKind::Mixed;
    }

    let ports = detect_static_ports(dir, &scripts, None, framework.as_deref());
    let databases = detect_databases(dir);
    let ai_dependencies = detect_ai_dependencies(dir);
    Some(Project {
        id: path.clone(),
        path,
        name,
        version,
        kind,
        framework,
        scripts,
        git: detect_git(dir),
        build: detect_build(dir),
        node_modules: has_js && has_node_modules(dir),
        parent,
        ports,
        databases,
        ai_dependencies,
    })
}

/// Manifest / language project (not bare-git fallback).
fn is_language_project(dir: &Path, config: &Config) -> bool {
    dir.join("package.json").exists()
        || dir.join("Cargo.toml").exists()
        || dir.join("pyproject.toml").exists()
        || dir.join("requirements.txt").exists()
        || dir.join("go.mod").exists()
        || dir.join("docker-compose.yml").exists()
        || dir.join("docker-compose.yaml").exists()
        || dir.join("compose.yml").exists()
        || dir.join("compose.yaml").exists()
        || (ahk_active(config) && dir_has_ahk(dir))
        || is_swift_project(dir)
}

fn is_git_only_project(dir: &Path, config: &Config) -> bool {
    dir.join(".git").exists() && !is_language_project(dir, config)
}

/// Language project or bare-git fallback.
fn is_project(dir: &Path, config: &Config) -> bool {
    is_language_project(dir, config) || is_git_only_project(dir, config)
}

fn should_skip(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return true;
    };
    name.starts_with('.') || SKIP_DIRS.iter().any(|skip| *skip == name)
}

fn folder_name(dir: &Path) -> String {
    dir.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("project")
        .to_string()
}

fn read_package(path: &Path) -> Option<PackageJson> {
    let data = crate::util::read_bytes_capped(path)?;
    let data = crate::config::strip_bom(&data);
    serde_json::from_slice(data).ok()
}

fn workspace_members(dir: &Path, package_path: &Path) -> Vec<PathBuf> {
    let mut patterns = Vec::new();
    if let Some(pkg) = read_package(package_path) {
        if let Some(workspaces) = pkg.workspaces {
            patterns.extend(workspaces.patterns());
        }
    }
    if dir.join("apps").is_dir() && !patterns.iter().any(|p| p == "apps/*" || p == "apps/*/") {
        patterns.push("apps/*".to_string());
    }
    let mut members = Vec::new();
    for pattern in patterns {
        members.extend(expand_glob(dir, &pattern));
    }
    members.sort();
    members.dedup();
    members
}

fn expand_glob(root: &Path, pattern: &str) -> Vec<PathBuf> {
    let pattern = pattern.replace('\\', "/").trim_end_matches('/').to_string();
    if pattern.is_empty() {
        return Vec::new();
    }
    let parts: Vec<&str> = pattern.split('/').collect();
    let mut current = vec![root.to_path_buf()];
    for part in parts {
        let mut next = Vec::new();
        for dir in current {
            if part == "*" {
                if let Ok(entries) = fs::read_dir(&dir) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.is_dir() && !should_skip(&path) {
                            next.push(path);
                        }
                    }
                }
            } else if part == "**" {
                // Keep it simple: treat as a single-level star, plus the directory itself.
                next.push(dir.clone());
                if let Ok(entries) = fs::read_dir(&dir) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.is_dir() && !should_skip(&path) {
                            next.push(path);
                        }
                    }
                }
            } else {
                let child = dir.join(part);
                if child.exists() {
                    next.push(child);
                }
            }
        }
        current = next;
    }
    current
}

fn read_cargo_package(dir: &Path) -> Option<(String, Option<String>)> {
    let text = crate::util::read_text_capped(dir.join("Cargo.toml"))?;
    let value: toml::Value = text.parse().ok()?;
    // Workspace roots may not have [package]; prefer [package], else folder name.
    if let Some(package) = value.get("package") {
        let name = package.get("name")?.as_str()?.to_string();
        let version = package
            .get("version")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        return Some((name, version));
    }
    if value.get("workspace").is_some() {
        return Some((folder_name(dir), None));
    }
    None
}

fn read_pyproject(dir: &Path) -> Option<(String, Option<String>)> {
    let text = crate::util::read_text_capped(dir.join("pyproject.toml"))?;
    let value: toml::Value = text.parse().ok()?;
    if let Some(project) = value.get("project") {
        let name = project
            .get("name")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| folder_name(dir));
        let version = project
            .get("version")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        return Some((name, version));
    }
    if let Some(poetry) = value.get("tool").and_then(|t| t.get("poetry")) {
        let name = poetry
            .get("name")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| folder_name(dir));
        let version = poetry
            .get("version")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        return Some((name, version));
    }
    None
}

fn read_go_module(dir: &Path) -> Option<String> {
    let text = crate::util::read_text_capped(dir.join("go.mod"))?;
    for line in text.lines() {
        let line = line.trim();
        if let Some(module) = line.strip_prefix("module ") {
            return Some(module.trim().to_string());
        }
    }
    None
}
