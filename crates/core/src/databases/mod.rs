//! Detect local databases a project is likely to use.
//!
//! Signals are read from config-like files only (env, Prisma, compose,
//! package manifests, shallow SQLite paths). Nothing connects to a database
//! and connection-string passwords are never retained.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::display_path;

mod types;
mod env;
mod prisma;
mod compose;
mod deps;
mod sqlite_files;

pub use types::*;
pub use env::*;
pub use prisma::*;
pub use compose::*;
pub use deps::*;
pub use sqlite_files::*;
