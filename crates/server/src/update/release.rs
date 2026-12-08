use super::*;

pub fn stale_exe_path() -> Option<PathBuf> {
    let exe = current_exe().ok()?;
    Some(stale_path_for(&exe))
}

pub fn current_exe() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|err| format!("current exe: {err}"))?;
    Ok(fs::canonicalize(&exe).unwrap_or(exe))
}

pub fn stale_path_for(exe: &Path) -> PathBuf {
    let stem = exe
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("orbitry");
    let ext = exe.extension().and_then(|s| s.to_str());
    match ext {
        Some(ext) => exe.with_file_name(format!("{stem}.old.{ext}")),
        None => exe.with_file_name(format!("{stem}.old")),
    }
}

pub fn platform_asset() -> Option<&'static str> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Some("orbitry-windows-x64.exe")
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("orbitry-macos-aarch64")
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some("orbitry-macos-x64")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("orbitry-linux-x64")
    } else {
        None
    }
}

pub fn normalize_tag(tag: &str) -> String {
    tag.trim().trim_start_matches('v').to_string()
}

pub fn parse_semver(value: &str) -> Option<(u64, u64, u64)> {
    let normalized = normalize_tag(value);
    let core = normalized
        .split_once('-')
        .map(|(core, _)| core)
        .unwrap_or(&normalized);
    let core = core.split_once('+').map(|(core, _)| core).unwrap_or(core);
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_semver(latest), parse_semver(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

pub fn truncate_notes(body: String) -> String {
    const LIMIT: usize = 2000;
    let trimmed = body.trim();
    if trimmed.chars().count() <= LIMIT {
        trimmed.to_string()
    } else {
        let shortened: String = trimmed.chars().take(LIMIT).collect();
        format!("{shortened}…")
    }
}

#[derive(Deserialize)]
pub struct GithubRelease {
    pub(crate) tag_name: String,
    pub(crate) html_url: String,
    pub(crate) body: Option<String>,
    #[serde(default)]
    pub(crate) draft: bool,
    #[serde(default)]
    pub(crate) prerelease: bool,
    pub(crate) assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
pub struct GithubAsset {
    pub(crate) name: String,
    pub(crate) browser_download_url: String,
}

pub async fn fetch_latest() -> Result<GithubRelease, String> {
    let client = api_client(API_TIMEOUT)?;
    let response = client
        .get(GITHUB_RELEASES)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|err| format!("Could not reach GitHub: {err}"))?;
    let status = response.status();
    if status.as_u16() == 404 {
        return Err("not-found".into());
    }
    if !status.is_success() {
        return Err(format!("GitHub returned {status} while checking for updates."));
    }
    let releases: Vec<GithubRelease> = response
        .json()
        .await
        .map_err(|err| format!("Could not read the GitHub release: {err}"))?;
    let wanted = platform_asset();
    let mut usable: Vec<GithubRelease> = releases
        .into_iter()
        .filter(|release| release_is_installable(release, wanted))
        .collect();
    if usable.is_empty() {
        return Err("not-found".into());
    }
    usable.sort_by(|a, b| match (parse_semver(&a.tag_name), parse_semver(&b.tag_name)) {
        (Some(left), Some(right)) => right.cmp(&left),
        _ => b.tag_name.cmp(&a.tag_name),
    });
    Ok(usable.remove(0))
}

pub fn release_is_installable(release: &GithubRelease, asset: Option<&str>) -> bool {
    if release.draft || release.prerelease {
        return false;
    }
    let has_checksums = release
        .assets
        .iter()
        .any(|item| item.name == CHECKSUMS_NAME);
    let has_asset = asset.is_some_and(|name| release.assets.iter().any(|item| item.name == name));
    has_checksums && has_asset
}

pub fn api_client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(timeout)
        .redirect(redirect_policy())
        .build()
        .map_err(|err| format!("http client: {err}"))
}
