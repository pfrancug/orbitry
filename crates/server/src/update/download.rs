use super::*;

pub async fn download_and_replace(
    service: &UpdateService,
    asset_url: &str,
    asset_name: &str,
    checksums_url: &str,
    signature_url: Option<&str>,
    port: u16,
) -> Result<(), String> {
    // Reject non-allowlisted hosts before any download starts.
    validate_download_url(asset_url)?;
    validate_download_url(checksums_url)?;
    if let Some(url) = signature_url {
        validate_download_url(url)?;
    }
    // Fail closed on a misconfigured pin before any download; `Some(key)`
    // means the checksums must carry a valid signature (checked below).
    let pinned = pinned_update_pubkey()?;
    let client = api_client(DOWNLOAD_TIMEOUT)?;
    let exe = current_exe()?;
    let dir = exe.parent().unwrap_or_else(|| Path::new("."));
    let tmp = dir.join(format!("{asset_name}.download"));
    service.set_phase(UpdatePhase::Downloading, Some(0), Some("Pobieranie pakietu…"));
    // Stream to the temp file (never buffered whole in memory), hashing
    // incrementally; the SHA-256 check below is unchanged.
    let actual = download_to_file(&client, asset_url, service, &tmp).await?;
    service.set_phase(UpdatePhase::Verifying, None, Some("Sprawdzanie SHA-256…"));
    // Download the checksums as bytes: when a pinned key is configured the
    // exact bytes are the signed message, so they must be verified before
    // the checksum inside them is trusted.
    let checksums_bytes = match download(&client, checksums_url).await {
        Ok(bytes) => bytes,
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
    };
    if let Some(pubkey) = &pinned {
        let Some(sig_url) = signature_url else {
            let _ = fs::remove_file(&tmp);
            return Err(
                "The release is missing its update signature. The update was not installed."
                    .into(),
            );
        };
        let signature = match download(&client, sig_url).await {
            Ok(bytes) => bytes,
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                return Err(err);
            }
        };
        if let Err(err) = verify_checksums_signature(pubkey, &checksums_bytes, &signature) {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
    }
    let checksums = match String::from_utf8(checksums_bytes) {
        Ok(text) => text,
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            return Err(format!("checksums file is not text: {err}"));
        }
    };
    let expected = match parse_checksum(&checksums, asset_name) {
        Some(hash) => hash,
        None => {
            let _ = fs::remove_file(&tmp);
            return Err(format!("The checksums file does not list {asset_name}."));
        }
    };
    if actual != expected {
        let _ = fs::remove_file(&tmp);
        return Err(
            "The downloaded file did not match its checksum. The update was not installed.".into(),
        );
    }
    log_update(&format!("wrote download to {}", tmp.display()));

    service.set_phase(UpdatePhase::Installing, None, Some("Przygotowanie instalacji…"));
    let stale = stale_path_for(&exe);
    write_pending(&PendingUpdate {
        old_pid: std::process::id(),
        target: exe.to_string_lossy().to_string(),
        source: tmp.to_string_lossy().to_string(),
        stale: stale.to_string_lossy().to_string(),
        port,
    })?;
    spawn_replacement(&tmp, port)?;
    log_update("spawned replacement helper");
    Ok(())
}

/// Stream a response body to `dest`, hashing as it goes. Aborts and
/// removes the partial file as soon as `MAX_UPDATE_BYTES` is exceeded.
pub async fn download_to_file(
    client: &reqwest::Client,
    url: &str,
    service: &UpdateService,
    dest: &Path,
) -> Result<String, String> {
    let url = validate_download_url(url)?;
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|err| format!("download failed: {err}"))?;
    if !response.status().is_success() {
        return Err(format!("download failed: GitHub returned {}", response.status()));
    }
    let total = response.content_length();
    if total.is_some_and(|value| value > MAX_UPDATE_BYTES) {
        return Err("download failed: file exceeds the maximum update size".into());
    }
    let mut file = fs::File::create(dest)
        .map_err(|err| format!("could not write download: {err}"))?;
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    let mut last_pct: u8 = 255;
    let mut outcome: Result<(), String> = Ok(());
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                written = written.saturating_add(chunk.len() as u64);
                if written > MAX_UPDATE_BYTES {
                    outcome = Err("download failed: file exceeds the maximum update size".into());
                    break;
                }
                hasher.update(&chunk);
                if let Err(err) = file.write_all(&chunk) {
                    outcome = Err(format!("could not write download: {err}"));
                    break;
                }
                if let Some(total) = total.filter(|value| *value > 0) {
                    let pct = (written.min(total) * 100 / total) as u8;
                    if pct != last_pct {
                        last_pct = pct;
                        service.set_phase(
                            UpdatePhase::Downloading,
                            Some(pct),
                            Some("Pobieranie pakietu…"),
                        );
                    }
                }
            }
            Ok(None) => break,
            Err(err) => {
                outcome = Err(format!("download failed: {err}"));
                break;
            }
        }
    }
    if let Err(err) = outcome {
        drop(file);
        let _ = fs::remove_file(dest);
        return Err(err);
    }
    if let Err(err) = file.sync_all() {
        drop(file);
        let _ = fs::remove_file(dest);
        return Err(format!("could not write download: {err}"));
    }
    drop(file);
    service.set_phase(UpdatePhase::Downloading, Some(100), Some("Pobieranie zakończone."));
    let digest = hasher.finalize();
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub async fn download(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let url = validate_download_url(url)?;
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|err| format!("download failed: {err}"))?;
    if !response.status().is_success() {
        return Err(format!("download failed: GitHub returned {}", response.status()));
    }
    if response
        .content_length()
        .is_some_and(|value| value > MAX_CHECKSUMS_BYTES)
    {
        return Err("download failed: checksums file exceeds the maximum size".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| format!("download failed: {err}"))?
    {
        if bytes.len() as u64 + chunk.len() as u64 > MAX_CHECKSUMS_BYTES {
            return Err("download failed: checksums file exceeds the maximum size".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub fn parse_checksum(text: &str, asset: &str) -> Option<String> {
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (hash, name) = split_checksum_line(line)?;
        let name = name
            .trim()
            .trim_start_matches('*')
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(name);
        if name == asset {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn split_checksum_line(line: &str) -> Option<(&str, &str)> {
    if let Some((hash, name)) = line.split_once("  ") {
        return Some((hash.trim(), name.trim()));
    }
    if let Some((hash, name)) = line.split_once(" *") {
        return Some((hash.trim(), name.trim()));
    }
    let mut parts = line.split_whitespace();
    Some((parts.next()?, parts.next()?))
}

#[allow(dead_code)]
pub fn replace_exe(exe: &Path, new_file: &Path) -> Result<PathBuf, String> {
    let old = stale_path_for(exe);
    if old.exists() {
        let _ = fs::remove_file(&old);
    }
    fs::rename(exe, &old).map_err(|err| {
        format!(
            "could not move the running app aside ({}): {err}",
            exe.display()
        )
    })?;
    if let Err(err) = fs::copy(new_file, exe) {
        let _ = fs::rename(&old, exe);
        return Err(format!(
            "could not write the new app ({}): {err}",
            exe.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = fs::metadata(exe) {
            let mut perms = metadata.permissions();
            perms.set_mode(0o755);
            let _ = fs::set_permissions(exe, perms);
        }
    }
    Ok(exe.to_path_buf())
}

pub fn spawn_replacement(exe: &Path, port: u16) -> Result<(), String> {
    let mut cmd = Command::new(exe);
    cmd.arg("--replace-wait")
        .arg(std::process::id().to_string())
        .arg("--port")
        .arg(port.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x00000008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x00000200;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn()
        .map_err(|err| format!("could not start the new Orbitry process: {err}"))?;
    Ok(())
}
