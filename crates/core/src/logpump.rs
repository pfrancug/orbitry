//! Detached stdin-to-file pump with size-based rotation.
//!
//! Spawned as `orbitry --internal-log-pump` from a copy of the executable under
//! the config directory, so it does not lock the official binary during updates.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::config::config_path;
use crate::logs::{file_cap_bytes, open_append, redact_secrets, rotate_log, DEFAULT_LOG_LIMIT_MB};

const COPY_NAME: &str = if cfg!(windows) { "logpump.exe" } else { "logpump" };

pub fn run_log_pump(args: &[String]) -> i32 {
    let mut log_path = None;
    let mut limit_file = None;
    let mut cap = file_cap_bytes(DEFAULT_LOG_LIMIT_MB);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--log" => {
                if let Some(value) = args.get(i + 1) {
                    log_path = Some(PathBuf::from(value));
                    i += 2;
                    continue;
                }
            }
            "--limit-file" => {
                if let Some(value) = args.get(i + 1) {
                    limit_file = Some(PathBuf::from(value));
                    i += 2;
                    continue;
                }
            }
            "--file-cap" => {
                if let Some(value) = args.get(i + 1) {
                    if let Ok(parsed) = value.parse::<u64>() {
                        if parsed > 0 {
                            cap = parsed;
                        }
                    }
                    i += 2;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let Some(log_path) = log_path else {
        eprintln!("logpump: missing --log");
        return 2;
    };
    if let Err(err) = pump_loop(&log_path, limit_file.as_deref(), cap) {
        eprintln!("logpump: {err}");
        return 1;
    }
    0
}

fn pump_loop(log_path: &Path, limit_file: Option<&Path>, mut cap: u64) -> io::Result<()> {
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut file = Some(open_append(log_path)?);
    let mut written = file
        .as_ref()
        .and_then(|f| f.metadata().ok())
        .map(|m| m.len())
        .unwrap_or(0);
    let mut buf = [0u8; 16 * 1024];
    let mut pending: Vec<u8> = Vec::new();
    let mut last_check = Instant::now();
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if last_check.elapsed() >= Duration::from_secs(2) {
            if let Some(path) = limit_file {
                if let Ok(data) = fs::read_to_string(path) {
                    if let Ok(value) = data.trim().parse::<u64>() {
                        if value > 0 {
                            cap = value;
                        }
                    }
                }
            }
            last_check = Instant::now();
        }
        pending.extend_from_slice(&buf[..n]);
        // Only complete lines are redacted and written, so a secret split
        // across reads is still caught. A line with no newline for over
        // 1 MiB is flushed as-is (redacted if valid UTF-8) to bound memory.
        while let Some(pos) = pending.iter().rposition(|byte| *byte == b'\n') {
            let chunk: Vec<u8> = pending.drain(..=pos).collect();
            pump_write(&mut file, log_path, &chunk, &mut written, cap)?;
        }
        if pending.len() >= 1024 * 1024 {
            let chunk = std::mem::take(&mut pending);
            pump_write(&mut file, log_path, &chunk, &mut written, cap)?;
        }
    }
    if !pending.is_empty() {
        let chunk = std::mem::take(&mut pending);
        pump_write(&mut file, log_path, &chunk, &mut written, cap)?;
    }
    if let Some(open_file) = file.as_mut() {
        open_file.flush()?;
    }
    Ok(())
}

/// Write one chunk with secret redaction and the usual size rotation.
/// Valid UTF-8 chunks are redacted; other bytes (binary log output) pass
/// through unchanged, matching the previous raw-byte behavior.
fn pump_write(
    file: &mut Option<fs::File>,
    log_path: &Path,
    chunk: &[u8],
    written: &mut u64,
    cap: u64,
) -> io::Result<()> {
    let owned: Vec<u8> = match std::str::from_utf8(chunk) {
        Ok(text) => redact_secrets(text).into_bytes(),
        Err(_) => chunk.to_vec(),
    };
    if *written > 0 && written.saturating_add(owned.len() as u64) > cap {
        // Close the handle first: renaming an open file fails on Windows.
        drop(file.take());
        rotate_log(log_path)?;
        *file = Some(open_append(log_path)?);
        *written = 0;
    }
    match file.as_mut() {
        Some(open_file) => open_file.write_all(&owned)?,
        None => return Err(io::Error::new(io::ErrorKind::BrokenPipe, "log file closed")),
    }
    *written = written.saturating_add(owned.len() as u64);
    Ok(())
}

/// Ensure a reusable logpump copy exists in the config directory and return its path.
pub fn ensure_logpump_exe() -> io::Result<PathBuf> {
    let dir = config_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    fs::create_dir_all(&dir)?;
    let dest = dir.join(COPY_NAME);
    let src = std::env::current_exe()?;
    let need_copy = match (dest.metadata(), src.metadata()) {
        (Ok(dst), Ok(src_meta)) => {
            dst.len() != src_meta.len()
                || dst.modified().ok() != src_meta.modified().ok() && dst.len() != src_meta.len()
        }
        (Err(_), _) => true,
        _ => false,
    };
    // Also copy when the stamp disagrees with this binary's size.
    let stamp = dir.join("logpump.stamp");
    let src_len = src.metadata().map(|m| m.len()).unwrap_or(0);
    let stamped = fs::read_to_string(&stamp)
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok());
    if need_copy || stamped != Some(src_len) || !dest.exists() {
        let tmp = dir.join(format!("{COPY_NAME}.new"));
        if fs::copy(&src, &tmp).is_ok() {
            if fs::rename(&tmp, &dest).is_err() {
                // The running copy may be locked; leave the existing dest in place
                // and drop the temp file. New runs keep using the previous pump.
                let _ = fs::remove_file(&tmp);
            } else {
                let _ = fs::write(&stamp, format!("{src_len}\n"));
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(0o755));
                }
            }
        }
    }
    if dest.exists() {
        Ok(dest)
    } else {
        Ok(src)
    }
}

pub fn apply_detach_flags(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
}

#[cfg(windows)]
pub fn create_no_window_flags() -> u32 {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    CREATE_NO_WINDOW
}

pub fn detach_creation_flags() -> u32 {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB
}

#[cfg(windows)]
pub fn detach_creation_flags_no_breakaway() -> u32 {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP
}

pub fn apply_detach_flags_tokio(cmd: &mut tokio::process::Command) {
    #[cfg(unix)]
    {
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    {
        let _ = cmd;
    }
}
