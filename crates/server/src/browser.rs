pub fn open_dashboard(url: &str) {
    #[cfg(windows)]
    {
        open_windows(url);
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new(absolute_tool_or_bogus("open")).arg(url).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new(absolute_tool_or_bogus("xdg-open"))
            .arg(url)
            .spawn();
    }
}

/// Resolve a bare opener name to an absolute canonical path BEFORE any
/// spawn: system locations first, then absolute `PATH` entries only, so
/// a planted executable in the working directory can never shadow it.
/// When unresolved, an absolute path under a system directory that
/// resolution already proved absent is returned, so the spawn fails
/// closed instead of falling back to a bare name (same pattern as
/// `open::absolute_tool` and core's `resolve_tool_or_bogus`).
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn absolute_tool_or_bogus(name: &str) -> std::path::PathBuf {
    use std::path::PathBuf;
    let system_dirs = ["/usr/bin", "/bin", "/usr/local/bin"];
    for dir in system_dirs {
        if let Ok(found) = std::fs::canonicalize(PathBuf::from(dir).join(name)) {
            return found;
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            if !dir.is_absolute() {
                continue;
            }
            if let Ok(found) = std::fs::canonicalize(dir.join(name)) {
                return found;
            }
        }
    }
    PathBuf::from(system_dirs[0]).join(name)
}

#[cfg(windows)]
fn open_windows(url: &str) {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    fn wide(value: &str) -> Vec<u16> {
        std::ffi::OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    let operation = wide("open");
    let target = wide(url);
    unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            ptr::null_mut(),
            operation.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

#[cfg(windows)]
pub fn show_error(message: &str) {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    fn wide(value: &str) -> Vec<u16> {
        std::ffi::OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    let title = wide("Orbitry");
    let body = wide(message);
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
            ptr::null_mut(),
            body.as_ptr(),
            title.as_ptr(),
            windows_sys::Win32::UI::WindowsAndMessaging::MB_OK
                | windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONERROR
                | windows_sys::Win32::UI::WindowsAndMessaging::MB_SETFOREGROUND,
        );
    }
}

#[cfg(not(windows))]
pub fn show_error(_message: &str) {}
