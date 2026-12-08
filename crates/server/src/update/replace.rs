use super::*;

#[derive(Serialize, Deserialize)]
pub struct PendingUpdate {
    pub(crate) old_pid: u32,
    pub(crate) target: String,
    pub(crate) source: String,
    pub(crate) stale: String,
    pub(crate) port: u16,
}

pub enum ReplaceOutcome {
    LaunchedSuccessor,
    Continue,
}

/// Called by a freshly launched helper (`--replace-wait`). Waits for — and if
/// needed stops — the previous Orbitry process, then either swaps the new
/// binary into place or continues startup when the swap already happened.
pub fn complete_replace(pid: u32, port: u16) -> Result<ReplaceOutcome, String> {
    log_update(&format!("replace-wait for pid {pid} on port {port}"));
    match instance::wait_for_pid_or_kill(pid, Duration::from_secs(20)) {
        Ok(()) => log_update(&format!("process {pid} is gone")),
        Err(err) => {
            log_update(&format!("wait/kill failed: {err}"));
            if let Some(pending) = load_pending() {
                let _ = restore_and_relaunch(&pending, &err);
            }
            return Err(err);
        }
    }

    let Some(pending) = load_pending() else {
        log_update("no pending swap; continuing startup of this binary");
        return Ok(ReplaceOutcome::Continue);
    };

    match swap_with_retry(&pending) {
        Ok(()) => {
            log_update("swap complete");
            let _ = fs::remove_file(pending_path());
            spawn_official(Path::new(&pending.target), pending.port)?;
            log_update("launched official executable");
            Ok(ReplaceOutcome::LaunchedSuccessor)
        }
        Err(err) => {
            log_update(&format!("swap failed: {err}"));
            let _ = restore_and_relaunch(&pending, &err);
            Err(err)
        }
    }
}

pub fn pending_path() -> PathBuf {
    orbitry_core::config_path().with_file_name("update-pending.json")
}

pub fn update_log_path() -> PathBuf {
    orbitry_core::config_path().with_file_name("update.log")
}

pub fn log_update(message: &str) {
    let path = update_log_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let message = orbitry_core::redact_secrets(message);
    let line = format!("{}  {message}\n", log_timestamp());
    let mut file = match fs::OpenOptions::new().create(true).append(true).open(&path) {
        Ok(file) => file,
        Err(_) => return,
    };
    let _ = file.write_all(line.as_bytes());
}

pub fn log_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|item| item.as_secs())
        .unwrap_or(0);
    secs.to_string()
}

pub fn write_pending(pending: &PendingUpdate) -> Result<(), String> {
    let path = pending_path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|err| format!("create {}: {err}", dir.display()))?;
    }
    let data = serde_json::to_vec_pretty(pending).map_err(|err| format!("pending json: {err}"))?;
    fs::write(&path, data).map_err(|err| format!("write {}: {err}", path.display()))?;
    log_update(&format!("wrote pending swap to {}", path.display()));
    Ok(())
}

pub fn load_pending() -> Option<PendingUpdate> {
    let path = pending_path();
    let data = fs::read(&path).ok()?;
    serde_json::from_slice(&data).ok()
}

pub fn swap_with_retry(pending: &PendingUpdate) -> Result<(), String> {
    let target = PathBuf::from(&pending.target);
    let source = PathBuf::from(&pending.source);
    let stale = PathBuf::from(&pending.stale);
    retry(8, Duration::from_millis(400), || {
        if stale.exists() {
            let _ = fs::remove_file(&stale);
        }
        if target.exists() {
            fs::rename(&target, &stale).map_err(|err| {
                format!("could not move the running app aside ({}): {err}", target.display())
            })?;
        }
        if let Err(err) = fs::copy(&source, &target) {
            let _ = fs::rename(&stale, &target);
            return Err(format!(
                "could not write the new app ({}): {err}",
                target.display()
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(metadata) = fs::metadata(&target) {
                let mut perms = metadata.permissions();
                perms.set_mode(0o755);
                let _ = fs::set_permissions(&target, perms);
            }
        }
        Ok(())
    })
}

pub fn restore_and_relaunch(pending: &PendingUpdate, reason: &str) -> Result<(), String> {
    let target = PathBuf::from(&pending.target);
    let stale = PathBuf::from(&pending.stale);
    if !target.exists() && stale.exists() {
        let _ = retry(5, Duration::from_millis(300), || {
            fs::rename(&stale, &target).map_err(|err| format!("restore: {err}"))
        });
    }
    log_update(&format!("rolled back after: {reason}"));
    if target.exists() {
        let _ = spawn_official(&target, pending.port);
    }
    crate::browser::show_error(&format!(
        "The Orbitry update failed and the previous version was restored.\n\n{reason}"
    ));
    let _ = fs::remove_file(pending_path());
    Ok(())
}

pub fn retry<T>(times: u32, delay: Duration, mut op: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    let mut last = "retry failed".to_string();
    for attempt in 1..=times {
        match op() {
            Ok(value) => return Ok(value),
            Err(err) => {
                last = err;
                log_update(&format!("attempt {attempt}/{times} failed: {last}"));
                thread::sleep(delay);
            }
        }
    }
    Err(last)
}

pub fn spawn_official(exe: &Path, port: u16) -> Result<(), String> {
    let mut cmd = Command::new(exe);
    cmd.arg("--port")
        .arg(port.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x00000008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x00000200;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn()
        .map_err(|err| format!("could not start Orbitry at {}: {err}", exe.display()))?;
    Ok(())
}

pub fn start_exit_watchdog() {
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(8));
        log_update("exit watchdog: forcing process exit");
        std::process::exit(0);
    });
}

pub fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
