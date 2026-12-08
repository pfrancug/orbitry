//! Native Swift technology detector plugin. The implementation lives in
//! `plugins/swift/classifier.rs` and is included below, the same embedding
//! pattern the AutoHotkey plugin uses. When disabled (`langSwift` off) the
//! detector does not run: no name/framework/dep tokens come from
//! Package.swift/project.yml/Xcode bundles (see `plugins/mod.rs`).

use crate::config::Config;
use crate::plugins::TechPluginStatus;

include!("../../../../plugins/swift/classifier.rs");

/// Plugin manifest (`plugins/swift/plugin.json`), embedded at build time
/// like the AutoHotkey manifest.
#[allow(dead_code)]
const PLUGIN_MANIFEST: &str = include_str!("../../../../plugins/swift/plugin.json");

pub fn status(config: &Config) -> TechPluginStatus {
    super::tech_status(config.lang_swift)
}
