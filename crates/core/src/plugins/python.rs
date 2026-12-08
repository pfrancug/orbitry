//! Native Python technology detector plugin. The implementation lives in
//! `plugins/python/classifier.rs` and is included below, the same embedding
//! pattern the AutoHotkey plugin uses. When disabled (`langPython` off) the
//! detector does not run: no name/version/framework/deps come from
//! pyproject.toml/requirements.txt/setup.py (see `plugins/mod.rs`).

use std::path::Path;

use crate::config::Config;
use crate::plugins::TechPluginStatus;

include!("../../../../plugins/python/classifier.rs");

/// Plugin manifest (`plugins/python/plugin.json`), embedded at build time
/// like the AutoHotkey manifest.
#[allow(dead_code)]
const PLUGIN_MANIFEST: &str = include_str!("../../../../plugins/python/plugin.json");

pub fn status(config: &Config) -> TechPluginStatus {
    super::tech_status(config.lang_python)
}
