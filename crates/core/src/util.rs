//! Shared helpers used by process spawning and port detection.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Cap for project files read during scan (mirrors the 512 KiB per-file
/// cap the models attribution scan already used). A file larger than this
/// is treated exactly like a missing/unreadable one at every call site
/// (the existing `let Some(..) else continue` / `if let Some(..)` /
/// `?`-on-`Option` patterns), so oversized files are skipped, never
/// truncated mid-parse. Line caps at individual sites (e.g. the Swift
/// `take(80)`/`take(120)` reads) are unchanged and now bound the read too.
pub const MAX_PROJECT_FILE_BYTES: u64 = 512 * 1024;

/// Windows `CREATE_NO_WINDOW` creation flag, shared by every child-process
/// spawn site in core so hidden-console behavior lives in one place.
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn read_capped(path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.by_ref()
        .take(MAX_PROJECT_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_PROJECT_FILE_BYTES {
        return None;
    }
    Some(buf)
}

/// Read a project text file during scan, or `None` when it is missing,
/// unreadable, not valid UTF-8, or larger than [`MAX_PROJECT_FILE_BYTES`].
pub fn read_text_capped(path: impl AsRef<Path>) -> Option<String> {
    String::from_utf8(read_capped(path.as_ref())?).ok()
}

/// Bytes variant of [`read_text_capped`] for JSON package manifests.
pub fn read_bytes_capped(path: impl AsRef<Path>) -> Option<Vec<u8>> {
    read_capped(path.as_ref())
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Hide a child console on Windows. The release exe is a GUI-subsystem
/// binary, so any unhidden child (`git`, `netstat`, scripts, …) pops a
/// visible console window.
pub fn hide_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = command;
}
