use super::*;

pub const PLUGIN_JS: &str = include_str!("../../../../../plugins/config-bridge/index.mjs");

pub const PLUGIN_PKG: &str = include_str!("../../../../../plugins/config-bridge/package.json");

/// Pinned SHA-256 of the embedded plugin script (LF-normalized, see
/// `sha256_hex`). Any change to `plugins/config-bridge/index.mjs` must
/// update this digest or the bridge refuses to run.
pub const EXPECTED_PLUGIN_SHA256: &str =
    "bfd719594bef790bb70417ce3f04bed5b1ba1026a4167d2885c460b9ed4c8b4d";

pub const HASH_MISMATCH_ERROR: &str =
    "embedded config-bridge plugin hash mismatch; refusing to run unverified code";

/// Environment passed to bridge child processes after `env_clear`. Only
/// variables the Node plugin protocol actually needs: locating tools the
/// evaluated config may spawn (PATH), Windows loader roots, temp dirs for
/// config loaders (esbuild and friends), the mode Vite configs commonly
/// read, and our own marker. Everything else (tokens, passwords, host
/// secrets) is deliberately not forwarded.
pub const BRIDGE_ENV_ALLOWLIST: &[&str] = &[
    "PATH",
    "SystemRoot",
    "windir",
    "TEMP",
    "TMP",
    "TMPDIR",
    "NODE_ENV",
    "ORBITRY_CONFIG_BRIDGE",
];

pub const TIMEOUT: Duration = Duration::from_secs(8);

pub const CONCURRENCY: usize = 4;

pub const MAX_WALK_DEPTH: usize = 6;

pub const CONFIG_FILES: &[&str] = &[
    "vite.config.ts",
    "vite.config.mts",
    "vite.config.js",
    "vite.config.mjs",
    "vite.config.cjs",
    "next.config.ts",
    "next.config.mts",
    "next.config.js",
    "next.config.mjs",
    "next.config.cjs",
    "astro.config.ts",
    "astro.config.mjs",
    "astro.config.js",
];

pub static CURRENT: Mutex<Option<Arc<Session>>> = Mutex::new(None);

pub fn sha256_hex(bytes: &[u8]) -> String {
    // LF-normalize so the digest is stable across checkout line endings.
    let mut normalized = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' => {
                normalized.push(b'\n');
                if bytes.get(index + 1) == Some(&b'\n') {
                    index += 1;
                }
            }
            byte => normalized.push(byte),
        }
        index += 1;
    }
    let mut hasher = Sha256::new();
    hasher.update(&normalized);
    hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn embedded_verified() -> bool {
    sha256_hex(PLUGIN_JS.as_bytes()) == EXPECTED_PLUGIN_SHA256
}

pub fn file_verified(path: &Path) -> bool {
    fs::read(path).is_ok_and(|bytes| sha256_hex(&bytes) == EXPECTED_PLUGIN_SHA256)
}

/// The only plugin path the bridge may execute: the materialized embedded
/// copy (or the canonical exe-adjacent `plugins/` copy), and only when its
/// hash matches the pinned digest.
pub fn verified_plugin() -> Option<PathBuf> {
    if !embedded_verified() {
        return None;
    }
    ensure_plugin().ok().or_else(locate_plugin)
}

pub fn unverified_plugin_error() -> Option<String> {
    for candidate in plugin_candidates() {
        if candidate.is_file() && !file_verified(&candidate) {
            return Some(format!(
                "config-bridge plugin at {} failed SHA-256 verification; \
                 refusing to run unverified code",
                candidate.display()
            ));
        }
    }
    None
}

pub fn ensure_plugin() -> CoreResult<PathBuf> {
    if !embedded_verified() {
        eprintln!("orbitry: config-bridge: {HASH_MISMATCH_ERROR}");
        return Err(CoreError::message(HASH_MISMATCH_ERROR));
    }
    let dir = plugin_dir();
    fs::create_dir_all(&dir)
        .map_err(|err| CoreError::io("could not create", dir.clone(), err))?;
    let script = dir.join("index.mjs");
    let pkg = dir.join("package.json");
    write_if_changed(&script, PLUGIN_JS)?;
    if let Err(err) = write_if_changed(&pkg, PLUGIN_PKG) {
        eprintln!("orbitry: config-bridge: {err}");
    }
    if !file_verified(&script) {
        let err = "config-bridge plugin failed SHA-256 verification after write; \
                   refusing to run unverified code";
        eprintln!("orbitry: config-bridge: {err}");
        return Err(CoreError::message(err));
    }
    Ok(script)
}

pub fn write_if_changed(path: &Path, contents: &str) -> CoreResult<()> {
    let existing = fs::read_to_string(path).ok();
    if existing.as_deref() == Some(contents) {
        return Ok(());
    }
    fs::write(path, contents).map_err(|err| CoreError::io("write", path.to_path_buf(), err))
}

/// Canonical plugin locations only: the materialized copy under the config
/// directory's `plugins/` folder and the `plugins/` folder directly beside
/// the executable. No ancestor-directory or cwd search, and a candidate is
/// returned only when its hash matches the pinned digest.
pub fn plugin_candidates() -> Vec<PathBuf> {
    let mut candidates = vec![plugin_dir().join("index.mjs")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("plugins/config-bridge/index.mjs"));
        }
    }
    candidates
}

pub fn locate_plugin() -> Option<PathBuf> {
    if !embedded_verified() {
        return None;
    }
    plugin_candidates()
        .into_iter()
        .find(|path| path.is_file() && file_verified(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_hex_vectors_and_lf_normalization() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // CRLF and lone CR normalize to LF before hashing.
        assert_eq!(sha256_hex(b"a\r\nb"), sha256_hex(b"a\nb"));
        assert_eq!(sha256_hex(b"a\rb"), sha256_hex(b"a\nb"));
        assert_ne!(sha256_hex(b"a\nb"), sha256_hex(b"a\nc"));
    }

    #[test]
    fn embedded_plugin_hash_and_env_allowlist() {
        assert!(embedded_verified(), "pinned digest must match embedded plugin");
        assert_eq!(EXPECTED_PLUGIN_SHA256.len(), 64);

        let dir = std::env::temp_dir().join(format!(
            "orbitry-bridge-hash-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        let good = dir.join("index.mjs");
        fs::write(&good, PLUGIN_JS.as_bytes()).expect("write plugin copy");
        assert!(file_verified(&good));

        let tampered = dir.join("tampered.mjs");
        fs::write(&tampered, format!("{PLUGIN_JS}\n// tampered\n")).expect("write tampered copy");
        assert!(!file_verified(&tampered));
        assert!(!file_verified(&dir.join("missing.mjs")));
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(BRIDGE_ENV_ALLOWLIST.len(), 8);
        for key in [
            "PATH",
            "SystemRoot",
            "windir",
            "TEMP",
            "TMP",
            "TMPDIR",
            "NODE_ENV",
            "ORBITRY_CONFIG_BRIDGE",
        ] {
            assert!(BRIDGE_ENV_ALLOWLIST.contains(&key), "missing {key}");
        }
        for secret in ["AWS_SECRET_ACCESS_KEY", "GITHUB_TOKEN", "DATABASE_URL"] {
            assert!(!BRIDGE_ENV_ALLOWLIST.contains(&secret), "leaked {secret}");
        }
    }
}
