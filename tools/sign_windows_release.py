"""Authenticode-sign the Windows game EXE and any legacy standalone updater in a portable ZIP."""
import argparse
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import zipfile

FOLDER = "clannad-remake-windows-x64"
GAME = f"{FOLDER}/clannad-remake.exe"
UPDATER = f"{FOLDER}/clannad-updater.exe"
SIGNED = (GAME, UPDATER)


def sign_release(archive, signtool, identity, timestamp_url):
    output = archive.with_name(f"{archive.stem}-signed.zip")
    with zipfile.ZipFile(archive) as original, tempfile.TemporaryDirectory(dir=archive.parent) as tmp:
        names = original.namelist()
        if len(set(names)) != len(names) or GAME not in names or f"{FOLDER}/standard.pak" not in names:
            raise ValueError("Expected a CLANNAD Windows portable ZIP with clannad-remake.exe and standard.pak")
        # New packages embed the updater in the game EXE and no longer ship it
        # separately. Keep signing older ZIPs that still contain it.
        signable = [name for name in SIGNED if name in names]

        signed_files = {}
        for name in signable:
            local = Path(tmp) / Path(name).name
            with original.open(name) as src, local.open("wb") as dst:
                shutil.copyfileobj(src, dst, 1024 * 1024)
            subprocess.run([signtool, "sign", "/fd", "SHA256", "/tr", timestamp_url,
                            "/td", "SHA256", *identity, local], check=True)
            # /pa uses Authenticode policy. /tw makes a missing timestamp a warning.
            # SignTool exits nonzero on both errors and warnings.
            subprocess.run([signtool, "verify", "/pa", "/all", "/tw", "/v", local], check=True)
            signed_files[name] = local

        staged = Path(tmp) / output.name
        with zipfile.ZipFile(staged, "w", zipfile.ZIP_DEFLATED, compresslevel=1) as signed:
            for info in original.infolist():
                if info.filename in signed_files:
                    signed.write(
                        signed_files[info.filename],
                        info.filename,
                        compress_type=zipfile.ZIP_DEFLATED,
                        compresslevel=6,
                    )
                elif info.is_dir():
                    signed.writestr(info.filename, b"", compress_type=zipfile.ZIP_STORED)
                else:
                    with original.open(info) as src, signed.open(
                        info.filename, "w", force_zip64=info.file_size >= zipfile.ZIP64_LIMIT
                    ) as dst:
                        shutil.copyfileobj(src, dst, 1024 * 1024)
        staged.replace(output)
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path, help="portable ZIP from tools/package.py")
    parser.add_argument("--signtool", default="signtool.exe", help="Windows SDK SignTool executable")
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--thumbprint", help="public code-signing certificate in CurrentUser/My")
    mode.add_argument("--metadata", type=Path, help="Azure Artifact Signing Public Trust profile JSON")
    parser.add_argument("--dlib", type=Path, help="Azure.CodeSigning.Dlib.dll for --metadata")
    parser.add_argument("--timestamp-url", help="RFC 3161 timestamp URL from your signing provider")
    args = parser.parse_args()
    if args.metadata is not None:
        if not args.metadata.is_file() or args.dlib is None or not args.dlib.is_file():
            parser.error("Azure signing requires existing --metadata and --dlib files")
        identity = ["/dlib", args.dlib.resolve(), "/dmdf", args.metadata.resolve()]
        timestamp = args.timestamp_url or "http://timestamp.acs.microsoft.com"
    else:
        if args.dlib is not None:
            parser.error("--dlib is only used with --metadata")
        thumbprint = "".join(args.thumbprint.split())
        if not re.fullmatch(r"[a-fA-F0-9]{40}", thumbprint) or not args.timestamp_url:
            parser.error("supply a 40-digit certificate thumbprint and the provider's --timestamp-url")
        identity = ["/s", "My", "/sha1", thumbprint]
        timestamp = args.timestamp_url
    tool = shutil.which(args.signtool)
    if not tool:
        parser.error("Open a Windows SDK developer shell or pass the path to signtool.exe")
    try:
        print("Signed archive:", sign_release(args.archive.resolve(), tool, identity, timestamp))
    except (OSError, ValueError, zipfile.BadZipFile, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Signing failed: {error}\n")


if __name__ == "__main__":
    main()
