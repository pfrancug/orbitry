// Python technology plugin classifier.
//
// This file is the plugin implementation and lives in `plugins/python/`;
// it is included into `crates/core/src/plugins/python.rs` with `include!`,
// the same embedding pattern the AutoHotkey plugin uses. The extraction
// logic below is the former `crates/core/src/scan.rs` pyproject handling
// moved verbatim, plus the dependency readers formerly in
// `databases/deps.rs` and `ai.rs`, so the core databases/AI services
// consume plugin-produced lists. Detection markers (registry): pyproject.toml,
// requirements.txt, setup.py. A setup.py-only project matches with no
// name/version or dependency extraction, exactly as the file provides no
// `[project]` table to read.
//
// Runnable scripts are this plugin's own list: declared entry points plus
// conventional entry files (union). The core scan appends that list to the
// project's scripts; it never merges or deduplicates it against scripts
// produced by other plugins.

use std::collections::BTreeSet;
// `Path` comes from the embedding module (`plugins/python.rs`), like the rest
// of this file's core imports; only `PathBuf` is imported here.
use std::path::PathBuf;

use crate::config::ScriptKind;
use crate::scripts::{classify_scope, detect_scripts, DetectedScript, ScriptSource};

/// Stable blocked-reason code attached to generated scripts when no Python
/// interpreter can be resolved, so a script is never silently launched as a
/// bare `python` that may not exist or may resolve inside the project folder.
/// The UI disables blocked scripts, maps this code to localized text, and
/// falls back to the raw value for unknown reasons.
const MISSING_INTERPRETER: &str = "python-missing";

/// Virtualenv directory names, in precedence order.
const VENV_DIRS: &[&str] = &[".venv", "venv", "virtualenv", "env"];

/// Interpreter the generated commands use, plus the block reason when no
/// interpreter exists on this machine or in the project.
struct ProjectInterpreter {
    /// Command token: an absolute (quoted when it contains spaces) path, or
    /// `python` only as the blocked last resort.
    token: String,
    blocked_reason: Option<String>,
}

/// Everything the core scan needs from the Python manifests.
#[derive(Debug, Clone, Default)]
pub struct PythonExtract {
    /// `[project]`/`[tool.poetry]` name/version from pyproject.toml.
    pub name_version: Option<(String, Option<String>)>,
    /// Framework value produced by this classifier (never a core literal).
    pub framework: Option<String>,
    /// Dependency names for the core databases service. `None` when no
    /// names were found (former `read_python_dep_names` semantics).
    pub dep_names: Option<Vec<String>>,
    /// AI-related package names already filtered by this plugin's rules
    /// (former `ai.rs` Python collection, moved verbatim).
    pub ai_dep_names: Vec<String>,
    /// Runnable scripts: declared entry points plus conventional entry
    /// files (union), owned entirely by this plugin.
    pub scripts: Vec<DetectedScript>,
}

/// Classify one candidate directory. Called by the generic core scan only
/// when this plugin is enabled and its registry marker matched.
pub fn classify(dir: &Path) -> Option<PythonExtract> {
    if !dir.join("pyproject.toml").exists()
        && !dir.join("requirements.txt").exists()
        && !dir.join("setup.py").exists()
    {
        return None;
    }
    let dep_names_opt = dep_names_in(dir);
    let dep_names_set: BTreeSet<String> = dep_names_opt
        .as_deref()
        .map(|names| names.iter().cloned().collect())
        .unwrap_or_default();
    let interpreter = project_interpreter(dir);
    let explicit = explicit_scripts(dir, &interpreter.token);
    let mut scripts = detect_scripts(&explicit, &[], dir, &dep_names_set);
    for script in &mut scripts {
        script.source = ScriptSource::Python;
        if let Some(reason) = &interpreter.blocked_reason {
            script.blocked_reason = Some(reason.clone());
        }
    }
    // Union: a project may declare a CLI entry point and still keep a
    // conventional `server/app.py`. Names stay unique within this list.
    let mut taken: BTreeSet<String> = scripts.iter().map(|script| script.name.clone()).collect();
    scripts.extend(fallback_scripts(
        dir,
        &interpreter.token,
        interpreter.blocked_reason.as_deref(),
        &dep_names_set,
        &mut taken,
    ));
    Some(PythonExtract {
        name_version: read_pyproject(dir),
        framework: Some("python".to_string()),
        dep_names: dep_names_opt,
        ai_dep_names: ai_dependency_names_in(dir),
        scripts,
    })
}

/// Explicit entry-point scripts declared in `pyproject.toml`:
/// `[project.scripts]` (PEP 621), `[tool.poetry.scripts]` (Poetry), and
/// `[tool.setuptools.entry-points]` console_scripts (setuptools). Each
/// spec becomes a runnable interpreter command; a name repeated across
/// tables is kept once (first table wins).
fn explicit_scripts(dir: &Path, interpreter: &str) -> Vec<(String, String)> {
    let Some(text) = crate::util::read_text_capped(dir.join("pyproject.toml")) else {
        return Vec::new();
    };
    let Ok(value) = text.parse::<toml::Value>() else {
        return Vec::new();
    };
    let mut scripts: Vec<(String, String)> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut add = |table: &toml::map::Map<String, toml::Value>| {
        for (name, spec) in table {
            // Non-string TOML values are not entry points; skip them.
            let Some(spec) = spec.as_str() else {
                continue;
            };
            let Some(command) = entry_point_command(interpreter, spec) else {
                continue;
            };
            if seen.insert(name.clone()) {
                scripts.push((name.clone(), command));
            }
        }
    };
    // [project.scripts] (PEP 621)
    if let Some(table) = value
        .get("project")
        .and_then(|p| p.get("scripts"))
        .and_then(|s| s.as_table())
    {
        add(table);
    }
    // [tool.poetry.scripts] (Poetry)
    if let Some(table) = value
        .get("tool")
        .and_then(|t| t.get("poetry"))
        .and_then(|p| p.get("scripts"))
        .and_then(|s| s.as_table())
    {
        add(table);
    }
    // [tool.setuptools.entry-points] console_scripts (setuptools)
    if let Some(table) = value
        .get("tool")
        .and_then(|t| t.get("setuptools"))
        .and_then(|s| s.get("entry-points"))
        .and_then(|e| e.as_table())
        .and_then(|c| c.get("console_scripts"))
        .and_then(|cs| cs.as_table())
    {
        add(table);
    }
    scripts
}

/// Entry-point spec (`module:callable`, optionally with trailing
/// `[extras]`) turned into the command that runs it. `python -m module`
/// is enough: the callable lives inside that module, so only the module
/// part is used. A `.py` target (older Poetry script paths) runs as a
/// file; a spec without a callable is still treated as a module. `None`
/// when the spec has no usable target.
fn entry_point_command(interpreter: &str, spec: &str) -> Option<String> {
    let module = spec.split(':').next().unwrap_or(spec).trim();
    let module = module.split_whitespace().next().unwrap_or(module);
    if module.is_empty() {
        return None;
    }
    if module.ends_with(".py") {
        Some(format!("{interpreter} {module}"))
    } else {
        Some(format!("{interpreter} -m {module}"))
    }
}

/// Resolve the interpreter generated commands use, before any command is
/// built:
///
/// 1. a virtualenv inside the project (the documented `VENV_DIRS` order, then
///    `VIRTUAL_ENV` when it points at the project or a subdirectory) — the
///    absolute path to that venv's `python` is emitted, without following the
///    final symlink (a POSIX venv's `bin/python` is a symlink to the base
///    interpreter; resolving it would lose the venv and its dependencies);
/// 2. otherwise the globally resolved absolute interpreter path from the
///    shared runtime probe (its 60 s cache is shared with the plugin panel, so
///    a scan does not probe per project; a cold cache may run one
///    `python --version` for the whole machine, never a project command);
/// 3. otherwise the script is blocked with [`MISSING_INTERPRETER`] instead of
///    being runnable as a bare `python`.
///
/// Project-local candidates are only checked for existence; no user project is
/// started or executed here.
fn project_interpreter(dir: &Path) -> ProjectInterpreter {
    let local = venv_python_in(dir).or_else(|| virtual_env_python(dir));
    if let Some(path) = local.as_deref().and_then(local_interpreter_file) {
        return ProjectInterpreter {
            token: interpreter_token(&path),
            blocked_reason: None,
        };
    }
    let runtime = crate::plugins::runtime::python_runtime();
    if let Some(path) = runtime.path.as_deref().filter(|path| !path.trim().is_empty()) {
        return ProjectInterpreter {
            token: interpreter_token(Path::new(path)),
            blocked_reason: None,
        };
    }
    // Blocked: the command stays readable for the preview, but the UI
    // disables the script and shows the reason.
    ProjectInterpreter {
        token: "python".to_string(),
        blocked_reason: Some(MISSING_INTERPRETER.to_string()),
    }
}

/// Absolute path of an existing project-local interpreter candidate. Only a
/// relative path is joined with the current directory, and a Windows verbatim
/// prefix is dropped; the final component is never resolved, because a POSIX
/// virtualenv's `bin/python` is a symlink to the base interpreter, so
/// canonicalizing it would lose the venv. `None` when the file is gone or its
/// path is not valid UTF-8 (the command cannot represent it).
fn local_interpreter_file(path: &Path) -> Option<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    // Check the real path first: `display_path` is lossy, so a non-UTF-8
    // path (a POSIX virtualenv under such a path) must not be rejected just
    // because its lossy form does not exist.
    if !absolute.is_file() {
        return None;
    }
    // The interpreter command is a UTF-8 string. A non-UTF-8 path cannot be
    // represented, so return `None` and fall through to the global interpreter
    // probe / blocked state instead of emitting a lossy path that does not
    // exist.
    if absolute.to_str().is_none() {
        return None;
    }
    Some(PathBuf::from(crate::config::display_path(&absolute)))
}

/// Project-local interpreter, in the documented precedence: every
/// `Scripts/python.exe` (Windows layout) of [`VENV_DIRS`] first, then every
/// `bin/python` (POSIX layout). Only existing files match.
fn venv_python_in(dir: &Path) -> Option<PathBuf> {
    for rel in ["Scripts/python.exe", "bin/python"] {
        for name in VENV_DIRS {
            let candidate = dir.join(name).join(rel);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// The interpreter of an already-activated virtualenv, but only when
/// `VIRTUAL_ENV` canonicalizes to the project directory or a subdirectory of
/// it. Environment variables are read; no `.env` file is ever opened.
fn virtual_env_python(dir: &Path) -> Option<PathBuf> {
    let raw = std::env::var_os("VIRTUAL_ENV")?;
    let env = std::fs::canonicalize(PathBuf::from(raw)).ok()?;
    let root = std::fs::canonicalize(dir).ok()?;
    if !env.starts_with(&root) {
        return None;
    }
    venv_python_at(&env)
}

/// `python` inside one virtualenv root, Windows layout first.
fn venv_python_at(venv: &Path) -> Option<PathBuf> {
    ["Scripts/python.exe", "bin/python"]
        .into_iter()
        .map(|rel| venv.join(rel))
        .find(|candidate| candidate.is_file())
}

/// Command token for an interpreter path: absolute, quoted only when it
/// contains whitespace (the command parser is quote-aware).
fn interpreter_token(path: &Path) -> String {
    let text = crate::config::display_path(path);
    if text.chars().any(char::is_whitespace) {
        format!("\"{text}\"")
    } else {
        text
    }
}

/// Conventional entry-point files, reported next to explicit entry
/// points (union). Names come from the file path and stay unique within
/// the Python list (`server/app`, `app`, `main`, `manage`, ...), because
/// runs and start lookups are keyed by name plus plugin source. A
/// `blocked_reason` is carried over from the interpreter resolution so every
/// generated Python script is disabled when no interpreter exists.
fn fallback_scripts(
    dir: &Path,
    interpreter: &str,
    blocked_reason: Option<&str>,
    dep_names: &BTreeSet<String>,
    taken: &mut BTreeSet<String>,
) -> Vec<DetectedScript> {
    const CANDIDATES: &[&str] = &[
        "server/app.py",
        "server/main.py",
        "app.py",
        "main.py",
        "manage.py",
        "run.py",
        "cli.py",
    ];
    let django = dep_names.contains("django");
    let mut scripts = Vec::new();
    for rel in CANDIDATES {
        if !dir.join(rel).is_file() {
            continue;
        }
        let base = rel.trim_end_matches(".py");
        let (command, kind) = if *rel == "manage.py" {
            if django {
                (format!("{interpreter} manage.py runserver"), ScriptKind::Dev)
            } else {
                // Plain `python manage.py` only prints command help: list
                // it as a non-run script, never as a dev/run action.
                (format!("{interpreter} manage.py"), ScriptKind::Other)
            }
        } else {
            (format!("{interpreter} {rel}"), ScriptKind::Dev)
        };
        let name = unique_name(taken, base);
        let scope = classify_scope(&name, dir, dep_names);
        scripts.push(DetectedScript {
            name,
            command,
            kind,
            scope,
            cwd: Some(crate::config::display_path(dir)),
            source: ScriptSource::Python,
            source_name: None,
            label: None,
            ahk_version: None,
            blocked_reason: blocked_reason.map(ToString::to_string),
            autostart_eligible: false,
        });
    }
    scripts
}

/// Insert `base` into `taken`, appending a numeric suffix when the name
/// is already used so every Python script keeps a distinct key.
fn unique_name(taken: &mut BTreeSet<String>, base: &str) -> String {
    let mut candidate = base.to_string();
    let mut suffix = 2;
    while !taken.insert(candidate.clone()) {
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
    candidate
}

/// Dependency names from pyproject.toml + requirements.txt. Formerly
/// `databases::deps::read_python_dep_names`, moved verbatim.
pub fn dep_names_in(dir: &Path) -> Option<Vec<String>> {
    let mut names = Vec::new();
    if let Some(text) = crate::util::read_text_capped(dir.join("pyproject.toml")) {
        if let Ok(value) = text.parse::<toml::Value>() {
            if let Some(project) = value.get("project") {
                if let Some(deps) = project.get("dependencies").and_then(|v| v.as_array()) {
                    for dep in deps {
                        if let Some(s) = dep.as_str() {
                            names.push(python_dep_name(s));
                        }
                    }
                }
            }
            if let Some(poetry) = value.get("tool").and_then(|t| t.get("poetry")) {
                if let Some(deps) = poetry.get("dependencies").and_then(|v| v.as_table()) {
                    names.extend(deps.keys().cloned());
                }
            }
        }
    }
    if let Some(text) = crate::util::read_text_capped(dir.join("requirements.txt")) {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('-') {
                continue;
            }
            names.push(python_dep_name(line));
        }
    }
    if names.is_empty() {
        None
    } else {
        Some(names)
    }
}

pub fn python_dep_name(spec: &str) -> String {
    let base = spec
        .split(['=', '<', '>', '!', '~', ';', '['])
        .next()
        .unwrap_or(spec)
        .trim();
    base.to_ascii_lowercase()
}

fn read_pyproject(dir: &Path) -> Option<(String, Option<String>)> {
    let text = crate::util::read_text_capped(dir.join("pyproject.toml"))?;
    let value: toml::Value = text.parse().ok()?;
    if let Some(project) = value.get("project") {
        let name = project
            .get("name")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| crate::scan::folder_name(dir));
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
            .unwrap_or_else(|| crate::scan::folder_name(dir));
        let version = poetry
            .get("version")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        return Some((name, version));
    }
    None
}

const PYTHON_AI_PACKAGES: &[&str] = &[
    "openai",
    "anthropic",
    "langchain",
    "langchain-core",
    "langchain-openai",
    "transformers",
    "torch",
    "torchvision",
    "torchaudio",
    "diffusers",
    "accelerate",
    "sentence-transformers",
    "ollama",
    "llama-cpp-python",
    "llama_cpp",
    "comfyui",
    "safetensors",
    "huggingface-hub",
    "gradio",
    "vllm",
];

/// AI-related Python package names in this directory. Formerly the Python
/// collection in `crates/core/src/ai.rs` (`collect_python_ai`), moved
/// verbatim; the core AI service inserts these names unchanged.
pub fn ai_dependency_names_in(dir: &Path) -> Vec<String> {
    let mut found = std::collections::BTreeSet::new();
    for file in ["requirements.txt", "requirements-dev.txt"] {
        if let Some(text) = crate::util::read_text_capped(dir.join(file)) {
            for line in text.lines() {
                let pkg = python_req_name(line);
                if let Some(pkg) = pkg {
                    if is_python_ai_package(&pkg) {
                        found.insert(pkg);
                    }
                }
            }
        }
    }
    if let Some(text) = crate::util::read_text_capped(dir.join("pyproject.toml")) {
        let lower = text.to_ascii_lowercase();
        for pkg in PYTHON_AI_PACKAGES {
            // Cheap token search in pyproject bodies.
            if lower.contains(&format!("\"{pkg}\""))
                || lower.contains(&format!("'{pkg}'"))
                || lower.contains(&format!("\n{pkg} "))
                || lower.contains(&format!("\n{pkg}="))
                || lower.contains(&format!("\n{pkg}\n"))
            {
                found.insert((*pkg).to_string());
            }
        }
    }
    found.into_iter().collect()
}

fn python_req_name(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('-') {
        return None;
    }
    let token = trimmed
        .split(['=', '>', '<', '!', ';', '[', ' ', '\t'])
        .next()?
        .trim();
    if token.is_empty() {
        return None;
    }
    Some(token.to_ascii_lowercase())
}

fn is_python_ai_package(name: &str) -> bool {
    PYTHON_AI_PACKAGES.iter().any(|item| *item == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "orbitry-python-interpreter-{}-{name}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(dir: &Path, rel: &str) {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, b"").unwrap();
    }

    #[test]
    fn venv_detection_finds_the_windows_scripts_layout() {
        let dir = temp_dir("scripts");
        touch(&dir, ".venv/Scripts/python.exe");
        assert_eq!(
            venv_python_in(&dir),
            Some(dir.join(".venv").join("Scripts").join("python.exe"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn venv_detection_finds_the_posix_bin_layout() {
        let dir = temp_dir("bin");
        touch(&dir, "venv/bin/python");
        assert_eq!(
            venv_python_in(&dir),
            Some(dir.join("venv").join("bin").join("python"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn venv_precedence_is_scripts_then_bin_then_dir_order() {
        // Every `Scripts/python.exe` candidate outranks every `bin/python`
        // one, and within a layout the documented directory order applies.
        let dir = temp_dir("precedence");
        touch(&dir, "venv/Scripts/python.exe");
        touch(&dir, ".venv/bin/python");
        assert_eq!(
            venv_python_in(&dir),
            Some(dir.join("venv").join("Scripts").join("python.exe")),
            "a Scripts interpreter wins over an earlier venv dir's bin one"
        );

        touch(&dir, ".venv/Scripts/python.exe");
        assert_eq!(
            venv_python_in(&dir),
            Some(dir.join(".venv").join("Scripts").join("python.exe")),
            ".venv wins between two Scripts interpreters"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn venv_detection_returns_none_without_a_virtualenv() {
        let dir = temp_dir("none");
        touch(&dir, "app.py");
        assert_eq!(venv_python_in(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn interpreter_token_quotes_only_paths_with_spaces() {
        assert_eq!(
            interpreter_token(Path::new("/usr/bin/python3")),
            "/usr/bin/python3"
        );
        assert_eq!(
            interpreter_token(Path::new(r"C:\Program Files\Python\python.exe")),
            "\"C:\\Program Files\\Python\\python.exe\""
        );
    }

    #[cfg(unix)]
    #[test]
    fn project_interpreter_keeps_a_symlinked_venv_interpreter_in_the_venv() {
        // A POSIX virtualenv's `bin/python` is a symlink to the base
        // interpreter. Canonicalizing it would emit the base path, lose the
        // venv, and with it every installed dependency.
        let dir = temp_dir("venv-symlink");
        std::fs::create_dir_all(dir.join("base")).unwrap();
        let base = dir.join("base").join("python3");
        std::fs::write(&base, b"").unwrap();
        std::fs::create_dir_all(dir.join(".venv").join("bin")).unwrap();
        std::os::unix::fs::symlink(&base, dir.join(".venv").join("bin").join("python")).unwrap();

        let interpreter = project_interpreter(&dir);
        assert!(interpreter.blocked_reason.is_none());
        let token = interpreter.token.trim_matches('"');
        let venv = crate::config::display_path(&dir.join(".venv"));
        assert!(
            token.starts_with(&venv),
            "the venv interpreter must not resolve to the base interpreter: {token}"
        );
        assert_ne!(token, crate::config::display_path(&base));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_interpreter_file_checks_the_real_path() {
        let dir = temp_dir("local-file");
        touch(&dir, ".venv/bin/python");
        let python = dir.join(".venv").join("bin").join("python");
        assert_eq!(
            local_interpreter_file(&python),
            Some(PathBuf::from(crate::config::display_path(&python)))
        );
        assert_eq!(
            local_interpreter_file(&dir.join(".venv").join("bin").join("missing")),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A lossy `display_path` must never be used for the token: it would point
    /// at a path that does not exist, so a non-UTF-8 virtualenv is rejected and
    /// the caller falls through to the global interpreter probe.
    #[cfg(unix)]
    #[test]
    fn local_interpreter_file_rejects_a_non_utf8_path() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = temp_dir("non-utf8");
        let venv = dir.join(OsStr::from_bytes(b"venv-\xff"));
        std::fs::create_dir_all(venv.join("bin")).unwrap();
        let python = venv.join("bin").join("python");
        std::fs::write(&python, b"").unwrap();
        assert_eq!(local_interpreter_file(&python), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
