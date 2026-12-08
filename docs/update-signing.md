# Update signing

Orbitry updates are verified in two layers:

1. The asset's SHA-256 must match its line in `SHA256SUMS.txt` from the
   same release (always checked).
2. When a signing key is pinned, `SHA256SUMS.txt` itself must carry a
   valid raw Ed25519 signature (`SHA256SUMS.txt.sig` release asset),
   verified against the pinned public key before the checksums are
   trusted.

## Pinned public key resolution

In order:

1. The `ORBITRY_UPDATE_PUBKEY_HEX` environment variable (64 hex chars,
   the raw 32-byte Ed25519 public key).
2. The embedded default in `plugins/update-pubkey.hex` at the repo root
   (the single `plugins/` registry area, next to `registry.toml`). The
   file currently contains comments only — no key material.

Behavior by state:

- **Pinned key configured** — fail closed: a release without
  `SHA256SUMS.txt.sig`, an invalid signature, or a malformed pinned key
  means the update is refused (not offered / not installed).
- **No key pinned** — legacy unsigned mode: only the SHA-256 check
  above. This is the behavior of every build until the ceremony below
  is done and a build containing the pin (or the env var) is used.
- **Development builds** (`debug_assertions`) never check for or install
  updates at all, signed or not.

## One-time key ceremony

Do this once, on a trusted machine, and keep the private half offline
afterwards. No key material exists in the repo; never commit the
private key.

1. Generate the keypair (save the private PEM somewhere safe, e.g. an
   encrypted backup; you will need it only via CI):

   ```sh
   openssl genpkey -algorithm ED25519 -out orbitry-update-signing.pem
   ```

2. Put the private half in CI: copy the full PEM text into the GitHub
   Actions secret `ORBITRY_UPDATE_SIGNING_KEY_PEM`
   (repo Settings → Secrets and variables → Actions → New repository
   secret).
3. Extract the raw public key as hex (the last 32 bytes of the DER
   encoding):

   ```sh
   openssl pkey -in orbitry-update-signing.pem -pubout -outform DER \
     | tail -c 32 | xxd -p -c 256
   ```

4. Pin the public half: put the 64 hex chars on their own line in
   `plugins/update-pubkey.hex` (public material — safe to commit) and
   commit that change. Delete the local private PEM if you do not keep
   an offline backup.

Order matters: pin first, then tag. The first signed release must be
built from a tree that already contains the pinned public key, so its
own installer verifies it. Builds from before the pin keep the legacy
unsigned behavior until they update to a pinned build; on a machine
that already runs Orbitry, the env var above pins a key immediately,
with no reinstall.

## Release flow

The Release workflow's publish job runs
`scripts/sign-checksums.py dist/SHA256SUMS.txt`, which signs with the
secret key via OpenSSL, self-verifies the signature, and uploads
`SHA256SUMS.txt.sig` with the release. Without the secret it prints a
notice and the release publishes unsigned (legacy mode) — so existing
releases keep working before the ceremony.

## Rotation

A new keypair means new pins: publish a build carrying the new public
key first (clients pinned to the old key will refuse updates signed
with the new one), then switch the CI secret. There is no shortcut —
that refusal is the point of pinning.
