use super::*;

/// Listening TCP ports keyed by PID, then filtered to a process tree.
pub fn listening_ports_for(root_pid: u32) -> Vec<PortInfo> {
    ListeningSnapshot::collect().ports_for(root_pid)
}

pub fn process_tree(root: u32) -> Vec<u32> {
    #[cfg(windows)]
    {
        return windows_process_tree(root);
    }
    #[cfg(not(windows))]
    {
        unix_process_tree(root)
    }
}

#[cfg(windows)]
pub fn windows_process_tree(root: u32) -> Vec<u32> {
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut pairs: Vec<(u32, u32)> = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return vec![root];
        }
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                pairs.push((entry.th32ProcessID, entry.th32ParentProcessID));
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    expand_tree(root, &pairs)
}

#[cfg(not(windows))]
pub fn unix_process_tree(root: u32) -> Vec<u32> {
    let mut cmd = Command::new(crate::process::resolve_tool_or_bogus("ps"));
    cmd.args(["-axo", "pid=,ppid="]);
    hide_console(&mut cmd);
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::null());
    let Ok(output) = cmd.output() else {
        return vec![root];
    };
    if !output.status.success() {
        return vec![root];
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut pairs = Vec::new();
    for line in text.lines() {
        let mut bits = line.split_whitespace();
        let Some(pid) = bits.next().and_then(|v| v.parse().ok()) else {
            continue;
        };
        let Some(ppid) = bits.next().and_then(|v| v.parse().ok()) else {
            continue;
        };
        pairs.push((pid, ppid));
    }
    expand_tree(root, &pairs)
}

pub fn expand_tree(root: u32, pairs: &[(u32, u32)]) -> Vec<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (pid, ppid) in pairs {
        children.entry(*ppid).or_default().push(*pid);
    }
    let mut pids = vec![root];
    let mut i = 0;
    while i < pids.len() {
        if let Some(kids) = children.get(&pids[i]) {
            for kid in kids {
                if !pids.contains(kid) {
                    pids.push(*kid);
                }
            }
        }
        i += 1;
    }
    pids
}

pub fn collect_listeners() -> Vec<Listener> {
    let names = process_names();
    let mut listeners = raw_listeners();
    for listener in &mut listeners {
        if listener.process.is_none() {
            listener.process = names.get(&listener.pid).cloned();
        }
        listener.address = normalize_bind(&listener.address);
    }
    listeners
}

pub fn raw_listeners() -> Vec<Listener> {
    #[cfg(windows)]
    {
        return windows_listeners();
    }
    #[cfg(not(windows))]
    {
        unix_listeners()
    }
}

pub fn process_names() -> HashMap<u32, String> {
    #[cfg(windows)]
    {
        return windows_process_names();
    }
    #[cfg(not(windows))]
    {
        unix_process_names()
    }
}

#[cfg(windows)]
pub fn windows_process_names() -> HashMap<u32, String> {
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut names = HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return names;
        }
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                names.insert(entry.th32ProcessID, wide_to_string(&entry.szExeFile));
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    names
}

#[cfg(windows)]
pub fn wide_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|unit| *unit == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

#[cfg(windows)]
pub fn windows_listeners() -> Vec<Listener> {
    let mut cmd = Command::new(crate::process::resolve_tool_or_bogus("netstat"));
    cmd.args(["-ano"]);
    hide_console(&mut cmd);
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::null());
    let Ok(output) = cmd.output() else {
        return Vec::new();
    };
    parse_netstat(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(windows)]
pub fn parse_netstat(text: &str) -> Vec<Listener> {
    let mut listeners = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.to_ascii_uppercase().starts_with("TCP") {
            continue;
        }
        if !trimmed.to_ascii_uppercase().contains("LISTENING") {
            continue;
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        let local = parts[1];
        let pid = parts
            .last()
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(0);
        if pid == 0 {
            continue;
        }
        if let Some((address, port)) = split_local_addr(local) {
            listeners.push(Listener {
                port,
                address,
                pid,
                process: None,
            });
        }
    }
    listeners
}

pub fn split_local_addr(local: &str) -> Option<(String, u16)> {
    let local = local.trim();
    if let Some(rest) = local.strip_prefix('[') {
        let end = rest.find("]:")?;
        let host = rest[..end].to_string();
        let port = parse_port_token(&rest[end + 2..])?;
        return Some((host, port));
    }
    let (host, port) = local.rsplit_once(':')?;
    Some((host.to_string(), parse_port_token(port)?))
}

#[allow(dead_code)]
pub fn port_from_local_addr(local: &str) -> Option<u16> {
    split_local_addr(local).map(|(_, port)| port)
}

#[cfg(not(windows))]
pub fn unix_process_names() -> HashMap<u32, String> {
    let mut cmd = Command::new(crate::process::resolve_tool_or_bogus("ps"));
    cmd.args(["-axo", "pid=,comm="]);
    hide_console(&mut cmd);
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::null());
    let Ok(output) = cmd.output() else {
        return HashMap::new();
    };
    let mut names = HashMap::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let trimmed = line.trim();
        let Some((pid, name)) = trimmed.split_once(char::is_whitespace) else {
            continue;
        };
        if let Ok(pid) = pid.parse::<u32>() {
            names.insert(pid, name.trim().to_string());
        }
    }
    names
}

#[cfg(not(windows))]
pub fn unix_listeners() -> Vec<Listener> {
    if let Some(listeners) =
        run_hidden_listeners("lsof", &["-nP", "-iTCP", "-sTCP:LISTEN"], parse_lsof)
    {
        if !listeners.is_empty() {
            return listeners;
        }
    }
    run_hidden_listeners("ss", &["-lptn"], parse_ss).unwrap_or_default()
}

#[cfg(not(windows))]
pub fn run_hidden_listeners(
    bin: &str,
    args: &[&str],
    parse: fn(&str) -> Vec<Listener>,
) -> Option<Vec<Listener>> {
    let mut cmd = Command::new(crate::process::resolve_tool_or_bogus(bin));
    cmd.args(args);
    hide_console(&mut cmd);
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::null());
    let output = cmd.output().ok()?;
    if !output.status.success() && output.stdout.is_empty() {
        return None;
    }
    Some(parse(&String::from_utf8_lossy(&output.stdout)))
}

#[cfg(not(windows))]
pub fn parse_lsof(text: &str) -> Vec<Listener> {
    let mut listeners = Vec::new();
    for line in text.lines().skip(1) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 9 {
            continue;
        }
        let Ok(pid) = parts[1].parse::<u32>() else {
            continue;
        };
        let name = parts[8];
        let parsed = split_local_addr(name).or_else(|| {
            name.rsplit(':')
                .next()
                .and_then(parse_port_token)
                .map(|port| (guess_lsof_host(name), port))
        });
        let Some((address, port)) = parsed else {
            continue;
        };
        listeners.push(Listener {
            port,
            address,
            pid,
            process: Some(parts[0].to_string()),
        });
    }
    listeners
}

#[cfg(not(windows))]
pub fn guess_lsof_host(name: &str) -> String {
    if name.starts_with('*') {
        return "0.0.0.0".into();
    }
    name.rsplit_once(':')
        .map(|(host, _)| {
            host.trim_start_matches('[')
                .trim_end_matches(']')
                .to_string()
        })
        .unwrap_or_else(|| "0.0.0.0".into())
}

#[cfg(not(windows))]
pub fn parse_ss(text: &str) -> Vec<Listener> {
    let mut listeners = Vec::new();
    for line in text.lines() {
        if !line.to_ascii_uppercase().contains("LISTEN") {
            continue;
        }
        let pid = line.split("pid=").nth(1).and_then(|rest| {
            rest.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse()
                .ok()
        });
        let Some(pid) = pid else {
            continue;
        };
        let process = line.split("users:((").nth(1).and_then(|rest| {
            rest.trim_start_matches(|c| c == '"' || c == '\'')
                .split(|c| c == '"' || c == '\'' || c == ',')
                .next()
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        });
        for token in line.split_whitespace() {
            if let Some((address, port)) = split_local_addr(token) {
                listeners.push(Listener {
                    port,
                    address,
                    pid,
                    process: process.clone(),
                });
                break;
            }
        }
    }
    listeners
}
