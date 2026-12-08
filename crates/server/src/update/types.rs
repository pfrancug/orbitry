use super::*;

pub const GITHUB_RELEASES: &str = "https://api.github.com/repos/pfrancug/orbitry/releases?per_page=30";

pub const USER_AGENT: &str = concat!("orbitry/", env!("CARGO_PKG_VERSION"));

pub const CHECKSUMS_NAME: &str = "SHA256SUMS.txt";

/// Raw Ed25519 signature over `SHA256SUMS.txt` (see `signing.rs`).
pub const SIGNATURE_NAME: &str = "SHA256SUMS.txt.sig";

pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

pub const API_TIMEOUT: Duration = Duration::from_secs(30);

/// Hard cap for a downloaded update binary streamed to disk. Far above
/// any real release binary, far below a disk-filling abuse.
pub const MAX_UPDATE_BYTES: u64 = 256 * 1024 * 1024;

/// Cap for the (tiny) checksums file.
pub const MAX_CHECKSUMS_BYTES: u64 = 1024 * 1024;

/// Only hosts the update flow legitimately talks to: the GitHub API,
/// github.com (release pages and the initial asset URL), and the
/// objects host GitHub redirects asset downloads to.
pub const ALLOWED_UPDATE_HOSTS: &[&str] = &[
    "api.github.com",
    "github.com",
    "objects.githubusercontent.com",
];

pub fn host_allowlisted(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str()
            .is_some_and(|host| ALLOWED_UPDATE_HOSTS.iter().any(|allowed| host.eq_ignore_ascii_case(allowed)))
}

/// Parse and allowlist-check a download URL before any request is made.
pub fn validate_download_url(raw: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(raw)
        .map_err(|_| "download failed: invalid download URL".to_string())?;
    if !host_allowlisted(&url) {
        return Err("download failed: untrusted download host".into());
    }
    Ok(url)
}

/// Redirects must stay on the allowlist too: a release asset URL may
/// redirect github.com -> objects.githubusercontent.com, nothing else.
pub fn redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() > 10 {
            attempt.error("too many redirects")
        } else if host_allowlisted(attempt.url()) {
            attempt.follow()
        } else {
            attempt.error("redirect to non-allowlisted host")
        }
    })
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionInfo {
    pub current: String,
    pub latest: Option<String>,
    pub update_available: bool,
    pub notes_url: Option<String>,
    pub notes: Option<String>,
    pub checking: bool,
    pub installing: bool,
    pub error: Option<String>,
    pub auto_check: bool,
    pub dev: bool,
    pub phase: UpdatePhase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub rolled_back: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdatePhase {
    #[default]
    Idle,
    Downloading,
    Verifying,
    Installing,
    Restarting,
    Error,
}

impl VersionInfo {
    pub(crate) fn fresh(auto_check: bool) -> Self {
        Self {
            current: current_version_label(),
            latest: None,
            update_available: false,
            notes_url: None,
            notes: None,
            checking: false,
            installing: false,
            error: None,
            auto_check,
            dev: is_dev_build(),
            phase: UpdatePhase::Idle,
            progress: None,
            message: None,
            rolled_back: false,
            checked_at: None,
        }
    }
}

pub fn phase_tooltip(info: &VersionInfo) -> Option<String> {
    if !info.installing && info.phase == UpdatePhase::Idle {
        return None;
    }
    let text = match info.phase {
        UpdatePhase::Downloading => match info.progress {
            Some(pct) => format!("Orbitry · pobieranie {pct}%"),
            None => "Orbitry · pobieranie".into(),
        },
        UpdatePhase::Verifying => "Orbitry · weryfikacja SHA-256".into(),
        UpdatePhase::Installing => "Orbitry · instalacja".into(),
        UpdatePhase::Restarting => "Orbitry · restart".into(),
        UpdatePhase::Error => "Orbitry · aktualizacja nie powiodła się".into(),
        UpdatePhase::Idle if info.installing => "Orbitry · aktualizacja".into(),
        UpdatePhase::Idle => return None,
    };
    Some(text)
}
