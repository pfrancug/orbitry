use super::*;

pub fn framework_label(framework: &str) -> String {
    match framework.to_ascii_lowercase().as_str() {
        "vite" | "vitest" => "Vite".into(),
        "svelte" => "Svelte".into(),
        "sveltekit" => "SvelteKit".into(),
        "next" | "next.js" => "Next.js".into(),
        "nuxt" => "Nuxt".into(),
        "remix" => "Remix".into(),
        "express" => "Express".into(),
        "hono" => "Hono".into(),
        "fastify" => "Fastify".into(),
        "nest" | "nestjs" => "Nest".into(),
        "koa" => "Koa".into(),
        "react" | "cra" => "React".into(),
        "webpack" => "webpack".into(),
        "angular" => "Angular".into(),
        "astro" => "Astro".into(),
        "django" => "Django".into(),
        "flask" => "Flask".into(),
        "fastapi" => "FastAPI".into(),
        "uvicorn" => "Uvicorn".into(),
        "python" => "Python".into(),
        "go" | "gin" => "Go".into(),
        "axum" | "actix" | "rocket" | "warp" | "rust" => "Rust".into(),
        other => {
            let mut label = other.to_string();
            if let Some(first) = label.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            label
        }
    }
}

/// Merge `incoming` into `ports`, keeping the more specific source for a port.
pub fn merge_ports(ports: &mut Vec<PortInfo>, incoming: impl IntoIterator<Item = PortInfo>) {
    for port in incoming {
        if let Some(existing) = ports.iter_mut().find(|item| item.port == port.port) {
            // Decide the name before updating the source. Otherwise a log/process
            // merge would look like a log-to-log rename after the source is raised.
            if should_take_name(existing, &port) {
                existing.name = port.name;
            }
            if port.source.rank() > existing.source.rank() {
                existing.source = port.source;
            }
            for bind in port.binds {
                if !existing.binds.iter().any(|item| item == &bind) {
                    existing.binds.push(bind);
                }
            }
            if port.pid.is_some()
                && (existing.pid.is_none() || port.source.rank() >= existing.source.rank())
            {
                existing.pid = port.pid;
                existing.process = port.process;
            }
            if existing.url.is_none() {
                existing.url = port.url;
            } else if port.url.is_some() && port.source.rank() >= existing.source.rank() {
                existing.url = port.url;
            }
            if port.health_url.is_some() {
                existing.health_url = port.health_url;
            }
            existing.ignored = existing.ignored || port.ignored;
        } else {
            ports.push(port);
        }
    }
    ports.sort_by_key(|item| item.port);
}

/// Config, env, flags, the config-bridge, and framework defaults are the source
/// of truth for a port's name. Logs and live process inspection only confirm
/// that the port is listening and must not overwrite a config-derived name.
pub fn is_config_derived_source(source: PortSource) -> bool {
    matches!(
        source,
        PortSource::Default
            | PortSource::Config
            | PortSource::Env
            | PortSource::Flag
            | PortSource::Bridge
    )
}

pub fn name_priority(source: PortSource) -> u8 {
    match source {
        PortSource::Config | PortSource::Bridge => 5,
        PortSource::Env | PortSource::Flag => 4,
        PortSource::Default => 3,
        PortSource::Process => 2,
        PortSource::Log => 1,
    }
}

pub fn should_take_name(existing: &PortInfo, incoming: &PortInfo) -> bool {
    let Some(_) = incoming.name.as_ref().map(|name| name.trim()).filter(|name| !name.is_empty()) else {
        return false;
    };
    match existing.name.as_ref().map(|name| name.trim()).filter(|name| !name.is_empty()) {
        None => true,
        Some(_) => {
            let incoming_config = is_config_derived_source(incoming.source);
            let existing_config = is_config_derived_source(existing.source);
            if existing_config && !incoming_config {
                false
            } else if incoming_config && !existing_config {
                true
            } else {
                name_priority(incoming.source) >= name_priority(existing.source)
            }
        }
    }
}

/// Pick a display name for a live port: config-derived names win over log names.
pub fn preferred_port_name<'a, I>(port: u16, existing: Option<&str>, known: I) -> Option<String>
where
    I: IntoIterator<Item = &'a PortInfo>,
{
    let known: Vec<&PortInfo> = known.into_iter().filter(|item| item.port == port).collect();
    let config_name = known
        .iter()
        .find(|item| is_config_derived_source(item.source) && item.name.as_ref().is_some_and(|name| !name.trim().is_empty()))
        .and_then(|item| item.name.clone());
    if let Some(name) = config_name {
        return Some(name);
    }
    if let Some(name) = existing.map(str::trim).filter(|name| !name.is_empty()) {
        return Some(name.to_string());
    }
    known
        .iter()
        .find(|item| item.name.as_ref().is_some_and(|name| !name.trim().is_empty()))
        .and_then(|item| item.name.clone())
}

/// Apply user port overrides from Orbitry config: custom names and health URLs.
/// The `ignore` field is still accepted in config for compatibility, but it is no longer applied.
pub fn apply_port_overrides(ports: &mut Vec<PortInfo>, part_id: &str, overrides: &[PortOverride]) {
    let relevant: Vec<&PortOverride> = overrides
        .iter()
        .filter(|item| item.matches_part(part_id))
        .collect();
    if relevant.is_empty() {
        return;
    }
    for port in ports.iter_mut() {
        let Some(item) = relevant.iter().find(|item| item.port == port.port) else {
            continue;
        };
        if let Some(name) = item.name.as_deref().map(str::trim).filter(|value| !value.is_empty()) {
            port.name = Some(name.to_string());
        }
        if let Some(url) = item
            .health_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            port.health_url = Some(url.to_string());
        }
        let _ = item.ignore;
    }
}

pub fn default_port_for(framework: &str) -> Option<u16> {
    let name = framework.to_ascii_lowercase();
    let port = match name.as_str() {
        "vite" | "svelte" | "sveltekit" | "vitest" => 5173,
        "next" | "next.js" | "nuxt" | "remix" | "express" | "hono" | "fastify" | "nest"
        | "nestjs" | "koa" | "react" | "cra" | "webpack" | "angular" => 3000,
        "astro" => 4321,
        "django" | "flask" | "fastapi" | "uvicorn" | "python" => 8000,
        "go" | "gin" | "axum" | "actix" | "rocket" | "warp" | "rust" => 8080,
        _ => return None,
    };
    Some(port)
}
