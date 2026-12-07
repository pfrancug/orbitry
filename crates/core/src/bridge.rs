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

const PLUGIN_JS: &str = include_str!("../../../plugins/config-bridge/index.mjs");
const PLUGIN_PKG: &str = include_str!("../../../plugins/config-bridge/package.json");
/// Pinned SHA-256 of the embedded plugin script (LF-normalized, see
/// `sha256_hex`). Any change to `plugins/config-bridge/index.mjs` must
/// update this digest or the bridge refuses to run.
const EXPECTED_PLUGIN_SHA256: &str =
    "bfd719594bef790bb70417ce3f04bed5b1ba1026a4167d2885c460b9ed4c8b4d";
const HASH_MISMATCH_ERROR: &str =
    "embedded config-bridge plugin hash mismatch; refusing to run unverified code";
/// Environment passed to bridge child processes after `env_clear`. Only
/// variables the Node plugin protocol actually needs: locating tools the
/// evaluated config may spawn (PATH), Windows loader roots, temp dirs for
/// config loaders (esbuild and friends), the mode Vite configs commonly
/// read, and our own marker. Everything else (tokens, passwords, host
/// secrets) is deliberately not forwarded.
const BRIDGE_ENV_ALLOWLIST: &[&str] = &[
    "PATH",
    "SystemRoot",
    "windir",
    "TEMP",
    "TMP",
    "TMPDIR",
    "NODE_ENV",
    "ORBITRY_CONFIG_BRIDGE",
];
const TIMEOUT: Duration = Duration::from_secs(8);
const CONCURRENCY: usize = 4;
const MAX_WALK_DEPTH: usize = 6;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const CONFIG_FILES: &[&str] = &[
    "vite.config.ts",
    "vite.config.mts",
    "vite.config.js",
    "vite.config.mjs",
    "vite.config.cjs",
    "next.config.ts",
    "next.config.mts",
    "next.config.js",
    "next.config.mjs",
    "next.config.cjs",
    "astro.config.ts",
    "astro.config.mjs",
    "astro.config.js",
];

static CURRENT: Mutex<Option<Arc<Session>>> = Mutex::new(None);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeStatus {
    pub mode: ConfigBridgeMode,
    pub available: bool,
    pub node: bool,
    pub plugin: bool,
    pub label: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NodeInfo {
    pub path: PathBuf,
    pub version: Option<String>,
}

pub fn bridge_status(config: &Config) -> BridgeStatus {
    let mode = config.config_bridge;
    let plugin_path = verified_plugin();
    let plugin_error = if mode.is_off() {
        None
    } else if !embedded_verified() {
        Some(HASH_MISMATCH_ERROR.to_string())
    } else if plugin_path.is_none() {
        unverified_plugin_error().or_else(|| {
            ensure_plugin().err().map(|err| {
                format!("The config-bridge plugin could not be written: {err}")
            })
        })
    } else {
        None
    };
    let info = probe_node();
    let node = info.is_some();
    let plugin = plugin_path.is_some();
    let opted_in = config.has_bridge_opt_ins();
    let node_version = info.as_ref().and_then(|item| item.version.clone());
    let node_path = info.as_ref().map(|item| display_path(&item.path));
    let (state, label, error) = if matches!(mode, ConfigBridgeMode::Off) {
        ("disabled", "disabled".to_string(), None)
    } else if let Some(err) = plugin_error.clone().filter(|_| !plugin) {
        ("error", format!("error: {err}"), Some(err))
    } else if !node {
        ("node-missing", "Node missing".to_string(), None)
    } else if !plugin {
        ("plugin-missing", "plugin missing".to_string(), None)
    } else if !opted_in {
        (
            "opt-in-required",
            "opt-in required per root/project".to_string(),
            None,
        )
    } else if let Some(version) = &node_version {
        ("available", format!("available · Node {version}"), None)
    } else {
        ("available", "available".to_string(), None)
    };
    BridgeStatus {
        mode,
        available: node && plugin && opted_in && !matches!(mode, ConfigBridgeMode::Off),
        node,
        plugin,
        label,
        state: state.to_string(),
        node_version,
        node_path,
        error,
    }
}

pub fn plugin_dir() -> PathBuf {
    config_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("plugins")
        .join("config-bridge")
}

pub fn cache_path() -> PathBuf {
    config_path().with_file_name("bridge-cache.json")
}

fn sha256_hex(bytes: &[u8]) -> String {
    // LF-normalize so the digest is stable across checkout line endings.
    let mut normalized = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' => {
                normalized.push(b'\n');
                if bytes.get(index + 1) == Some(&b'\n') {
                    index += 1;
                }
            }
            byte => normalized.push(byte),
        }
        index += 1;
    }
    let mut hasher = Sha256::new();
    hasher.update(&normalized);
    hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

fn embedded_verified() -> bool {
    sha256_hex(PLUGIN_JS.as_bytes()) == EXPECTED_PLUGIN_SHA256
}

fn file_verified(path: &Path) -> bool {
    fs::read(path).is_ok_and(|bytes| sha256_hex(&bytes) == EXPECTED_PLUGIN_SHA256)
}

/// The only plugin path the bridge may execute: the materialized embedded
/// copy (or the canonical exe-adjacent `plugins/` copy), and only when its
/// hash matches the pinned digest.
fn verified_plugin() -> Option<PathBuf> {
    if !embedded_verified() {
        return None;
    }
    ensure_plugin().ok().or_else(locate_plugin)
}

fn unverified_plugin_error() -> Option<String> {
    for candidate in plugin_candidates() {
        if candidate.is_file() && !file_verified(&candidate) {
            return Some(format!(
                "config-bridge plugin at {} failed SHA-256 verification; \
                 refusing to run unverified code",
                candidate.display()
            ));
        }
    }
    None
}

pub fn ensure_plugin() -> CoreResult<PathBuf> {
    if !embedded_verified() {
        eprintln!("orbitry: config-bridge: {HASH_MISMATCH_ERROR}");
        return Err(CoreError::message(HASH_MISMATCH_ERROR));
    }
    let dir = plugin_dir();
    fs::create_dir_all(&dir)
        .map_err(|err| CoreError::io("could not create", dir.clone(), err))?;
    let script = dir.join("index.mjs");
    let pkg = dir.join("package.json");
    write_if_changed(&script, PLUGIN_JS)?;
    if let Err(err) = write_if_changed(&pkg, PLUGIN_PKG) {
        eprintln!("orbitry: config-bridge: {err}");
    }
    if !file_verified(&script) {
        let err = "config-bridge plugin failed SHA-256 verification after write; \
                   refusing to run unverified code";
        eprintln!("orbitry: config-bridge: {err}");
        return Err(CoreError::message(err));
    }
    Ok(script)
}

fn write_if_changed(path: &Path, contents: &str) -> CoreResult<()> {
    let existing = fs::read_to_string(path).ok();
    if existing.as_deref() == Some(contents) {
        return Ok(());
    }
    fs::write(path, contents).map_err(|err| CoreError::io("write", path.to_path_buf(), err))
}

/// Canonical plugin locations only: the materialized copy under the config
/// directory's `plugins/` folder and the `plugins/` folder directly beside
/// the executable. No ancestor-directory or cwd search, and a candidate is
/// returned only when its hash matches the pinned digest.
fn plugin_candidates() -> Vec<PathBuf> {
    let mut candidates = vec![plugin_dir().join("index.mjs")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("plugins/config-bridge/index.mjs"));
        }
    }
    candidates
}

pub fn locate_plugin() -> Option<PathBuf> {
    if !embedded_verified() {
        return None;
    }
    plugin_candidates()
        .into_iter()
        .find(|path| path.is_file() && file_verified(path))
}

static NODE_CACHE: Mutex<Option<(Instant, Option<NodeInfo>)>> = Mutex::new(None);
const NODE_TTL: Duration = Duration::from_secs(60);

pub fn find_node() -> Option<PathBuf> {
    probe_node().map(|info| info.path)
}

pub fn probe_node() -> Option<NodeInfo> {
    if let Ok(cache) = NODE_CACHE.lock() {
        if let Some((at, info)) = cache.as_ref() {
            if at.elapsed() < NODE_TTL {
                return info.clone();
            }
        }
    }
    let info = look_up_node();
    if let Ok(mut cache) = NODE_CACHE.lock() {
        *cache = Some((Instant::now(), info.clone()));
    }
    info
}

fn look_up_node() -> Option<NodeInfo> {
    let path = locate_node_binary()?;
    let version = read_node_version(&path);
    Some(NodeInfo { path, version })
}

/// Canonicalize an existing file path; `None` when it does not exist.
/// Tool paths resolved through this are absolute before any `cwd` is set,
/// so a planted executable in a project directory cannot shadow them.
fn absolute_existing(path: &Path) -> Option<PathBuf> {
    fs::canonicalize(path).ok()
}

/// Command for a bridge child process: environment cleared and rebuilt
/// from `BRIDGE_ENV_ALLOWLIST` only, no console window on Windows.
fn bridge_command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.env_clear();
    for key in BRIDGE_ENV_ALLOWLIST {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(windows)]
fn system_tool(name: &str) -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("windir"))?;
    absolute_existing(&PathBuf::from(root).join("System32").join(name))
}

#[cfg(not(windows))]
fn system_tool(name: &str) -> Option<PathBuf> {
    ["/usr/bin", "/bin", "/usr/local/bin"]
        .into_iter()
        .map(|dir| PathBuf::from(dir).join(name))
        .find_map(|p| absolute_existing(&p))
}

fn locate_node_binary() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "node.exe" } else { "node" };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            // Relative PATH entries (including an empty entry = cwd) are
            // skipped: only absolute entries may resolve the tool.
            if !dir.is_absolute() {
                continue;
            }
            if let Some(found) = absolute_existing(&dir.join(exe)) {
                return Some(found);
            }
        }
    }
    if let Some(path) = which_on_path("node") {
        return Some(path);
    }
    let mut extras = Vec::new();
    if cfg!(windows) {
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            extras.push(PathBuf::from(program_files).join("nodejs").join(exe));
        }
        if let Some(symlink) = std::env::var_os("NVM_SYMLINK") {
            extras.push(PathBuf::from(symlink).join(exe));
        }
        if let Some(home) = std::env::var_os("NVM_HOME") {
            extras.push(PathBuf::from(home).join(exe));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            extras.push(PathBuf::from(local).join("Programs").join("nodejs").join(exe));
        }
    }
    extras.into_iter().find_map(|path| absolute_existing(&path))
}

fn which_on_path(name: &str) -> Option<PathBuf> {
    let helper_name = if cfg!(windows) { "where.exe" } else { "which" };
    // Resolve the lookup helper itself to an absolute system path first;
    // never spawn a bare name that a project/cwd executable could shadow.
    let helper = system_tool(helper_name)
        .or_else(|| {
            let path = std::env::var_os("PATH")?;
            std::env::split_paths(&path)
                .into_iter()
                .filter(|dir| dir.is_absolute())
                .find_map(|dir| absolute_existing(&dir.join(helper_name)))
        })?;
    let mut command = Command::new(&helper);
    command.arg(name).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let first = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .to_string();
    let path = PathBuf::from(first);
    if path.is_absolute() {
        absolute_existing(&path)
    } else {
        None
    }
}

fn read_node_version(path: &Path) -> Option<String> {
    let mut command = bridge_command(path);
    let output = command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeCacheEntry {
    pub fingerprint: String,
    pub result: BridgeResult,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeResult {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub framework: Option<String>,
    #[serde(default)]
    pub config_path: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub strict_port: bool,
    #[serde(default)]
    pub preview: Option<BridgePreview>,
    #[serde(default)]
    pub proxy: Vec<BridgeProxy>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgePreview {
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub host: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeProxy {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub target: String,
}

struct Session {
    enabled: bool,
    node: Option<PathBuf>,
    plugin: Option<PathBuf>,
    /// Canonical roots/projects explicitly opted in to bridge execution.
    /// A directory is opted in only when it is inside one of these paths.
    opted_in: Vec<PathBuf>,
    cache: Mutex<BTreeMap<String, BridgeCacheEntry>>,
    slots: Semaphore,
}

struct Semaphore {
    inner: Mutex<usize>,
    cvar: Condvar,
}

impl Semaphore {
    fn new(permits: usize) -> Self {
        Self {
            inner: Mutex::new(permits),
            cvar: Condvar::new(),
        }
    }

    fn acquire(&self) -> SemaphoreGuard<'_> {
        let mut left = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        while *left == 0 {
            left = self.cvar.wait(left).unwrap_or_else(|err| err.into_inner());
        }
        *left -= 1;
        SemaphoreGuard(self)
    }
}

struct SemaphoreGuard<'a>(&'a Semaphore);

impl Drop for SemaphoreGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut left) = self.0.inner.lock() {
            *left += 1;
            self.0.cvar.notify_one();
        }
    }
}

pub struct SessionGuard {
    session: Arc<Session>,
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        self.session.flush();
        if let Ok(mut current) = CURRENT.lock() {
            *current = None;
        }
    }
}

impl Session {
    fn new(mode: ConfigBridgeMode, opted_in: Vec<PathBuf>) -> Self {
        let plugin = verified_plugin();
        if !embedded_verified() {
            eprintln!("orbitry: config-bridge: {HASH_MISMATCH_ERROR}");
        } else if plugin.is_none() {
            if let Some(err) = unverified_plugin_error() {
                eprintln!("orbitry: config-bridge: {err}");
            }
        }
        let node = find_node();
        let enabled = match mode {
            ConfigBridgeMode::Off => false,
            ConfigBridgeMode::On => {
                if node.is_none() {
                    eprintln!("orbitry: config-bridge: Node was not found on PATH");
                }
                if plugin.is_none() && embedded_verified() {
                    eprintln!("orbitry: config-bridge: plugin script was not found");
                }
                node.is_some() && plugin.is_some() && !opted_in.is_empty()
            }
        };
        Self {
            enabled,
            node,
            plugin,
            opted_in,
            cache: Mutex::new(load_cache()),
            slots: Semaphore::new(CONCURRENCY),
        }
    }

    fn is_opted_in(&self, dir: &Path) -> bool {
        if self.opted_in.is_empty() {
            return false;
        }
        let dir = canonical(dir);
        self.opted_in.iter().any(|base| dir.starts_with(base))
    }

    fn ports_for(&self, dir: &Path, scripts: &[DetectedScript]) -> Vec<PortInfo> {
        let Some(result) = self.resolve(dir) else {
            return Vec::new();
        };
        ports_from_result(&result, scripts)
    }

    fn resolve(&self, dir: &Path) -> Option<BridgeResult> {
        if !self.enabled || !self.is_opted_in(dir) {
            return None;
        }
        let Some(fingerprint) = dir_fingerprint(dir) else {
            return None;
        };
        let key = cache_key(dir);
        if let Ok(cache) = self.cache.lock() {
            if let Some(entry) = cache.get(&key) {
                if entry.fingerprint == fingerprint {
                    return if entry.result.ok {
                        Some(entry.result.clone())
                    } else {
                        None
                    };
                }
            }
        }
        let result = self.run_plugin(dir);
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(
                key,
                BridgeCacheEntry {
                    fingerprint,
                    result: result.clone().unwrap_or_default(),
                },
            );
        }
        result
    }

    fn run_plugin(&self, dir: &Path) -> Option<BridgeResult> {
        let node = self.node.as_ref()?;
        let plugin = self.plugin.as_ref()?;
        let _slot = self.slots.acquire();
        match invoke_plugin(node, plugin, dir) {
            Ok(result) if result.ok => Some(result),
            Ok(result) => {
                if let Some(error) = result.error.as_deref() {
                    if error != "no supported config file" {
                        eprintln!(
                            "orbitry: config-bridge: {}: {error}",
                            display_path(dir)
                        );
                    }
                }
                None
            }
            Err(err) => {
                eprintln!("orbitry: config-bridge: {}: {err}", display_path(dir));
                None
            }
        }
    }

    fn prefetch(&self, dirs: Vec<PathBuf>) {
        if !self.enabled || dirs.is_empty() {
            return;
        }
        let session = {
            let current = CURRENT.lock().ok();
            current.and_then(|guard| guard.clone())
        };
        let Some(session) = session else { return };
        let mut handles = Vec::new();
        for dir in dirs {
            let session = Arc::clone(&session);
            handles.push(thread::spawn(move || {
                let _ = session.resolve(&dir);
            }));
        }
        for handle in handles {
            let _ = handle.join();
        }
    }

    fn flush(&self) {
        let Ok(cache) = self.cache.lock() else { return };
        let path = cache_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let Ok(json) = serde_json::to_string_pretty(&*cache) else {
            return;
        };
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, json + "\n").is_err() {
            return;
        }
        if path.exists() {
            let _ = fs::remove_file(&path);
        }
        if fs::rename(&tmp, &path).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }

    fn export(&self) -> BTreeMap<String, BridgeCacheEntry> {
        self.cache
            .lock()
            .map(|cache| cache.clone())
            .unwrap_or_default()
    }
}

pub fn begin(config: &Config) -> SessionGuard {
    // Canonical opt-in set: opted-in roots and projects alike. A project
    // directory runs the bridge only when it sits inside one of these.
    let opted_in: Vec<PathBuf> = config
        .bridge_opt_in_roots
        .iter()
        .chain(config.bridge_opt_in_projects.iter())
        .map(|path| canonical(&PathBuf::from(path)))
        .collect();
    let session = Arc::new(Session::new(config.config_bridge, opted_in));
    if let Ok(mut current) = CURRENT.lock() {
        *current = Some(Arc::clone(&session));
    }
    if session.enabled {
        session.prefetch(find_candidate_dirs(&config.roots));
    }
    SessionGuard { session }
}

pub fn ports_for(dir: &Path, scripts: &[DetectedScript]) -> Vec<PortInfo> {
    let session = CURRENT.lock().ok().and_then(|guard| guard.clone());
    session
        .map(|session| session.ports_for(dir, scripts))
        .unwrap_or_default()
}

pub fn export_cache() -> BTreeMap<String, BridgeCacheEntry> {
    CURRENT
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|session| session.export()))
        .unwrap_or_else(load_cache)
}

fn load_cache() -> BTreeMap<String, BridgeCacheEntry> {
    let path = cache_path();
    let data = match fs::read(&path) {
        Ok(data) => data,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return BTreeMap::new();
        }
        Err(err) => {
            eprintln!(
                "orbitry: config-bridge: cache read {}: {err}",
                path.display()
            );
            return BTreeMap::new();
        }
    };
    match serde_json::from_slice(&data) {
        Ok(entries) => entries,
        Err(err) => {
            eprintln!(
                "orbitry: config-bridge: cache parse {}: {err}",
                path.display()
            );
            BTreeMap::new()
        }
    }
}

fn cache_key(dir: &Path) -> String {
    display_path(&crate::config::canonical(dir)).to_ascii_lowercase()
}

fn dir_fingerprint(dir: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for name in CONFIG_FILES {
        let path = dir.join(name);
        if let Some(mark) = file_fingerprint(&path) {
            parts.push(format!("{name}:{mark}"));
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("|"))
    }
}

fn file_fingerprint(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let bytes = crate::util::read_bytes_capped(path)?;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in &bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    Some(format!("{mtime}:{}:{hash:016x}", bytes.len()))
}

fn find_candidate_dirs(roots: &[String]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for root in roots {
        let root = PathBuf::from(root);
        if !root.exists() {
            continue;
        }
        walk_candidates(&root, 0, &mut found, &mut seen);
    }
    found
}

fn walk_candidates(
    dir: &Path,
    depth: usize,
    found: &mut Vec<PathBuf>,
    seen: &mut std::collections::HashSet<String>,
) {
    if depth > MAX_WALK_DEPTH || should_skip(dir) {
        return;
    }
    if dir_fingerprint(dir).is_some() {
        let key = cache_key(dir);
        if seen.insert(key) {
            found.push(dir.to_path_buf());
        }
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    children.sort();
    for child in children {
        walk_candidates(&child, depth + 1, found, seen);
    }
}

fn should_skip(path: &Path) -> bool {
    const SKIP: &[&str] = &[
        "node_modules",
        "dist",
        "build",
        "target",
        ".git",
        ".next",
        "out",
        "__pycache__",
        ".venv",
        "venv",
        ".idea",
        ".vscode",
        "coverage",
    ];
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| SKIP.iter().any(|skip| name.eq_ignore_ascii_case(skip)))
}

fn invoke_plugin(node: &Path, plugin: &Path, cwd: &Path) -> CoreResult<BridgeResult> {
    // Resolve both executables to absolute canonical paths before spawning;
    // the plugin receives the project dir as an argument, and the child
    // environment is cleared to the allowlist (see `bridge_command`).
    let node = absolute_existing(node).ok_or_else(|| CoreError::message("node executable not found"))?;
    let plugin = absolute_existing(plugin)
        .ok_or_else(|| CoreError::message("config-bridge plugin not found"))?;
    if !file_verified(&plugin) {
        return Err(CoreError::message(
            "config-bridge plugin failed SHA-256 verification; refusing to run unverified code",
        ));
    }
    let mut command = bridge_command(&node);
    command
        .arg(&plugin)
        .arg("--cwd")
        .arg(canonical(cwd))
        .arg("--kind")
        .arg("auto")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("ORBITRY_CONFIG_BRIDGE", "1");
    let mut child = command
        .spawn()
        .map_err(|err| CoreError::message(format!("spawn node: {err}")))?;
    let stdout = child.stdout.take();
    let reader = thread::spawn(move || {
        use std::io::Read;
        let mut buf = String::new();
        if let Some(mut stream) = stdout {
            let _ = stream.read_to_string(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|err| CoreError::message(format!("wait node: {err}")))?
        {
            break status;
        }
        if Instant::now() >= deadline {
            let pid = child.id();
            let _ = child.kill();
            let _ = child.wait();
            kill_tree(pid);
            return Err(CoreError::message("timed out"));
        }
        thread::sleep(Duration::from_millis(20));
    };
    let output = reader.join().unwrap_or_default();
    let line = output
        .lines()
        .rev()
        .find(|line| line.trim().starts_with('{'))
        .unwrap_or(output.trim());
    if line.is_empty() {
        return Err(CoreError::message(if status.success() {
            "empty plugin output".to_string()
        } else {
            format!("plugin exited with status {status}")
        }));
    }
    serde_json::from_str(line)
        .map_err(|err| CoreError::message(format!("plugin json: {err}")))
}

fn kill_tree(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if let Some(taskkill) = system_tool("taskkill.exe") {
            let _ = Command::new(taskkill)
                .args(["/T", "/F", "/PID", &pid.to_string()])
                .creation_flags(CREATE_NO_WINDOW)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
    #[cfg(unix)]
    {
        if let Some(kill) = system_tool("kill") {
            let _ = Command::new(kill)
                .args(["-TERM", &format!("-{pid}")])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

fn ports_from_result(result: &BridgeResult, scripts: &[DetectedScript]) -> Vec<PortInfo> {
    let mut ports = Vec::new();
    if let Some(port) = result.port {
        let name = result.framework.clone();
        merge_ports(
            &mut ports,
            PortInfo::named(port, PortSource::Bridge, name).map(|mut info| {
                if let Some(host) = result.host.as_deref() {
                    info.binds = vec![host.to_string()];
                }
                info
            }),
        );
    }
    let wants_preview = scripts
        .iter()
        .any(|script| matches!(script.kind, ScriptKind::Preview));
    if wants_preview {
        if let Some(port) = result
            .preview
            .as_ref()
            .and_then(|preview| preview.port)
            .filter(|port| result.port != Some(*port))
        {
            merge_ports(
                &mut ports,
                PortInfo::named(port, PortSource::Bridge, Some("preview".into())),
            );
        }
    }
    // Proxy targets are where this app connects, not ports it binds.
    let _ = &result.proxy;
    ports
}
