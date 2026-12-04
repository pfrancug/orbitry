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
use orbitry_core::now_ms;
use rand::RngCore;
use serde::{Deserialize, Serialize};

pub const SESSION_COOKIE: &str = "orbitry_session";
const SESSION_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;
const MAX_FAILURES: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredSession {
    token: String,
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
}

impl AuthState {
    pub fn new(config_path: &Path) -> Self {
        let sessions_path = config_path.with_file_name("sessions.json");
        let sessions = load_sessions(&sessions_path);
        Self {
            sessions: Mutex::new(sessions),
            failures: Mutex::new(HashMap::new()),
            sessions_path,
        }
    }

    pub fn invalidate_all(&self) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.clear();
        }
        let _ = save_sessions(&self.sessions_path, &HashMap::new());
    }

    pub fn create_session(&self) -> Result<String, String> {
        let token = random_token();
        let expires_at = now_ms() + SESSION_TTL_MS;
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| "session lock failed".to_string())?;
        sessions.retain(|_, exp| *exp > now_ms());
        sessions.insert(token.clone(), expires_at);
        save_sessions(&self.sessions_path, &sessions)?;
        Ok(token)
    }

    pub fn revoke_session(&self, token: &str) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.remove(token);
            let _ = save_sessions(&self.sessions_path, &sessions);
        }
    }

    pub fn session_valid(&self, token: &str) -> bool {
        let Ok(mut sessions) = self.sessions.lock() else {
            return false;
        };
        let now = now_ms();
        sessions.retain(|_, exp| *exp > now);
        match sessions.get(token) {
            Some(exp) if *exp > now => true,
            Some(_) => {
                sessions.remove(token);
                let _ = save_sessions(&self.sessions_path, &sessions);
                false
            }
            None => false,
        }
    }

    pub fn check_rate_limit(&self, ip: &str) -> Result<(), String> {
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
        Ok(())
    }

    pub fn record_failure(&self, ip: &str) {
        if let Ok(mut failures) = self.failures.lock() {
            let bucket = failures.entry(ip.to_string()).or_default();
            bucket.count = bucket.count.saturating_add(1);
            if bucket.count >= MAX_FAILURES {
                bucket.locked_until = Some(Instant::now() + LOCKOUT);
                bucket.count = 0;
            }
        }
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
    if password.len() < 4 {
        return Err("Password must be at least 4 characters.".into());
    }
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|err| format!("Could not hash password: {err}"))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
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
        "/api/auth/login"
            | "/api/auth/status"
            | "/login"
            | "/mcp"
            | "/favicon.ico"
            | "/favicon.svg"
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

pub(crate) fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn load_sessions(path: &Path) -> HashMap<String, i64> {
    let Ok(data) = fs::read(path) else {
        return HashMap::new();
    };
    let Ok(items) = serde_json::from_slice::<Vec<StoredSession>>(&data) else {
        return HashMap::new();
    };
    let now = now_ms();
    items
        .into_iter()
        .filter(|item| item.expires_at > now && !item.token.is_empty())
        .map(|item| (item.token, item.expires_at))
        .collect()
}

fn save_sessions(path: &Path, sessions: &HashMap<String, i64>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("create {}: {err}", parent.display()))?;
    }
    let items: Vec<StoredSession> = sessions
        .iter()
        .map(|(token, expires_at)| StoredSession {
            token: token.clone(),
            expires_at: *expires_at,
        })
        .collect();
    let json = serde_json::to_string_pretty(&items).map_err(|err| err.to_string())?;
    fs::write(path, json + "\n").map_err(|err| format!("write {}: {err}", path.display()))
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
