//! Native Go technology detector plugin. The implementation lives in
//! `plugins/go/classifier.rs` and is included below, the same embedding
//! pattern the AutoHotkey plugin uses. When disabled (`langGo` off) the
//! detector does not run: no name/framework/deps come from `go.mod`
//! (see `plugins/mod.rs` uniform contract).

use std::path::Path;

use crate::config::Config;
use crate::plugins::TechPluginStatus;

include!("../../../../plugins/go/classifier.rs");

/// Plugin manifest (`plugins/go/plugin.json`), embedded at build time
/// like the AutoHotkey manifest.
#[allow(dead_code)]
const PLUGIN_MANIFEST: &str = include_str!("../../../../plugins/go/plugin.json");

pub fn status(config: &Config) -> TechPluginStatus {
    super::tech_status(config.lang_go)
}
