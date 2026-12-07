//! Shared Compose/YAML line helpers for `docker` and `databases`.
//!
//! Extracted verbatim from the two parsers that previously carried their
//! own copies (`looks_like_service_key`/`service_key`/`is_compose_field`
//! in docker.rs, `looks_like_yaml_key`/`yaml_key`/`is_known_compose_field`
//! in databases.rs); behavior is unchanged.

/// Indent width of a YAML line (leading spaces/tabs count as one each).
pub(crate) fn line_indent(raw: &str) -> usize {
    raw.chars().take_while(|ch| *ch == ' ' || *ch == '\t').count()
}

/// True when a trimmed line starts with a plausible YAML mapping key.
pub(crate) fn looks_like_yaml_key(trimmed: &str) -> bool {
    let Some(key) = trimmed.split(':').next() else {
        return false;
    };
    !key.is_empty() && !key.starts_with('-') && !key.contains(' ') && !key.contains('{')
}

/// Known Compose service fields (not service names) under `services:`.
pub(crate) fn is_known_compose_field(trimmed: &str) -> bool {
    const FIELDS: &[&str] = &[
        "image:", "build:", "command:", "ports:", "environment:", "env_file:", "volumes:",
        "depends_on:", "restart:", "networks:", "network_mode:", "container_name:", "profiles:",
        "healthcheck:", "labels:", "expose:", "stdin_open:", "tty:", "user:", "working_dir:",
        "entrypoint:", "extra_hosts:", "cap_add:", "cap_drop:", "devices:", "deploy:", "logging:",
        "secrets:", "configs:", "extends:", "pid:", "privileged:", "pull_policy:", "scale:",
        "init:", "read_only:", "platform:", "runtime:", "sysctls:", "shm_size:", "hostname:",
    ];
    let lower = trimmed.to_ascii_lowercase();
    FIELDS.iter().any(|field| lower.starts_with(field))
}

/// The mapping key of a trimmed `key: ...` line, anchors/aliases rejected.
pub(crate) fn yaml_key(trimmed: &str) -> Option<String> {
    let key = trimmed.split(':').next()?.trim();
    if key.is_empty() || key.starts_with('&') || key.starts_with('*') {
        return None;
    }
    Some(key.to_string())
}
