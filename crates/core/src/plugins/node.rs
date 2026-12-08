//! Native Node.js technology detector plugin. The implementation lives in
//! `plugins/node/classifier.rs` and is included below, the same embedding
//! pattern the AutoHotkey plugin uses. When disabled (`langNode` off) the
//! detector does not run: no name/version/scripts/framework/deps come from
//! `package.json` (see `plugins/mod.rs` uniform contract).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use crate::config::Config;
use crate::plugins::TechPluginStatus;
use crate::scripts::{detect_scripts, DetectedScript};

include!("../../../../plugins/node/classifier.rs");

/// Plugin manifest (`plugins/node/plugin.json`), embedded at build time
/// like the AutoHotkey manifest.
#[allow(dead_code)]
const PLUGIN_MANIFEST: &str = include_str!("../../../../plugins/node/plugin.json");

pub fn status(config: &Config) -> TechPluginStatus {
    super::tech_status(config.lang_node)
}
