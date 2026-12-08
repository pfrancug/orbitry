// Node.js technology plugin classifier.
//
// This file is the plugin implementation and lives in `plugins/node/`; it
// is included into `crates/core/src/plugins/node.rs` with `include!`, the
// same embedding pattern the AutoHotkey plugin uses. The extraction logic
// below is the former `crates/core/src/scan.rs` package.json handling moved
// verbatim (name/version/scripts/framework/deps), plus the dependency-list
// reader formerly in `databases/deps.rs` so the core database/AI services
// consume plugin-produced lists. Script kind/scope classification stays a
// generic core service (`crate::scripts::detect_scripts`).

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

/// Everything the core scan needs from a `package.json`, extracted by this
/// plugin. `Some` is returned whenever the manifest exists, even when it
/// does not parse (kind is still javascript, fields stay empty) — the same
/// behavior the inline scan code had.
#[derive(Debug, Clone)]
pub struct NodeExtract {
    pub name: Option<String>,
    pub version: Option<String>,
    pub scripts: Vec<DetectedScript>,
    pub framework: Option<String>,
    /// Dependency names feeding script scope + framework detection
    /// (dependencies + devDependencies + peerDependencies).
    pub dep_names: BTreeSet<String>,
    /// All dependency names (also optionalDependencies) feeding the core
    /// databases/AI services. `None` when the manifest does not parse.
    pub all_dep_names: Option<Vec<String>>,
}

/// Classify one candidate directory. Called by the generic core scan only
/// when this plugin is enabled and its registry marker matched.
pub fn classify(dir: &Path, config: &Config) -> Option<NodeExtract> {
    let package_path = dir.join("package.json");
    if !package_path.exists() {
        return None;
    }
    let mut extract = NodeExtract {
        name: None,
        version: None,
        scripts: Vec::new(),
        framework: None,
        dep_names: BTreeSet::new(),
        all_dep_names: all_dep_names_in(dir),
    };
    if let Some(pkg) = read_package(&package_path) {
        extract.name = pkg.name.filter(|s| !s.is_empty());
        extract.version = pkg.version;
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
        extract.scripts =
            detect_scripts(&script_pairs, &config.script_patterns, dir, &dep_names);
        extract.framework = guess_js_framework(&dep_names);
        extract.dep_names = dep_names;
    }
    Some(extract)
}

/// All dependency names from `package.json` (dependencies, devDependencies,
/// peerDependencies, optionalDependencies — in that order). Formerly
/// `databases::deps::read_js_dep_names`; the core databases/AI services now
/// consume this plugin-produced list.
pub fn all_dep_names_in(dir: &Path) -> Option<Vec<String>> {
    let data = crate::util::read_bytes_capped(dir.join("package.json"))?;
    let data = crate::config::strip_bom(&data);
    let value: Value = serde_json::from_slice(data).ok()?;
    let mut names = Vec::new();
    for key in ["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"] {
        if let Some(map) = value.get(key).and_then(|v| v.as_object()) {
            names.extend(map.keys().cloned());
        }
    }
    Some(names)
}

/// Workspace member directories declared by this package (list or
/// `packages` object), plus the implicit `apps/*` fallback. Formerly the
/// `workspace_members` helper in `scan.rs`, moved verbatim; the generic
/// scan still owns when members are expanded (only for enabled plugins).
pub fn workspace_member_dirs(dir: &Path) -> Vec<PathBuf> {
    let package_path = dir.join("package.json");
    if !package_path.exists() {
        return Vec::new();
    }
    let mut patterns = Vec::new();
    if let Some(pkg) = read_package(&package_path) {
        if let Some(workspaces) = pkg.workspaces {
            patterns.extend(workspaces.patterns());
        }
    }
    if dir.join("apps").is_dir() && !patterns.iter().any(|p| p == "apps/*" || p == "apps/*/")
    {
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
                        if path.is_dir() && !crate::scan::should_skip(&path) {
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
                        if path.is_dir() && !crate::scan::should_skip(&path) {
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

fn read_package(path: &Path) -> Option<PackageJson> {
    let data = crate::util::read_bytes_capped(path)?;
    let data = crate::config::strip_bom(&data);
    serde_json::from_slice(data).ok()
}

/// Framework guess from dependency names. Moved verbatim from
/// `crates/core/src/scripts.rs` (`guess_js_framework`).
pub fn guess_js_framework(dep_names: &BTreeSet<String>) -> Option<String> {
    const ORDER: &[(&str, &str)] = &[
        ("next", "next"),
        ("nuxt", "nuxt"),
        ("@remix-run/react", "remix"),
        ("@sveltejs/kit", "sveltekit"),
        ("astro", "astro"),
        ("gatsby", "gatsby"),
        ("vite", "vite"),
        ("electron", "electron"),
        ("@tauri-apps/api", "tauri"),
        ("@nestjs/core", "nestjs"),
        ("hono", "hono"),
        ("fastify", "fastify"),
        ("express", "express"),
        ("@angular/core", "angular"),
        ("vue", "vue"),
        ("svelte", "svelte"),
        ("react", "react"),
        ("preact", "preact"),
        ("solid-js", "solid"),
    ];
    ORDER
        .iter()
        .find(|(dep, _)| dep_names.contains(*dep))
        .map(|(_, name)| (*name).to_string())
}
