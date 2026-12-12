use super::*;
use crate::config::ScriptKind;
use crate::ports_resolve::ScriptTarget;
use crate::scripts::ScriptSource;

pub fn detect_static_ports(
    dir: &Path,
    scripts: &[DetectedScript],
    script_filter: Option<&str>,
    framework: Option<&str>,
    source: Option<ScriptSource>,
) -> Vec<PortInfo> {
    detect_ports(dir, scripts, script_filter, framework, source, false)
}

/// Ports a script is expected to bring up, including children started by a
/// composite orchestrator (concurrently, npm-run-all, turbo, `npm -w`).
pub fn detect_expected_ports(
    dir: &Path,
    scripts: &[DetectedScript],
    script_filter: Option<&str>,
    framework: Option<&str>,
    source: Option<ScriptSource>,
) -> Vec<PortInfo> {
    detect_ports(dir, scripts, script_filter, framework, source, true)
}

/// True when the script is one of the package's own `package.json` scripts.
/// `None` keeps the historical source-less behavior. A plugin script (Python,
/// AutoHotkey) is not in `package.json`, so neither its commands, its inline
/// env, nor the JS framework/config defaults say anything about its ports.
fn is_package_script(source: Option<ScriptSource>) -> bool {
    matches!(
        source,
        None | Some(ScriptSource::Package) | Some(ScriptSource::Workspace)
    )
}

/// Name and (when known) source match. A source-less caller keeps the
/// historical name-only match.
fn script_matches(script: &DetectedScript, name: &str, source: Option<ScriptSource>) -> bool {
    script.name == name && source.is_none_or(|source| script.source == source)
}

/// Framework used for a default port. A Python script always uses the Python
/// default, whatever the JS package/config in the same directory declares; an
/// AutoHotkey script has no default port.
fn framework_for(
    source: Option<ScriptSource>,
    explicit: Option<&str>,
    dir: &Path,
) -> Option<String> {
    match source {
        Some(ScriptSource::Python) => Some("python".to_string()),
        Some(ScriptSource::Ahk) => None,
        _ => explicit.map(str::to_string).or_else(|| infer_framework(dir)),
    }
}

pub fn detect_ports(
    dir: &Path,
    scripts: &[DetectedScript],
    script_filter: Option<&str>,
    framework: Option<&str>,
    source: Option<ScriptSource>,
    include_composite_children: bool,
) -> Vec<PortInfo> {
    let filters: Vec<(Option<String>, Option<ScriptSource>)> = if let Some(name) = script_filter {
        vec![(Some(name.to_string()), source)]
    } else if !scripts.is_empty() {
        // With no explicit filter, each script brings its own source so a
        // same-name script from another plugin is never mixed in.
        scripts
            .iter()
            .map(|script| (Some(script.name.clone()), Some(script.source)))
            .collect()
    } else {
        vec![(None, source)]
    };

    let own_serves = package_can_bind(dir, scripts, script_filter, source);
    let mut ports = Vec::new();
    for (filter, filter_source) in filters {
        // Only a `package.json` script can delegate to a composite or a
        // workspace package. A plugin script (Python, AutoHotkey) happens to
        // share the name of a `package.json` script here; expanding that
        // foreign graph would attach the child package's ports to it.
        let targets = if is_package_script(filter_source) {
            resolve_script_targets(dir, filter.as_deref())
        } else {
            vec![ScriptTarget {
                dir: dir.to_path_buf(),
                script: filter.clone(),
                name: None,
            }]
        };
        for target in targets {
            let foreign = !is_same_dir(&target.dir, dir);
            if foreign && !include_composite_children {
                continue;
            }
            if !foreign && !own_serves {
                continue;
            }
            if foreign
                && is_package_script(filter_source)
                && !script_starts_server(&target.dir, target.script.as_deref())
            {
                continue;
            }
            let mut found = Vec::new();
            let script_name = target.script.as_deref().or(filter.as_deref());
            let target_scripts = if foreign { &[][..] } else { scripts };
            collect_local_ports(
                &target.dir,
                target_scripts,
                script_name,
                filter_source,
                &mut found,
            );
            if found.is_empty() {
                // A foreign package was already required to look like a
                // server above; for this package the script kind decides.
                // The gate stays kind-aware for this source only: a foreign
                // target can never come from a plugin script.
                let allow_default = if foreign {
                    is_package_script(filter_source)
                } else {
                    default_port_allowed(&target.dir, target_scripts, script_name, filter_source)
                };
                if allow_default {
                    let inferred = framework_for(filter_source, None, &target.dir);
                    if let Some(port) = inferred.as_deref().and_then(default_port_for) {
                        merge_ports(&mut found, PortInfo::named(port, PortSource::Default, target.name.clone()));
                    }
                }
            } else if let Some(name) = &target.name {
                for item in &mut found {
                    if item.name.is_none() {
                        item.name = Some(name.clone());
                    }
                }
            }
            merge_ports(&mut ports, found);
        }
    }

    if ports.is_empty() && own_serves && !include_composite_children {
        let allow_default = match script_filter {
            Some(name) => default_port_allowed(dir, scripts, Some(name), source),
            None if scripts.is_empty() => {
                !is_package_script(source) || script_starts_server(dir, None)
            }
            None => scripts
                .iter()
                .any(|script| default_port_allowed(dir, scripts, Some(&script.name), Some(script.source))),
        };
        if allow_default {
            let inferred = framework_for(source, framework, dir);
            if let Some(port) = inferred.as_deref().and_then(default_port_for) {
                merge_ports(&mut ports, PortInfo::new(port, PortSource::Default));
            }
        }
    }

    if own_serves || include_composite_children {
        merge_ports(&mut ports, crate::plugins::bridge::ports_for(dir, scripts));
    }
    ports
}

pub fn is_same_dir(a: &Path, b: &Path) -> bool {
    let a = canonical(a);
    let b = canonical(b);
    paths_equal(&a.to_string_lossy(), &b.to_string_lossy())
}

pub fn package_can_bind(
    dir: &Path,
    scripts: &[DetectedScript],
    script_filter: Option<&str>,
    source: Option<ScriptSource>,
) -> bool {
    if !is_package_script(source) {
        // A plugin script is not a `package.json` script; its own kind and
        // command decide whether it can bind (see `default_port_allowed`).
        return true;
    }
    if !dir.join("package.json").exists() {
        return true;
    }
    if let Some(name) = script_filter {
        return script_starts_server(dir, Some(name));
    }
    if !scripts.is_empty() {
        return scripts
            .iter()
            .any(|script| script_starts_server(dir, Some(&script.name)));
    }
    match package_script_commands(dir, None) {
        Some(commands) => commands.iter().any(|command| command_starts_server(command)),
        None => false,
    }
}

pub fn collect_local_ports(
    dir: &Path,
    scripts: &[DetectedScript],
    script_filter: Option<&str>,
    source: Option<ScriptSource>,
    ports: &mut Vec<PortInfo>,
) {
    let env = env_port_bindings(dir, script_filter, source);
    for (key, &port) in &env {
        if is_port_env_key(key) {
            merge_ports(ports, PortInfo::new(port, PortSource::Env));
        }
    }
    collect_env_ports(dir, ports);
    if is_package_script(source) {
        collect_config_ports(dir, ports, script_filter);
    }
    collect_flag_ports(dir, scripts, script_filter, source, ports);
    if is_package_script(source) {
        collect_source_ports(dir, ports, &env);
    }
}

pub fn ports_from_log(line: &str) -> Vec<PortInfo> {
    if !is_listen_ready_line(line) {
        return Vec::new();
    }
    let name = concurrent_prefix(line);
    let mut found = Vec::new();
    for port in ports_from_host_urls(line) {
        merge_ports(&mut found, PortInfo::named(port, PortSource::Log, name.clone()));
    }
    if found.is_empty() {
        let lower = line.to_ascii_lowercase();
        for port in extract_ports(&lower, false) {
            merge_ports(&mut found, PortInfo::named(port, PortSource::Log, name.clone()));
        }
    }
    found
}

pub fn is_listen_ready_line(line: &str) -> bool {
    let lower = strip_ansi(line).to_ascii_lowercase();
    const MARKERS: &[&str] = &[
        "listening",
        "listen on",
        "local:",
        "ready in",
        "ready started",
        "started server",
        "server running",
        "server started",
        "now running",
        "bound to",
        "listening at",
        "listening on",
        "running at",
        "running on",
        "started on",
        "serving at",
        "serving on",
    ];
    MARKERS.iter().any(|marker| lower.contains(marker))
}

pub fn concurrent_prefix(line: &str) -> Option<String> {
    let stripped: String = strip_ansi(line);
    let trimmed = stripped.trim_start();
    if !trimmed.starts_with('[') {
        return None;
    }
    let end = trimmed.find(']')?;
    let name = trimmed[1..end].trim();
    if name.is_empty() || name.len() > 40 {
        return None;
    }
    Some(name.to_string())
}

pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
            i += 2;
            while i < bytes.len() {
                let ch = bytes[i];
                i += 1;
                if ch.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn collect_env_ports(dir: &Path, ports: &mut Vec<PortInfo>) {
    const NAMES: &[&str] = &[
        ".env",
        ".env.local",
        ".env.development",
        ".env.development.local",
        ".env.dev",
    ];
    // Only this package's env files. A repo-root `.env` must not be treated as
    // a bind port for every workspace app (libraries, frontends, extensions).
    for name in NAMES {
        let path = dir.join(name);
        if let Some(text) = crate::util::read_text_capped(&path) {
            for (label, port) in ports_from_env(&text) {
                merge_ports(
                    ports,
                    PortInfo::named(port, PortSource::Env, Some(label)),
                );
            }
        }
    }
}

pub fn collect_config_ports(dir: &Path, ports: &mut Vec<PortInfo>, script_filter: Option<&str>) {
    const NAMES: &[&str] = &[
        "vite.config.ts",
        "vite.config.js",
        "vite.config.mjs",
        "vite.config.mts",
        "svelte.config.js",
        "svelte.config.ts",
        "next.config.js",
        "next.config.mjs",
        "next.config.ts",
        "astro.config.mjs",
        "astro.config.ts",
        "astro.config.js",
        "nuxt.config.ts",
        "nuxt.config.js",
        "webpack.config.js",
        "webpack.config.ts",
        "remix.config.js",
        "angular.json",
    ];
    for name in NAMES {
        let path = dir.join(name);
        if let Some(raw) = crate::util::read_text_capped(&path) {
            let text = if is_dev_script(script_filter) {
                strip_preview_block(&raw)
            } else {
                raw
            };
            for port in extract_ports(&text, true) {
                merge_ports(ports, PortInfo::new(port, PortSource::Config));
            }
        }
    }
}

pub fn collect_flag_ports(
    dir: &Path,
    scripts: &[DetectedScript],
    script_filter: Option<&str>,
    source: Option<ScriptSource>,
    ports: &mut Vec<PortInfo>,
) {
    let mut commands: Vec<String> = scripts
        .iter()
        .filter(|script| script_filter.map(|name| script.name == name).unwrap_or(true))
        .filter(|script| source.is_none_or(|source| script.source == source))
        .map(|script| script.command.clone())
        .collect();

    // A plugin script's flags are only in its own command; the package's
    // `package.json` commands must never leak into it.
    if commands.is_empty() && is_package_script(source) {
        if let Some(from_pkg) = package_script_commands(dir, script_filter) {
            commands = from_pkg;
        }
    }

    for command in commands {
        for port in ports_from_flags(&command) {
            merge_ports(ports, PortInfo::new(port, PortSource::Flag));
        }
        for (key, port) in bindings_from_inline_env(&command) {
            if is_port_env_key(&key) {
                merge_ports(
                    ports,
                    PortInfo::named(port, PortSource::Env, Some(label_from_port_env_key(&key))),
                );
            }
        }
    }
}

pub fn script_starts_server(dir: &Path, script: Option<&str>) -> bool {
    let Some(commands) = package_script_commands(dir, script) else {
        return true;
    };
    commands.iter().any(|command| command_starts_server(command))
}

/// Whether the framework default port (8000 for Python, 5173 for Vite, …) may
/// be attached to a script without an explicitly detected port.
///
/// A `ScriptKind::Other` script — a CLI entry point, a lint step, a plain
/// `python manage.py` — is not a server unless its exact command shows one, so
/// it gets no default port. Real dev/preview scripts keep their existing
/// behavior, and explicit `--port` / `PORT=` / env / config ports are never
/// affected by this gate. A known source only considers that plugin's
/// same-name scripts, and package scripts alone consult `package.json`.
fn default_port_allowed(
    dir: &Path,
    scripts: &[DetectedScript],
    filter: Option<&str>,
    source: Option<ScriptSource>,
) -> bool {
    let Some(name) = filter else {
        // No named script: `package.json` decides for package scripts; a
        // plugin script without metadata may still be a server.
        if !scripts.is_empty() {
            return scripts.iter().any(|script| {
                default_port_allowed(dir, scripts, Some(&script.name), Some(script.source))
            });
        }
        return !is_package_script(source) || script_starts_server(dir, None);
    };
    if is_package_script(source) && !script_starts_server(dir, Some(name)) {
        return false;
    }
    let mut matching = scripts
        .iter()
        .filter(|script| script_matches(script, name, source));
    let Some(first) = matching.next() else {
        // No script metadata (e.g. a manager spawn with an empty list): keep
        // the historical package-command decision.
        return true;
    };
    std::iter::once(first).chain(matching).any(|script| {
        // Package scripts keep their historical default-port behavior (the
        // command check above already decided); only a non-package `Other`
        // script needs positive server evidence in its exact command.
        is_package_script(Some(script.source))
            || script.kind != ScriptKind::Other
            || command_has_server_evidence(&script.command)
    })
}

/// Positive server evidence in an exact plugin command. A deliberately small
/// marker list: it only gates the *default* port for non-package `Other`
/// scripts. Markers match whole tokens, so "observe", "preserve" and
/// "listener" do not count as "serve"/"listen".
fn command_has_server_evidence(command: &str) -> bool {
    const MARKERS: &[&str] = &[
        "vite",
        "next dev",
        "next start",
        "nuxt",
        "astro",
        "remix",
        "webpack",
        "serve",
        "runserver",
        "uvicorn",
        "gunicorn",
        "hypercorn",
        "http.server",
        "flask run",
        "fastapi",
        "app.run",
        "listen",
        "tsx",
        "ts-node",
        "nodemon",
        "cargo run",
        "go run",
        "dotnet run",
    ];
    let lower = command.to_ascii_lowercase();
    MARKERS.iter().any(|marker| marker_in_words(&lower, marker))
}

/// True when `marker` occurs in `text` as a whole token (not inside a longer
/// identifier such as "observe" or "listener").
fn marker_in_words(text: &str, marker: &str) -> bool {
    let mut from = 0;
    while let Some(index) = text[from..].find(marker) {
        let start = from + index;
        let end = start + marker.len();
        let before_ok = text[..start]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_marker_word_char(ch));
        let after_ok = text[end..]
            .chars()
            .next()
            .is_none_or(|ch| !is_marker_word_char(ch));
        if before_ok && after_ok {
            return true;
        }
        from = start + marker.chars().next().map(char::len_utf8).unwrap_or(1);
    }
    false
}

fn is_marker_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

pub fn command_starts_server(command: &str) -> bool {
    let lower = command.to_ascii_lowercase();
    let has_vite_build = lower.contains("vite build");
    let has_dev_vite = lower.contains("vite") && !has_vite_build;
    let has_server = has_dev_vite
        || lower.contains("vite dev")
        || lower.contains("vite preview")
        || lower.contains("vite serve")
        || lower.contains("next dev")
        || lower.contains("nuxt dev")
        || lower.contains("nuxt start")
        || lower.contains("astro dev")
        || lower.contains("remix dev")
        || lower.contains("webpack serve")
        || lower.contains("webpack-dev-server")
        || lower.contains("tsx ")
        || lower.contains("ts-node")
        || lower.contains("nodemon")
        || lower.contains("cargo run")
        || lower.contains("cargo watch")
        || lower.contains("uvicorn")
        || lower.contains("dotnet run")
        || lower.contains("go run")
        || (lower.contains("preview") && !has_vite_build)
        || (lower.contains(" serve") && !has_vite_build);
    if has_server {
        return true;
    }
    if has_vite_build || lower.contains("tsc") || lower.contains("rimraf") {
        return false;
    }
    true
}

pub fn package_script_commands(dir: &Path, script_filter: Option<&str>) -> Option<Vec<String>> {
    let text = crate::util::read_text_capped(dir.join("package.json"))?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let scripts = value.get("scripts")?.as_object()?;
    let commands = scripts
        .iter()
        .filter(|(name, _)| script_filter.map(|filter| filter == name.as_str()).unwrap_or(true))
        .filter_map(|(_, command)| command.as_str().map(ToOwned::to_owned))
        .collect::<Vec<_>>();
    if commands.is_empty() {
        None
    } else {
        Some(commands)
    }
}

pub fn infer_framework(dir: &Path) -> Option<String> {
    const MARKERS: &[(&str, &str)] = &[
        ("vite.config.ts", "vite"),
        ("vite.config.js", "vite"),
        ("vite.config.mjs", "vite"),
        ("svelte.config.js", "sveltekit"),
        ("next.config.js", "next"),
        ("next.config.mjs", "next"),
        ("next.config.ts", "next"),
        ("astro.config.mjs", "astro"),
        ("astro.config.ts", "astro"),
        ("nuxt.config.ts", "nuxt"),
        ("nuxt.config.js", "nuxt"),
        ("angular.json", "angular"),
        ("manage.py", "django"),
    ];
    for (name, framework) in MARKERS {
        if dir.join(name).exists() {
            return Some((*framework).to_string());
        }
    }
    let pkg = crate::util::read_text_capped(dir.join("package.json"))?;
    let lower = pkg.to_ascii_lowercase();
    for (needle, framework) in [
        ("\"vite\"", "vite"),
        ("\"next\"", "next"),
        ("\"nuxt\"", "nuxt"),
        ("\"astro\"", "astro"),
        ("\"@sveltejs/kit\"", "sveltekit"),
        ("\"express\"", "express"),
        ("\"hono\"", "hono"),
        ("\"fastify\"", "fastify"),
        ("\"@nestjs/core\"", "nest"),
    ] {
        if lower.contains(needle) {
            return Some(framework.to_string());
        }
    }
    if dir.join("Cargo.toml").exists() {
        return Some("rust".to_string());
    }
    if dir.join("pyproject.toml").exists() || dir.join("manage.py").exists() {
        return Some("python".to_string());
    }
    if dir.join("go.mod").exists() {
        return Some("go".to_string());
    }
    None
}

pub fn is_port_env_key(key: &str) -> bool {
    const KEYS: &[&str] = &[
        "port",
        "server_port",
        "app_port",
        "vite_port",
        "vite_dev_server_port",
        "host_port",
        "http_port",
        "api_port",
        "backend_port",
        "frontend_port",
        "nuxt_port",
        "astro_port",
    ];
    KEYS.iter()
        .any(|candidate| key.eq_ignore_ascii_case(candidate))
}

pub fn ports_from_env(text: &str) -> Vec<(String, u16)> {
    let mut ports = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().trim_start_matches("export ").trim();
        if is_port_env_key(key) {
            if let Some(port) = parse_port_token(value.trim().trim_matches(['\'', '"'])) {
                ports.push((label_from_port_env_key(key), port));
            }
        }
    }
    ports
}

/// Human label for an env-sourced port. Never empty — every port needs a name.
pub fn label_from_port_env_key(key: &str) -> String {
    let upper = key.trim().to_ascii_uppercase();
    match upper.as_str() {
        "PORT" | "APP_PORT" | "SERVER_PORT" | "HOST_PORT" | "HTTP_PORT" => "server".into(),
        "API_PORT" | "BACKEND_PORT" => "api".into(),
        "FRONTEND_PORT" => "web".into(),
        "VITE_PORT" | "VITE_DEV_SERVER_PORT" | "NUXT_PORT" | "ASTRO_PORT" => "dev".into(),
        _ => {
            if let Some(prefix) = upper.strip_suffix("_PORT") {
                let label = prefix.trim_matches('_').to_ascii_lowercase().replace('_', "-");
                if !label.is_empty() {
                    return label;
                }
            }
            "server".into()
        }
    }
}

pub fn ports_from_flags(command: &str) -> Vec<u16> {
    let mut ports = Vec::new();
    let tokens: Vec<&str> = command.split_whitespace().collect();
    let mut i = 0;
    while i < tokens.len() {
        let token = tokens[i];
        let lower = token.to_ascii_lowercase();
        if let Some(rest) = lower
            .strip_prefix("--port=")
            .or_else(|| lower.strip_prefix("--listen-port="))
            .or_else(|| lower.strip_prefix("-p="))
        {
            if let Some(port) = parse_port_token(rest) {
                ports.push(port);
            }
        } else if matches!(lower.as_str(), "--port" | "--listen-port" | "-p" | "--listen") {
            if let Some(next) = tokens.get(i + 1) {
                if let Some(port) = parse_port_token(next) {
                    ports.push(port);
                    i += 1;
                }
            }
        }
        i += 1;
    }
    ports
}

pub fn ports_from_host_urls(text: &str) -> Vec<u16> {
    const PREFIXES: &[&str] = &[
        "localhost:",
        "127.0.0.1:",
        "0.0.0.0:",
        "[::]:",
        "[::1]:",
        "https://localhost:",
        "http://localhost:",
        "https://127.0.0.1:",
        "http://127.0.0.1:",
        "https://0.0.0.0:",
        "http://0.0.0.0:",
    ];
    let lower = text.to_ascii_lowercase();
    let mut ports = Vec::new();
    for prefix in PREFIXES {
        let mut start = 0;
        while let Some(at) = lower[start..].find(prefix) {
            let abs = start + at + prefix.len();
            if let Some(port) = parse_port_at(&lower, abs) {
                ports.push(port);
            }
            start = abs;
        }
    }
    ports
}

pub fn extract_ports(text: &str, config_like: bool) -> Vec<u16> {
    let lower = text.to_ascii_lowercase();
    let mut ports = Vec::new();
    let mut search = 0;
    while let Some(at) = lower[search..].find("port") {
        let abs = search + at;
        let after = abs + 4;
        let rest = lower[after..].trim_start_matches(|c: char| {
            c.is_ascii_whitespace() || matches!(c, ':' | '=' | ',' | '(')
        });
        // Skip identifiers like portable, portion, portrait.
        let prev = if abs == 0 {
            ' '
        } else {
            lower.as_bytes()[abs - 1] as char
        };
        let next = lower.as_bytes().get(after).copied().unwrap_or(b' ') as char;
        if prev.is_ascii_alphanumeric() || next.is_ascii_alphanumeric() {
            search = after;
            continue;
        }
        // Only accept a number that immediately follows `port` / `port:`, not a
        // later digit sequence in the same file (proxy URLs, other settings).
        let immediate = rest.trim_start_matches(['\'', '"', '`']);
        if immediate.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            if let Some(port) = parse_port_token(immediate.split(|c: char| !c.is_ascii_digit()).next().unwrap_or("")) {
                if !config_like || is_app_port(port) {
                    ports.push(port);
                }
            }
        }
        search = after;
    }
    ports
}

pub fn parse_port_at(text: &str, start: usize) -> Option<u16> {
    let digits: String = text[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    parse_port_token(&digits)
}

pub fn parse_port_token(raw: &str) -> Option<u16> {
    let trimmed = raw.trim().trim_end_matches(|c: char| !c.is_ascii_digit());
    let digits: String = trimmed
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        return None;
    }
    let port: u16 = digits.parse().ok()?;
    if is_plausible_port(port) {
        Some(port)
    } else {
        None
    }
}

pub fn is_plausible_port(port: u16) -> bool {
    port != 0
}

pub fn is_app_port(port: u16) -> bool {
    matches!(port, 80 | 443) || (1024..=65535).contains(&port)
}

pub fn is_dev_script(script: Option<&str>) -> bool {
    script.is_some_and(|name| {
        let lower = name.to_ascii_lowercase();
        lower == "dev" || lower.starts_with("dev:") || lower.starts_with("dev-")
    })
}

pub fn strip_preview_block(text: &str) -> String {
    let Some(start) = find_ident(text, "preview") else {
        return text.to_string();
    };
    let rest = &text[start + 7..];
    let Some(brace_rel) = rest.find('{') else {
        return text.to_string();
    };
    if !rest[..brace_rel].chars().all(|c| c.is_whitespace() || c == ':') {
        return text.to_string();
    }
    let abs = start + 7 + brace_rel;
    let Some(end) = matching_brace(text, abs) else {
        return text.to_string();
    };
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..start]);
    out.push_str(&text[end + 1..]);
    out
}

pub fn find_ident(text: &str, ident: &str) -> Option<usize> {
    let mut search = 0;
    while let Some(at) = text[search..].find(ident) {
        let abs = search + at;
        let before = if abs == 0 { ' ' } else { text.as_bytes()[abs - 1] as char };
        let after = text.as_bytes().get(abs + ident.len()).copied().unwrap_or(b' ') as char;
        if !before.is_ascii_alphanumeric() && before != '_' && !after.is_ascii_alphanumeric() && after != '_' {
            return Some(abs);
        }
        search = abs + ident.len();
    }
    None
}

pub fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(open) != Some(&b'{') {
        return None;
    }
    let mut depth = 0;
    for (i, ch) in bytes.iter().enumerate().skip(open) {
        match ch {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

pub fn collect_source_ports(dir: &Path, ports: &mut Vec<PortInfo>, env: &HashMap<String, u16>) {
    const FILES: &[&str] = &[
        "src/index.ts",
        "src/index.js",
        "src/server.ts",
        "src/server.js",
        "src/main.ts",
        "src/main.js",
        "src/app.ts",
        "src/constants.ts",
        "index.ts",
        "server.ts",
    ];
    let mut sources = Vec::new();
    for name in FILES {
        if let Some(text) = crate::util::read_text_capped(dir.join(name)) {
            sources.push(text);
        }
    }
    let combined = sources.join("
");
    for (port, source) in resolved_port_assignments(&combined, env) {
        merge_ports(ports, PortInfo::new(port, source));
    }

    // Resolve imported PORT constants from a workspace "shared" package.
    if combined.contains("PORT") {
        for ancestor in dir.ancestors().take(4) {
            for child in ["apps/shared", "packages/shared", "shared"] {
                let shared = ancestor.join(child);
                if !shared.join("package.json").exists() {
                    continue;
                }
                for name in FILES {
                    if let Some(text) = crate::util::read_text_capped(shared.join(name)) {
                        for (port, source) in resolved_port_assignments(&text, env) {
                            merge_ports(ports, PortInfo::new(port, source));
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
pub fn ports_from_port_assignments(text: &str) -> Vec<u16> {
    resolved_port_assignments(text, &HashMap::new())
        .into_iter()
        .map(|(port, _source)| port)
        .collect()
}

/// Resolve `PORT = process.env.PORT || 5177` style assignments.
/// An env value for the referenced variable wins; otherwise the fallback
/// literal after `||` / `??` is used. A bare `PORT = 5177` is a config literal.
pub fn resolved_port_assignments(text: &str, env: &HashMap<String, u16>) -> Vec<(u16, PortSource)> {
    let mut ports = Vec::new();
    let lower = text.to_ascii_lowercase();
    let mut search = 0;
    while let Some(at) = lower[search..].find("port") {
        let abs = search + at;
        let start = text[..abs]
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .map(|i| i + 1)
            .unwrap_or(0);
        let ident = &lower[start..abs + 4];
        if ident == "port" || ident.ends_with("_port") {
            let after = &text[abs + 4..];
            let stmt_end = after
                .find(|c: char| c == ';' || c == '\n' || c == '\r')
                .unwrap_or(after.len());
            for item in resolve_assignment_rhs(&after[..stmt_end], env) {
                if !ports.iter().any(|(port, _)| *port == item.0) {
                    ports.push(item);
                }
            }
            search = abs + 4 + stmt_end;
            continue;
        }
        search = abs + 4;
    }
    ports
}

pub fn resolve_assignment_rhs(stmt: &str, env: &HashMap<String, u16>) -> Vec<(u16, PortSource)> {
    let keys = assignment_env_keys(stmt);
    let rhs_ports = ports_from_assignment_rhs(stmt);
    if !keys.is_empty() {
        for key in &keys {
            if let Some(&port) = env.get(key) {
                return vec![(port, PortSource::Env)];
            }
        }
        // No env value: use the code fallback after || or ??, if any.
        let fallbacks = assignment_fallback_ports(stmt);
        return fallbacks
            .into_iter()
            .map(|port| (port, PortSource::Config))
            .collect();
    }
    rhs_ports
        .into_iter()
        .map(|port| (port, PortSource::Config))
        .collect()
}

pub fn assignment_fallback_ports(stmt: &str) -> Vec<u16> {
    let mut ports = Vec::new();
    let lower = stmt.to_ascii_lowercase();
    for sep in ["||", "??"] {
        let mut start = 0;
        while let Some(at) = lower[start..].find(sep) {
            let abs = start + at + sep.len();
            let rest = stmt[abs..].trim_start().trim_start_matches(['\'', '"', '`', '(']);
            if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                if let Some(port) = parse_port_token(rest.split(|c: char| !c.is_ascii_digit()).next().unwrap_or("")) {
                    if !ports.contains(&port) {
                        ports.push(port);
                    }
                }
            }
            start = abs;
        }
    }
    ports
}

pub fn assignment_env_keys(stmt: &str) -> Vec<String> {
    let lower = stmt.to_ascii_lowercase();
    let mut keys = Vec::new();
    let mut search = 0;
    let marker = "process.env";
    while let Some(at) = lower[search..].find(marker) {
        let rest = &lower[search + at + marker.len()..];
        let key = if let Some(stripped) = rest.strip_prefix('.') {
            let ident: String = stripped
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if ident.is_empty() {
                None
            } else {
                Some(ident)
            }
        } else {
            let rest = rest.trim_start();
            if rest.starts_with('[') {
                let inner = rest[1..].trim_start().trim_start_matches(['\'', '"', '`']);
                let ident: String = inner
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if ident.is_empty() {
                    None
                } else {
                    Some(ident)
                }
            } else {
                None
            }
        };
        if let Some(key) = key {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        search += at + marker.len();
    }
    keys
}

pub fn env_port_bindings(
    dir: &Path,
    script_filter: Option<&str>,
    source: Option<ScriptSource>,
) -> HashMap<String, u16> {
    let mut map = HashMap::new();
    const NAMES: &[&str] = &[
        ".env",
        ".env.local",
        ".env.development",
        ".env.development.local",
        ".env.dev",
    ];
    for name in NAMES {
        if let Some(text) = crate::util::read_text_capped(dir.join(name)) {
            for (key, port) in bindings_from_env_text(&text) {
                map.insert(key, port);
            }
        }
    }
    // Inline `PORT=…` prefixes belong to `package.json` commands only.
    if is_package_script(source) {
        if let Some(commands) = package_script_commands(dir, script_filter) {
            for command in commands {
                for (key, port) in bindings_from_inline_env(&command) {
                    map.insert(key, port);
                }
            }
        }
    }
    map
}

pub fn bindings_from_env_text(text: &str) -> Vec<(String, u16)> {
    let mut bindings = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().trim_start_matches("export ").trim().to_ascii_lowercase();
        if key.is_empty() {
            continue;
        }
        if let Some(port) = parse_port_token(value.trim().trim_matches(['\'', '"'])) {
            bindings.push((key, port));
        }
    }
    bindings
}

pub fn bindings_from_inline_env(command: &str) -> Vec<(String, u16)> {
    let mut bindings = Vec::new();
    for token in command.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        if key.starts_with('-') {
            continue;
        }
        let key = key.trim().to_ascii_lowercase();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        if let Some(port) = parse_port_token(value.trim_matches(['\'', '"'])) {
            bindings.push((key, port));
        }
    }
    bindings
}

pub fn ports_from_assignment_rhs(stmt: &str) -> Vec<u16> {
    let mut ports = Vec::new();
    let lower = stmt.to_ascii_lowercase();
    // Fallback literals: `|| 5177`, `?? 5177`, `|| "5177"`, `process.env.PORT || '5177'`.
    for sep in ["||", "??"] {
        let mut start = 0;
        while let Some(at) = lower[start..].find(sep) {
            let abs = start + at + sep.len();
            let rest = stmt[abs..].trim_start().trim_start_matches(['\'', '"', '`', '(']);
            if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                if let Some(port) = parse_port_token(rest.split(|c: char| !c.is_ascii_digit()).next().unwrap_or("")) {
                    if !ports.contains(&port) {
                        ports.push(port);
                    }
                }
            }
            start = abs;
        }
    }
    // Direct literals: `PORT = 5177`, `PORT: 5177`, or `const PORT: number = 5177`.
    if let Some(at) = lower.rfind('=') {
        let rest = stmt[at + 1..].trim_start().trim_start_matches(['\'', '"', '`']);
        if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            if let Some(port) = parse_port_token(rest.split(|c: char| !c.is_ascii_digit()).next().unwrap_or("")) {
                if !ports.contains(&port) {
                    ports.insert(0, port);
                }
            }
        }
    } else {
        let after = stmt.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '='));
        let immediate = after.trim_start_matches(['\'', '"', '`']);
        if immediate.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            if let Some(port) = parse_port_token(immediate.split(|c: char| !c.is_ascii_digit()).next().unwrap_or("")) {
                if !ports.contains(&port) {
                    ports.push(port);
                }
            }
        }
    }
    ports
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ScriptScope;

    fn script(name: &str, command: &str, kind: ScriptKind, source: ScriptSource) -> DetectedScript {
        DetectedScript {
            name: name.into(),
            command: command.into(),
            kind,
            scope: ScriptScope::Shared,
            cwd: None,
            source,
            source_name: None,
            label: None,
            ahk_version: None,
            blocked_reason: None,
            autostart_eligible: false,
        }
    }

    #[test]
    fn server_evidence_matches_whole_tokens_only() {
        assert!(command_has_server_evidence("serve -s build"));
        assert!(command_has_server_evidence("python -m http.server 8000"));
        assert!(command_has_server_evidence("uvicorn app:main"));
        assert!(command_has_server_evidence("node --listen 0.0.0.0"));
        assert!(command_has_server_evidence("tsx src/server.ts"));
        assert!(command_has_server_evidence("cargo run"));
        // Substrings of longer identifiers are not evidence.
        assert!(!command_has_server_evidence("python observe.py"));
        assert!(!command_has_server_evidence("preserve-data"));
        assert!(!command_has_server_evidence("listener.js"));
    }

    #[test]
    fn package_other_scripts_keep_their_default_port_gate() {
        let dir = std::env::temp_dir().join(format!(
            "orbitry-detect-evidence-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("package.json"),
            r#"{"name":"x","scripts":{"lint":"eslint ."}}"#,
        )
        .unwrap();
        let scripts = vec![script(
            "lint",
            "eslint .",
            ScriptKind::Other,
            ScriptSource::Package,
        )];
        assert!(
            default_port_allowed(&dir, &scripts, Some("lint"), Some(ScriptSource::Package)),
            "a package Other script keeps its historical default-port behavior"
        );

        let python = vec![script(
            "lint",
            "python lint.py",
            ScriptKind::Other,
            ScriptSource::Python,
        )];
        assert!(
            !default_port_allowed(&dir, &python, Some("lint"), Some(ScriptSource::Python)),
            "a non-package Other script still needs server evidence"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
