use super::*;

#[derive(Clone, Copy)]
pub enum SpawnKind {
    Script,
    Install,
}

#[derive(Clone)]
pub enum SpawnTarget {
    Npm,
    Ahk { exe: PathBuf, script: PathBuf },
    /// Plugin-produced command line spawned directly as argv (no shell).
    Command { command: String },
}

pub fn make_app_command(
    pm: &str,
    script: &str,
    cwd: &Path,
    kind: SpawnKind,
    target: &SpawnTarget,
) -> tokio::process::Command {
    match (kind, target) {
        (SpawnKind::Install, _) => install_command(pm, cwd),
        (SpawnKind::Script, SpawnTarget::Ahk { exe, script }) => ahk_command(exe, script, cwd),
        (SpawnKind::Script, SpawnTarget::Command { command }) => command_command(command, cwd),
        (SpawnKind::Script, SpawnTarget::Npm) => script_command(pm, script, cwd),
    }
}

pub fn spawn_detached_app(
    pm: &str,
    script: &str,
    cwd: &Path,
    log_path: &Path,
    file_cap: u64,
    kind: SpawnKind,
    target: &SpawnTarget,
) -> CoreResult<(tokio::process::Child, Option<u32>)> {
    let (reader, writer) =
        os_pipe::pipe().map_err(|err| CoreError::message(format!("log pipe: {err}")))?;
    let writer_err = writer
        .try_clone()
        .map_err(|err| CoreError::message(format!("log pipe: {err}")))?;

    let mut pump_cmd = std::process::Command::new(
        crate::logpump::ensure_logpump_exe().map_err(|err| CoreError::message(format!("logpump: {err}")))?,
    );
    pump_cmd
        .args([
            "--internal-log-pump",
            "--log",
            &log_path.to_string_lossy(),
            "--limit-file",
            &crate::logs::log_limit_path().to_string_lossy(),
            "--file-cap",
            &file_cap.to_string(),
        ])
        .stdin(std::process::Stdio::from(reader))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    apply_detach_flags(&mut pump_cmd);
    let mut pump = match pump_cmd.spawn() {
        Ok(child) => child,
        Err(_) => {
            #[cfg(windows)]
            {
                pump_cmd.creation_flags(detach_creation_flags_no_breakaway());
            }
            pump_cmd
                .spawn()
                .map_err(|err| CoreError::message(format!("logpump: {err}")))?
        }
    };
    std::thread::spawn(move || {
        let _ = pump.wait();
    });

    let mut cmd = make_app_command(pm, script, cwd, kind, target);
    cmd.stdout(std::process::Stdio::from(writer))
        .stderr(std::process::Stdio::from(writer_err));
    match cmd.spawn() {
        Ok(child) => {
            let pid = child.id();
            Ok((child, pid))
        }
        Err(err) => {
            #[cfg(windows)]
            {
                let mut retry = make_app_command(pm, script, cwd, kind, target);
                retry.creation_flags(detach_creation_flags_no_breakaway());
                // The previous pipe writers were moved; we cannot retry with the same
                // handles. Surface the original error instead of a broken retry.
                let _ = detach_creation_flags();
                let _ = retry;
            }
            let command = match (kind, target) {
                (SpawnKind::Install, _) => format!("{pm} install"),
                (SpawnKind::Script, SpawnTarget::Ahk { exe, script }) => {
                    ahk_command_label(exe, script)
                }
                (SpawnKind::Script, SpawnTarget::Command { command }) => {
                    command.trim().to_string()
                }
                (SpawnKind::Script, SpawnTarget::Npm) => format!("{pm} run {script}"),
            };
            Err(CoreError::message(format!("spawn {command}: {err}")))
        }
    }
}
