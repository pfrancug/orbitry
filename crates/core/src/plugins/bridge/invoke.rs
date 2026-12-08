use super::*;

/// Cap on bridge stdout bytes retained in memory. The reader keeps
/// draining (and discarding) past the cap so the child never blocks on
/// a full pipe, then the overflow is reported as an error below.
const MAX_STDOUT_BYTES: usize = 4 * 1024 * 1024;

pub fn invoke_plugin(node: &Path, plugin: &Path, cwd: &Path) -> CoreResult<BridgeResult> {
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
        let mut bytes: Vec<u8> = Vec::new();
        let mut overflow = false;
        if let Some(mut stream) = stdout {
            let mut chunk = [0u8; 8192];
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(count) => {
                        if bytes.len() < MAX_STDOUT_BYTES {
                            let take = (MAX_STDOUT_BYTES - bytes.len()).min(count);
                            bytes.extend_from_slice(&chunk[..take]);
                            overflow |= count > take;
                        } else {
                            overflow = true;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        (bytes, overflow)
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
    let (bytes, overflow) = reader.join().unwrap_or_default();
    if overflow {
        return Err(CoreError::message("plugin output exceeds maximum size"));
    }
    let output = String::from_utf8(bytes).unwrap_or_default();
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

pub fn kill_tree(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if let Some(taskkill) = system_tool("taskkill.exe") {
            let _ = Command::new(taskkill)
                .args(["/T", "/F", "/PID", &pid.to_string()])
                .creation_flags(crate::util::CREATE_NO_WINDOW)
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

pub fn ports_from_result(result: &BridgeResult, scripts: &[DetectedScript]) -> Vec<PortInfo> {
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
