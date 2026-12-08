// Go technology plugin classifier.
//
// This file is the plugin implementation and lives in `plugins/go/`; it
// is included into `crates/core/src/plugins/go.rs` with `include!`, the
// same embedding pattern the other technology plugins use. The extraction
// logic below is the former `crates/core/src/scan.rs` go.mod handling moved
// verbatim (module name), plus the dependency-name reader formerly applied
// by the scan from `databases/deps.rs` so the core database service
// consumes this plugin-produced list.

/// Everything the core scan needs from a `go.mod`.
#[derive(Debug, Clone)]
pub struct GoExtract {
    /// Module path from the `module` line, when present.
    pub module: Option<String>,
    /// Framework value produced by this classifier (never a core literal).
    pub framework: Option<String>,
    /// Dependency names for the core databases service.
    pub dep_names: Option<Vec<String>>,
}

/// Classify one candidate directory. Called by the generic core scan only
/// when this plugin is enabled and its registry marker matched.
pub fn classify(dir: &Path) -> Option<GoExtract> {
    if !dir.join("go.mod").exists() {
        return None;
    }
    Some(GoExtract {
        module: read_go_module(dir),
        framework: Some("go".to_string()),
        dep_names: dep_names_in(dir),
    })
}

/// Dependency names from `go.mod`. Moved verbatim from
/// `databases::deps::read_go_dep_names`; the legacy databases entry point
/// (`DatabaseInputs::from_dir`) now reads through this classifier too, so
/// core keeps no `go.mod` reader of its own.
pub fn dep_names_in(dir: &Path) -> Option<Vec<String>> {
    let text = crate::util::read_text_capped(dir.join("go.mod"))?;
    let mut names = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("require ") && !line.contains('(') {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2 {
                names.push(parts[1].to_string());
            }
        } else if line.contains('/') && !line.starts_with("module ") && !line.starts_with("go ") {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if !parts.is_empty() && parts[0].contains('/') {
                names.push(parts[0].to_string());
            }
        }
    }
    Some(names)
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
