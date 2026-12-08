use super::*;

pub static NODE_CACHE: Mutex<Option<(Instant, Option<NodeInfo>)>> = Mutex::new(None);

pub const NODE_TTL: Duration = Duration::from_secs(60);

pub fn find_node() -> Option<PathBuf> {
    probe_node().map(|info| info.path)
}

pub fn probe_node() -> Option<NodeInfo> {
    if let Ok(cache) = NODE_CACHE.lock() {
        if let Some((at, info)) = cache.as_ref() {
            if at.elapsed() < NODE_TTL {
                return info.clone();
            }
        }
    }
    let info = look_up_node();
    if let Ok(mut cache) = NODE_CACHE.lock() {
        *cache = Some((Instant::now(), info.clone()));
    }
    info
}

pub fn look_up_node() -> Option<NodeInfo> {
    let path = locate_node_binary()?;
    let version = read_node_version(&path);
    Some(NodeInfo { path, version })
}

/// Canonicalize an existing file path; `None` when it does not exist.
/// Tool paths resolved through this are absolute before any `cwd` is set,
/// so a planted executable in a project directory cannot shadow them.
pub fn absolute_existing(path: &Path) -> Option<PathBuf> {
    fs::canonicalize(path).ok()
}

/// Command for a bridge child process: environment cleared and rebuilt
/// from `BRIDGE_ENV_ALLOWLIST` only, no console window on Windows.
pub fn bridge_command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.env_clear();
    for key in BRIDGE_ENV_ALLOWLIST {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(crate::util::CREATE_NO_WINDOW);
    }
    command
}

#[cfg(windows)]
pub fn system_tool(name: &str) -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("windir"))?;
    absolute_existing(&PathBuf::from(root).join("System32").join(name))
}

#[cfg(not(windows))]
pub fn system_tool(name: &str) -> Option<PathBuf> {
    ["/usr/bin", "/bin", "/usr/local/bin"]
        .into_iter()
        .map(|dir| PathBuf::from(dir).join(name))
        .find_map(|p| absolute_existing(&p))
}

pub fn locate_node_binary() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "node.exe" } else { "node" };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            // Relative PATH entries (including an empty entry = cwd) are
            // skipped: only absolute entries may resolve the tool.
            if !dir.is_absolute() {
                continue;
            }
            if let Some(found) = absolute_existing(&dir.join(exe)) {
                return Some(found);
            }
        }
    }
    if let Some(path) = which_on_path("node") {
        return Some(path);
    }
    let mut extras = Vec::new();
    if cfg!(windows) {
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            extras.push(PathBuf::from(program_files).join("nodejs").join(exe));
        }
        if let Some(symlink) = std::env::var_os("NVM_SYMLINK") {
            extras.push(PathBuf::from(symlink).join(exe));
        }
        if let Some(home) = std::env::var_os("NVM_HOME") {
            extras.push(PathBuf::from(home).join(exe));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            extras.push(PathBuf::from(local).join("Programs").join("nodejs").join(exe));
        }
    }
    extras.into_iter().find_map(|path| absolute_existing(&path))
}

pub fn which_on_path(name: &str) -> Option<PathBuf> {
    let helper_name = if cfg!(windows) { "where.exe" } else { "which" };
    // Resolve the lookup helper itself to an absolute system path first;
    // never spawn a bare name that a project/cwd executable could shadow.
    let helper = system_tool(helper_name)
        .or_else(|| {
            let path = std::env::var_os("PATH")?;
            std::env::split_paths(&path)
                .into_iter()
                .filter(|dir| dir.is_absolute())
                .find_map(|dir| absolute_existing(&dir.join(helper_name)))
        })?;
    let mut command = Command::new(&helper);
    command.arg(name).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(crate::util::CREATE_NO_WINDOW);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let first = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .to_string();
    let path = PathBuf::from(first);
    if path.is_absolute() {
        absolute_existing(&path)
    } else {
        None
    }
}

pub fn read_node_version(path: &Path) -> Option<String> {
    let mut command = bridge_command(path);
    let output = command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_command_env_is_allowlist_only() {
        // A non-allowlisted variable present in the parent environment
        // must not be forwarded to the bridge child.
        std::env::set_var("ORBITRY_BRIDGE_TEST_SECRET", "sentinel");
        let command = bridge_command(Path::new("node"));
        assert_eq!(command.get_program(), "node");
        let mut saw_path = false;
        for (key, value) in command.get_envs() {
            assert_ne!(key, "ORBITRY_BRIDGE_TEST_SECRET");
            if value.is_some() {
                let key = key.to_string_lossy();
                assert!(
                    BRIDGE_ENV_ALLOWLIST.contains(&key.as_ref()),
                    "forwarded non-allowlisted env var: {key}"
                );
                if key == "PATH" {
                    saw_path = true;
                }
            }
        }
        assert!(saw_path, "PATH is allowlisted and set in the test environment");
    }
}
