use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::config::normalize_path_str;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitInfo {
    pub branch: String,
    pub commit: String,
    pub dirty: bool,
}

static CACHE: Mutex<Option<HashMap<String, Option<GitInfo>>>> = Mutex::new(None);

/// Drop cached repo info so the next scan reads git fresh.
pub fn clear_git_cache() {
    if let Ok(mut cache) = CACHE.lock() {
        *cache = None;
    }
}

fn cache_key(repo: &Path) -> String {
    let raw = normalize_path_str(&repo.to_string_lossy());
    if cfg!(windows) {
        raw.to_ascii_lowercase()
    } else {
        raw
    }
}

pub fn detect_git(path: &Path) -> Option<GitInfo> {
    let repo = find_git_root(path)?;
    let key = cache_key(&repo);
    if let Ok(cache) = CACHE.lock() {
        if let Some(map) = cache.as_ref() {
            if let Some(info) = map.get(&key) {
                return info.clone();
            }
        }
    }
    let info = detect_git_fresh(&repo);
    if let Ok(mut cache) = CACHE.lock() {
        cache.get_or_insert_with(HashMap::new).insert(key, info.clone());
    }
    info
}

fn detect_git_fresh(repo: &Path) -> Option<GitInfo> {
    let branch = git(repo, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let commit = git(repo, &["rev-parse", "--short", "HEAD"])?;
    let status = git(repo, &["status", "--porcelain"])?;
    Some(GitInfo {
        branch,
        commit,
        dirty: !status.is_empty(),
    })
}

pub fn find_git_root(start: &Path) -> Option<PathBuf> {
    for dir in start.ancestors() {
        if dir.join(".git").exists() {
            return Some(dir.to_path_buf());
        }
    }
    None
}

/// Absolute, canonicalized `git` executable, resolved once. Relative PATH
/// entries are skipped, so a planted `git.exe` in a scanned project (the
/// process `cwd`) can never shadow the real tool.
fn git_exe() -> Option<&'static PathBuf> {
    static GIT_EXE: OnceLock<Option<PathBuf>> = OnceLock::new();
    GIT_EXE.get_or_init(resolve_git_exe).as_ref()
}

fn resolve_git_exe() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "git.exe" } else { "git" };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            if !dir.is_absolute() {
                continue;
            }
            if let Ok(found) = fs::canonicalize(dir.join(exe)) {
                return Some(found);
            }
        }
    }
    let mut extras: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            extras.push(
                PathBuf::from(program_files)
                    .join("Git")
                    .join("cmd")
                    .join(exe),
            );
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            extras.push(
                PathBuf::from(local)
                    .join("Programs")
                    .join("Git")
                    .join("cmd")
                    .join(exe),
            );
        }
    } else {
        for dir in ["/usr/bin", "/bin", "/usr/local/bin"] {
            extras.push(PathBuf::from(dir).join(exe));
        }
    }
    extras.into_iter().find_map(|path| fs::canonicalize(path).ok())
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let exe = git_exe()?;
    let mut command = Command::new(exe);
    command.args(args).current_dir(dir);
    // A GUI-subsystem exe has no console, so every git call would otherwise
    // pop up its own console window. Keep them hidden.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() && args.first().copied() != Some("status") {
        return None;
    }
    Some(text)
}
