//! Local AI model inventory: Ollama, common caches, and weight files in project roots.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::{
    canonical, config_path, display_path, normalize_path_str, paths_equal, Config,
};
use crate::error::{CoreError, CoreResult};
use crate::git::find_git_root;
use crate::group::RepoGroup;
use crate::scan_cache::now_ms;


mod types;
mod cache;
mod scan;
mod ollama;
mod caches;
mod weights;

pub use types::*;
pub use cache::*;
pub use scan::*;
pub use ollama::*;
pub use caches::*;
pub use weights::*;
