//! Optional Node config-bridge: resolve ports from Vite/Next configs.
//!
//! Orbitry never requires Node. When the plugin and Node are available, a
//! short-lived, hidden process evaluates the project's own config and exits.
//!
//! Trust rules: the bridge only ever runs code from the embedded plugin
//! copy after its SHA-256 matches the pinned digest below, only for roots
//! or projects the user explicitly opted in, and only with a cleared
//! environment rebuilt from the allowlist in `bridge_command`. A hash
//! mismatch refuses to run — there is no fallback to unverified code.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::{canonical, config_path, display_path, Config, ConfigBridgeMode};
use crate::error::{CoreError, CoreResult};
use crate::ports::{merge_ports, PortInfo, PortSource};
use crate::scripts::DetectedScript;
use crate::ScriptKind;

mod status;
mod plugin;
mod node;
mod session;
mod cache;
mod invoke;

pub use status::*;
pub use plugin::*;
pub use node::*;
pub use session::*;
pub use cache::*;
pub use invoke::*;
