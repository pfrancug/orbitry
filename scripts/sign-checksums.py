#!/usr/bin/env python3
"""Sign a release checksums file with the pinned Ed25519 update key.

Usage (from the Release workflow's publish job):

    python3 scripts/sign-checksums.py dist/SHA256SUMS.txt

Reads the private key from the ``ORBITRY_UPDATE_SIGNING_KEY_PEM``
environment variable: either PEM text (the CI secret) or a path to a
PEM file. Produces ``<checksums>.sig`` (raw 64-byte Ed25519 signature)
next to the input and self-verifies it with the matching public key
before returning — a bad signature fails the release instead of shipping.

When ``plugins/update-pubkey.hex`` contains a pinned key, the public
half derived from the signing secret must match the pin (raw 32-byte
key as hex, last 32 bytes of the DER public key); a mismatch fails the
release before anything is signed or published, so a rotated or wrong
CI secret can never ship a release that pinned clients would refuse.

When the variable is unset/empty and no pinned key is configured, the
script prints a notice and exits 0 without signing: releases stay
publishable in the documented legacy unsigned mode until the one-time
key ceremony is done (docs/update-signing.md). When a pinned key is
present, a missing/empty secret instead fails the release before
anything is published, because pinned clients would refuse unsigned
checksums. This script never generates key material.
"""

import os
import subprocess
import sys
import tempfile
from pathlib import Path

SECRET_ENV = "ORBITRY_UPDATE_SIGNING_KEY_PEM"

# The pinned update public key (raw 32-byte Ed25519 key as 64 hex chars;
# comment/blank lines ignored). Resolved relative to this script so the
# check works from any working directory.
PIN_PATH = Path(__file__).resolve().parent.parent / "plugins" / "update-pubkey.hex"


def pinned_pubkey_hex(pin_path=PIN_PATH):
    """Return the pinned public key hex, or None when the pin file
    holds no key material (comments/blank lines only, legacy mode)."""
    if not pin_path.is_file():
        return None
    tokens = []
    for line in pin_path.read_text(encoding="utf-8").splitlines():
        stripped = line.strip()
        if stripped and not stripped.startswith("#"):
            tokens.append(stripped)
    if not tokens:
        return None
    return "".join(tokens).lower()


def check_pin_matches_secret(key_path, temporaries):
    """Refuse to sign when the secret's public half differs from the pin.

    Derives the raw public key hex from the signing secret (last 32
    bytes of the DER encoding, as in docs/update-signing.md) and fails
    the release on any mismatch with `plugins/update-pubkey.hex`.
    Returns True when there is no pin or the pin matches.
    """
    pinned = pinned_pubkey_hex()
    if pinned is None:
        return True
    if len(pinned) != 64 or any(c not in "0123456789abcdef" for c in pinned):
        print(
            "sign-checksums: pinned public key in plugins/update-pubkey.hex "
            "is malformed (expected 64 hex chars); refusing to sign",
            file=sys.stderr,
        )
        return False
    fd, tmp_der = tempfile.mkstemp(suffix=".der")
    os.close(fd)
    temporaries.append(Path(tmp_der))
    run(
        [
            "openssl", "pkey", "-in", str(key_path),
            "-pubout", "-outform", "DER", "-out", tmp_der,
        ]
    )
    der = Path(tmp_der).read_bytes()
    if len(der) < 32:
        print(
            "sign-checksums: could not derive a public key from the signing secret; "
            "refusing to sign",
            file=sys.stderr,
        )
        return False
    derived = der[-32:].hex()
    if derived != pinned:
        print(
            "sign-checksums: signing secret does not match the pinned public key "
            "in plugins/update-pubkey.hex; refusing to sign (re-pinning is a "
            "deliberate key-ceremony step, see docs/update-signing.md)",
            file=sys.stderr,
        )
        return False
    print("sign-checksums: signing key matches the pinned public key")
    return True


def run(cmd):
    result = subprocess.run(cmd, capture_output=True, text=True)
    if result.returncode != 0:
        detail = (result.stderr or result.stdout or "").strip()
        raise SystemExit(f"sign-checksums: {' '.join(cmd[:2])} failed: {detail}")
    return result


def main(argv):
    target = Path(argv[1] if len(argv) > 1 else "dist/SHA256SUMS.txt")
    if not target.is_file():
        print(f"sign-checksums: checksums file not found: {target}", file=sys.stderr)
        return 1

    secret = os.environ.get(SECRET_ENV, "").strip()
    if not secret:
        if pinned_pubkey_hex() is not None:
            print(
                f"sign-checksums: {SECRET_ENV} is not set but a pinned public "
                "key is present in plugins/update-pubkey.hex; refusing to "
                "publish UNSIGNED checksums (pinned clients would refuse "
                "them). See docs/update-signing.md for the one-time key "
                "ceremony.",
                file=sys.stderr,
            )
            return 1
        print(
            f"sign-checksums: {SECRET_ENV} is not set; "
            "publishing UNSIGNED checksums (legacy mode). "
            "See docs/update-signing.md for the one-time key ceremony."
        )
        return 0

    signature = target.with_name(target.name + ".sig")
    temporaries = []
    try:
        if secret.startswith("-----BEGIN"):
            fd, tmp_path = tempfile.mkstemp(suffix=".pem")
            temporaries.append(Path(tmp_path))
            with os.fdopen(fd, "w", encoding="utf-8") as handle:
                handle.write(secret if secret.endswith("\n") else secret + "\n")
            key_path = Path(tmp_path)
        else:
            key_path = Path(secret)
            if not key_path.is_file():
                print(
                    f"sign-checksums: {SECRET_ENV} is neither PEM text nor an existing file",
                    file=sys.stderr,
                )
                return 1

        # Fail the release before signing when a pinned key is configured
        # and this secret does not match it.
        if not check_pin_matches_secret(key_path, temporaries):
            return 1

        run(
            [
                "openssl", "pkeyutl", "-sign", "-rawin",
                "-inkey", str(key_path),
                "-in", str(target),
                "-out", str(signature),
            ]
        )

        # Self-verify with the public half derived from the same key, so a
        # mismatched/corrupt signature can never reach the release page.
        fd, tmp_pub = tempfile.mkstemp(suffix="-pub.pem")
        os.close(fd)
        temporaries.append(Path(tmp_pub))
        run(
            [
                "openssl", "pkey", "-in", str(key_path),
                "-pubout", "-out", tmp_pub,
            ]
        )
        run(
            [
                "openssl", "pkeyutl", "-verify", "-rawin",
                "-pubin", "-inkey", tmp_pub,
                "-in", str(target),
                "-sigfile", str(signature),
            ]
        )
    finally:
        for path in temporaries:
            path.unlink(missing_ok=True)

    if signature.stat().st_size != 64:
        print(
            f"sign-checksums: unexpected signature size {signature.stat().st_size}",
            file=sys.stderr,
        )
        return 1
    print(f"sign-checksums: signed {target} -> {signature} (verified)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
