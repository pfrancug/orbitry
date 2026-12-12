use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::artifacts::{detect_build, has_node_modules, BuildInfo};
use crate::config::{canonical, display_path, Config};
use crate::ai::{detect_ai_dependencies_from_inputs, AiDependencyInputs};
use crate::databases::{detect_databases_with_inputs, DatabaseInfo, DatabaseInputs};
use crate::git::{detect_git, GitInfo};
use crate::ports::{apply_port_overrides, detect_static_ports, PortInfo};
use crate::plugins::ahk::{apply_autostart_markers, detect_ahk_scripts};
use crate::plugins::{dispatch_detectors, plugin_registry, DetectorOutcomes, PluginDefinition};
use crate::scripts::DetectedScript;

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
/// then `contents` emissions per fully processed catalog. Discovery is
/// git-only by default (`scan_git_only`): recursively every directory with
/// a `.git` entry under a root (nested repos included), plus workspace
/// members inside git projects. With the gate off it mirrors the previous
/// interleaved traversal (root / sorted children / lang-only workspace
/// members, depth-first; bare-git root only when a root contributed no new
/// project). The contents pass calls `inspect_project` in discovery order.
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

fn definitions() -> &'static Vec<PluginDefinition> {
    static DEFS: OnceLock<Vec<PluginDefinition>> = OnceLock::new();
    DEFS.get_or_init(plugin_registry)
}

fn discover_catalogs<F: FnMut(&ScanProgress)>(
    config: &Config,
    reporter: &mut ScanProgressReporter<F>,
) -> Vec<CatalogEntry> {
    let mut entries = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    if config.scan_git_only {
        // Default discovery: candidate project directories are ONLY
        // directories containing a `.git` entry (directory or file, covering
        // worktrees/submodules) under the configured roots. Nested `.git`
        // roots are separate candidates; workspace members inside a git
        // project are added by `discover_into` as before.
        for root in &config.roots {
            let root = PathBuf::from(root);
            if !root.exists() {
                continue;
            }
            walk_git_candidates(&root, config, &mut seen, &mut entries, reporter);
        }
        return entries;
    }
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

/// Recursive git-only candidate walk: every directory with a `.git` entry
/// becomes a candidate (via `discover_into`, which also expands workspace
/// members); the walk continues below candidates so nested `.git` roots
/// are separate candidates of their own.
fn walk_git_candidates<F: FnMut(&ScanProgress)>(
    dir: &Path,
    config: &Config,
    seen: &mut HashSet<String>,
    entries: &mut Vec<CatalogEntry>,
    reporter: &mut ScanProgressReporter<F>,
) {
    if dir.join(".git").exists() {
        discover_into(dir, None, config, seen, entries, reporter);
    }
    let Ok(entries_dir) = fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries_dir
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && !should_skip(path))
        .collect();
    children.sort();
    for child in children {
        walk_git_candidates(&child, config, seen, entries, reporter);
    }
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
    // Workspace members are a node-plugin extraction; when the node
    // detector is disabled its members are not expanded.
    if config.lang_node {
        for member in crate::plugins::node::workspace_member_dirs(dir) {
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

/// Compose a part's script list from the matched plugin detectors, in
/// registration order: Node scripts first, then AutoHotkey, then Python.
///
/// AutoHotkey must run before the Python append on purpose: its detector
/// skips `.ahk` files whose stem collides with an already-registered script
/// name, and it must only ever see the names it saw before the Python plugin
/// existed. Passing Python names there would let a Python `app.py` hide
/// `app.ahk`. The three lists stay independent otherwise: no cross-plugin
/// merge, rename or dedupe (names are unique within the Python list only).
fn compose_scripts(dir: &Path, results: &DetectorOutcomes) -> Vec<DetectedScript> {
    let mut scripts = results
        .node
        .as_ref()
        .map(|node| node.scripts.clone())
        .unwrap_or_default();
    if results.ahk.is_some() {
        let existing: Vec<String> = scripts.iter().map(|script| script.name.clone()).collect();
        scripts.extend(detect_ahk_scripts(dir, &existing));
    }
    if let Some(python) = &results.python {
        scripts.extend(python.scripts.iter().cloned());
    }
    scripts
}

fn inspect_project(dir: &Path, parent: Option<String>, config: &Config) -> Option<Project> {
    let path = display_path(&canonical(dir));
    let results = dispatch_detectors(definitions(), dir, config);
    let has_js = results.node.is_some();
    // Core generic fallback: a `.git` directory no enabled detector
    // matched (bare checkout, or every matching detector disabled).
    let has_git_fallback = dir.join(".git").exists() && results.matched_count() == 0;

    if results.matched_count() == 0 && !has_git_fallback {
        return None;
    }

    let mut name = folder_name(dir);
    let mut version = None;
    let mut framework = None;
    // Kind rule (registry-driven, decision site): collect the distinct
    // `projectKind` values declared by the matched detectors, in registry
    // order. Exactly one distinct kind yields that kind, mapped from the
    // registry data by `project_kind_from_registry`; more than one
    // distinct kind yields Mixed (HEAD parity: `language_count > 1 =>
    // Mixed` -- a multi-technology folder is Mixed, never
    // first-match-wins); no match yields the core Generic git fallback.
    let mut distinct_kinds: Vec<&str> = Vec::new();
    for definition in &results.matched {
        let declared = definition.project_kind.as_str();
        if !declared.is_empty() && !distinct_kinds.contains(&declared) {
            distinct_kinds.push(declared);
        }
    }
    let kind = match distinct_kinds.len() {
        1 => crate::plugins::project_kind_from_registry(distinct_kinds[0])
            .unwrap_or(ProjectKind::Generic),
        0 => ProjectKind::Generic,
        _ => ProjectKind::Mixed,
    };
    // Application order below preserves the pre-refactor
    // name/version/framework/scripts precedence exactly (parity).

    if let Some(node) = &results.node {
        if let Some(pkg_name) = &node.name {
            name = pkg_name.clone();
        }
        version = node.version.clone();
        framework = node.framework.clone();
    }

    // Script composition order (see `compose_scripts`): Node, then
    // AutoHotkey, then Python. Each plugin's list is its own; nothing is
    // merged or renamed across plugins.
    let mut scripts = compose_scripts(dir, &results);

    if let Some(ahk) = &results.ahk {
        if framework.is_none() {
            framework = ahk.framework.clone();
        }
    }

    // Plugin registration: when the AutoHotkey plugin toggle is on, its
    // classifier (plugins/ahk/) marks the scripts it recognizes with the
    // generic autostart marker. When off, no marker is applied, so those
    // scripts stay listed without autostart eligibility.
    if config.ahk_plugin {
        apply_autostart_markers(&mut scripts);
    }

    if let Some(swift) = &results.swift {
        if let Some(pkg_name) = &swift.name {
            if !has_js {
                name = pkg_name.clone();
            }
        }
        if framework.is_none() {
            framework = Some(swift.framework.to_string());
        }
    }

    if framework.is_none() {
        if let Some(rust) = &results.rust {
            if let Some((cargo_name, cargo_version)) = &rust.name_version {
                if !has_js {
                    name = cargo_name.clone();
                    version = cargo_version.clone().or(version);
                    framework = rust.framework.clone();
                }
            } else if !has_js {
                framework = rust.framework.clone();
            }
        } else if let Some(python) = &results.python {
            if let Some((py_name, py_version)) = &python.name_version {
                name = py_name.clone();
                version = py_version.clone().or(version);
            }
            framework = python.framework.clone();
        } else if let Some(go) = &results.go {
            if let Some(module) = &go.module {
                name = module.rsplit('/').next().unwrap_or(module).to_string();
            }
            framework = go.framework.clone();
        } else if let Some(docker) = &results.docker {
            framework = docker.framework.clone();
        }
    }

    // Part-level ports are a union over every script; without an explicit
    // source `detect_static_ports` uses each script's own plugin source.
    let ports = detect_static_ports(dir, &scripts, None, framework.as_deref(), None);
    // Databases stay a core cross-technology service consuming the
    // plugin-produced dependency lists / swift tokens / compose services
    // from the ENABLED detectors above (plus core env/prisma/sqlite
    // signals inside `detect_databases_with_inputs`).
    let db_inputs = DatabaseInputs {
        js_dep_names: results
            .node
            .as_ref()
            .and_then(|node| node.all_dep_names.clone()),
        cargo_dep_names: results.rust.as_ref().and_then(|rust| rust.dep_names.clone()),
        python_dep_names: results
            .python
            .as_ref()
            .and_then(|python| python.dep_names.clone()),
        go_dep_names: results
            .go
            .as_ref()
            .and_then(|go| go.dep_names.clone()),
        swift_dep_tokens: results
            .swift
            .as_ref()
            .map(|swift| swift.dep_tokens.clone())
            .unwrap_or_default(),
        swift_model_paths: results
            .swift
            .as_ref()
            .map(|swift| swift.model_paths.clone())
            .unwrap_or_default(),
        compose: results.docker.as_ref().and_then(|docker| {
            docker
                .file
                .as_ref()
                .map(|_| (docker.file_name.clone(), docker.service_details.clone()))
        }),
    };
    let databases = detect_databases_with_inputs(dir, &db_inputs);
    let ai_inputs = AiDependencyInputs {
        js_dep_names: db_inputs.js_dep_names.clone(),
        python_ai_names: results
            .python
            .as_ref()
            .map(|python| python.ai_dep_names.clone())
            .unwrap_or_default(),
        swift_dep_tokens: db_inputs.swift_dep_tokens.clone(),
    };
    let ai_dependencies = detect_ai_dependencies_from_inputs(dir, &ai_inputs);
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

/// Manifest / language project (not bare-git fallback): any ENABLED
/// registry detector matches (uniform dispatch in `plugins/mod.rs`).
fn is_language_project(dir: &Path, config: &Config) -> bool {
    crate::plugins::any_detector_matches(definitions(), dir, config)
}

fn is_git_only_project(dir: &Path, config: &Config) -> bool {
    dir.join(".git").exists() && !is_language_project(dir, config)
}

/// Language project or bare-git fallback.
fn is_project(dir: &Path, config: &Config) -> bool {
    is_language_project(dir, config) || is_git_only_project(dir, config)
}

pub(crate) fn should_skip(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return true;
    };
    name.starts_with('.') || SKIP_DIRS.iter().any(|skip| *skip == name)
}

pub(crate) fn folder_name(dir: &Path) -> String {
    dir.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("project")
        .to_string()
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_root(name: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "orbitry-scan-test-{}-{name}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, rel: &str, content: &str) {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn git_marker(dir: &Path) {
        fs::create_dir_all(dir.join(".git")).unwrap();
    }

    fn config_for(root: &Path) -> Config {
        Config {
            roots: vec![root.to_string_lossy().into_owned()],
            ..Config::default()
        }
    }

    fn by_name<'a>(projects: &'a [Project], name: &str) -> Option<&'a Project> {
        projects.iter().find(|project| project.name == name)
    }

    #[test]
    fn git_only_default_skips_non_git_marker_dir() {
        let root = temp_root("git-only-skip");
        write(
            &root.join("plain"),
            "package.json",
            r#"{"name":"plain","scripts":{"dev":"vite"},"dependencies":{"vite":"1"}}"#,
        );
        let git_dir = root.join("real");
        git_marker(&git_dir);
        write(
            &git_dir,
            "package.json",
            r#"{"name":"real","version":"1.2.3","scripts":{"dev":"vite dev"},"devDependencies":{"@sveltejs/kit":"1"}}"#,
        );
        let projects = scan(&config_for(&root));
        assert!(by_name(&projects, "plain").is_none(), "non-git dir must be skipped by default: {projects:?}");
        let real = by_name(&projects, "real").expect("git project discovered");
        assert_eq!(real.kind, ProjectKind::Javascript);
        assert_eq!(real.framework.as_deref(), Some("sveltekit"));
        assert_eq!(real.version.as_deref(), Some("1.2.3"));
        assert_eq!(real.scripts.len(), 1);
        assert_eq!(real.scripts[0].kind, crate::ScriptKind::Dev);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn git_only_nested_repo_is_own_candidate() {
        let root = temp_root("git-only-nested");
        let outer = root.join("outer");
        git_marker(&outer);
        write(&outer, "package.json", r#"{"name":"outer","scripts":{"dev":"vite"}}"#);
        let inner = outer.join("inner");
        git_marker(&inner);
        write(&inner, "Cargo.toml", "[package]\nname = \"inner\"\nversion = \"0.1.0\"\n");
        let projects = scan(&config_for(&root));
        let outer_p = by_name(&projects, "outer").expect("outer discovered");
        assert_eq!(outer_p.kind, ProjectKind::Javascript);
        let inner_p = by_name(&projects, "inner").expect("nested git repo is its own candidate");
        assert_eq!(inner_p.kind, ProjectKind::Rust);
        assert_eq!(inner_p.framework.as_deref(), Some("rust"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_git_only_false_restores_marker_discovery() {
        let root = temp_root("marker-mode");
        write(
            &root.join("plain"),
            "package.json",
            r#"{"name":"plain","scripts":{"dev":"vite"}}"#,
        );
        let mut config = config_for(&root);
        config.scan_git_only = false;
        let projects = scan(&config);
        assert!(by_name(&projects, "plain").is_some(), "marker mode discovers non-git project");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn disabled_node_detector_falls_back_to_generic() {
        let root = temp_root("node-disabled");
        let dir = root.join("only-js");
        git_marker(&dir);
        write(
            &dir,
            "package.json",
            r#"{"name":"only-js","scripts":{"dev":"vite"},"dependencies":{"pg":"1"}}"#,
        );
        let mut config = config_for(&root);
        config.lang_node = false;
        let projects = scan(&config);
        let project = by_name(&projects, "only-js").expect("git fallback project");
        assert_eq!(project.kind, ProjectKind::Generic);
        assert!(project.framework.is_none());
        assert!(project.scripts.is_empty());
        assert!(project.databases.is_empty(), "disabled node contributes no dependency databases");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn mixed_and_workspace_parity_inside_git_project() {
        let root = temp_root("parity");
        let mono = root.join("mono");
        git_marker(&mono);
        write(
            &mono,
            "package.json",
            r#"{"name":"mono","workspaces":["packages/*"],"scripts":{"dev":"vite dev"},"devDependencies":{"@sveltejs/kit":"1","pg":"1"}}"#,
        );
        write(&mono, "Cargo.toml", "[package]\nname = \"mono-rs\"\nversion = \"0.2.0\"\n");
        write(
            &mono.join("packages/liba"),
            "package.json",
            r#"{"name":"liba","scripts":{"build":"tsc"}}"#,
        );
        let projects = scan(&config_for(&root));
        let mono_p = by_name(&projects, "mono").expect("mono discovered");
        assert_eq!(mono_p.kind, ProjectKind::Mixed);
        assert_eq!(mono_p.framework.as_deref(), Some("sveltekit"));
        assert!(mono_p.databases.iter().any(|db| db.engine == "postgres"), "pg dep feeds core databases: {:?}", mono_p.databases);
        let liba = by_name(&projects, "liba").expect("workspace member discovered inside git project");
        assert_eq!(liba.kind, ProjectKind::Javascript);
        assert!(liba.parent.is_some(), "workspace member keeps parent");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn registry_order_dispatch_exercised() {
        let root = temp_root("dispatch-order");
        let dir = root.join("multi");
        git_marker(&dir);
        write(&dir, "package.json", r#"{"name":"multi","scripts":{"dev":"vite"}}"#);
        write(&dir, "Cargo.toml", "[package]\nname = \"multi-rs\"\nversion = \"0.1.0\"\n");
        write(&dir, "go.mod", "module example.com/multi\n");
        let config = config_for(&root);
        let outcomes = dispatch_detectors(definitions(), &dir, &config);
        let matched_ids: Vec<&str> = outcomes
            .matched
            .iter()
            .map(|definition| definition.id.as_str())
            .collect();
        assert_eq!(matched_ids, ["node", "rust", "go"], "dispatch must follow registry order");
        let matched_kinds: Vec<&str> = outcomes
            .matched
            .iter()
            .map(|definition| definition.project_kind.as_str())
            .collect();
        assert_eq!(matched_kinds, ["javascript", "rust", "go"]);
        assert!(crate::plugins::any_detector_matches(definitions(), &dir, &config));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn project_kind_consumed_mixed_rust_python() {
        let root = temp_root("kind-mixed");
        let dir = root.join("mixproj");
        git_marker(&dir);
        write(&dir, "Cargo.toml", "[package]\nname = \"mixrs\"\nversion = \"0.1.0\"\n");
        write(&dir, "pyproject.toml", "[project]\nname = \"mixpy\"\nversion = \"0.2.0\"\n");
        let projects = scan(&config_for(&root));
        let project = by_name(&projects, "mixrs").expect("mixed rust+python project discovered");
        assert_eq!(project.kind, ProjectKind::Mixed, "two distinct registry kinds yield Mixed");
        assert_eq!(project.framework.as_deref(), Some("rust"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn python_app_never_hides_ahk_app() {
        // Composition order matters: AutoHotkey's name-collision check must
        // only see the scripts registered before the Python append.
        let root = temp_root("ahk-python-independent");
        let dir = root.join("both");
        write(&dir, "app.ahk", "; ahk\n");
        let python_script = DetectedScript {
            name: "app".into(),
            command: "python app.py".into(),
            kind: crate::config::ScriptKind::Dev,
            scope: crate::config::ScriptScope::Shared,
            cwd: None,
            source: crate::scripts::ScriptSource::Python,
            source_name: None,
            label: None,
            ahk_version: None,
            blocked_reason: None,
            autostart_eligible: false,
        };
        let results = DetectorOutcomes {
            python: Some(crate::plugins::python::PythonExtract {
                scripts: vec![python_script],
                ..Default::default()
            }),
            ahk: Some(crate::plugins::ahk::AhkExtract {
                framework: Some("autohotkey".into()),
            }),
            ..Default::default()
        };
        let scripts = compose_scripts(&dir, &results);
        let names: Vec<(String, crate::scripts::ScriptSource)> = scripts
            .iter()
            .map(|script| (script.name.clone(), script.source))
            .collect();
        assert!(
            names.contains(&("app".into(), crate::scripts::ScriptSource::Python)),
            "python script kept: {names:?}"
        );
        assert!(
            names.contains(&("app".into(), crate::scripts::ScriptSource::Ahk)),
            "app.ahk must not be hidden by a Python app: {names:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn python_scripts_append_without_cross_plugin_dedupe() {
        let root = temp_root("python-scripts");
        // A declared entry point plus conventional files: the Python list
        // is the union of both, with unique file-derived names.
        let entry = root.join("entryproj");
        git_marker(&entry);
        write(
            &entry,
            "pyproject.toml",
            "[project]\nname = \"entryproj\"\nversion = \"0.1.0\"\n[project.scripts]\nmycli = \"pkg.cli:main [extra]\"\nnonstr = 42\n",
        );
        write(&entry, "server/app.py", "print('hello')\n");
        write(&entry, "manage.py", "print('manage')\n");
        // Fallback-only project with Django: manage.py runs the server.
        let fallback = root.join("fallbackproj");
        git_marker(&fallback);
        write(&fallback, "requirements.txt", "Django==5.0\n");
        write(&fallback, "app.py", "print('app')\n");
        write(&fallback, "main.py", "print('main')\n");
        write(&fallback, "manage.py", "print('manage')\n");
        // Mixed project: a Node `dev` and a Python `dev` entry point stay
        // two separate scripts (no cross-source dedupe).
        let mixed = root.join("mixedproj");
        git_marker(&mixed);
        write(
            &mixed,
            "package.json",
            r#"{"name":"mixedproj","scripts":{"dev":"vite"},"dependencies":{"vite":"1"}}"#,
        );
        write(
            &mixed,
            "pyproject.toml",
            "[project]\nname = \"mixedpy\"\n[project.scripts]\ndev = \"pkg.cli:main\"\n",
        );

        let projects = scan(&config_for(&root));

        let entry_p = by_name(&projects, "entryproj").expect("python project discovered");
        let names: Vec<&str> = entry_p
            .scripts
            .iter()
            .map(|script| script.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["mycli", "server/app", "manage"],
            "entry point + fallback files, unique names: {entry_p:?}"
        );
        let cli = &entry_p.scripts[0];
        assert!(
            cli.command.ends_with(" -m pkg.cli"),
            "entry point runs its module: {}",
            cli.command
        );
        assert_eq!(cli.source, crate::ScriptSource::Python);
        let manage = entry_p
            .scripts
            .iter()
            .find(|script| script.name == "manage")
            .expect("manage.py listed");
        assert_eq!(
            manage.kind,
            crate::ScriptKind::Other,
            "no Django: plain manage.py is not a run action"
        );
        assert!(!manage.is_autostart_eligible());

        let fallback_p = by_name(&projects, "fallbackproj").expect("fallback project discovered");
        let names: Vec<&str> = fallback_p
            .scripts
            .iter()
            .map(|script| script.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["app", "main", "manage"],
            "unique file-derived names: {fallback_p:?}"
        );
        let manage = fallback_p
            .scripts
            .iter()
            .find(|script| script.name == "manage")
            .expect("manage.py listed");
        assert!(
            manage.command.ends_with("manage.py runserver"),
            "Django manage.py runs the server: {}",
            manage.command
        );
        assert_eq!(manage.kind, crate::ScriptKind::Dev);

        let mixed_p = by_name(&projects, "mixedproj").expect("mixed project discovered");
        let devs: Vec<&crate::scripts::DetectedScript> = mixed_p
            .scripts
            .iter()
            .filter(|script| script.name == "dev")
            .collect();
        assert_eq!(
            devs.len(),
            2,
            "node and python dev scripts are both kept: {mixed_p:?}"
        );
        assert!(
            devs.iter().any(|script| script.command == "vite"),
            "node script kept: {:?}",
            mixed_p.scripts
        );
        assert!(
            devs.iter()
                .any(|script| script.command.ends_with(" -m pkg.cli")),
            "python script kept: {:?}",
            mixed_p.scripts
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn go_project_detected_as_go_kind() {
        let root = temp_root("go-kind");
        let dir = root.join("goproj");
        git_marker(&dir);
        write(
            &dir,
            "go.mod",
            "module example.com/demo\n\ngo 1.22\n\nrequire github.com/lib/pq v1.0\n",
        );
        let projects = scan(&config_for(&root));
        let project = by_name(&projects, "demo").expect("go project discovered by module name");
        assert_eq!(project.kind, ProjectKind::Go);
        assert_eq!(project.framework.as_deref(), Some("go"));
        assert!(project.databases.iter().any(|db| db.engine == "postgres"), "go dep feeds core databases: {:?}", project.databases);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn lang_go_disabled_falls_back_generic_and_next() {
        let root = temp_root("go-disabled");
        let only = root.join("only-go");
        git_marker(&only);
        write(&only, "go.mod", "module example.com/onlygo\n");
        let both = root.join("go-rust");
        git_marker(&both);
        write(&both, "go.mod", "module example.com/both\n");
        write(&both, "Cargo.toml", "[package]\nname = \"gorust\"\nversion = \"0.3.0\"\n");
        let mut config = config_for(&root);
        config.lang_go = false;
        let projects = scan(&config);
        let only_p = by_name(&projects, "only-go").expect("git fallback project when go detector disabled");
        assert_eq!(only_p.kind, ProjectKind::Generic);
        assert!(only_p.framework.is_none());
        let both_p = by_name(&projects, "gorust").expect("next matching detector wins when go disabled");
        assert_eq!(both_p.kind, ProjectKind::Rust);
        assert_eq!(both_p.framework.as_deref(), Some("rust"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_registry_dispatches_nothing() {
        let root = temp_root("empty-registry");
        let dir = root.join("bare");
        git_marker(&dir);
        write(&dir, "Cargo.toml", "[package]\nname = \"bare\"\nversion = \"0.1.0\"\n");
        let config = config_for(&root);
        let outcomes = dispatch_detectors(&[], &dir, &config);
        assert_eq!(outcomes.matched_count(), 0, "an empty registry matches nothing");
        assert!(outcomes.node.is_none());
        assert!(outcomes.rust.is_none());
        assert!(outcomes.go.is_none());
        assert!(!crate::plugins::any_detector_matches(&[], &dir, &config));
        // No declared kind means the core Generic fallback, never a panic.
        assert!(crate::plugins::project_kind_from_registry("").is_none());
        assert!(crate::plugins::project_kind_from_registry("unknown-tech").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn disabled_node_does_not_expand_workspace_members() {
        let root = temp_root("node-workspaces-off");
        let mono = root.join("mono");
        git_marker(&mono);
        write(
            &mono,
            "package.json",
            r#"{"name":"mono","workspaces":["packages/*"],"scripts":{"dev":"vite"}}"#,
        );
        write(
            &mono.join("packages/liba"),
            "package.json",
            r#"{"name":"liba","scripts":{"build":"tsc"}}"#,
        );
        let mut config = config_for(&root);
        config.lang_node = false;
        let projects = scan(&config);
        let mono_p = by_name(&projects, "mono").expect("git fallback keeps the root");
        assert_eq!(mono_p.kind, ProjectKind::Generic);
        assert!(
            by_name(&projects, "liba").is_none(),
            "workspace members are a node-plugin extraction; disabled node must not expand them: {projects:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn swift_project_via_registry_markers() {
        let root = temp_root("swift-markers");
        let dir = root.join("swiftapp");
        git_marker(&dir);
        write(
            &dir,
            "Package.swift",
            "// swift-tools-version: 5.9\nimport PackageDescription\nlet package = Package(\nname: \"DemoSwift\",\ntargets: []\n)\n",
        );
        let projects = scan(&config_for(&root));
        let project = by_name(&projects, "DemoSwift").expect("swift project discovered");
        assert_eq!(project.kind, ProjectKind::Swift);
        assert_eq!(project.framework.as_deref(), Some("swift"));
        let _ = fs::remove_dir_all(&root);
    }
}
