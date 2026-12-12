use super::*;

impl ProcessManager {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                runs: HashMap::new(),
                overrides: Vec::new(),
                restore_error: None,
            }),
            log_limit_mb: AtomicU32::new(DEFAULT_LOG_LIMIT_MB),
            pids: RunPidIndex::default(),
        })
    }

    pub fn pid_index(&self) -> &RunPidIndex {
        &self.pids
    }

    pub async fn set_log_limit_mb(self: &Arc<Self>, limit_mb: u32) {
        let limit = crate::logs::clamp_log_limit_mb(limit_mb);
        self.log_limit_mb.store(limit, Ordering::Relaxed);
        let _ = write_log_limit(limit);
        let manager = Arc::clone(self);
        tokio::task::spawn_blocking(move || manager.cleanup_now()).await.ok();
    }

    pub fn log_limit_mb(&self) -> u32 {
        self.log_limit_mb.load(Ordering::Relaxed)
    }

    pub async fn restore(self: &Arc<Self>) {
        let _ = ensure_logs_dir();
        let _ = write_log_limit(self.log_limit_mb());
        let path = runs_path();
        let data = match std::fs::read(&path) {
            Ok(data) => data,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                self.spawn_reaper();
                return;
            }
            Err(err) => {
                // Present but unreadable: log and remember it for the
                // dashboard warning. Return without persisting, so the
                // stored registry is not overwritten with an empty list.
                let core = CoreError::read(&path, err);
                eprintln!("orbitry: runs: {core}");
                self.inner.lock().await.restore_error = Some(core);
                self.spawn_reaper();
                return;
            }
        };
        let persisted: Vec<Run> = match serde_json::from_slice(&data) {
            Ok(persisted) => persisted,
            Err(err) => {
                let core = CoreError::parse(&path, err);
                eprintln!("orbitry: runs: {core}");
                self.inner.lock().await.restore_error = Some(core);
                self.spawn_reaper();
                return;
            }
        };
        for mut info in persisted {
            // `source` loads as persisted: a registry written before the field
            // existed yields `None` (legacy unknown) and is adopted as-is; it
            // is matched by part+script until the run stops.
            let id = info.id.clone();
            let was_running = info.status == RunStatus::Running;
            if was_running {
                let still = match (info.pid, info.process_start) {
                    (Some(pid), Some(start)) => pid_still_same(pid, start),
                    _ => false,
                };
                if !still {
                    info.status = RunStatus::Exited;
                    info.ended_at = Some(now_ms());
                    info.exit_code = None;
                    info.health = HealthInfo::unknown();
                }
            }
            let (tx, _) = broadcast::channel(BROADCAST_CAP);
            let mut rec = RunRecord {
                info: info.clone(),
                buffer: VecDeque::new(),
                tx,
                next_seq: 1,
                stop_requested: false,
                tail_offset: 0,
            };
            load_log_history(&mut rec);
            if rec.info.status == RunStatus::Running {
                rec.push_system("reconnected after Orbitry restart");
            } else if was_running {
                rec.push_system("process was no longer running after Orbitry restart");
            }
            let running_again = rec.info.status == RunStatus::Running;
            let offset = rec.file_end();
            rec.tail_offset = offset;
            {
                let mut inner = self.inner.lock().await;
                inner.runs.insert(id.clone(), rec);
            }
            if running_again {
                let manager = Arc::clone(self);
                tokio::spawn(async move { manager.tail_and_reap(&id).await });
            }
        }
        self.publish_pids().await;
        self.persist().await;
        self.spawn_reaper();
        let manager = Arc::clone(self);
        tokio::task::spawn_blocking(move || manager.cleanup_now());
    }

    /// Present-but-corrupt run registry error recorded by `restore`, if any.
    pub async fn restore_error(&self) -> Option<CoreError> {
        self.inner.lock().await.restore_error.clone()
    }

    pub async fn start(
        self: &Arc<Self>,
        part_id: String,
        part_name: String,
        part_path: String,
        script: String,
        cwd: Option<String>,
        source: ScriptSource,
        scripts: &[DetectedScript],
        command: Option<String>,
    ) -> Result<Run, StartError> {
        let target = match source {
            ScriptSource::Ahk => {
                let script_path = command
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(PathBuf::from)
                    .ok_or_else(|| StartError::Message("AHK script path missing".into()))?;
                if !script_path.is_file() {
                    return Err(StartError::Message(format!(
                        "AHK script not found: {}",
                        display_path(&script_path)
                    )));
                }
                let version = parse_requires(&script_path).unwrap_or(AhkVersion::V2);
                let exe = resolve_interpreter(version).ok_or_else(|| {
                    StartError::Message(crate::plugins::ahk::missing_version_message(version))
                })?;
                SpawnTarget::Ahk { exe, script: script_path }
            }
            ScriptSource::Python => python_command_target(command.as_deref())?,
            _ => SpawnTarget::Npm,
        };
        self.spawn_run(
            part_id,
            part_name,
            part_path,
            script,
            cwd,
            source,
            scripts,
            SpawnKind::Script,
            target,
        )
        .await
    }

    pub async fn start_install(
        self: &Arc<Self>,
        part_id: String,
        part_name: String,
        part_path: String,
    ) -> Result<Run, StartError> {
        self.spawn_run(
            part_id,
            part_name,
            part_path,
            "install".into(),
            None,
            ScriptSource::Package,
            &[],
            SpawnKind::Install,
            SpawnTarget::Npm,
        )
        .await
    }

    async fn spawn_run(
        self: &Arc<Self>,
        part_id: String,
        part_name: String,
        part_path: String,
        script: String,
        cwd: Option<String>,
        source: ScriptSource,
        scripts: &[DetectedScript],
        kind: SpawnKind,
        target: SpawnTarget,
    ) -> Result<Run, StartError> {
        let cwd_raw = cwd
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(part_path.as_str());
        let cwd = PathBuf::from(cwd_raw);
        if !cwd.is_dir() {
            return Err(StartError::Message(format!(
                "project folder not found: {}",
                display_path(&cwd)
            )));
        }

        {
            let inner = self.inner.lock().await;
            if inner.runs.values().any(|run| {
                run.info.status == RunStatus::Running
                    && run.info.part_id == part_id
                    && run.info.script == script
                    && sources_compatible(run.info.source, Some(source))
            }) {
                return Err(StartError::AlreadyRunning);
            }
        }

        let overrides = {
            let inner = self.inner.lock().await;
            inner.overrides.clone()
        };
        let _ = ensure_logs_dir();
        let pm = detect_package_manager(&cwd);
        let command = match (&kind, &target) {
            (SpawnKind::Install, _) => install_command_label(pm),
            (SpawnKind::Script, SpawnTarget::Ahk { exe, script }) => {
                ahk_command_label(exe, script)
            }
            (SpawnKind::Script, SpawnTarget::Command { command }) => command_label(command),
            (SpawnKind::Script, SpawnTarget::Npm) => run_command_label(pm, &script),
        };
        let id = uuid::Uuid::new_v4().to_string();
        let log_path = run_log_path(&id);
        let file_cap = file_cap_bytes(self.log_limit_mb());
        let child_and_pid =
            spawn_detached_app(pm, &script, &cwd, &log_path, file_cap, kind, &target)
                .map_err(|err| StartError::Message(err.to_string()))?;
        let (mut child, pid) = child_and_pid;
        let process_start = pid.and_then(process_start_time);

        // The resolved script list (not an empty one) lets
        // `default_port_allowed` gate a plugin `Other` script exactly like the
        // scan does: no framework default unless the command shows a server.
        let mut expected_ports =
            expected_ports_for_target(&cwd, &script, source, scripts, &target);
        apply_port_overrides(&mut expected_ports, &part_id, &overrides);

        let info = Run {
            id: id.clone(),
            part_id,
            part_name,
            part_path,
            script: script.clone(),
            command: command.clone(),
            source: Some(source),
            cwd: display_path(&cwd),
            pid,
            process_start,
            log_path: Some(log_path.display().to_string()),
            status: RunStatus::Running,
            exit_code: None,
            stop_requested: false,
            started_at: now_ms(),
            ended_at: None,
            ports: Vec::new(),
            expected_ports,
            health: HealthInfo::unknown(),
            warnings: Vec::new(),
            log_ports: Vec::new(),
        };

        let (tx, _) = broadcast::channel(BROADCAST_CAP);
        {
            let mut inner = self.inner.lock().await;
            let mut rec = RunRecord {
                info: info.clone(),
                buffer: VecDeque::new(),
                tx,
                next_seq: 1,
                stop_requested: false,
                tail_offset: 0,
            };
            let pid_label = pid
                .map(|value| value.to_string())
                .unwrap_or_else(|| "?".into());
            rec.push_system(&format!("started {command} (pid {pid_label})"));
            inner.runs.insert(id.clone(), rec);
        }

        let waiter = Arc::clone(self);
        let wait_id = id.clone();
        tokio::spawn(async move {
            let status = child.wait().await;
            let code = status.ok().and_then(|s| s.code());
            waiter.finish(&wait_id, code).await;
        });

        let tailer = Arc::clone(self);
        let tail_id = id.clone();
        tokio::spawn(async move { tailer.tail_logs(&tail_id).await });

        self.publish_pids().await;
        self.persist().await;

        let inner = self.inner.lock().await;
        Ok(inner
            .runs
            .get(&id)
            .map(|rec| rec.info.clone())
            .unwrap_or(info))
    }

    /// Locate a live run the same way `stop_all` does (status + part + script).
    /// A known source prefers the exact run: a same-name script from another
    /// plugin is a different run, so it is never chosen over the exact match.
    /// An unknown side (legacy run persisted without a source, or a source-less
    /// caller) keeps the historical part+name match.
    pub async fn running_id_for(
        &self,
        part_id: &str,
        script: &str,
        source: Option<ScriptSource>,
    ) -> Option<String> {
        let inner = self.inner.lock().await;
        pick_running_id(
            inner.runs.values().map(|rec| &rec.info),
            part_id,
            script,
            source,
        )
    }

    pub async fn stop(&self, id: &str) -> CoreResult<Run> {
        let (pid, process_start) = {
            let mut inner = self.inner.lock().await;
            let rec = inner
                .runs
                .get_mut(id)
                .ok_or_else(|| CoreError::message("run not found"))?;
            if rec.info.status != RunStatus::Running {
                return Ok(rec.info.clone());
            }
            rec.stop_requested = true;
            rec.push_system("stopping...");
            (rec.info.pid, rec.info.process_start)
        };
        if let Some(pid) = pid {
            // Re-checks the stored start time immediately before killing;
            // kills nothing when it is unknown or no longer matches.
            let _ = kill_process_tree_checked(pid, process_start);
        }

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            {
                let mut inner = self.inner.lock().await;
                if let Some(rec) = inner.runs.get(id) {
                    if rec.info.status != RunStatus::Running {
                        let info = rec.info.clone();
                        self.persist_sync(&mut inner);
                        return Ok(info);
                    }
                } else {
                    return Err(CoreError::message("run not found"));
                }
            }
            if tokio::time::Instant::now() >= deadline {
                if let Some(pid) = pid {
                    let _ = kill_process_tree_force_checked(pid, process_start);
                }
                tokio::time::sleep(Duration::from_millis(800)).await;
                self.finish(id, None).await;
                let inner = self.inner.lock().await;
                return inner
                    .runs
                    .get(id)
                    .map(|rec| rec.info.clone())
                    .ok_or_else(|| CoreError::message("run not found"));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub async fn stop_all(&self) {
        // Deterministic order (oldest launch first): every run is addressed by
        // id, so source matching never depends on HashMap iteration order.
        let ids: Vec<String> = {
            let inner = self.inner.lock().await;
            let mut live: Vec<(i64, String)> = inner
                .runs
                .values()
                .filter(|rec| rec.info.status == RunStatus::Running)
                .map(|rec| (rec.info.started_at, rec.info.id.clone()))
                .collect();
            live.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            live.into_iter().map(|(_, id)| id).collect()
        };
        for id in ids {
            let _ = self.stop(&id).await;
        }
    }

    pub async fn list(&self) -> Vec<Run> {
        self.refresh_live().await;
        self.list_cached().await
    }

    pub async fn set_port_overrides(&self, overrides: Vec<PortOverride>) {
        let mut inner = self.inner.lock().await;
        inner.overrides = overrides;
    }

    pub async fn list_cached(&self) -> Vec<Run> {
        let inner = self.inner.lock().await;
        let mut runs: Vec<Run> = inner.runs.values().map(|rec| rec.info.clone()).collect();
        runs.sort_by(|a, b| {
            let a_running = a.status == RunStatus::Running;
            let b_running = b.status == RunStatus::Running;
            b_running
                .cmp(&a_running)
                .then(b.started_at.cmp(&a.started_at))
        });
        runs
    }

    pub async fn get(&self, id: &str) -> Option<Run> {
        let inner = self.inner.lock().await;
        inner.runs.get(id).map(|rec| rec.info.clone())
    }

    pub async fn subscribe(&self, id: &str) -> Option<Subscription> {
        let inner = self.inner.lock().await;
        let rec = inner.runs.get(id)?;
        Some(Subscription {
            run: rec.info.clone(),
            lines: rec.buffer.iter().cloned().collect(),
            rx: rec.tx.subscribe(),
        })
    }

    async fn finish(&self, id: &str, exit_code: Option<i32>) {
        {
            let mut inner = self.inner.lock().await;
            let Some(rec) = inner.runs.get_mut(id) else {
                return;
            };
            if rec.info.status != RunStatus::Running {
                return;
            }
            rec.info.exit_code = exit_code;
            rec.info.ended_at = Some(now_ms());
            rec.info.stop_requested = rec.stop_requested;
            rec.info.status = if rec.stop_requested || exit_code == Some(0) {
                RunStatus::Exited
            } else {
                RunStatus::Failed
            };
            rec.info.health = HealthInfo {
                status: HealthStatus::Unknown,
                url: rec.info.health.url.clone(),
                checked_at: rec.info.health.checked_at,
                ports: rec.info.health.ports.clone(),
            };
            rec.info.warnings.clear();
            let code_label = exit_code
                .map(|code| code.to_string())
                .unwrap_or_else(|| "unknown".into());
            rec.push_system(&format!("exited with code {code_label}"));
            let run = rec.info.clone();
            let _ = rec.tx.send(RunEvent::Status { run });
            prune_finished(&mut inner);
            self.persist_sync(&mut inner);
        }
        self.publish_pids().await;
        let manager_limit = self.log_limit_mb();
        let manager = {
            // capture finished + running for cleanup
            let inner = self.inner.lock().await;
            collect_cleanup_state(&inner)
        };
        tokio::task::spawn_blocking(move || {
            cleanup_logs(manager_limit, &manager.0, &manager.1);
        });
    }

    async fn push_line(&self, id: &str, stream: LogStream, text: String) {
        let mut inner = self.inner.lock().await;
        if let Some(rec) = inner.runs.get_mut(id) {
            let found = ports_from_log(&text);
            rec.push(stream, text);
            if !found.is_empty() {
                rec.info.merge_log_ports(found);
            }
        }
    }

    pub async fn refresh_live(&self) {
        let snapshots: Vec<(String, Option<u32>, bool)> = {
            let inner = self.inner.lock().await;
            inner
                .runs
                .values()
                .filter(|rec| rec.info.status == RunStatus::Running)
                .map(|rec| {
                    (
                        rec.info.id.clone(),
                        rec.info.pid,
                        rec.info.health.is_stale(now_ms(), 2500),
                    )
                })
                .collect()
        };
        if snapshots.is_empty() {
            return;
        }

        let snapshot = tokio::task::spawn_blocking(ListeningSnapshot::collect)
            .await
            .unwrap_or_default();

        let probes: Vec<(String, Vec<crate::ports::PortInfo>)> = {
            let mut inner = self.inner.lock().await;
            let overrides = inner.overrides.clone();
            let mut ready = Vec::new();
            for (id, pid, stale) in snapshots {
                let Some(rec) = inner.runs.get_mut(&id) else {
                    continue;
                };
                if rec.info.status != RunStatus::Running {
                    continue;
                }
                let live = pid
                    .map(|value| snapshot.ports_for(value))
                    .unwrap_or_default();
                rec.info.apply_live_ports(live);
                apply_port_overrides(
                    &mut rec.info.ports,
                    &rec.info.part_id,
                    &overrides,
                );
                if stale {
                    ready.push((id, rec.info.ports.clone()));
                }
            }
            ready
        };

        let mut healths = Vec::new();
        for (id, ports) in probes {
            let health = check_health(&ports).await;
            healths.push((id, health));
        }

        if healths.is_empty() {
            return;
        }
        let mut inner = self.inner.lock().await;
        for (id, health) in healths {
            if let Some(rec) = inner.runs.get_mut(&id) {
                if rec.info.status == RunStatus::Running {
                    rec.info.health = health;
                }
            }
        }
    }

    async fn persist(&self) {
        let mut inner = self.inner.lock().await;
        self.persist_sync(&mut inner);
    }

    fn persist_sync(&self, inner: &mut Inner) {
        let runs: Vec<Run> = inner.runs.values().map(|rec| rec.info.clone()).collect();
        if let Ok(data) = serde_json::to_vec_pretty(&runs) {
            // First successful persist after a corrupt load: the registry
            // on disk is valid again, so retire the restore error (the
            // server mirrors this into its corrupt-runs warning).
            if atomic_write(&runs_path(), &data).is_ok() {
                inner.restore_error = None;
            }
        }
    }

    async fn publish_pids(&self) {
        let inner = self.inner.lock().await;
        let pids: Vec<(String, u32)> = inner
            .runs
            .values()
            .filter(|rec| rec.info.status == RunStatus::Running)
            .filter_map(|rec| rec.info.pid.map(|pid| (rec.info.id.clone(), pid)))
            .collect();
        self.pids.set(pids);
    }

    fn spawn_reaper(self: &Arc<Self>) {
        let manager = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                manager.reap_missing().await;
            }
        });
    }

    async fn reap_missing(&self) {
        let stale: Vec<String> = {
            let inner = self.inner.lock().await;
            inner
                .runs
                .values()
                .filter(|rec| rec.info.status == RunStatus::Running)
                .filter(|rec| match (rec.info.pid, rec.info.process_start) {
                    (Some(pid), Some(start)) => !pid_still_same(pid, start),
                    (Some(pid), None) => process_start_time(pid).is_none(),
                    _ => true,
                })
                .map(|rec| rec.info.id.clone())
                .collect()
        };
        for id in stale {
            self.finish(&id, None).await;
        }
    }

    async fn tail_and_reap(&self, id: &str) {
        tokio::join!(self.tail_logs(id), async {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let running = {
                    let inner = self.inner.lock().await;
                    inner
                        .runs
                        .get(id)
                        .is_some_and(|rec| rec.info.status == RunStatus::Running)
                };
                if !running {
                    break;
                }
            }
        });
    }

    async fn tail_logs(&self, id: &str) {
        let log_path = run_log_path(id);
        let rotated = run_log_rotated_path(id);
        let mut offset = {
            let inner = self.inner.lock().await;
            inner.runs.get(id).map(|rec| rec.tail_offset).unwrap_or(0)
        };
        let mut buf = Vec::new();
        loop {
            {
                let inner = self.inner.lock().await;
                if inner
                    .runs
                    .get(id)
                    .is_none_or(|rec| rec.info.status != RunStatus::Running)
                {
                    // One last read so the final lines still appear.
                    let _ = self.read_new_lines(id, &log_path, &rotated, &mut offset, &mut buf).await;
                    break;
                }
            }
            let _ = self
                .read_new_lines(id, &log_path, &rotated, &mut offset, &mut buf)
                .await;
            tokio::time::sleep(TAIL_POLL).await;
        }
    }

    async fn read_new_lines(
        &self,
        id: &str,
        path: &Path,
        rotated: &Path,
        offset: &mut u64,
        leftover: &mut Vec<u8>,
    ) -> std::io::Result<()> {
        let size = match tokio::fs::metadata(path).await {
            Ok(meta) => meta.len(),
            Err(_) => return Ok(()),
        };
        if size < *offset {
            // The live file was rotated; drain the remainder of the previous file first.
            if rotated.exists() {
                if let Ok(mut file) = tokio::fs::File::open(rotated).await {
                    let _ = file.seek(tokio::io::SeekFrom::Start(*offset)).await;
                    let mut rest = Vec::new();
                    let _ = file.read_to_end(&mut rest).await;
                    leftover.extend_from_slice(&rest);
                    self.flush_lines(id, leftover, false).await;
                }
            }
            *offset = 0;
        }
        if size == *offset {
            return Ok(());
        }
        let mut file = tokio::fs::File::open(path).await?;
        file.seek(tokio::io::SeekFrom::Start(*offset)).await?;
        let mut chunk = Vec::new();
        file.read_to_end(&mut chunk).await?;
        *offset += chunk.len() as u64;
        leftover.extend_from_slice(&chunk);
        self.flush_lines(id, leftover, false).await;
        Ok(())
    }

    async fn flush_lines(&self, id: &str, leftover: &mut Vec<u8>, drain: bool) {
        let text = String::from_utf8_lossy(leftover);
        let last_nl = text.rfind('\n');
        let (complete, rest) = if let Some(index) = last_nl {
            let split = index + 1;
            let bytes = split.min(leftover.len());
            let complete = String::from_utf8_lossy(&leftover[..bytes]).to_string();
            let rest = leftover[bytes..].to_vec();
            (complete, rest)
        } else if drain {
            let complete = String::from_utf8_lossy(leftover).to_string();
            leftover.clear();
            if complete.is_empty() {
                return;
            }
            (complete, Vec::new())
        } else {
            return;
        };
        *leftover = rest;
        for line in complete.split_inclusive(['\n', '\r']) {
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                continue;
            }
            self.push_line(id, LogStream::Stdout, line.to_string()).await;
        }
    }

    fn cleanup_now(&self) {
        // Best-effort; called from a blocking thread.
        let running;
        let finished;
        if let Ok(inner) = self.inner.try_lock() {
            let state = collect_cleanup_state(&inner);
            running = state.0;
            finished = state.1;
        } else {
            return;
        }
        cleanup_logs(self.log_limit_mb(), &running, &finished);
    }
}

/// Two known sources must be equal (a Python `dev` never matches a running
/// Node `dev`). An unknown side — a legacy run persisted without a source, or
/// a source-less legacy request — keeps the historical part+name match.
fn sources_compatible(run: Option<ScriptSource>, requested: Option<ScriptSource>) -> bool {
    match (run, requested) {
        (Some(run), Some(requested)) => run == requested,
        _ => true,
    }
}

/// True when a run is the exact live target of a start/stop request.
fn is_live_target(run: &Run, part_id: &str, script: &str, source: Option<ScriptSource>) -> bool {
    run.status == RunStatus::Running
        && run.part_id == part_id
        && run.script == script
        && sources_compatible(run.source, source)
}

/// Resolve a start/stop request to one live run. An exact source match wins
/// immediately. Otherwise the fallback is deterministic: a run without a
/// source (legacy) first, then the oldest `started_at`, tie-broken by id, so
/// two same-name runs never depend on HashMap iteration order.
fn pick_running_id<'a>(
    runs: impl Iterator<Item = &'a Run>,
    part_id: &str,
    script: &str,
    source: Option<ScriptSource>,
) -> Option<String> {
    let mut legacy: Option<&Run> = None;
    for run in runs {
        if !is_live_target(run, part_id, script, source) {
            continue;
        }
        if source.is_some() && run.source.is_some() {
            return Some(run.id.clone());
        }
        let better = legacy.map_or(true, |current| {
            (run.source.is_some(), run.started_at, &run.id)
                < (current.source.is_some(), current.started_at, &current.id)
        });
        if better {
            legacy = Some(run);
        }
    }
    legacy.map(|run| run.id.clone())
}

/// Python scripts run their exact detected interpreter command directly.
/// Missing or unparsable commands fail before anything is spawned.
fn python_command_target(command: Option<&str>) -> Result<SpawnTarget, StartError> {
    let command = command
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| StartError::Message("Python command missing".into()))?;
    if parse_command_line(command).is_none() {
        return Err(StartError::Message(format!(
            "Python command has no executable: {command}"
        )));
    }
    Ok(SpawnTarget::Command {
        command: command.to_string(),
    })
}

/// Expected ports of one spawn target. The resolved script list is passed so
/// `default_port_allowed` can gate a plugin `Other` script by its kind, the
/// same way the scan does (no framework default without server evidence).
fn expected_ports_for_target(
    cwd: &Path,
    script: &str,
    source: ScriptSource,
    scripts: &[DetectedScript],
    target: &SpawnTarget,
) -> Vec<PortInfo> {
    match target {
        SpawnTarget::Ahk { .. } => Vec::new(),
        SpawnTarget::Command { command } => {
            let mut ports =
                detect_expected_ports(cwd, scripts, Some(script), None, Some(source));
            add_command_ports(&mut ports, command);
            ports
        }
        SpawnTarget::Npm => {
            detect_expected_ports(cwd, scripts, Some(script), None, Some(source))
        }
    }
}

/// Add `--port` flags and inline `PORT=…` prefixes from the exact command to
/// the expected ports, beyond what the package/config scan already found.
fn add_command_ports(ports: &mut Vec<PortInfo>, command: &str) {
    for port in ports_from_flags(command) {
        merge_ports(ports, PortInfo::new(port, PortSource::Flag));
    }
    for (key, port) in bindings_from_inline_env(command) {
        if is_port_env_key(&key) {
            merge_ports(
                ports,
                PortInfo::named(port, PortSource::Env, Some(label_from_port_env_key(&key))),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_source_maps_to_a_direct_command_target() {
        let target = python_command_target(Some("python -m pkg.cli"))
            .expect("python command target");
        match target {
            SpawnTarget::Command { command } => assert_eq!(command, "python -m pkg.cli"),
            _ => panic!("python must spawn its command directly, not through npm"),
        }
        assert!(python_command_target(None).is_err());
        assert!(python_command_target(Some("   ")).is_err());
    }

    #[test]
    fn command_targets_gate_the_default_port_by_the_resolved_script_kind() {
        let dir = std::env::temp_dir().join(format!(
            "orbitry-command-ports-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("pyproject.toml"), "[project]\nname = \"x\"\n").unwrap();

        let cli = DetectedScript {
            name: "cli".into(),
            command: "python cli.py".into(),
            kind: crate::config::ScriptKind::Other,
            scope: crate::config::ScriptScope::Shared,
            cwd: None,
            source: ScriptSource::Python,
            source_name: None,
            label: None,
            ahk_version: None,
            blocked_reason: None,
            autostart_eligible: false,
        };
        let target = SpawnTarget::Command {
            command: "python cli.py".into(),
        };
        assert!(
            expected_ports_for_target(
                &dir,
                "cli",
                ScriptSource::Python,
                std::slice::from_ref(&cli),
                &target,
            )
            .is_empty(),
            "a Python Other script gets no default port at start"
        );

        let dev = DetectedScript {
            name: "app".into(),
            command: "python app.py".into(),
            kind: crate::config::ScriptKind::Dev,
            ..cli.clone()
        };
        let target = SpawnTarget::Command {
            command: "python app.py".into(),
        };
        assert_eq!(
            expected_ports_for_target(
                &dir,
                "app",
                ScriptSource::Python,
                std::slice::from_ref(&dev),
                &target,
            )
            .iter()
            .map(|port| port.port)
            .collect::<Vec<_>>(),
            vec![8000],
            "a Python dev keeps its framework default"
        );

        let flagged = DetectedScript {
            name: "cli".into(),
            command: "python cli.py --port 9001".into(),
            ..cli
        };
        let target = SpawnTarget::Command {
            command: "python cli.py --port 9001".into(),
        };
        assert_eq!(
            expected_ports_for_target(
                &dir,
                "cli",
                ScriptSource::Python,
                std::slice::from_ref(&flagged),
                &target,
            )
            .iter()
            .map(|port| port.port)
            .collect::<Vec<_>>(),
            vec![9001],
            "an explicit --port is still expected"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn running(script: &str, source: ScriptSource) -> Run {
        Run {
            id: format!("{source:?}-{script}"),
            part_id: "/tmp/app".into(),
            part_name: "app".into(),
            part_path: "/tmp/app".into(),
            script: script.into(),
            command: "cmd".into(),
            source: Some(source),
            cwd: "/tmp/app".into(),
            pid: Some(1),
            process_start: None,
            log_path: None,
            status: RunStatus::Running,
            exit_code: None,
            stop_requested: false,
            started_at: 0,
            ended_at: None,
            ports: Vec::new(),
            expected_ports: Vec::new(),
            health: HealthInfo::unknown(),
            warnings: Vec::new(),
            log_ports: Vec::new(),
        }
    }

    fn live_run(id: &str, source: Option<ScriptSource>, started_at: i64) -> Run {
        Run {
            id: id.into(),
            source,
            started_at,
            ..running("dev", ScriptSource::Package)
        }
    }

    #[test]
    fn running_id_fallback_is_deterministic() {
        // Deliberately not in map or start order: the legacy (source-less) run
        // must win over both sourced runs, even a newer one.
        let runs = [
            live_run("node", Some(ScriptSource::Package), 1),
            live_run("legacy-new", None, 9),
            live_run("python", Some(ScriptSource::Python), 5),
            live_run("legacy-old", None, 3),
        ];
        assert_eq!(
            pick_running_id(runs.iter(), "/tmp/app", "dev", None).as_deref(),
            Some("legacy-old"),
            "a source-less caller picks the oldest source-less legacy run"
        );
        assert_eq!(
            pick_running_id(runs.iter(), "/tmp/app", "dev", Some(ScriptSource::Python)).as_deref(),
            Some("python"),
            "a known source still prefers the exact source"
        );
        assert_eq!(
            pick_running_id(runs.iter(), "/tmp/app", "dev", Some(ScriptSource::Ahk)).as_deref(),
            Some("legacy-old"),
            "a known source falls back to the oldest legacy run when it is missing"
        );

        let sourced = [
            live_run("newer", Some(ScriptSource::Python), 9),
            live_run("older", Some(ScriptSource::Package), 1),
        ];
        assert_eq!(
            pick_running_id(sourced.iter(), "/tmp/app", "dev", None).as_deref(),
            Some("older"),
            "without a legacy run the oldest started_at wins"
        );

        let tied = [
            live_run("b", Some(ScriptSource::Package), 4),
            live_run("a", Some(ScriptSource::Python), 4),
        ];
        assert_eq!(
            pick_running_id(tied.iter(), "/tmp/app", "dev", None).as_deref(),
            Some("a"),
            "equal started_at ties break by id"
        );
    }

    #[test]
    fn live_target_requires_an_exact_source_when_known() {
        let node = running("dev", ScriptSource::Package);
        assert!(is_live_target(&node, "/tmp/app", "dev", Some(ScriptSource::Package)));
        assert!(
            !is_live_target(&node, "/tmp/app", "dev", Some(ScriptSource::Python)),
            "a Python dev request must not match the running Node dev"
        );
        assert!(
            is_live_target(&node, "/tmp/app", "dev", None),
            "source-less callers keep part+name matching"
        );
        let stopped = Run {
            status: RunStatus::Exited,
            ..node
        };
        assert!(!is_live_target(&stopped, "/tmp/app", "dev", Some(ScriptSource::Package)));
    }

    #[test]
    fn legacy_run_without_a_source_matches_by_name_only() {
        let legacy = Run {
            source: None,
            ..running("dev", ScriptSource::Package)
        };
        assert!(
            is_live_target(&legacy, "/tmp/app", "dev", Some(ScriptSource::Python)),
            "a run persisted before sources existed still matches by part+name"
        );
        assert!(is_live_target(&legacy, "/tmp/app", "dev", None));

        // Two known sources must never cross-match, even through the
        // source-less legacy helper.
        let node = running("dev", ScriptSource::Package);
        let python = running("dev", ScriptSource::Python);
        assert!(!sources_compatible(node.source, python.source));
        assert!(sources_compatible(node.source, node.source));
        assert!(sources_compatible(legacy.source, python.source));
    }
}
