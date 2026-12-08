#!/usr/bin/env python3
"""Sign a release checksums file with the pinned Ed25519 update key.

Usage (from the Release workflow's publish job):

    python3 scripts/sign-checksums.py dist/SHA256SUMS.txt

Reads the private key from the ``ORBITRY_UPDATE_SIGNING_KEY_PEM``
environment variable: either PEM text (the CI secret) or a path to a
PEM file. Produces ``<checksums>.sig`` (raw 64-byte Ed25519 signature)
next to the input and self-verifies it with the matching public key
before returning — a bad signature fails the release instead of shipping.

When the variable is unset/empty the script prints a notice and exits 0
without signing: releases stay publishable in the documented legacy
unsigned mode until the one-time key ceremony is done
(docs/update-signing.md). This script never generates key material.
"""

import os
import subprocess
import sys
import tempfile
from pathlib import Path

SECRET_ENV = "ORBITRY_UPDATE_SIGNING_KEY_PEM"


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
