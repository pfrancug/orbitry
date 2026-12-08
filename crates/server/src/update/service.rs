use super::*;

#[derive(Clone)]
pub struct UpdateService {
    inner: Arc<Mutex<Inner>>,
}

pub struct Inner {
    info: VersionInfo,
    asset_url: Option<String>,
    asset_name: Option<String>,
    checksums_url: Option<String>,
    signature_url: Option<String>,
}

impl UpdateService {
    pub fn new(auto_check: bool) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                info: VersionInfo::fresh(auto_check),
                asset_url: None,
                asset_name: None,
                checksums_url: None,
                signature_url: None,
            })),
        }
    }

    pub fn snapshot(&self, auto_check: bool) -> VersionInfo {
        let mut info = self
            .inner
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .info
            .clone();
        info.auto_check = auto_check;
        info.dev = is_dev_build();
        if info.current.is_empty() {
            info.current = current_version_label();
        }
        info
    }

    pub(crate) fn set_phase(&self, phase: UpdatePhase, progress: Option<u8>, message: Option<&str>) {
        let mut inner = self.lock();
        inner.info.phase = phase.clone();
        inner.info.progress = progress;
        inner.info.message = message.map(str::to_string);
        inner.info.installing = !matches!(phase, UpdatePhase::Idle | UpdatePhase::Error);
        if phase == UpdatePhase::Error {
            inner.info.installing = false;
        }
        log_update(&format!(
            "phase={phase:?} progress={progress:?} {}",
            message.unwrap_or("")
        ));
    }

    pub async fn check(&self) -> Result<VersionInfo, String> {
        if is_dev_build() {
            return Ok(self.snapshot(true));
        }

        {
            let mut inner = self.lock();
            inner.info.checking = true;
            inner.info.error = None;
        }

        let result = fetch_latest().await;

        let mut inner = self.lock();
        inner.info.checking = false;
        inner.info.checked_at = Some(now_unix_ms());
        match result {
            Ok(release) => {
                let latest = normalize_tag(&release.tag_name);
                let available = is_newer(&latest, env!("CARGO_PKG_VERSION"));
                let asset_name = platform_asset().map(str::to_string);
                let asset = asset_name
                    .as_deref()
                    .and_then(|name| release.assets.iter().find(|asset| asset.name == name));
                let checksums = release
                    .assets
                    .iter()
                    .find(|asset| asset.name == CHECKSUMS_NAME);
                let signature = release
                    .assets
                    .iter()
                    .find(|asset| asset.name == SIGNATURE_NAME);

                inner.info.latest = Some(format!("v{latest}"));
                inner.info.update_available = available;
                inner.info.notes_url = Some(release.html_url);
                inner.info.notes = release.body.map(truncate_notes);
                inner.info.error = None;
                if available {
                    if let Some(asset) = asset {
                        inner.asset_url = Some(asset.browser_download_url.clone());
                        inner.asset_name = Some(asset.name.clone());
                    } else {
                        inner.asset_url = None;
                        inner.asset_name = None;
                        inner.info.update_available = false;
                        inner.info.error = Some(format!(
                            "A newer version is available, but no build for this system was attached (wanted {}).",
                            asset_name.unwrap_or_else(|| "this platform".into())
                        ));
                    }
                    inner.checksums_url = checksums.map(|asset| asset.browser_download_url.clone());
                    if inner.info.update_available && inner.checksums_url.is_none() {
                        inner.asset_url = None;
                        inner.info.update_available = false;
                        inner.info.error = Some(
                            "A newer version is available, but the release is missing checksums."
                                .into(),
                        );
                    }
                    // Fail closed when a pinned signing key is configured:
                    // no signature asset means no installable update. With
                    // no key pinned this stays the legacy unsigned mode
                    // (SHA-256 from the same release only; see signing.rs).
                    inner.signature_url =
                        signature.map(|asset| asset.browser_download_url.clone());
                    match pinned_update_pubkey() {
                        Err(err) => {
                            inner.asset_url = None;
                            inner.info.update_available = false;
                            inner.info.error =
                                Some(format!("Update signing is misconfigured: {err}"));
                        }
                        Ok(Some(_)) if inner.info.update_available && inner.signature_url.is_none() => {
                            inner.asset_url = None;
                            inner.info.update_available = false;
                            inner.info.error = Some(
                                "A newer version is available, but the release is missing its \
                                 signature. The update was not made available."
                                    .into(),
                            );
                        }
                        _ => {}
                    }
                } else {
                    inner.asset_url = None;
                    inner.asset_name = None;
                    inner.checksums_url = None;
                    inner.signature_url = None;
                }
                Ok(inner.info.clone())
            }
            Err(err) if err == "not-found" => {
                inner.info.latest = None;
                inner.info.update_available = false;
                inner.info.error = None;
                inner.asset_url = None;
                inner.asset_name = None;
                inner.checksums_url = None;
                inner.signature_url = None;
                Ok(inner.info.clone())
            }
            Err(err) => {
                // `info.error` is API-visible: scrub absolute paths; the
                // full error is returned/logged server-side by callers.
                inner.info.error = Some(orbitry_core::strip_absolute_paths(&err));
                Err(err)
            }
        }
    }

    pub async fn install(&self, shutdown: Shutdown, port: u16) -> Result<(), String> {
        if is_dev_build() {
            return Err("Updates are disabled in development builds.".into());
        }
        {
            let mut inner = self.lock();
            if inner.info.installing {
                return Err("An update is already in progress.".into());
            }
            inner.info.installing = true;
            inner.info.error = None;
        }

        let (mut asset_url, mut asset_name, mut checksums_url, mut signature_url) = {
            let inner = self.lock();
            (
                inner.asset_url.clone(),
                inner.asset_name.clone(),
                inner.checksums_url.clone(),
                inner.signature_url.clone(),
            )
        };

        let result = async {
            // Fail closed on a misconfigured pin before any download.
            if let Err(err) = pinned_update_pubkey() {
                return Err(format!("Update signing is misconfigured: {err}"));
            }
            let signing_pinned = matches!(pinned_update_pubkey(), Ok(Some(_)));
            if asset_url.is_none()
                || asset_name.is_none()
                || checksums_url.is_none()
                || (signing_pinned && signature_url.is_none())
            {
                self.check().await?;
                let (next_url, next_name, next_sums, next_sig, missing) = {
                    let inner = self.lock();
                    (
                        inner.asset_url.clone(),
                        inner.asset_name.clone(),
                        inner.checksums_url.clone(),
                        inner.signature_url.clone(),
                        inner.info.error.clone(),
                    )
                };
                asset_url = next_url;
                asset_name = next_name;
                checksums_url = next_sums;
                signature_url = next_sig;
                if asset_url.is_none() || asset_name.is_none() || checksums_url.is_none() {
                    return Err(missing.unwrap_or_else(|| {
                        "No update is available for this system.".into()
                    }));
                }
            }
            if signing_pinned && signature_url.is_none() {
                return Err(
                    "The release is missing its update signature. The update was not installed."
                        .into(),
                );
            }
            self.set_phase(UpdatePhase::Downloading, Some(0), Some("Pobieranie nowej wersji…"));
            download_and_replace(
                self,
                asset_url.as_deref().unwrap(),
                asset_name.as_deref().unwrap(),
                checksums_url.as_deref().unwrap(),
                signature_url.as_deref(),
                port,
            )
            .await
        }
        .await;

        match result {
            Ok(()) => {
                self.set_phase(UpdatePhase::Restarting, None, Some("Uruchamianie nowej wersji…"));
                shutdown.request_update();
                start_exit_watchdog();
                Ok(())
            }
            Err(err) => {
                log_update(&format!("install failed: {err}"));
                let mut inner = self.lock();
                inner.info.installing = false;
                inner.info.phase = UpdatePhase::Error;
                // API-visible fields: scrub absolute paths (full error was
                // logged to update.log above).
                let public_err = orbitry_core::strip_absolute_paths(&err);
                inner.info.error = Some(public_err.clone());
                inner.info.message = Some(public_err);
                Err(err)
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|err| err.into_inner())
    }
}

pub fn is_dev_build() -> bool {
    cfg!(debug_assertions)
}

pub fn current_version_label() -> String {
    format!("v{}", env!("CARGO_PKG_VERSION").trim_start_matches('v'))
}

pub fn cleanup_stale_exe() {
    if let Some(path) = stale_exe_path() {
        if path.exists() {
            let _ = fs::remove_file(&path);
        }
    }
    if let Ok(exe) = current_exe() {
        if let Some(dir) = exe.parent() {
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|ext| ext.to_str()) == Some("download") {
                        let _ = fs::remove_file(path);
                    }
                }
            }
        }
    }
    let _ = fs::remove_file(pending_path());
}
