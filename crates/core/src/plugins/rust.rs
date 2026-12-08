//! Native Rust technology detector plugin. The implementation lives in
//! `plugins/rust/classifier.rs` and is included below, the same embedding
//! pattern the AutoHotkey plugin uses. When disabled (`langRust` off) the
//! detector does not run: no name/version/framework/deps come from
//! `Cargo.toml` (see `plugins/mod.rs` uniform contract).

use std::path::Path;

use crate::config::Config;
use crate::plugins::TechPluginStatus;

include!("../../../../plugins/rust/classifier.rs");

/// Plugin manifest (`plugins/rust/plugin.json`), embedded at build time
/// like the AutoHotkey manifest.
#[allow(dead_code)]
const PLUGIN_MANIFEST: &str = include_str!("../../../../plugins/rust/plugin.json");

pub fn status(config: &Config) -> TechPluginStatus {
    super::tech_status(config.lang_rust)
}
