//! Log-file layout, size limits, rotation, and cleanup for detached runs.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::config::config_path;
use crate::process::now_ms;

/// Default total log budget per app (live file + one rotation), in megabytes.
pub const DEFAULT_LOG_LIMIT_MB: u32 = 10;
pub const MIN_LOG_LIMIT_MB: u32 = 2;
pub const MAX_LOG_LIMIT_MB: u32 = 100;

/// Keep at most this many finished-run logs per app (part + script).
pub const FINISHED_LOGS_PER_APP: usize = 8;
/// Drop finished-run logs older than this.
pub const FINISHED_LOG_MAX_AGE: Duration = Duration::from_secs(3 * 24 * 60 * 60);

const MB: u64 = 1024 * 1024;
const BASE_GLOBAL_CAP: u64 = 200 * MB;

pub fn clamp_log_limit_mb(value: u32) -> u32 {
    value.clamp(MIN_LOG_LIMIT_MB, MAX_LOG_LIMIT_MB)
}

pub fn per_app_limit_bytes(limit_mb: u32) -> u64 {
    u64::from(clamp_log_limit_mb(limit_mb)) * MB
}

/// Half of the per-app budget goes to the live file; the other half is the rotated copy.
pub fn file_cap_bytes(limit_mb: u32) -> u64 {
    per_app_limit_bytes(limit_mb) / 2
}

pub fn global_cap_bytes(limit_mb: u32) -> u64 {
    BASE_GLOBAL_CAP.max(20 * per_app_limit_bytes(limit_mb))
}

pub fn logs_dir() -> PathBuf {
    config_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("logs")
}

pub fn runs_path() -> PathBuf {
    config_path().with_file_name("runs.json")
}

pub fn log_limit_path() -> PathBuf {
    config_path().with_file_name("log-limit")
}

pub fn ensure_logs_dir() -> io::Result<PathBuf> {
    let dir = logs_dir();
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn run_log_path(run_id: &str) -> PathBuf {
    logs_dir().join(format!("{run_id}.log"))
}

pub fn run_log_rotated_path(run_id: &str) -> PathBuf {
    logs_dir().join(format!("{run_id}.log.1"))
}

pub fn run_system_log_path(run_id: &str) -> PathBuf {
    logs_dir().join(format!("{run_id}.system.log"))
}

pub fn write_log_limit(limit_mb: u32) -> io::Result<()> {
    let path = log_limit_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = file_cap_bytes(limit_mb);
    fs::write(path, format!("{bytes}\n"))
}

pub fn open_append(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    OpenOptions::new().create(true).append(true).open(path)
}

/// Placeholder replacing a redacted secret value in logs.
const REDACTED: &str = "[REDACTED]";

/// Conservative secret redaction for log text, applied at every log
/// write/stream chokepoint (`append_line`, the detached log pump,
/// `RunRecord::push`, history loading, Compose log output, update log).
///
/// Pattern set (deliberately narrow, no regex dependency):
/// - URL userinfo with a password (`scheme://user:pass@host`),
/// - `key=value` / `key: value` pairs whose key (lowercased) contains a
///   sensitive substring (`password`, `passwd`, `pwd`, `secret`, `token`,
///   `apikey`/`api_key`/`api-key`, `access_key`/`accesskey`, `private_key`,
///   `client_secret`, `credential`, `cookie`, `authorization`,
///   `auth_key`/`authkey`, `session_key`/`sessionkey`) — for
///   `Authorization` the whole `Bearer <token>`/`Basic <token>` value,
/// - standalone `Bearer <token>` values,
/// - well-known token shapes (`sk-…`, `ghp_…`/`gho_…`/`github_pat_…`,
///   `AKIA…`, `AIza…`, `xox[bpasr]-…`, JWT `eyJ….….…`).
///
/// Prose mentions without a separator (e.g. `the password is …`) are not
/// covered. Non-secret log text is passed through unchanged.
pub fn redact_secrets(text: &str) -> String {
    let text = redact_url_userinfo(text);
    let text = redact_key_values(&text);
    redact_known_tokens(&text)
}

fn apply_spans(text: &str, mut spans: Vec<(usize, usize)>) -> String {
    if spans.is_empty() {
        return text.to_string();
    }
    spans.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut covered_end = 0;
    for (start, end) in spans {
        if start < covered_end || end <= start {
            continue;
        }
        out.push_str(&text[last..start]);
        out.push_str(REDACTED);
        last = end;
        covered_end = end;
    }
    out.push_str(&text[last..]);
    out
}

fn is_value_end(byte: u8) -> bool {
    byte.is_ascii_whitespace()
        || matches!(
            byte,
            b',' | b';' | b')' | b']' | b'}' | b'"' | b'\'' | b'`' | b'&'
        )
}

fn value_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && !is_value_end(bytes[end]) {
        end += 1;
    }
    end
}

fn redact_url_userinfo(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b':' && bytes[i + 1] == b'/' && bytes[i + 2] == b'/' {
            let start = i + 3;
            let mut end = start;
            while end < bytes.len()
                && !matches!(bytes[end], b'/' | b'?' | b'#' | b'@' | b'"' | b'\'' | b'<' | b'>')
                && !bytes[end].is_ascii_whitespace()
            {
                end += 1;
            }
            if end < bytes.len()
                && bytes[end] == b'@'
                && end > start
                && text[start..end].contains(':')
            {
                spans.push((start, end));
            }
            i = end.max(i + 3);
        } else {
            i += 1;
        }
    }
    apply_spans(text, spans)
}

fn is_sensitive_key(key_lower: &str) -> bool {
    const NEEDLES: &[&str] = &[
        "password",
        "passwd",
        "pwd",
        "secret",
        "token",
        "apikey",
        "api_key",
        "api-key",
        "access_key",
        "accesskey",
        "private_key",
        "privatekey",
        "client_secret",
        "credential",
        "cookie",
        "authorization",
        "auth_key",
        "authkey",
        "session_key",
        "sessionkey",
    ];
    NEEDLES.iter().any(|needle| key_lower.contains(needle))
}

fn redact_key_values(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'=' && bytes[i] != b':' {
            i += 1;
            continue;
        }
        // Key token immediately before the separator (spaces allowed).
        let mut key_end = i;
        while key_end > 0 && matches!(bytes[key_end - 1], b' ' | b'\t') {
            key_end -= 1;
        }
        // Quoted (JSON-style) key: the closing quote (`"` or `'`) sits
        // before the separator, e.g. `"password": ...`. Step over it so
        // the token scan lands on the key itself; the matching opening
        // quote is verified after the scan.
        let mut key_quote: Option<u8> = None;
        if key_end > 0 && matches!(bytes[key_end - 1], b'"' | b'\'') {
            key_quote = Some(bytes[key_end - 1]);
            key_end -= 1;
        }
        let mut key_start = key_end;
        while key_start > 0
            && (bytes[key_start - 1].is_ascii_alphanumeric()
                || matches!(bytes[key_start - 1], b'-' | b'_'))
        {
            key_start -= 1;
        }
        if key_start == key_end {
            i += 1;
            continue;
        }
        if let Some(quote) = key_quote {
            if key_start == 0 || bytes[key_start - 1] != quote {
                i += 1;
                continue;
            }
        }
        let key = text[key_start..key_end].to_ascii_lowercase();
        if !is_sensitive_key(&key) {
            i += 1;
            continue;
        }
        let mut value_start = i + 1;
        while value_start < bytes.len() && matches!(bytes[value_start], b' ' | b'\t') {
            value_start += 1;
        }
        let mut opening_quote: Option<u8> = None;
        if value_start < bytes.len()
            && matches!(bytes[value_start], b'"' | b'\'' | b'`')
        {
            opening_quote = Some(bytes[value_start]);
            value_start += 1;
        }
        if text[value_start..].starts_with(REDACTED) || value_start >= bytes.len() {
            i = value_start.max(i + 1);
            continue;
        }
        let mut end = value_end(bytes, value_start);
        if key.contains("authorization") {
            let first = &text[value_start..end];
            let is_scheme = ["bearer", "basic", "digest", "token", "apikey", "api-key"]
                .iter()
                .any(|scheme| first.eq_ignore_ascii_case(scheme));
            if is_scheme {
                let mut second = end;
                while second < bytes.len() && matches!(bytes[second], b' ' | b'\t') {
                    second += 1;
                }
                let second_end = value_end(bytes, second);
                if second_end > second {
                    end = second_end;
                }
            }
        }
        if let Some(quote) = opening_quote {
            // A quoted value may contain spaces (e.g. a JSON-style
            // `"correct horse battery"`); redact through the matching
            // closing quote for every sensitive key, like the cookie
            // branch below, instead of stopping at the first word.
            end = bytes[value_start..]
                .iter()
                .position(|byte| *byte == quote)
                .map(|pos| value_start + pos)
                .unwrap_or(bytes.len());
        }
        if key.contains("cookie") {
            // A cookie header carries several name=value pairs; redact
            // through the closing quote or to end-of-line, not just the
            // first pair.
            end = match opening_quote {
                Some(quote) => bytes[value_start..]
                    .iter()
                    .position(|byte| *byte == quote)
                    .map(|pos| value_start + pos)
                    .unwrap_or(bytes.len()),
                None => {
                    let mut stop = bytes[value_start..]
                        .iter()
                        .position(|byte| *byte == b'\n')
                        .map(|pos| value_start + pos)
                        .unwrap_or(bytes.len());
                    while stop > value_start && bytes[stop - 1] == b'\r' {
                        stop -= 1;
                    }
                    stop
                }
            };
        }
        if end > value_start {
            spans.push((value_start, end));
            i = end;
        } else {
            i += 1;
        }
    }
    apply_spans(text, spans)
}

fn find_ascii_ci(bytes: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || bytes.len() < needle.len() {
        return None;
    }
    (from..=bytes.len() - needle.len())
        .find(|&start| bytes[start..start + needle.len()].eq_ignore_ascii_case(needle))
}

fn at_token_boundary(bytes: &[u8], start: usize) -> bool {
    start == 0
        || !(bytes[start - 1].is_ascii_alphanumeric()
            || matches!(bytes[start - 1], b'-' | b'_' | b'/'))
}

fn redact_known_tokens(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut spans: Vec<(usize, usize)> = Vec::new();

    // Standalone Bearer tokens.
    let mut from = 0;
    while let Some(at) = find_ascii_ci(bytes, b"bearer", from) {
        from = at + b"bearer".len();
        if !at_token_boundary(bytes, at) {
            continue;
        }
        let mut start = from;
        while start < bytes.len() && matches!(bytes[start], b' ' | b'\t') {
            start += 1;
        }
        let end = value_end(bytes, start);
        if end.saturating_sub(start) >= 8 {
            spans.push((start, end));
        }
    }

    // Well-known token prefixes.
    const PREFIXES: &[&str] = &[
        "github_pat_",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "sk-",
        "AKIA",
        "AIza",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxr-",
    ];
    for prefix in PREFIXES {
        let mut from = 0;
        while let Some(rel) = text[from..].find(prefix) {
            let start = from + rel;
            from = start + prefix.len();
            if !at_token_boundary(bytes, start) {
                continue;
            }
            let mut end = start;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'-' | b'_' | b'.'))
            {
                end += 1;
            }
            let min_len = if *prefix == "AKIA" { 16 } else { prefix.len() + 4 };
            if end.saturating_sub(start) >= min_len {
                spans.push((start, end));
            }
        }
    }

    // JWTs: eyJ...segments separated by dots.
    let mut from = 0;
    while let Some(rel) = text[from..].find("eyJ") {
        let start = from + rel;
        from = start + 3;
        if !at_token_boundary(bytes, start) {
            continue;
        }
        let mut end = start;
        let mut dots = 0;
        while end < bytes.len()
            && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'-' | b'_' | b'.'))
        {
            if bytes[end] == b'.' {
                dots += 1;
            }
            end += 1;
        }
        if dots >= 2 && end.saturating_sub(start) >= 20 {
            spans.push((start, end));
        }
    }

    apply_spans(text, spans)
}

pub fn append_line(path: &Path, line: &str) -> io::Result<()> {
    let redacted = redact_secrets(line);
    let mut file = open_append(path)?;
    file.write_all(redacted.as_bytes())?;
    if !redacted.ends_with('\n') {
        file.write_all(b"\n")?;
    }
    Ok(())
}

pub fn atomic_write(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data)?;
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).map_err(|_| err)?;
    }
    Ok(())
}

/// Rotate `path` to `path.1`, replacing any previous rotation.
pub fn rotate_log(path: &Path) -> io::Result<()> {
    let rotated = rotated_sibling(path);
    if rotated.exists() {
        let _ = fs::remove_file(&rotated);
    }
    if path.exists() {
        fs::rename(path, &rotated)?;
    }
    Ok(())
}

fn rotated_sibling(path: &Path) -> PathBuf {
    let name = path.file_name().and_then(|value| value.to_str()).unwrap_or("log");
    if let Some(parent) = path.parent() {
        parent.join(format!("{name}.1"))
    } else {
        PathBuf::from(format!("{name}.1"))
    }
}

#[derive(Debug, Clone)]
pub struct LogFileInfo {
    pub run_id: String,
    pub len: u64,
    pub modified: Option<SystemTime>,
    pub running: bool,
}

/// All log files that belong to a run id (live, rotation, system).
pub fn collect_log_files(running_ids: &[String]) -> Vec<LogFileInfo> {
    let Ok(entries) = fs::read_dir(logs_dir()) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        let Some(run_id) = run_id_from_log_name(name) else {
            continue;
        };
        let meta = entry.metadata().ok();
        files.push(LogFileInfo {
            running: running_ids.iter().any(|id| id == &run_id),
            run_id,
            len: meta.as_ref().map(|m| m.len()).unwrap_or(0),
            modified: meta.and_then(|m| m.modified().ok()),
        });
    }
    files
}

fn run_id_from_log_name(name: &str) -> Option<String> {
    let stem = name
        .strip_suffix(".system.log")
        .or_else(|| name.strip_suffix(".log.1"))
        .or_else(|| name.strip_suffix(".log"))?;
    if stem.is_empty() {
        return None;
    }
    Some(stem.to_string())
}

#[derive(Debug, Clone)]
pub struct FinishedLog {
    pub run_id: String,
    pub part_key: String,
    pub ended_at_ms: i64,
}

/// Delete logs for finished runs that are too old, exceed the per-app count, or
/// push the directory over the global cap. Never touches logs of a running app.
pub fn cleanup_logs(
    limit_mb: u32,
    running_ids: &[String],
    finished: &[FinishedLog],
) {
    let _ = ensure_logs_dir();
    let now = now_ms();
    let max_age_ms = FINISHED_LOG_MAX_AGE.as_millis() as i64;

    let mut delete_ids: Vec<String> = Vec::new();

    for item in finished {
        if running_ids.iter().any(|id| id == &item.run_id) {
            continue;
        }
        if item.ended_at_ms > 0 && now.saturating_sub(item.ended_at_ms) > max_age_ms {
            delete_ids.push(item.run_id.clone());
        }
    }

    let mut by_app: std::collections::HashMap<String, Vec<&FinishedLog>> =
        std::collections::HashMap::new();
    for item in finished {
        if running_ids.iter().any(|id| id == &item.run_id) {
            continue;
        }
        if delete_ids.iter().any(|id| id == &item.run_id) {
            continue;
        }
        by_app.entry(item.part_key.clone()).or_default().push(item);
    }
    for group in by_app.values_mut() {
        group.sort_by_key(|item| item.ended_at_ms);
        if group.len() > FINISHED_LOGS_PER_APP {
            let extra = group.len() - FINISHED_LOGS_PER_APP;
            for item in group.iter().take(extra) {
                delete_ids.push(item.run_id.clone());
            }
        }
    }

    for id in &delete_ids {
        delete_run_logs(id);
    }

    enforce_global_cap(limit_mb, running_ids, finished);
}

fn enforce_global_cap(limit_mb: u32, running_ids: &[String], finished: &[FinishedLog]) {
    let cap = global_cap_bytes(limit_mb);
    let files = collect_log_files(running_ids);
    let total: u64 = files.iter().map(|f| f.len).sum();
    if total <= cap {
        return;
    }

    let mut finished_ids: Vec<(i64, String)> = finished
        .iter()
        .filter(|item| running_ids.iter().all(|id| id != &item.run_id))
        .map(|item| (item.ended_at_ms, item.run_id.clone()))
        .collect();

    // Also consider finished log files not present in the in-memory list.
    for file in &files {
        if file.running {
            continue;
        }
        if finished_ids.iter().any(|(_, id)| id == &file.run_id) {
            continue;
        }
        let ended = file
            .modified
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        finished_ids.push((ended, file.run_id.clone()));
    }
    finished_ids.sort_by_key(|(ended, _)| *ended);

    let mut remaining = total;
    let mut seen = std::collections::HashSet::new();
    for (_, id) in finished_ids {
        if remaining <= cap {
            break;
        }
        if !seen.insert(id.clone()) {
            continue;
        }
        let size: u64 = files
            .iter()
            .filter(|f| f.run_id == id)
            .map(|f| f.len)
            .sum();
        delete_run_logs(&id);
        remaining = remaining.saturating_sub(size);
    }
}

pub fn delete_run_logs(run_id: &str) {
    for path in [
        run_log_path(run_id),
        run_log_rotated_path(run_id),
        run_system_log_path(run_id),
    ] {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_unquoted_key_values() {
        let cases = [
            ("password=hunter2", "password=[REDACTED]"),
            ("api_key: abc123xyz rest", "api_key: [REDACTED] rest"),
            (
                "Authorization: Bearer abcdefghij",
                "Authorization: [REDACTED]",
            ),
            (
                "connect postgres://user:passw0rd@db.local:5432/app failed",
                "connect postgres://[REDACTED]@db.local:5432/app failed",
            ),
            ("leaked ghp_1234567890abcdef end", "leaked [REDACTED] end"),
        ];
        for (input, expected) in cases {
            assert_eq!(redact_secrets(input), expected, "input: {input}");
        }
    }

    #[test]
    fn redact_quoted_single_word() {
        let cases = [
            (r#"password="hunter2""#, r#"password="[REDACTED]""#),
            ("token='abc123'", "token='[REDACTED]'"),
            (r#"secret: "abc123""#, r#"secret: "[REDACTED]""#),
        ];
        for (input, expected) in cases {
            assert_eq!(redact_secrets(input), expected, "input: {input}");
        }
    }

    #[test]
    fn redact_quoted_multiword_cookie() {
        let cases = [
            (
                "cookie: session=abc123; theme=dark",
                "cookie: [REDACTED]",
            ),
            (
                r#"cookie: "session=abc123; theme=dark""#,
                r#"cookie: "[REDACTED]""#,
            ),
            (
                "cookie: a=1; b=2\nnext line",
                "cookie: [REDACTED]\nnext line",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(redact_secrets(input), expected, "input: {input}");
        }
    }

    #[test]
    fn redact_quoted_multiword_values() {
        // CR S2 shape (plain quoted): the whole quoted value is redacted,
        // not just its first word.
        let cases = [
            (
                "password='correct horse battery'",
                "password='[REDACTED]'",
            ),
            (
                r#"password="correct horse battery" rest"#,
                r#"password="[REDACTED]" rest"#,
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(redact_secrets(input), expected, "input: {input}");
        }
    }

    // CR S2 shape (JSON): a quoted sensitive key is recognized like the
    // unquoted form, so the quote-aware value span redacts the whole
    // multi-word value.
    #[test]
    fn redact_quoted_multiword_json_s2_pending() {
        assert_eq!(
            redact_secrets(r#"{"password": "correct horse battery"}"#),
            r#"{"password": "[REDACTED]"}"#
        );
    }

    #[test]
    fn redact_quoted_json_key_variants() {
        let cases = [
            // Single-quoted JSON-style key.
            (
                r#"{'password': "correct horse battery"}"#,
                r#"{'password': "[REDACTED]"}"#,
            ),
            // Sensitive key with whitespace around the colon.
            (
                r#"{"password" : "correct horse battery"}"#,
                r#"{"password" : "[REDACTED]"}"#,
            ),
            // Quoted non-sensitive key stays untouched.
            (
                r#"{"name": "correct horse battery"}"#,
                r#"{"name": "correct horse battery"}"#,
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(redact_secrets(input), expected, "input: {input}");
        }
    }

    #[test]
    fn redact_leaves_non_secret_lines_unchanged() {
        for input in [
            "server listening on http://127.0.0.1:5177",
            "started app, ready in 12 ms",
            "port = 5177",
            "PORT=5177",
            "",
        ] {
            assert_eq!(redact_secrets(input), input, "input: {input}");
        }
    }
}
