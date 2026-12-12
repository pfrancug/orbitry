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
use crate::scripts::ScriptSource;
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
    /// Plugin that produced the script. New runs always serialize it
    /// (including `package`) so dashboard consumers can require an exact
    /// source match. A registry written before plugin sources existed has no
    /// field: that loads as `None` (legacy unknown), which matches by
    /// part+script alone — never as `Package`, and never as "any source" when
    /// both sides are known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ScriptSource>,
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
pub(crate) fn canonical_file(path: &Path) -> Option<PathBuf> {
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

/// One parsed plugin command: leading `KEY=VALUE` env assignments, the
/// program, and its arguments. Quoting is removed so the program and arguments
/// can be spawned directly without a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCommand {
    pub env: Vec<(String, String)>,
    pub program: String,
    pub args: Vec<String>,
}

/// Split a command line into tokens, keeping quoted spaces together and
/// allowing `\"` / `\\` escapes inside double quotes. The plugin emits simple
/// interpreter lines, so no shell expansion or operators are interpreted.
pub fn split_command_line(command: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = command.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            if q == '"' && ch == '\\' {
                if matches!(chars.peek(), Some(&'"') | Some(&'\\')) {
                    current.push(chars.next().unwrap_or_default());
                    continue;
                }
            }
            if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            continue;
        }
        if ch.is_whitespace() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.push(ch);
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn is_env_assignment(key: &str) -> bool {
    // An empty value is still an assignment (`PORT= python app.py`): treating
    // it as the program would spawn `PORT=` instead of the interpreter.
    !key.is_empty()
        && !key.starts_with('-')
        && key
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && key.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// Parse a command line into env assignments, program and arguments. `None`
/// when there is no program to run.
pub fn parse_command_line(command: &str) -> Option<ParsedCommand> {
    let mut env = Vec::new();
    let mut program = None;
    let mut args = Vec::new();
    for token in split_command_line(command) {
        if program.is_none() {
            if let Some((key, value)) = token.split_once('=') {
                if is_env_assignment(key) {
                    env.push((key.to_string(), value.to_string()));
                    continue;
                }
            }
            program = Some(token);
            continue;
        }
        args.push(token);
    }
    Some(ParsedCommand {
        env,
        program: program?,
        args,
    })
}

/// True for Windows `.bat` / `.cmd` shims, which cannot be spawned directly
/// with argv: they need `cmd.exe /C` (same handling as the runtime probes and
/// the package-manager runner). Never true off Windows.
pub(crate) fn is_batch_shim(program: &Path) -> bool {
    cfg!(windows)
        && program
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("bat") || ext.eq_ignore_ascii_case("cmd"))
}

/// Program path for one parsed plugin command. An absolute program that exists
/// is spawned as-is (it is already pinned to one file; canonicalizing would
/// resolve a POSIX venv's `bin/python` symlink to the base interpreter). Every
/// other case resolves through `PATH` to a canonical absolute path before
/// `cwd` is set, so the project directory can never shadow the tool; an
/// unresolvable name becomes a bogus absolute system path.
fn command_program(name: &str) -> PathBuf {
    let path = Path::new(name);
    if path.is_absolute() && path.is_file() {
        return path.to_path_buf();
    }
    resolve_tool(name).unwrap_or_else(|| bogus_tool_path(name))
}

/// Spawn a plugin-produced command directly (argv, no shell) in `cwd`, without
/// opening a new console window. Bare program names resolve to an absolute
/// canonical `PATH` path before `cwd` is set, so a planted executable in the
/// project directory can never shadow the interpreter. An absolute program
/// that exists is spawned as-is: it is already pinned to one file, and
/// canonicalizing it would follow a POSIX virtualenv's `bin/python` symlink to
/// the base interpreter, losing the venv and its dependencies. When the
/// program cannot be resolved, the spawn uses a bogus absolute system path and
/// fails instead of falling back to a bare name. Windows batch shims go
/// through `cmd.exe /C`, the only way a `.cmd`/`.bat` program can run.
pub fn command_command(command: &str, cwd: &Path) -> tokio::process::Command {
    let parsed = parse_command_line(command);
    let program = parsed
        .as_ref()
        .map(|parsed| command_program(&parsed.program))
        .unwrap_or_else(|| bogus_tool_path("missing-command"));
    let mut cmd = if is_batch_shim(&program) {
        let mut shim = tokio::process::Command::new(cmd_exe_path());
        shim.arg("/C").arg(&program);
        shim
    } else {
        tokio::process::Command::new(program)
    };
    #[cfg(windows)]
    {
        cmd.creation_flags(crate::logpump::detach_creation_flags());
    }
    #[cfg(unix)]
    {
        crate::logpump::apply_detach_flags_tokio(&mut cmd);
    }
    if let Some(parsed) = parsed {
        for (key, value) in parsed.env {
            cmd.env(key, value);
        }
        for arg in parsed.args {
            cmd.arg(arg);
        }
    }
    cmd.current_dir(cwd)
        .stdin(Stdio::null())
        .kill_on_drop(false);
    cmd
}

/// Display label for a directly spawned command: the detected command as-is.
pub fn command_label(command: &str) -> String {
    command.trim().to_string()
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
            source: Some(ScriptSource::Package),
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

    #[test]
    fn run_source_is_always_serialized_for_exact_matching() {
        let value = serde_json::to_value(run_with(Vec::new(), Vec::new())).expect("run serializes");
        assert_eq!(
            value["source"], "package",
            "package runs must carry their source so consumers never see a wildcard"
        );
    }

    #[test]
    fn legacy_persisted_runs_load_with_an_unknown_source() {
        let legacy: Run = serde_json::from_str(
            r#"{
                "id":"run","partId":"part","partName":"part","partPath":"/tmp/part",
                "script":"dev","command":"npm run dev","cwd":"/tmp/part","pid":1,
                "status":"running","exitCode":null,"startedAt":0,"endedAt":null,
                "ports":[],"health":{"status":"unknown","url":null,"checkedAt":null,"ports":[]}
            }"#,
        )
        .expect("a registry written before Run.source loads");
        assert_eq!(
            legacy.source, None,
            "an absent source is legacy unknown, not package"
        );
        let value = serde_json::to_value(&legacy).expect("legacy run serializes");
        assert!(
            value.get("source").is_none(),
            "an unknown source stays unknown on the next persist"
        );
    }

    #[test]
    fn only_windows_batch_shims_need_a_shell() {
        assert_eq!(is_batch_shim(Path::new("tool.cmd")), cfg!(windows));
        assert_eq!(is_batch_shim(Path::new("tool.BAT")), cfg!(windows));
        assert!(!is_batch_shim(Path::new("python.exe")));
        assert!(!is_batch_shim(Path::new("python")));
    }

    #[test]
    fn command_lines_split_into_argv_without_a_shell() {
        assert_eq!(
            parse_command_line("python -m pkg.cli"),
            Some(ParsedCommand {
                env: Vec::new(),
                program: "python".into(),
                args: vec!["-m".into(), "pkg.cli".into()],
            })
        );
        assert_eq!(
            parse_command_line("python \"server/my app.py\" --port 8790"),
            Some(ParsedCommand {
                env: Vec::new(),
                program: "python".into(),
                args: vec!["server/my app.py".into(), "--port".into(), "8790".into()],
            })
        );
        assert_eq!(
            parse_command_line("PORT=8790 python app.py"),
            Some(ParsedCommand {
                env: vec![("PORT".into(), "8790".into())],
                program: "python".into(),
                args: vec!["app.py".into()],
            })
        );
        // An empty value is an assignment, not the program to run.
        assert_eq!(
            parse_command_line("PORT= python app.py"),
            Some(ParsedCommand {
                env: vec![("PORT".into(), String::new())],
                program: "python".into(),
                args: vec!["app.py".into()],
            })
        );
        assert_eq!(
            parse_command_line("A= B=1 python app.py").map(|parsed| (parsed.env, parsed.program)),
            Some((
                vec![("A".into(), String::new()), ("B".into(), "1".into())],
                "python".into()
            ))
        );
        // A flag with an `=` value is never an env assignment.
        assert_eq!(
            parse_command_line("--port=8790 python app.py").map(|parsed| parsed.program),
            Some("--port=8790".into())
        );
        assert_eq!(parse_command_line("   "), None);
        assert_eq!(split_command_line("python 'my app.py'"), vec!["python", "my app.py"]);
    }

    #[test]
    fn absolute_programs_keep_their_path_without_canonicalizing() {
        // A project-local interpreter may be a symlink (POSIX venv layout);
        // its path must reach the spawn untouched.
        let dir = std::env::temp_dir().join(format!(
            "orbitry-command-program-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("python");
        std::fs::write(&program, b"").unwrap();
        assert_eq!(
            command_program(&program.to_string_lossy()),
            program,
            "an absolute existing program is spawned as-is"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
