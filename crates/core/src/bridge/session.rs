use super::*;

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

pub struct Session {
    enabled: bool,
    node: Option<PathBuf>,
    plugin: Option<PathBuf>,
    /// Canonical roots/projects explicitly opted in to bridge execution.
    /// A directory is opted in only when it is inside one of these paths.
    opted_in: Vec<PathBuf>,
    cache: Mutex<BTreeMap<String, BridgeCacheEntry>>,
    slots: Semaphore,
}

pub struct Semaphore {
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

pub struct SemaphoreGuard<'a>(&'a Semaphore);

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

    pub(crate) fn export(&self) -> BTreeMap<String, BridgeCacheEntry> {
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
