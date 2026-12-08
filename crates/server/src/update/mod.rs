//! GitHub Releases updater. Checks and installs only in release builds,
//! and never installs without an explicit click.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::instance;
use crate::shutdown::Shutdown;

mod types;
mod signing;
mod service;
mod release;
mod download;
mod replace;

pub use types::*;
pub use signing::*;
pub use service::*;
pub use release::*;
pub use download::*;
pub use replace::*;
