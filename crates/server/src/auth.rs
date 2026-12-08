//! LAN session auth for non-loopback clients.

use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use argon2::password_hash::{
    rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
};
use argon2::Argon2;
use axum::http::header::COOKIE;
use axum::http::{HeaderMap, HeaderValue};
use orbitry_core::{now_ms, CoreError};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const SESSION_COOKIE: &str = "orbitry_session";
// 7 days: a shorter LAN session lifetime limits how long a leaked session
// token stays usable if it is exposed on the local network.
const SESSION_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const MIN_PASSPHRASE_LEN: usize = 12;
const MAX_FAILURES: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredSession {
    token_hash: String,
    expires_at: i64,
}

/// On-disk shape accepted at load. Current entries carry `token_hash`;
/// pre-hardening entries carry a plaintext `token` instead and are
/// dropped by `load_sessions` (never trusted as sessions). Both fields
/// are optional here so a legacy file parses and can be classified;
/// `expires_at` stays required, so other malformed shapes still fail.
#[derive(Debug, Deserialize)]
#[allow(dead_code)] // `token` is type-checked by Serde but never trusted or used.
struct StoredSessionLoad {
    #[serde(default)]
    token_hash: Option<String>,
    #[serde(default)]
    token: Option<String>,
    expires_at: i64,
}

#[derive(Default)]
struct FailBucket {
    count: u32,
    locked_until: Option<Instant>,
}

pub struct AuthState {
    sessions: Mutex<HashMap<String, i64>>,
    failures: Mutex<HashMap<String, FailBucket>>,
    sessions_path: PathBuf,
    load_error: Mutex<Option<CoreError>>,
}

impl AuthState {
    pub fn new(config_path: &Path) -> Self {
        let sessions_path = config_path.with_file_name("sessions.json");
        let (sessions, load_error) = load_sessions(&sessions_path);
        Self {
            sessions: Mutex::new(sessions),
            failures: Mutex::new(HashMap::new()),
            sessions_path,
            load_error: Mutex::new(load_error),
        }
    }

    /// Present-but-corrupt/unreadable sessions file error from startup, if any.
    /// A missing file is not an error: it loads as no sessions. Cleared by
    /// the first successful sessions save (see `persist_sessions`), so the
    /// server can retire its startup warning without a restart.
    pub fn load_error(&self) -> Option<CoreError> {
        self.load_error
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
    }

    /// Save sessions and, on success, clear any startup load error: the
    /// file on disk now holds valid sessions again.
    fn persist_sessions(&self, sessions: &HashMap<String, i64>) -> Result<(), String> {
        match save_sessions(&self.sessions_path, sessions) {
            Ok(()) => {
                if let Ok(mut slot) = self.load_error.lock() {
                    *slot = None;
                }
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    pub fn invalidate_all(&self) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.clear();
        }
        if let Err(err) = self.persist_sessions(&HashMap::new()) {
            eprintln!("orbitry: sessions: saving cleared sessions failed: {err}");
        }
    }

    pub fn create_session(&self) -> Result<String, String> {
        let token = random_token();
        let expires_at = now_ms() + SESSION_TTL_MS;
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| "session lock failed".to_string())?;
        sessions.retain(|_, exp| *exp > now_ms());
        sessions.insert(hash_session_token(&token), expires_at);
        self.persist_sessions(&sessions)?;
        Ok(token)
    }

    pub fn revoke_session(&self, token: &str) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.remove(&hash_session_token(token));
            if let Err(err) = self.persist_sessions(&sessions) {
                eprintln!("orbitry: sessions: saving sessions failed: {err}");
            }
        }
    }

    pub fn session_valid(&self, token: &str) -> bool {
        let Ok(mut sessions) = self.sessions.lock() else {
            return false;
        };
        let now = now_ms();
        sessions.retain(|_, exp| *exp > now);
        let token_hash = hash_session_token(token);
        match sessions.get(&token_hash) {
            Some(exp) if *exp > now => true,
            Some(_) => {
                sessions.remove(&token_hash);
                if let Err(err) = self.persist_sessions(&sessions) {
                    eprintln!("orbitry: sessions: saving sessions failed: {err}");
                }
                false
            }
            None => false,
        }
    }

    pub fn begin_login_attempt(&self, ip: &str) -> Result<(), String> {
        let mut failures = self
            .failures
            .lock()
            .map_err(|_| "auth lock failed".to_string())?;
        let bucket = failures.entry(ip.to_string()).or_default();
        if let Some(until) = bucket.locked_until {
            if Instant::now() < until {
                let secs = until
                    .saturating_duration_since(Instant::now())
                    .as_secs()
                    .max(1);
                return Err(format!("Too many failed logins. Try again in {secs}s."));
            }
            bucket.locked_until = None;
            bucket.count = 0;
        }
        bucket.count = bucket.count.saturating_add(1);
        if bucket.count >= MAX_FAILURES {
            bucket.locked_until = Some(Instant::now() + LOCKOUT);
            bucket.count = 0;
        }
        Ok(())
    }

    pub fn clear_failures(&self, ip: &str) {
        if let Ok(mut failures) = self.failures.lock() {
            failures.remove(ip);
        }
    }
}

pub fn hash_password(password: &str) -> Result<String, String> {
    let password = password.trim();
    if password.is_empty() {
        return Err("Password cannot be empty.".into());
    }
    if password.chars().count() < MIN_PASSPHRASE_LEN {
        return Err(format!(
            "Password must be at least {MIN_PASSPHRASE_LEN} characters."
        ));
    }
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|err| format!("Could not hash password: {err}"))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    let password = password.trim();
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

pub fn is_loopback(addr: &SocketAddr) -> bool {
    match addr.ip() {
        std::net::IpAddr::V4(ip) => ip.is_loopback(),
        std::net::IpAddr::V6(ip) => ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()),
    }
}

pub fn cookie_value(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let part = part.trim();
        if let Some(value) = part.strip_prefix(SESSION_COOKIE) {
            let value = value.strip_prefix('=').unwrap_or(value).trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

pub fn set_session_cookie(token: &str) -> HeaderValue {
    // No Secure: LAN is plain HTTP. HttpOnly + SameSite=Strict.
    let max_age = SESSION_TTL_MS / 1000;
    let value = format!(
        "{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}"
    );
    HeaderValue::from_str(&value).unwrap_or_else(|_| HeaderValue::from_static("orbitry_session=; Path=/"))
}

pub fn clear_session_cookie() -> HeaderValue {
    HeaderValue::from_static(
        "orbitry_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0",
    )
}

pub fn path_is_public(path: &str) -> bool {
    let path = path.split('?').next().unwrap_or(path);
    matches!(
        path,
        "/api/auth/login" | "/api/auth/status" | "/login" | "/favicon.ico" | "/favicon.svg"
    ) || path.starts_with("/_app/")
        || path.starts_with("/assets/")
        || path.ends_with(".js")
        || path.ends_with(".css")
        || path.ends_with(".woff2")
        || path.ends_with(".svg")
        || path.ends_with(".png")
        || path.ends_with(".ico")
        || path.ends_with(".map")
}

pub fn client_authenticated(auth: &AuthState, headers: &HeaderMap) -> bool {
    cookie_value(headers)
        .map(|token| auth.session_valid(&token))
        .unwrap_or(false)
}

pub fn login_redirect_location(path: &str) -> String {
    let next_q = if path == "/" {
        String::new()
    } else {
        format!("?next={}", urlencoding_minimal(path))
    };
    format!("/login{next_q}")
}

fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hash_session_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Missing file loads as no sessions (first run). A present file that
/// cannot be read or parsed returns the error so the caller can log it
/// and surface a warning instead of silently dropping every session.
/// Legacy pre-hardening entries (no `token_hash`; the old format
/// carried a plaintext `token` instead) are dropped without an error:
/// they are never trusted as hashed sessions, so the user simply
/// signs in again; the next save rewrites the file in the current
/// hashed format. Any other malformed shape (invalid JSON, wrong
/// field types, missing `expires_at`) still returns the error
/// (fail closed).
fn load_sessions(path: &Path) -> (HashMap<String, i64>, Option<CoreError>) {
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return (HashMap::new(), None);
        }
        Err(err) => {
            let core = CoreError::read(path, err);
            eprintln!("orbitry: sessions: {core}");
            return (HashMap::new(), Some(core));
        }
    };
    let items: Vec<StoredSessionLoad> = match serde_json::from_slice(&data) {
        Ok(items) => items,
        Err(err) => {
            let core = CoreError::parse(path, err);
            eprintln!("orbitry: sessions: {core}");
            return (HashMap::new(), Some(core));
        }
    };
    let now = now_ms();
    let mut sessions: HashMap<String, i64> = HashMap::new();
    let mut legacy_dropped = 0usize;
    for item in items {
        match item.token_hash {
            Some(token_hash) if !token_hash.is_empty() => {
                if item.expires_at > now {
                    sessions.insert(token_hash, item.expires_at);
                }
            }
            // Empty hash: dropped silently, as before.
            Some(_) => {}
            // No token_hash: legacy plaintext-token entry (or a
            // credential-less one). Dropped, not corruption; the
            // plaintext `token`, if present, is never trusted.
            None => {
                legacy_dropped += 1;
            }
        }
    }
    if legacy_dropped > 0 {
        eprintln!(
            "orbitry: sessions: dropped {legacy_dropped} legacy session(s) without token_hash; sign-in again required"
        );
    }
    (sessions, None)
}

fn save_sessions(path: &Path, sessions: &HashMap<String, i64>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("create {}: {err}", parent.display()))?;
    }
    let items: Vec<StoredSession> = sessions
        .iter()
        .map(|(token_hash, expires_at)| StoredSession {
            token_hash: token_hash.clone(),
            expires_at: *expires_at,
        })
        .collect();
    let json = serde_json::to_string_pretty(&items).map_err(|err| err.to_string())?;
    // Atomic replace (same tmp+rename pattern as the scan cache): a
    // crash mid-write leaves the previous sessions file intact instead
    // of a truncated one.
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json + "\n").map_err(|err| format!("write {}: {err}", tmp.display()))?;
    if path.exists() {
        if let Err(err) = fs::remove_file(path) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("replace {}: {err}", path.display()));
        }
    }
    fs::rename(&tmp, path).map_err(|err| {
        let _ = fs::remove_file(&tmp);
        format!("rename {}: {err}", path.display())
    })
}

fn urlencoding_minimal(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginBody {
    pub password: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub authenticated: bool,
    pub loopback: bool,
    pub lan_required: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_config(tag: &str) -> (PathBuf, PathBuf) {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "orbitry-auth-{tag}-{}-{nanos}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        (dir.clone(), dir.join("config.json"))
    }

    #[test]
    fn session_issue_validate_revoke_and_persistence() {
        let (dir, config) = temp_config("lifecycle");
        let auth = AuthState::new(&config);
        assert!(auth.load_error().is_none());

        let token = auth.create_session().unwrap();
        assert_eq!(token.len(), 64);
        assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert!(auth.session_valid(&token));
        assert!(!auth.session_valid("not-the-token"));
        assert!(!auth.session_valid(""));

        // Only the token hash is persisted, never the raw token.
        let on_disk = fs::read_to_string(dir.join("sessions.json")).unwrap();
        assert!(!on_disk.contains(&token));
        assert!(on_disk.contains(&hash_session_token(&token)));

        let reloaded = AuthState::new(&config);
        assert!(reloaded.session_valid(&token), "session survives reload");

        reloaded.revoke_session(&token);
        assert!(!reloaded.session_valid(&token));

        let token2 = reloaded.create_session().unwrap();
        assert!(reloaded.session_valid(&token2));
        reloaded.invalidate_all();
        assert!(!reloaded.session_valid(&token2));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn expired_sessions_dropped_on_load_and_validate() {
        let (dir, config) = temp_config("expiry");
        let items = vec![
            StoredSession {
                token_hash: hash_session_token("expired-token"),
                expires_at: now_ms() - 1_000,
            },
            StoredSession {
                token_hash: hash_session_token("live-token"),
                expires_at: now_ms() + 60_000,
            },
        ];
        fs::write(
            dir.join("sessions.json"),
            serde_json::to_string(&items).unwrap(),
        )
        .unwrap();

        let auth = AuthState::new(&config);
        assert!(!auth.session_valid("expired-token"), "dropped at load");
        assert!(auth.session_valid("live-token"));

        // A session that expires after load is pruned by session_valid.
        let token = auth.create_session().unwrap();
        let hash = hash_session_token(&token);
        auth.sessions.lock().unwrap().insert(hash.clone(), now_ms() - 1);
        assert!(!auth.session_valid(&token));
        assert!(!auth.sessions.lock().unwrap().contains_key(&hash));
        assert!(auth.session_valid("live-token"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn passphrase_minimum_and_verify() {
        assert!(hash_password("").unwrap_err().contains("empty"));
        assert!(hash_password("   ").unwrap_err().contains("empty"));
        assert!(hash_password("short").unwrap_err().contains("at least 12"));
        assert!(hash_password("12345678901").unwrap_err().contains("at least 12"));
        // Length is counted in chars, not bytes: 11 multi-byte chars fail.
        assert!(hash_password(&"ę".repeat(11)).unwrap_err().contains("at least 12"));

        let hash = hash_password("123456789012").unwrap();
        assert!(verify_password("123456789012", &hash));
        assert!(verify_password("  123456789012  ", &hash));
        assert!(!verify_password("123456789013", &hash));
        assert!(!verify_password("123456789012", "not-a-hash"));
    }

    #[test]
    fn rate_limit_lockout_and_clear() {
        let (dir, config) = temp_config("ratelimit");
        let auth = AuthState::new(&config);
        let ip = "203.0.113.9";
        for _ in 0..MAX_FAILURES {
            auth.begin_login_attempt(ip).unwrap();
        }
        let err = auth.begin_login_attempt(ip).unwrap_err();
        assert!(err.contains("Too many failed logins"), "{err}");
        assert!(err.contains("Try again in"), "{err}");

        // Lockout is per-IP.
        auth.begin_login_attempt("198.51.100.7").unwrap();

        auth.clear_failures(ip);
        auth.begin_login_attempt(ip).unwrap();
        let failures = auth.failures.lock().unwrap();
        assert_eq!(failures.get(ip).map(|bucket| bucket.count), Some(1));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rate_limit_lockout_expiry_resets_count() {
        let (dir, config) = temp_config("lockout-expiry");
        let auth = AuthState::new(&config);
        let ip = "203.0.113.10";
        for _ in 0..MAX_FAILURES {
            auth.begin_login_attempt(ip).unwrap();
        }
        // Simulate LOCKOUT having elapsed (no waiting): a stale lock
        // resets the counter before the new attempt is counted.
        {
            let mut failures = auth.failures.lock().unwrap();
            let bucket = failures.get_mut(ip).unwrap();
            bucket.locked_until = Some(Instant::now() - Duration::from_secs(1));
            bucket.count = 4;
        }
        auth.begin_login_attempt(ip).unwrap();
        let failures = auth.failures.lock().unwrap();
        let bucket = failures.get(ip).unwrap();
        assert_eq!(bucket.count, 1);
        assert!(bucket.locked_until.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_sessions_without_token_hash_dropped_and_rewritten_hashed() {
        let (dir, config) = temp_config("legacy");
        let legacy_token = "legacy-plaintext-token";
        let expires_at = now_ms() + 60_000;
        // Pre-hardening fixture (before 75cfcc3): plaintext `token`, no
        // `token_hash`. Mixed with one current-format entry to prove the
        // rest of the file still loads normally.
        let fixture = format!(
            r#"[
                {{"token": "{legacy_token}", "expires_at": {expires_at}}},
                {{"token_hash": "{}", "expires_at": {expires_at}}}
            ]"#,
            hash_session_token("live-token")
        );
        fs::write(dir.join("sessions.json"), fixture).unwrap();

        let auth = AuthState::new(&config);
        assert!(
            auth.load_error().is_none(),
            "legacy shape must not surface as corruption: {:?}",
            auth.load_error()
        );
        assert!(
            !auth.session_valid(legacy_token),
            "legacy plaintext session dropped"
        );
        assert!(
            auth.session_valid("live-token"),
            "current-format entry still loads"
        );

        // Next save rewrites the file in the current hashed format.
        let token = auth.create_session().unwrap();
        let on_disk = fs::read_to_string(dir.join("sessions.json")).unwrap();
        assert!(
            !on_disk.contains(legacy_token),
            "legacy plaintext token must not survive rewrite: {on_disk}"
        );
        assert!(
            !on_disk.contains("\"token\":"),
            "no plaintext token field after rewrite: {on_disk}"
        );
        let rewritten: Vec<StoredSession> =
            serde_json::from_str(&on_disk).expect("rewritten file parses as current format");
        assert!(rewritten.iter().all(|item| !item.token_hash.is_empty()));
        assert!(rewritten
            .iter()
            .any(|item| item.token_hash == hash_session_token(&token)));
        assert!(rewritten
            .iter()
            .any(|item| item.token_hash == hash_session_token("live-token")));

        let reloaded = AuthState::new(&config);
        assert!(reloaded.load_error().is_none());
        assert!(reloaded.session_valid(&token));
        assert!(reloaded.session_valid("live-token"));
        assert!(!reloaded.session_valid(legacy_token));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_sessions_still_surface_load_error() {
        for (tag, contents) in [
            ("malformed-json", "{not json"),
            (
                "malformed-type",
                r#"[{"token_hash": 123, "expires_at": 9999999999999}]"#,
            ),
            (
                "malformed-legacy-type",
                r#"[{"token": 123, "expires_at": 9999999999999}]"#,
            ),
        ] {
            let (dir, config) = temp_config(tag);
            fs::write(dir.join("sessions.json"), contents).unwrap();
            let auth = AuthState::new(&config);
            assert!(
                auth.load_error().is_some(),
                "{tag}: genuinely malformed file must surface load_error"
            );
            assert!(!auth.session_valid("anything"));
            let _ = fs::remove_dir_all(&dir);
        }
    }
}
