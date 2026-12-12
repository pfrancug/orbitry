//! In-process manager for running detected scripts and streaming their logs.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::{broadcast, Mutex};

use crate::config::PortOverride;
use crate::display_path;
use crate::error::{CoreError, CoreResult};
use crate::health::{check_health, HealthInfo, HealthStatus};
use crate::logpump::apply_detach_flags;
#[cfg(windows)]
use crate::logpump::{detach_creation_flags, detach_creation_flags_no_breakaway};
use crate::logs::{
    append_line, atomic_write, cleanup_logs, ensure_logs_dir, file_cap_bytes, redact_secrets,
    run_log_path, run_log_rotated_path, run_system_log_path, runs_path, write_log_limit,
    FinishedLog, DEFAULT_LOG_LIMIT_MB,
};
use crate::metrics::{pid_still_same, process_start_time, RunPidIndex};
use crate::plugins::ahk::{parse_requires, resolve_interpreter, AhkVersion};
use crate::ports::{
    apply_port_overrides, bindings_from_inline_env, detect_expected_ports, is_port_env_key,
    label_from_port_env_key, merge_ports, ports_from_flags, ports_from_log, ListeningSnapshot,
    PortInfo, PortSource,
};
use crate::scripts::{DetectedScript, ScriptSource};
#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::process::{
    ahk_command, ahk_command_label, command_command, command_label, detect_package_manager,
    install_command, install_command_label, kill_process_tree_checked, kill_process_tree_force_checked,
    now_ms, parse_command_line, run_command_label, script_command, LogLine, LogStream, Run,
    RunEvent, RunStatus,
};


mod types;
mod engine;
mod record;
mod spawn;

pub use types::*;
pub use record::*;
pub use spawn::*;
