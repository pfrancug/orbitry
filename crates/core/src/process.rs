//! Script runners: package-manager detection, process-tree kill, and run types.
//!
//! Child processes use piped stdout/stderr rather than a pty. On Windows,
//! ConPTY plus npm trees and a reliable tree-kill is painful, and a hidden
//! `cmd /C` with `CREATE_NO_WINDOW` already avoids new console windows.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::health::HealthInfo;
use crate::ports::{localhost_url, merge_ports, preferred_port_name, PortInfo, PortSource};
use crate::warnings::Warning;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunStatus {
    Running,
    Exited,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    pub part_id: String,
    pub part_name: String,
    pub part_path: String,
    pub script: String,
    pub command: String,
    pub cwd: String,
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_start: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_path: Option<String>,
    pub status: RunStatus,
    pub exit_code: Option<i32>,
    /// True when the user asked Orbitry to stop this run. Present from 0.13.0;
    /// older clients ignore the field.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stop_requested: bool,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub ports: Vec<PortInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected_ports: Vec<PortInfo>,
    pub health: HealthInfo,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Warning>,
    #[serde(default, skip_serializing)]
    pub log_ports: Vec<PortInfo>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Run {
    pub fn merge_ports(&mut self, incoming: impl IntoIterator<Item = PortInfo>) {
        merge_ports(&mut self.ports, incoming);
        self.retain_display_ports();
    }

    pub fn merge_log_ports(&mut self, incoming: impl IntoIterator<Item = PortInfo>) {
        merge_ports(&mut self.log_ports, incoming);
    }

    pub fn apply_live_ports(&mut self, live: Vec<PortInfo>) {
        let mut live = live;
        for item in &mut live {
            item.name = preferred_port_name(
                item.port,
                item.name.as_deref(),
                self.expected_ports.iter().chain(self.log_ports.iter()),
            );
            if item.url.is_none() {
                item.url = Some(localhost_url(item.port, None));
            }
        }
        self.ports.retain(|port| port.source != PortSource::Process);
        merge_ports(&mut self.ports, live);
        self.retain_display_ports();
    }

    fn retain_display_ports(&mut self) {
        if self.status != RunStatus::Running {
            return;
        }
        if self.ports.iter().any(|port| port.source == PortSource::Process) {
            self.ports.retain(|port| port.source == PortSource::Process);
        } else {
            self.ports.clear();
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub seq: u64,
    pub stream: LogStream,
    pub text: String,
    pub ts: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogStream {
    Stdout,
    Stderr,
    System,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RunEvent {
    Line {
        seq: u64,
        stream: LogStream,
        text: String,
        ts: i64,
    },
    Status {
        run: Run,
    },
}

pub use crate::util::now_ms;

/// Pick npm, pnpm, yarn, or bun from lockfiles, walking up to the git root.
pub fn detect_package_manager(start: &Path) -> &'static str {
    for dir in start.ancestors() {
        if dir.join("bun.lockb").exists() || dir.join("bun.lock").exists() {
            return "bun";
        }
        if dir.join("pnpm-lock.yaml").exists() {
            return "pnpm";
        }
        if dir.join("yarn.lock").exists() {
            return "yarn";
        }
        if dir.join("package-lock.json").exists() || dir.join("npm-shrinkwrap.json").exists() {
            return "npm";
        }
        if dir.join(".git").exists() {
            break;
        }
    }
    "npm"
}

pub fn run_command_label(pm: &str, script: &str) -> String {
    format!("{pm} run {script}")
}

pub fn ahk_command_label(exe: &Path, script: &Path) -> String {
    let exe_name = exe
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("AutoHotkey");
    let script_name = script
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("script.ahk");
    format!("{exe_name} \"{script_name}\"")
}

/// Spawn AutoHotkey with a script path. Uses CREATE_NO_WINDOW on Windows.
/// The interpreter resolves to an absolute canonical path before `cwd` is
/// set, so a bare or relative name can never resolve inside the project.
pub fn ahk_command(exe: &Path, script: &Path, cwd: &Path) -> tokio::process::Command {
    let program = if exe.is_absolute() {
        canonical_file(exe).unwrap_or_else(|| exe.to_path_buf())
    } else {
        exe.file_name()
            .and_then(|name| name.to_str())
            .and_then(resolve_tool)
            .unwrap_or_else(|| bogus_tool_path(&exe.to_string_lossy()))
    };
    let mut cmd = tokio::process::Command::new(program);
    #[cfg(windows)]
    {
        cmd.creation_flags(crate::logpump::detach_creation_flags());
    }
    #[cfg(unix)]
    {
        crate::logpump::apply_detach_flags_tokio(&mut cmd);
    }
    cmd.arg(script)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .kill_on_drop(false);
    cmd
}

/// Canonicalize an existing file; `None` when missing or not a file.
/// Windows canonical paths carry a verbatim prefix that `cmd /C`
/// rejects, so it is stripped; the result stays absolute and canonical.
fn canonical_file(path: &Path) -> Option<PathBuf> {
    let found = fs::canonicalize(path).ok()?;
    found.is_file().then(|| strip_verbatim_prefix(found))
}

#[cfg(windows)]
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix("\\\\?\\UNC\\") {
        PathBuf::from(format!("\\\\{rest}"))
    } else if let Some(rest) = text.strip_prefix("\\\\?\\") {
        PathBuf::from(rest.to_string())
    } else {
        path
    }
}

#[cfg(not(windows))]
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    path
}

#[cfg(windows)]
fn system_dirs() -> Vec<PathBuf> {
    std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("windir"))
        .map(|root| PathBuf::from(root).join("System32"))
        .filter(|dir| dir.is_absolute())
        .into_iter()
        .collect()
}

#[cfg(not(windows))]
fn system_dirs() -> Vec<PathBuf> {
    ["/usr/bin", "/bin", "/usr/local/bin"]
        .into_iter()
        .map(PathBuf::from)
        .collect()
}

/// Candidate file names for `name` in one directory. On Windows a bare
/// name carries no extension, so `PATHEXT` extensions come first (the
/// extensionless `npm` shell shim next to `npm.cmd` must not win); the
/// exact name is the last resort. Other platforms try the exact name.
fn tool_candidates(dir: &Path, name: &str) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    #[cfg(windows)]
    {
        if Path::new(name).extension().is_none() {
            let pathext = std::env::var_os("PATHEXT")
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_else(|| {
                    ".COM;.EXE;.BAT;.CMD;.VBS;.VBE;.JS;.JSE;.WSF;.WSH;.MSC".to_string()
                });
            for ext in pathext.split(';') {
                let ext = ext.trim();
                if ext.is_empty() {
                    continue;
                }
                let ext = if ext.starts_with('.') {
                    ext.to_string()
                } else {
                    format!(".{ext}")
                };
                candidates.push(dir.join(format!("{name}{ext}")));
            }
        }
    }
    candidates.push(dir.join(name));
    candidates
}

/// Resolve a bare tool name to an absolute canonical path BEFORE the
/// caller sets a project directory as cwd (same pattern as the bridge
/// and git tool lookup): only absolute `PATH` entries and system
/// locations are consulted, so a planted executable in the project
/// directory can never shadow the real tool. Absolute inputs are
/// canonicalized; relative paths are refused. `None` when not found.
pub(crate) fn resolve_tool(name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    if path.is_absolute() {
        return canonical_file(path);
    }
    if path.components().count() != 1 {
        return None;
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(path_env) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path_env).filter(|dir| dir.is_absolute()));
    }
    dirs.extend(system_dirs());
    for dir in dirs {
        for candidate in tool_candidates(&dir, name) {
            if let Some(found) = canonical_file(&candidate) {
                return Some(found);
            }
        }
    }
    None
}

/// Absolute path under a system directory that resolution already
/// proved absent (it is searched last), used as the program when a
/// tool cannot be resolved: spawning it fails instead of ever falling
/// back to a bare name looked up in the project cwd.
pub(crate) fn bogus_tool_path(name: &str) -> PathBuf {
    let file = Path::new(name)
        .file_name()
        .map(|file| file.to_string_lossy().into_owned())
        .filter(|file| !file.is_empty())
        .unwrap_or_else(|| "missing-tool".to_string());
    if let Some(dir) = system_dirs().into_iter().next() {
        return dir.join(&file);
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|parent| parent.join(&file)))
        .unwrap_or_else(|| PathBuf::from(file))
}

/// Resolve `name` to an absolute path, or to a bogus absolute system
/// path when it cannot be resolved (spawn then fails closed instead of
/// ever falling back to a bare name). Shared by every bare-name spawn
/// site in core (`kill`, Docker, port listeners).
pub(crate) fn resolve_tool_or_bogus(name: &str) -> PathBuf {
    resolve_tool(name).unwrap_or_else(|| bogus_tool_path(name))
}

fn cmd_exe_path() -> PathBuf {
    resolve_tool("cmd.exe").unwrap_or_else(|| bogus_tool_path("cmd.exe"))
}

/// `<pm> <tail>` in `cwd`, without opening a new console window. `pm`
/// resolves to an absolute canonical path first; when it cannot be
/// resolved the spawned program is an absolute system path that does
/// not exist, so the spawn fails (the manager reports the failed
/// `spawn <pm> ...` command) instead of resolving a bare name inside
/// the project directory.
fn pm_command(pm: &str, tail: &[&str], cwd: &Path) -> tokio::process::Command {
    let mut cmd = if cfg!(windows) {
        let mut command = tokio::process::Command::new(cmd_exe_path());
        command.arg("/C");
        match resolve_tool(pm) {
            Some(resolved) => {
                command.arg(&resolved);
            }
            None => {
                command.arg(bogus_tool_path(pm));
            }
        }
        command.args(tail);
        #[cfg(windows)]
        {
            command.creation_flags(crate::logpump::detach_creation_flags());
        }
        command
    } else {
        let mut command =
            tokio::process::Command::new(resolve_tool(pm).unwrap_or_else(|| bogus_tool_path(pm)));
        command.args(tail);
        crate::logpump::apply_detach_flags_tokio(&mut command);
        command
    };
    cmd.current_dir(cwd)
        .env("FORCE_COLOR", "1")
        .env("npm_config_color", "always")
        .env("TERM", "xterm-256color")
        .env("PATH", path_with_node_bins(cwd))
        .stdin(Stdio::null())
        .kill_on_drop(false);
    cmd
}

/// `pm run <script>` in `cwd`, without opening a new console window.
pub fn script_command(pm: &str, script: &str, cwd: &Path) -> tokio::process::Command {
    pm_command(pm, &["run", script], cwd)
}

pub fn install_command_label(pm: &str) -> String {
    format!("{pm} install")
}

/// `pm install` in `cwd`, without opening a new console window.
pub fn install_command(pm: &str, cwd: &Path) -> tokio::process::Command {
    pm_command(pm, &["install"], cwd)
}

/// Prepend ancestor `node_modules/.bin` folders so hoisted workspace binaries resolve.
fn path_with_node_bins(start: &Path) -> std::ffi::OsString {
    let mut bins = Vec::new();
    for dir in start.ancestors() {
        let bin = dir.join("node_modules").join(".bin");
        if bin.is_dir() {
            bins.push(bin);
        }
        if dir.join(".git").exists() {
            break;
        }
    }
    let mut path = std::env::var_os("PATH").unwrap_or_default();
    if bins.is_empty() {
        return path;
    }
    let sep = if cfg!(windows) { ";" } else { ":" };
    let mut prefixed = std::ffi::OsString::new();
    for bin in bins {
        if !prefixed.is_empty() {
            prefixed.push(sep);
        }
        prefixed.push(bin);
    }
    if !path.is_empty() {
        prefixed.push(sep);
        prefixed.push(&path);
        path = prefixed;
    } else {
        path = prefixed;
    }
    path
}

pub fn kill_process_tree(pid: u32) -> CoreResult<()> {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new(resolve_tool_or_bogus("taskkill"))
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .creation_flags(crate::util::CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|err| CoreError::message(format!("taskkill {pid}: {err}")))?;
        Ok(())
    }
    #[cfg(unix)]
    {
        let _ = std::process::Command::new(resolve_tool_or_bogus("kill"))
            .args(["-TERM", &format!("-{pid}")])
            .status();
        Ok(())
    }
}

pub fn kill_process_tree_force(pid: u32) -> CoreResult<()> {
    #[cfg(windows)]
    {
        kill_process_tree(pid)
    }
    #[cfg(unix)]
    {
        let _ = std::process::Command::new(resolve_tool_or_bogus("kill"))
            .args(["-KILL", &format!("-{pid}")])
            .status();
        Ok(())
    }
}

/// Re-check the stored process start time immediately before killing.
/// Returns an error (and kills nothing) when the start time is unknown
/// or no longer matches the PID, e.g. after PID reuse.
fn check_pid_still_same(pid: u32, process_start: Option<u64>) -> CoreResult<()> {
    let Some(start) = process_start else {
        return Err(CoreError::message(format!(
            "refusing to kill pid {pid}: process start time unknown"
        )));
    };
    if !crate::metrics::pid_still_same(pid, start) {
        return Err(CoreError::message(format!(
            "refusing to kill pid {pid}: process start time does not match stored start"
        )));
    }
    Ok(())
}

pub fn kill_process_tree_checked(pid: u32, process_start: Option<u64>) -> CoreResult<()> {
    check_pid_still_same(pid, process_start)?;
    kill_process_tree(pid)
}

pub fn kill_process_tree_force_checked(pid: u32, process_start: Option<u64>) -> CoreResult<()> {
    check_pid_still_same(pid, process_start)?;
    kill_process_tree_force(pid)
}

#[cfg(windows)]
use std::os::windows::process::CommandExt as _;


#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::HealthInfo;
    use crate::ports::{PortInfo, PortSource};

    fn named(port: u16, source: PortSource, name: Option<&str>) -> PortInfo {
        PortInfo::named(port, source, name.map(str::to_string)).expect("plausible port")
    }

    fn run_with(expected: Vec<PortInfo>, logs: Vec<PortInfo>) -> Run {
        Run {
            id: "run".into(),
            part_id: "part".into(),
            part_name: "part".into(),
            part_path: "/tmp/part".into(),
            script: "dev".into(),
            command: "npm run dev".into(),
            cwd: "/tmp/part".into(),
            pid: Some(1),
            process_start: None,
            log_path: None,
            status: RunStatus::Running,
            exit_code: None,
            stop_requested: false,
            started_at: 0,
            ended_at: None,
            ports: Vec::new(),
            expected_ports: expected,
            health: HealthInfo::unknown(),
            warnings: Vec::new(),
            log_ports: logs,
        }
    }

    #[test]
    fn live_port_names_prefer_config_over_logs() {
        let mut run = run_with(
            vec![
                named(3000, PortSource::Default, Some("server")),
                named(5178, PortSource::Config, Some("dashboard")),
            ],
            vec![
                named(5177, PortSource::Log, Some("server")),
                named(5178, PortSource::Log, Some("server")),
            ],
        );
        run.apply_live_ports(vec![
            named(5177, PortSource::Process, Some("server")),
            named(5178, PortSource::Process, Some("server")),
        ]);
        let names: Vec<(u16, Option<&str>)> = run
            .ports
            .iter()
            .map(|port| (port.port, port.name.as_deref()))
            .collect();
        assert_eq!(
            names,
            vec![(5177, Some("server")), (5178, Some("dashboard"))],
            "config name must win for the dashboard port; the API port keeps the server label"
        );

        let mut monorepo = run_with(
            vec![
                named(3190, PortSource::Config, Some("backend")),
                named(5190, PortSource::Config, Some("frontend")),
            ],
            vec![
                named(3190, PortSource::Log, Some("backend")),
                named(5190, PortSource::Log, Some("frontend")),
            ],
        );
        monorepo.apply_live_ports(vec![
            named(3190, PortSource::Process, Some("backend")),
            named(5190, PortSource::Process, Some("frontend")),
        ]);
        let names: Vec<(u16, Option<&str>)> = monorepo
            .ports
            .iter()
            .map(|port| (port.port, port.name.as_deref()))
            .collect();
        assert_eq!(names, vec![(3190, Some("backend")), (5190, Some("frontend"))]);
    }
}
