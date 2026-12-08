//! Pinned-key signature verification for downloaded updates.
//!
//! The release signs `SHA256SUMS.txt` (the same file whose per-asset
//! SHA-256 the updater already checks) with an Ed25519 key; the raw
//! 64-byte signature ships as the `SHA256SUMS.txt.sig` release asset.
//! Verifying the checksums file before trusting it ties the downloaded
//! binary to the signing key, not just to whatever the release contains.
//!
//! Pinned public key resolution, in order:
//! 1. `ORBITRY_UPDATE_PUBKEY_HEX` environment variable (64 hex chars).
//! 2. The embedded default in `plugins/update-pubkey.hex` at the repo
//!    root (inside the single `plugins/` registry area, next to
//!    `registry.toml`). This placeholder file ships WITHOUT key material;
//!    the one-time key ceremony (docs/update-signing.md) puts only the
//!    public half there.
//!
//! Fail-closed rules:
//! - A pinned key is configured but the release has no signature, or the
//!   signature does not verify: the update is refused.
//! - A configured key value that is not 32-byte hex: refused (invalid
//!   pinning is a misconfiguration, never silently ignored).
//! - NO pinned key configured (env unset/empty and the embedded file has
//!   no key line): legacy unsigned behavior — the SHA-256 checksums from
//!   the same release are the only integrity check. Development builds
//!   never check or install updates at all (`is_dev_build`); see
//!   docs/update-signing.md.

/// Environment variable overriding the embedded pinned public key.
pub const UPDATE_PUBKEY_ENV: &str = "ORBITRY_UPDATE_PUBKEY_HEX";

/// Embedded default pinned key (`plugins/update-pubkey.hex`).
const EMBEDDED_PUBKEY_HEX: &str = include_str!("../../../../plugins/update-pubkey.hex");

/// Resolve the pinned Ed25519 public key.
///
/// `Ok(None)` = signing is not configured (legacy unsigned mode).
/// `Err(_)` = a key was configured but is invalid — callers must fail
/// closed and refuse the update.
pub fn pinned_update_pubkey() -> Result<Option<[u8; 32]>, String> {
    if let Ok(value) = std::env::var(UPDATE_PUBKEY_ENV) {
        let value = value.trim();
        if !value.is_empty() {
            return decode_pubkey_hex(value).map(Some);
        }
    }
    embedded_pubkey_hex()
        .map(|hex| decode_pubkey_hex(&hex))
        .transpose()
}

/// First non-comment, non-blank token of the embedded key file, if any.
fn embedded_pubkey_hex() -> Option<String> {
    for line in EMBEDDED_PUBKEY_HEX.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        return Some(line.split_whitespace().next()?.to_string());
    }
    None
}

fn decode_pubkey_hex(hex: &str) -> Result<[u8; 32], String> {
    let bytes = decode_hex(hex.trim())
        .ok_or_else(|| "pinned update public key is not valid hex".to_string())?;
    bytes
        .try_into()
        .map_err(|_| "pinned update public key must be 32 bytes (64 hex chars)".to_string())
        .map(|arr: [u8; 32]| arr)
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let bytes = hex.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let hi = hex_value(bytes[index])?;
        let lo = hex_value(bytes[index + 1])?;
        out.push((hi << 4) | lo);
        index += 2;
    }
    Some(out)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Verify a raw Ed25519 signature over the exact checksums-file bytes.
pub fn verify_checksums_signature(
    pubkey: &[u8; 32],
    checksums: &[u8],
    signature: &[u8],
) -> Result<(), String> {
    if signature.len() != 64 {
        return Err(
            "The update signature has an unexpected length. The update was not installed.".into(),
        );
    }
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, pubkey)
        .verify(checksums, signature)
        .map_err(|_| {
            "The update signature did not verify against the pinned key. \
             The update was not installed."
                .to_string()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_pubkey_hex_valid() {
        let expected: [u8; 32] = std::array::from_fn(|index| index as u8);
        let hex = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        assert_eq!(decode_pubkey_hex(hex).unwrap(), expected);
        assert_eq!(decode_pubkey_hex(&hex.to_uppercase()).unwrap(), expected);
        assert_eq!(decode_pubkey_hex(&format!("  {hex}\n")).unwrap(), expected);
    }

    #[test]
    fn decode_pubkey_hex_rejects_bad_shapes() {
        // Odd length and non-hex are "not valid hex"; wrong byte counts
        // (including empty) are the 32-byte error.
        for (input, fragment) in [
            ("0".repeat(63), "not valid hex"),
            (format!("zz{}", "00".repeat(31)), "not valid hex"),
            ("00".repeat(31), "32 bytes"),
            ("00".repeat(33), "32 bytes"),
            (String::new(), "32 bytes"),
        ] {
            let err = decode_pubkey_hex(&input).unwrap_err();
            assert!(err.contains(fragment), "input {input:?}: {err}");
        }
    }

    fn generated_keypair(rng: &ring::rand::SystemRandom) -> ring::signature::Ed25519KeyPair {
        let pkcs8 = ring::signature::Ed25519KeyPair::generate_pkcs8(rng)
            .expect("generate test keypair pkcs8");
        ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("load generated keypair")
    }

    fn pubkey_bytes(pair: &ring::signature::Ed25519KeyPair) -> [u8; 32] {
        use ring::signature::KeyPair;
        pair.public_key()
            .as_ref()
            .try_into()
            .expect("32-byte public key")
    }

    #[test]
    fn verify_checksums_signature_valid_and_tampered() {
        // Keypair generated in-test via ring; no fixture key material.
        let rng = ring::rand::SystemRandom::new();
        let pair = generated_keypair(&rng);
        let pubkey = pubkey_bytes(&pair);
        let checksums = b"e3b0c442  orbitry.exe\n";
        let signature = pair.sign(checksums);

        assert!(verify_checksums_signature(&pubkey, checksums, signature.as_ref()).is_ok());

        let tampered = b"e3b0c442  evil.exe\n";
        let err = verify_checksums_signature(&pubkey, tampered, signature.as_ref()).unwrap_err();
        assert!(err.contains("did not verify"), "{err}");

        let mut flipped = signature.as_ref().to_vec();
        flipped[0] ^= 0xff;
        let err = verify_checksums_signature(&pubkey, checksums, &flipped).unwrap_err();
        assert!(err.contains("did not verify"), "{err}");

        let err = verify_checksums_signature(&pubkey, checksums, &signature.as_ref()[..63])
            .unwrap_err();
        assert!(err.contains("unexpected length"), "{err}");

        let other = generated_keypair(&rng);
        let other_pubkey = pubkey_bytes(&other);
        assert!(verify_checksums_signature(&other_pubkey, checksums, signature.as_ref()).is_err());
    }
}
