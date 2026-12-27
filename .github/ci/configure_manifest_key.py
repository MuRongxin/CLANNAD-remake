#!/usr/bin/env python3
"""Generate or upload the Ed25519 manifest signing key for v2 update feeds."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile

SECRET_NAME = "CLANNAD_MANIFEST_ED25519_PEM"
ED25519_SPKI_PREFIX = bytes.fromhex("302a300506032b6570032100")


def extract_raw_pubkey(pem_path: Path) -> bytes:
    der = subprocess.check_output(
        ["openssl", "pkey", "-in", str(pem_path), "-pubout", "-outform", "DER"]
    )
    if len(der) != 44 or not der.startswith(ED25519_SPKI_PREFIX):
        raise ValueError("Expected an Ed25519 private key in PEM format")
    return der[12:]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--key", type=Path, help="Existing Ed25519 PEM private key; generates a new one if omitted")
    parser.add_argument("--out", type=Path, help="Save newly generated private key PEM to this path (mode 0600)")
    parser.add_argument("--upload-secret", action="store_true", help=f"Upload PEM to GitHub Actions secret {SECRET_NAME}")
    args = parser.parse_args()

    with tempfile.TemporaryDirectory() as tmp:
        pem_path = args.key
        if pem_path is None:
            pem_path = args.out or (Path(tmp) / "manifest-ed25519.pem")
            subprocess.run(
                ["openssl", "genpkey", "-algorithm", "ED25519", "-out", str(pem_path)],
                check=True,
                stderr=subprocess.DEVNULL,
            )
            os.chmod(pem_path, 0o600)
        raw_pub = extract_raw_pubkey(pem_path)
        print(f"CLANNAD_MANIFEST_PUBLIC_HEX={raw_pub.hex()}")
        if args.upload_secret:
            pem_bytes = pem_path.read_bytes()
            subprocess.run(["gh", "secret", "set", SECRET_NAME], input=pem_bytes, check=True)
            print(f"Uploaded {SECRET_NAME} to GitHub repository secrets.")


if __name__ == "__main__":
    main()
