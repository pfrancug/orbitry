//! Per-plugin runtime probes for the aggregated `plugins[]` payload.
//!
//! One additive `runtime` object per registry entry answers "are this
//! plugin's run tools present on this machine, and which version?" —
//! presence only; it never gates the detector (see
//! `.agents/proposals-plugin-panel.md` C.1–C.3). Probes resolve tools to
//! absolute paths first (`resolve_tool`, never a bare name a project cwd
//! could shadow), spawn hidden (`CREATE_NO_WINDOW` on Windows) with stdin
//! null and a short timeout, and fail soft to not-found on any error.
//! Results are cached 60 s per tool (both outcomes), mirroring the bridge
//! `NODE_CACHE` pattern; the docker probe is the exception — it only
//! reads the async refresher-warmed cache synchronously (see
//! `docker::docker_runtime_cached`), and a cache miss there yields no
//! `runtime` at all ("unknown"), never a false "not detected".

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::display_path;

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const PROBE_CACHE_TTL: Duration = Duration::from_secs(60);

/// Runtime presence of one plugin's run tool. Additive payload field:
/// older servers omit `runtime` entirely and older clients ignore it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginRuntimeStatus {
    /// Display name of the probed tool (`node`, `cargo`, `python3`, …).
    pub tool: String,
    /// Parsed version string, `null` when unparseable/unavailable.
    pub version: Option<String>,
    pub found: bool,
    pub path: Option<String>,
    /// Machine code qualifying `found`: `daemon-unreachable` (docker CLI
    /// present, daemon down) or `windows-only` (ahk off Windows).
    pub detail: Option<String>,
}

impl PluginRuntimeStatus {
    fn found(tool: &str, version: Option<String>, path: &Path) -> Self {
        PluginRuntimeStatus {
            tool: tool.to_string(),
            version,
            found: true,
            path: Some(display_path(path)),
            detail: None,
        }
    }

    fn not_found(tool: &str) -> Self {
        PluginRuntimeStatus {
            tool: tool.to_string(),
            version: None,
            found: false,
            path: None,
            detail: None,
        }
    }
}

/// Map a `docker info` outcome to the runtime `detail` code: a reachable
/// daemon needs no qualification, a failed one is `daemon-unreachable`
/// (the CLI version stays visible in `version`).
pub fn docker_daemon_detail(daemon_reachable: bool) -> Option<String> {
    if daemon_reachable {
        None
    } else {
        Some("daemon-unreachable".to_string())
    }
}

/// Shared node probe for the config-bridge and node detector cards. Uses
/// the bridge probe (`probe_node`, 60 s cache, `locate_node_binary`
/// absolute resolution), so the second Node card costs no extra spawn.
pub fn node_runtime() -> PluginRuntimeStatus {
    match crate::plugins::bridge::probe_node() {
        Some(info) => PluginRuntimeStatus::found(
            "node",
            info.version.as_deref().and_then(parse_node_version),
            &info.path,
        ),
        None => PluginRuntimeStatus::not_found("node"),
    }
}

/// Map the existing AHK interpreter status into the runtime shape:
/// `found` = any interpreter installed, `version` = the installed majors
/// summary (`v1`, `v2`, `v1, v2`), `detail = "windows-only"` off Windows.
pub fn ahk_runtime(status: &crate::plugins::ahk::AhkStatus) -> PluginRuntimeStatus {
    let installed: Vec<&crate::plugins::ahk::AhkInterpreter> = status
        .interpreters
        .iter()
        .filter(|item| item.installed)
        .collect();
    let found = !installed.is_empty();
    PluginRuntimeStatus {
        tool: "AutoHotkey".to_string(),
        version: found.then(|| {
            installed
                .iter()
                .map(|item| item.version.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        }),
        found,
        path: installed.first().and_then(|item| item.path.clone()),
        detail: (!status.windows).then(|| "windows-only".to_string()),
    }
}

static RUST_RUNTIME_CACHE: Mutex<Option<(Instant, PluginRuntimeStatus)>> = Mutex::new(None);
static PYTHON_RUNTIME_CACHE: Mutex<Option<(Instant, PluginRuntimeStatus)>> = Mutex::new(None);
static SWIFT_RUNTIME_CACHE: Mutex<Option<(Instant, PluginRuntimeStatus)>> = Mutex::new(None);

/// Rust toolchain: `cargo --version` first, `rustc --version` fallback —
/// whichever answers parseably wins and names the tool.
pub fn rust_runtime() -> PluginRuntimeStatus {
    cached_probe(&RUST_RUNTIME_CACHE, || {
        probe_candidates(
            &[
                Candidate {
                    tool: "cargo",
                    args: &["--version"],
                    parser: parse_cargo_version,
                },
                Candidate {
                    tool: "rustc",
                    args: &["--version"],
                    parser: parse_rustc_version,
                },
            ],
            false,
        )
    })
}

/// Python interpreter: `python3`, then `python`, then the Windows `py`
/// launcher. Only a parseable `Python X.Y.Z` answer counts as found, so
/// the Microsoft Store `python.exe` stub (no parseable output) never
/// counts as an installed interpreter.
pub fn python_runtime() -> PluginRuntimeStatus {
    cached_probe(&PYTHON_RUNTIME_CACHE, || {
        // `mut` only feeds the Windows-only `py` push below.
        #[allow(unused_mut)]
        let mut candidates = vec![
            Candidate {
                tool: "python3",
                args: &["--version"],
                parser: parse_python_version,
            },
            Candidate {
                tool: "python",
                args: &["--version"],
                parser: parse_python_version,
            },
        ];
        #[cfg(windows)]
        candidates.push(Candidate {
            tool: "py",
            args: &["--version"],
            parser: parse_python_version,
        });
        probe_candidates(&candidates, true)
    })
}

/// Swift toolchain: `swift --version` on every platform (what
/// `Package.swift` projects need). On macOS `xcodebuild -version` and
/// `xcodegen --version` are tried first; those tools do not exist on
/// Windows/Linux by design, so they are never spawned there (the
/// candidate list is cfg-gated, not merely skipped at runtime).
pub fn swift_runtime() -> PluginRuntimeStatus {
    cached_probe(&SWIFT_RUNTIME_CACHE, || {
        let mut candidates = Vec::new();
        #[cfg(target_os = "macos")]
        candidates.extend([
            Candidate {
                tool: "xcodebuild",
                args: &["-version"],
                parser: parse_xcodebuild_version,
            },
            Candidate {
                tool: "xcodegen",
                args: &["--version"],
                parser: parse_xcodegen_version,
            },
        ]);
        candidates.push(Candidate {
            tool: "swift",
            args: &["--version"],
            parser: parse_swift_version,
        });
        probe_candidates(&candidates, false)
    })
}

fn cached_probe(
    cache: &'static Mutex<Option<(Instant, PluginRuntimeStatus)>>,
    probe: impl FnOnce() -> PluginRuntimeStatus,
) -> PluginRuntimeStatus {
    if let Ok(guard) = cache.lock() {
        if let Some((at, value)) = guard.as_ref() {
            if at.elapsed() < PROBE_CACHE_TTL {
                return value.clone();
            }
        }
    }
    let value = probe();
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), value.clone()));
    }
    value
}

struct Candidate {
    tool: &'static str,
    args: &'static [&'static str],
    parser: fn(&str) -> Option<String>,
}

/// Try each candidate in order: resolve to an absolute path, spawn the
/// version command, parse. The first parseable answer wins. When
/// `require_parseable` is false a resolved-but-unparseable binary still
/// counts as found (version `null`); when true (python) only a parseable
/// answer counts and otherwise the result is not-found naming the first
/// candidate.
fn probe_candidates(candidates: &[Candidate], require_parseable: bool) -> PluginRuntimeStatus {
    let mut first_resolved: Option<(&str, PathBuf)> = None;
    for candidate in candidates {
        let Some(path) = crate::process::resolve_tool(candidate.tool) else {
            continue;
        };
        if first_resolved.is_none() {
            first_resolved = Some((candidate.tool, path.clone()));
        }
        let version = run_probe_output(&path, candidate.args).and_then(|(stdout, stderr)| {
            (candidate.parser)(&stdout).or_else(|| (candidate.parser)(&stderr))
        });
        if let Some(version) = version {
            return PluginRuntimeStatus::found(candidate.tool, Some(version), &path);
        }
    }
    if require_parseable {
        PluginRuntimeStatus::not_found(candidates[0].tool)
    } else if let Some((tool, path)) = first_resolved {
        PluginRuntimeStatus::found(tool, None, &path)
    } else {
        PluginRuntimeStatus::not_found(candidates[0].tool)
    }
}

/// Spawn `program args` hidden, stdin null, output piped, killed after
/// [`PROBE_TIMEOUT`]. Returns `(stdout, stderr)` text; `None` on spawn
/// failure or timeout (callers treat both as unparseable output).
fn run_probe_output(program: &Path, args: &[&str]) -> Option<(String, String)> {
    let mut command = probe_command(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().ok()?;
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    timed_out = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return None,
        }
    }
    let output = child.wait_with_output().ok()?;
    if timed_out {
        return None;
    }
    Some((
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

/// Command for a probe spawn: the resolved absolute program directly,
/// except Windows `.bat`/`.cmd` shims which need `cmd.exe /C` (same
/// pattern as the Docker/pm runners). Hidden via `CREATE_NO_WINDOW`.
fn probe_command(program: &Path) -> Command {
    let is_batch_shim = cfg!(windows)
        && program
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("bat") || ext.eq_ignore_ascii_case("cmd"));
    let mut command = if is_batch_shim {
        let mut cmd = Command::new(crate::process::resolve_tool_or_bogus("cmd.exe"));
        cmd.arg("/C").arg(program);
        cmd
    } else {
        Command::new(program)
    };
    crate::util::hide_console(&mut command);
    command
}

// --- Version parsers (pure functions over fake/real `--version` output) ---

fn clean_token(token: &str) -> &str {
    token.trim_matches(|ch| {
        matches!(
            ch,
            ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\'' | ':'
        )
    })
}

/// A token shaped like a version: starts with a digit, contains a dot,
/// and consists of alphanumerics plus `.`, `-`, `+` (e.g. `1.82.0`,
/// `2.29.1-desktop.1`, `3.12.0a4`). A leading `v` is stripped.
fn version_like(token: &str) -> Option<String> {
    let cleaned = clean_token(token);
    let candidate = match cleaned.strip_prefix('v') {
        Some(rest) if rest.chars().next().is_some_and(|ch| ch.is_ascii_digit()) => rest,
        _ => cleaned,
    };
    if !candidate
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_digit())
        || !candidate.contains('.')
        || !candidate
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '+'))
        || candidate.ends_with(['.', '-', '+'])
        || !candidate.split('.').all(|part| {
            !part.is_empty() && part.chars().next().is_some_and(|ch| ch.is_ascii_digit())
        })
    {
        return None;
    }
    Some(candidate.to_string())
}

fn first_version_token(text: &str) -> Option<String> {
    text.split_whitespace().find_map(version_like)
}

/// Version token following `name` in the output (`cargo 1.82.0 (…)`).
fn version_after(text: &str, name: &str) -> Option<String> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let at = tokens
        .iter()
        .position(|token| clean_token(token).eq_ignore_ascii_case(name))?;
    tokens[at + 1..]
        .iter()
        .find_map(|token| version_like(token))
}

/// `node --version` → `v22.11.0` → `22.11.0`.
pub fn parse_node_version(text: &str) -> Option<String> {
    let first = text.split_whitespace().next()?;
    version_like(first)
}

/// `cargo --version` → `cargo 1.82.0 (…)` → `1.82.0`.
pub fn parse_cargo_version(text: &str) -> Option<String> {
    version_after(text, "cargo")
}

/// `rustc --version` → `rustc 1.82.0 (…)` → `1.82.0`.
pub fn parse_rustc_version(text: &str) -> Option<String> {
    version_after(text, "rustc")
}

/// `python --version` → `Python 3.12.4` → `3.12.4`. Anything else
/// (empty output, a store stub message) is not an interpreter answer.
pub fn parse_python_version(text: &str) -> Option<String> {
    version_after(text, "Python")
}

/// `docker compose version` → `Docker Compose version v2.29.1` →
/// `2.29.1`; standalone `docker-compose version 1.29.2, build …` →
/// `1.29.2`.
pub fn parse_docker_compose_version(text: &str) -> Option<String> {
    first_version_token(text)
}

/// `swift --version` → `Swift version 6.0.3 (swift-6.0.3-RELEASE)` →
/// `6.0.3`.
pub fn parse_swift_version(text: &str) -> Option<String> {
    version_after(text, "Swift")
}

/// `xcodebuild -version` first line → `Xcode 16.2` → `16.2` (the
/// `Build version …` second line is deliberately not consulted).
/// Used only by the macOS-gated swift candidate; the parser itself is
/// platform-independent and unit-tested with fake output everywhere.
#[allow(dead_code)]
pub fn parse_xcodebuild_version(text: &str) -> Option<String> {
    let first_line = text.lines().next()?;
    let mut tokens = first_line.split_whitespace();
    if !tokens
        .next()
        .is_some_and(|token| clean_token(token).eq_ignore_ascii_case("Xcode"))
    {
        return None;
    }
    let token = tokens.next()?;
    let cleaned = clean_token(token);
    cleaned
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_digit())
        .then(|| cleaned.to_string())
        .filter(|candidate| {
            candidate.contains('.')
                && candidate
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '+'))
        })
}

/// `xcodegen --version` → `2.38.0` (also tolerates a `Version:` prefix).
/// macOS-gated swift candidate only; see `parse_xcodebuild_version`.
#[allow(dead_code)]
pub fn parse_xcodegen_version(text: &str) -> Option<String> {
    first_version_token(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::ahk::{AhkInterpreter, AhkStatus};

    #[test]
    fn parse_node_version_strips_leading_v() {
        assert_eq!(parse_node_version("v22.11.0\n").as_deref(), Some("22.11.0"));
        assert_eq!(parse_node_version("v18.20.4").as_deref(), Some("18.20.4"));
        assert_eq!(parse_node_version(""), None);
        assert_eq!(parse_node_version("not a version"), None);
    }

    #[test]
    fn parse_cargo_and_rustc_versions() {
        assert_eq!(
            parse_cargo_version("cargo 1.82.0 (ad8c71334 2024-10-26)\n").as_deref(),
            Some("1.82.0")
        );
        assert_eq!(
            parse_rustc_version("rustc 1.82.0 (ded5c06cf 2024-10-26)\n").as_deref(),
            Some("1.82.0")
        );
        assert_eq!(
            parse_cargo_version("rustc 1.82.0 (ded5c06cf 2024-10-26)"),
            None
        );
        assert_eq!(
            parse_rustc_version("cargo 1.82.0 (ad8c71334 2024-10-26)"),
            None
        );
    }

    #[test]
    fn parse_python_version_requires_python_token() {
        assert_eq!(
            parse_python_version("Python 3.12.4\n").as_deref(),
            Some("3.12.4")
        );
        assert_eq!(
            parse_python_version("Python 3.11.9 :: Anaconda, custom build\n").as_deref(),
            Some("3.11.9")
        );
        // Microsoft Store stub / empty output must not count as found.
        assert_eq!(parse_python_version(""), None);
        assert_eq!(parse_python_version("3.12.4"), None);
    }

    #[test]
    fn parse_docker_compose_version_outputs() {
        assert_eq!(
            parse_docker_compose_version("Docker Compose version v2.29.1\n").as_deref(),
            Some("2.29.1")
        );
        assert_eq!(
            parse_docker_compose_version("docker-compose version 1.29.2, build 5be0e69e\n")
                .as_deref(),
            Some("1.29.2")
        );
        assert_eq!(parse_docker_compose_version(""), None);
    }

    #[test]
    fn docker_info_failure_maps_to_daemon_unreachable_detail() {
        assert_eq!(
            docker_daemon_detail(false).as_deref(),
            Some("daemon-unreachable")
        );
        assert_eq!(docker_daemon_detail(true), None);
    }

    #[test]
    fn parse_swift_version_output() {
        assert_eq!(
            parse_swift_version("Swift version 6.0.3 (swift-6.0.3-RELEASE)\n").as_deref(),
            Some("6.0.3")
        );
        assert_eq!(
            parse_swift_version("Swift version 5.10.1 (swift-5.10.1-RELEASE)").as_deref(),
            Some("5.10.1")
        );
        assert_eq!(parse_swift_version(""), None);
    }

    #[test]
    fn parse_xcodebuild_version_uses_first_line_only() {
        assert_eq!(
            parse_xcodebuild_version("Xcode 16.2\nBuild version 16C5032a\n").as_deref(),
            Some("16.2")
        );
        assert_eq!(
            parse_xcodebuild_version("Xcode 15.4\nBuild version 15F31d").as_deref(),
            Some("15.4")
        );
        // A build-version line alone is not an Xcode version answer.
        assert_eq!(parse_xcodebuild_version("Build version 16C5032a\n"), None);
    }

    #[test]
    fn parse_xcodegen_version_output() {
        assert_eq!(
            parse_xcodegen_version("2.38.0\n").as_deref(),
            Some("2.38.0")
        );
        assert_eq!(
            parse_xcodegen_version("Version: 2.38.0\n").as_deref(),
            Some("2.38.0")
        );
    }

    #[test]
    fn ahk_runtime_maps_interpreters_and_windows_only() {
        let off_windows = AhkStatus {
            enabled: true,
            available: false,
            windows: false,
            installed: false,
            label: "Windows only".to_string(),
            state: "windows-only".to_string(),
            reason: None,
            interpreters: vec![
                AhkInterpreter {
                    version: "v1".to_string(),
                    installed: false,
                    path: None,
                },
                AhkInterpreter {
                    version: "v2".to_string(),
                    installed: false,
                    path: None,
                },
            ],
        };
        let runtime = ahk_runtime(&off_windows);
        assert!(!runtime.found);
        assert_eq!(runtime.version, None);
        assert_eq!(runtime.detail.as_deref(), Some("windows-only"));

        let mut both = off_windows.clone();
        both.windows = true;
        both.installed = true;
        both.interpreters[0].installed = true;
        both.interpreters[0].path = Some("/example/AutoHotkeyU64.exe".to_string());
        both.interpreters[1].installed = true;
        both.interpreters[1].path = Some("/example/v2/AutoHotkey64.exe".to_string());
        let runtime = ahk_runtime(&both);
        assert!(runtime.found);
        assert_eq!(runtime.version.as_deref(), Some("v1, v2"));
        assert_eq!(runtime.path.as_deref(), Some("/example/AutoHotkeyU64.exe"));
        assert_eq!(runtime.detail, None);
    }

    #[test]
    fn runtime_status_serializes_null_version_and_detail() {
        let runtime = PluginRuntimeStatus {
            tool: "python3".to_string(),
            version: None,
            found: false,
            path: None,
            detail: None,
        };
        let value = serde_json::to_value(&runtime).expect("runtime serializes");
        assert_eq!(value["tool"], "python3");
        assert!(
            value["version"].is_null(),
            "unparseable version stays explicit null"
        );
        assert_eq!(value["found"], false);
        assert!(value["path"].is_null());
        assert!(value["detail"].is_null());
    }

    #[test]
    fn plugins_status_fills_runtime_additively() {
        // Structural contract only: every assertion below holds whether
        // or not the tools exist on the host running the test. The one
        // host-dependent case is docker, whose runtime comes from the
        // refresher-warmed cache and may legitimately be absent here.
        use crate::config::Config;
        use std::collections::BTreeSet;

        let entries = super::super::plugins_status(&Config::default());
        let by_id = |id: &str| {
            entries
                .iter()
                .find(|entry| entry.id == id)
                .expect("registry entry present")
        };
        let keys_of = |entry: &super::super::PluginStatus| -> BTreeSet<String> {
            serde_json::to_value(entry)
                .expect("entry serializes")
                .as_object()
                .expect("entry is an object")
                .keys()
                .cloned()
                .collect()
        };
        let base: BTreeSet<String> = [
            "id",
            "uiId",
            "labelKey",
            "kind",
            "configKey",
            "windowsOnly",
            "directory",
            "enabled",
            "available",
            "state",
            "label",
        ]
        .iter()
        .map(|key| key.to_string())
        .collect();
        let with_runtime = |extra: &[&str]| -> BTreeSet<String> {
            let mut keys = base.clone();
            keys.extend(extra.iter().map(|key| key.to_string()));
            keys.insert("runtime".to_string());
            keys
        };
        let runtime_keys: BTreeSet<String> = ["tool", "version", "found", "path", "detail"]
            .iter()
            .map(|key| key.to_string())
            .collect();

        // Legacy shapes are byte-identical key sets plus the additive
        // `runtime`; nested bridge/ahk objects keep their exact fields.
        assert_eq!(keys_of(by_id("config-bridge")), with_runtime(&["bridge"]));
        assert_eq!(keys_of(by_id("ahk")), with_runtime(&["ahk"]));
        for id in ["node", "rust", "python", "swift"] {
            assert_eq!(keys_of(by_id(id)), with_runtime(&[]), "entry {id}");
        }
        assert_eq!(keys_of(by_id("go")), base, "go has no runtime probe yet");

        let bridge = by_id("config-bridge")
            .bridge
            .clone()
            .expect("bridge detail");
        let bridge_value = serde_json::to_value(&bridge).expect("bridge serializes");
        let bridge_keys: BTreeSet<String> = bridge_value
            .as_object()
            .expect("bridge is an object")
            .keys()
            .cloned()
            .collect();
        for required in ["mode", "available", "node", "plugin", "label", "state"] {
            assert!(bridge_keys.contains(required), "bridge key {required}");
        }

        let runtime_of = |id: &str| -> serde_json::Value {
            let entry = by_id(id);
            let value = serde_json::to_value(entry).expect("entry serializes");
            let runtime = value["runtime"].clone();
            assert!(runtime.is_object(), "runtime present for {id}: {value}");
            let keys: BTreeSet<String> = runtime
                .as_object()
                .expect("runtime is an object")
                .keys()
                .cloned()
                .collect();
            assert_eq!(keys, runtime_keys, "runtime keys for {id}");
            if runtime["found"] == true {
                assert!(
                    runtime["path"].is_string(),
                    "found runtime names a path: {id}"
                );
            } else {
                assert!(runtime["version"].is_null(), "not-found version: {id}");
                assert!(runtime["path"].is_null(), "not-found path: {id}");
            }
            runtime
        };

        // config-bridge and node share the one node probe.
        assert_eq!(runtime_of("config-bridge"), runtime_of("node"));
        assert_eq!(runtime_of("node")["tool"], "node");

        let rust = runtime_of("rust");
        assert!(
            matches!(rust["tool"].as_str(), Some("cargo") | Some("rustc")),
            "rust tool: {rust}"
        );

        let python = runtime_of("python");
        let python_tool = python["tool"].as_str().expect("python tool name");
        assert!(
            python_tool == "py" || python_tool.starts_with("python"),
            "python tool: {python_tool}"
        );

        let swift = runtime_of("swift");
        if cfg!(target_os = "macos") {
            assert!(
                matches!(
                    swift["tool"].as_str(),
                    Some("xcodebuild") | Some("xcodegen") | Some("swift")
                ),
                "swift tool on macOS: {swift}"
            );
        } else {
            assert_eq!(swift["tool"], "swift");
        }

        let ahk = runtime_of("ahk");
        assert_eq!(ahk["tool"], "AutoHotkey");
        if cfg!(windows) {
            assert!(ahk["detail"].is_null(), "ahk detail on Windows: {ahk}");
        } else {
            assert_eq!(ahk["detail"], "windows-only");
            assert_eq!(ahk["found"], false);
        }

        // Docker is the async-seam exception: cold cache -> no runtime
        // key at all ("unknown"); warmed cache -> a well-formed entry.
        let docker = by_id("docker");
        let docker_keys = keys_of(docker);
        if docker.runtime.is_none() {
            assert_eq!(docker_keys, base);
        } else {
            assert_eq!(docker_keys, with_runtime(&[]));
            let runtime = runtime_of("docker");
            assert!(
                matches!(
                    runtime["tool"].as_str(),
                    Some("docker") | Some("docker-compose")
                ),
                "docker tool: {runtime}"
            );
            assert!(
                runtime["detail"].is_null() || runtime["detail"] == "daemon-unreachable",
                "docker detail: {runtime}"
            );
        }
    }
}
