// Rust technology plugin classifier.
//
// This file is the plugin implementation and lives in `plugins/rust/`; it
// is included into `crates/core/src/plugins/rust.rs` with `include!`, the
// same embedding pattern the AutoHotkey plugin uses. The extraction logic
// below is the former `crates/core/src/scan.rs` Cargo.toml handling moved
// verbatim (name/version, workspace-root folder fallback), plus the
// dependency-name reader formerly in `databases/deps.rs` so the core
// database service consumes this plugin-produced list.

/// Everything the core scan needs from a `Cargo.toml`.
#[derive(Debug, Clone)]
pub struct RustExtract {
    /// `[package]` name/version, `[workspace]` folder fallback, or `None`
    /// when neither table yields a package (scan.rs `read_cargo_package`).
    pub name_version: Option<(String, Option<String>)>,
    /// Framework value produced by this classifier (never a core literal).
    pub framework: Option<String>,
    /// Dependency names (dependencies + dev/build-dependencies) for the
    /// core databases service. `None` when Cargo.toml is missing/unparsable.
    pub dep_names: Option<Vec<String>>,
}

/// Classify one candidate directory. Called by the generic core scan only
/// when this plugin is enabled and its registry marker matched.
pub fn classify(dir: &Path) -> Option<RustExtract> {
    if !dir.join("Cargo.toml").exists() {
        return None;
    }
    Some(RustExtract {
        name_version: read_cargo_package(dir),
        framework: Some("rust".to_string()),
        dep_names: dep_names_in(dir),
    })
}

/// Dependency names from `Cargo.toml`. Formerly
/// `databases::deps::read_cargo_dep_names`, moved verbatim.
pub fn dep_names_in(dir: &Path) -> Option<Vec<String>> {
    let text = crate::util::read_text_capped(dir.join("Cargo.toml"))?;
    let value: toml::Value = text.parse().ok()?;
    let mut names = Vec::new();
    for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(table) = value.get(section).and_then(|v| v.as_table()) {
            names.extend(table.keys().cloned());
        }
    }
    Some(names)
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
        return Some((crate::scan::folder_name(dir), None));
    }
    None
}
