use super::*;

#[derive(Clone)]
pub(crate) struct Inventory {
    pub(crate) groups: Vec<RepoGroup>,
    pub(crate) projects: Vec<Project>,
    pub(crate) scan: ScanStatus,
    pub(crate) warnings: Vec<Warning>,
}

#[derive(Default)]
pub(crate) struct NotifySeen {
    pub(crate) failed_runs: std::collections::HashSet<String>,
    pub(crate) unhealthy: std::collections::HashSet<String>,
}

/// Project-scan state: cached inventory, scan-in-progress flag, the live
/// scan-progress snapshot/broadcast, and the scan-cache path.
pub(crate) struct ScanState {
    pub(crate) cache_path: PathBuf,
    pub(crate) inventory: StdMutex<Inventory>,
    pub(crate) scanning: AtomicBool,
    /// Latest scan-progress snapshot (also mirrored into `inventory.scan.progress`).
    pub(crate) scan_progress: Arc<StdMutex<Option<ScanProgress>>>,
    pub(crate) scan_progress_tx: broadcast::Sender<ScanProgress>,
}

/// Local-model inventory state: snapshot, scan-in-progress flag, cache path.
pub(crate) struct ModelsState {
    pub(crate) inventory: Arc<StdMutex<ModelsInventory>>,
    pub(crate) scanning: AtomicBool,
    pub(crate) cache_path: PathBuf,
}

/// Docker Compose state: latest known compose projects.
pub(crate) struct ComposeState {
    pub(crate) projects: Arc<StdMutex<Vec<ComposeProject>>>,
}

pub(crate) struct AppState {
    pub(crate) config_path: PathBuf,
    pub(crate) manager: Arc<ProcessManager>,
    pub(crate) update: UpdateService,
    pub(crate) shutdown: Shutdown,
    pub(crate) port: u16,
    /// True when this process bound private LAN addresses (plus loopback).
    /// Bind changes need a restart.
    pub(crate) lan_bound: bool,
    /// Bound addresses accepted as Host/Origin (loopback + private LAN).
    pub(crate) allowed_ips: Vec<IpAddr>,
    pub(crate) auth: Arc<AuthState>,
    pub(crate) metrics: MetricsHub,
    pub(crate) startup_autostart: AtomicBool,
    pub(crate) app_autostart: StdMutex<AppAutostartReport>,
    pub(crate) autostart_warnings: StdMutex<Vec<Warning>>,
    /// Present-but-corrupt local data files (config, caches, sessions, run
    /// registry). Merged into the dashboard warnings on every live refresh.
    pub(crate) data_warnings: StdMutex<Vec<Warning>>,
    pub(crate) notify_seen: StdMutex<NotifySeen>,
    pub(crate) scan: ScanState,
    pub(crate) models: ModelsState,
    pub(crate) compose: ComposeState,
}
