//! Native Docker technology detector plugin. The implementation lives in
//! `plugins/docker/classifier.rs` and is included below, the same embedding
//! pattern the AutoHotkey plugin uses. When disabled (`langDocker` off) the
//! scan detector does not run (no docker kind/framework/compose inputs to
//! the core databases service); the compose runtime actions keep their own
//! availability reporting. See `plugins/mod.rs` uniform contract.

use crate::config::Config;
use crate::plugins::TechPluginStatus;

include!("../../../../plugins/docker/classifier.rs");

/// Plugin manifest (`plugins/docker/plugin.json`), embedded at build time
/// like the AutoHotkey manifest.
#[allow(dead_code)]
const PLUGIN_MANIFEST: &str = include_str!("../../../../plugins/docker/plugin.json");

pub fn status(config: &Config) -> TechPluginStatus {
    super::tech_status(config.lang_docker)
}
