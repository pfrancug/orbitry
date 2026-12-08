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
    Some(PythonExtract {
        name_version: read_pyproject(dir),
        framework: Some("python".to_string()),
        dep_names: dep_names_in(dir),
        ai_dep_names: ai_dependency_names_in(dir),
    })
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
