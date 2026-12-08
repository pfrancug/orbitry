//! Core domain facades.
//!
//! Each submodule re-exports one domain area of the core API (scanner,
//! processes, ports, models, databases, config-bridge) from the split
//! module layout (`ports/`, `models/`, `databases/`, `bridge/`,
//! `manager/`, ...). These facades sit on top of those module facades;
//! the flat `orbitry_core::*` re-exports in `lib.rs` remain the primary
//! surface and are unchanged.

/// Port detection: static config/env/flag detection, live listeners, logs.
pub mod ports {
    pub use crate::ports::{
        apply_port_overrides, detect_expected_ports, detect_static_ports, listening_ports_for,
        Listener, ListeningSnapshot, PortInfo, PortSource,
    };
}

/// Local AI model inventory (Ollama, caches, project weight files).
pub mod models {
    pub use crate::models::{
        empty_models_inventory, load_models_cache, models_cache_path, models_fingerprint,
        save_models_cache, scan_models, scan_models_with_sink, CacheSource, CachedModel,
        ModelUsage, ModelsInventory, ModelsScanState, ModelsScanStatus, OllamaInventory,
        OllamaModel, ProjectWeights, SourceTotal, WeightFile, MODELS_SCANNER_VERSION,
    };
}

/// Local database detection from config-like signals.
pub mod databases {
    pub use crate::databases::{detect_databases, DatabaseInfo, DatabaseSource};
}

/// Optional Node config-bridge (opt-in only; never required).
pub mod bridge {
    pub use crate::plugins::bridge::{bridge_status, export_cache, BridgeCacheEntry, BridgeStatus};
}

/// Managed processes: run/stop, log streaming, live refresh.
pub mod processes {
    pub use crate::manager::{ProcessManager, StartError, Subscription};
    pub use crate::process::{detect_package_manager, LogLine, LogStream, Run, RunEvent, RunStatus};
    pub use crate::logpump::run_log_pump;
}

/// Project scanning, grouping, and the scan cache/diff.
pub mod scanning {
    pub use crate::group::{group_projects, PartRole, ProjectPart, RepoGroup};
    pub use crate::scan::{
        scan, scan_with_progress, Project, ProjectKind, ScanAreaKey, ScanAreaState, ScanProgress,
        ScanProgressArea, ScanProgressPhase,
    };
    pub use crate::scan_cache::{
        config_fingerprint, diff_groups, load_scan_cache, now_ms, save_scan_cache, scan_cache_path,
        ScanCache, ScanChange, ScanChangeKind, ScanDiff, ScanState, ScanStatus, SCANNER_VERSION,
    };
}

/// User configuration: paths, script patterns, port overrides, LAN/bridge flags.
pub mod config {
    pub use crate::config::{
        canonical, config_path, default_kind_patterns, display_path, instance_path, load_config,
        paths_equal, save_config, AutostartApp, Config, ConfigBridgeMode, OpenInTargets,
        PortOverride, ScriptKind, ScriptPattern, ScriptScope,
    };
}

/// Port/app health checks.
pub mod health {
    pub use crate::health::{check_health, HealthInfo, HealthStatus};
}
