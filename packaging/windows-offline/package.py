"""Assemble the offline source kit from the Windows Cargo build selected by tools/package.py."""
import filecmp
import hashlib
import os
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import sys
import tarfile
import tempfile
from urllib.request import urlopen
import zipfile


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CACHE = ROOT / ".build-deps/windows-kit"
TARGET = "x86_64-pc-windows-gnu"
VERSION = "1.96.0"
DIST = "https://static.rust-lang.org/dist/2026-05-28"
# From the Rust 1.96.0 release channel manifest. The MinGW component includes the linker.
COMPONENTS = {
    "rustc": "6472d5d19eebeaed5d611a073192bd8e2c378aa0fc4cd3fe514510b0aadeaff2",
    "cargo": "06b3a0e42f80b420668a9b4e9e10cee1ad8d7fb75d1db8b85f7fb8358b465a4b",
    "rust-std": "4502f0fdac8151b874723acb771cc5dca9a33df9f12a40081947909058bb46dc",
    "rust-mingw": "092d13da42e200ce37b5caa2443fc43e991eac64fb5e2e178fb220cff799a995",
    "llvm-tools": "0f52ad59c96276199fba9d7d3be0d112f5d70a04a253525d43f98dd4fbe7067a",
}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def add_toolchain(bundle):
    for component, expected in COMPONENTS.items():
        archive = CACHE / f"{component}-{VERSION}-{TARGET}.tar.xz"
        if not archive.is_file() or digest(archive) != expected:
            with tempfile.TemporaryDirectory(dir=CACHE) as temp:
                download = Path(temp) / archive.name
                with urlopen(f"{DIST}/{archive.name}", timeout=90) as response, download.open("wb") as output:
                    shutil.copyfileobj(response, output)
                if digest(download) != expected:
                    raise ValueError(f"Unexpected SHA-256 for {archive.name}")
                download.replace(archive)
        with tarfile.open(archive, "r|xz") as package:
            for member in package:
                if not member.isfile():
                    continue
                parts = PurePosixPath(member.name).parts
                if len(parts) == 2 and parts[1] in {"LICENSE-MIT", "LICENSE-APACHE", "COPYRIGHT"}:
                    name = f"toolchain/licenses/{component}/{parts[1]}"
                elif component == "llvm-tools":
                    # Upstream LLVM installs llvm-dlltool as a second name for llvm-ar.
                    if parts[-1] != "llvm-ar.exe":
                        continue
                    name = "toolchain/bin/llvm-dlltool.exe"
                elif len(parts) >= 4 and parts[2] in {"bin", "lib", "libexec", "share", "etc"}:
                    name = "toolchain/" + "/".join(parts[2:])
                else:
                    continue
                with package.extractfile(member) as src, bundle.open(name, "w") as dst:
                    shutil.copyfileobj(src, dst, 1024 * 1024)


def add_registry(bundle):
    # A fresh Cargo home keeps unrelated packages, credentials and user configuration out.
    with tempfile.TemporaryDirectory(dir=CACHE) as home:
        subprocess.run(["cargo", "fetch", "--locked", "--target", TARGET], check=True,
                       cwd=ROOT, env={**os.environ, "CARGO_HOME": home})
        registry = Path(home) / "registry"
        for folder in ["index", "cache"]:
            for file in sorted((registry / folder).rglob("*")):
                if file.is_file():
                    bundle.write(file, "cargo-home/registry/" + file.relative_to(registry).as_posix())


def embedded_assets(binary, library):
    # rustc records the actual include_bytes!/include_str! inputs, including macro expansions.
    # Cargo exposes the final executable as a hard link or copy of the hashed deps artifact.
    deps = library.parent
    exe = next(file for file in deps.glob("clannad_remake-*.exe")
               if file.samefile(binary) or filecmp.cmp(file, binary, shallow=False))
    dep_files = [exe.with_suffix(".d"), deps / (library.stem.removeprefix("lib") + ".d")]
    assets = set()
    for info in dep_files:
        for line in info.read_text(encoding="utf-8").splitlines():
            if line.endswith(":"):
                name = line[:-1].replace("\\ ", " ")
                path = Path(os.path.abspath(ROOT / name))
                if path.is_relative_to(ROOT / "assets"):
                    assets.add(path)
    if not assets:
        raise ValueError("No embedded game assets found in rustc dependency information")
    return assets


def create(binary, library, out):
    dest = ROOT / "dist/clannad-remake-windows-x64-offline-source.zip"
    dest.parent.mkdir(exist_ok=True)
    CACHE.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as temp:
        archive = Path(temp) / dest.name
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, compresslevel=1) as bundle:
            assets = embedded_assets(binary, library)
            for file in ["assets/fonts/OFL.txt", "assets/branding/staff/OFL-Allura.txt", "assets/audio/provenance.json",
                         "assets/art/chapter-provenance.json", "assets/branding/provenance.json"]:
                assets.add(ROOT / file)
            for file in sorted(assets | {p for p in (ROOT / "src").rglob("*") if p.is_file()}):
                bundle.write(file, file.relative_to(ROOT).as_posix())
            for name in ["Cargo.toml", "Cargo.lock"]:
                bundle.write(ROOT / name, name)
            bundle.writestr("launch.cmd", (ROOT / "launch.cmd").read_text().replace("\n", "\r\n"))
            bundle.write(HERE / "build.rs", "build.rs")
            bundle.write(HERE / "README.txt", "Windows使用说明.txt")
            bundle.write(HERE / "config.toml", ".cargo/config.toml")
            for name in ["chapter_assets.rs", "voice_assets.rs", "pack_id.rs", "timeline-layout.json"]:
                bundle.write(out / name, "prepared/" + name)
            print("Adding prepared standard.pak", flush=True)
            bundle.write(out / "standard.pak", "prepared/standard.pak", compress_type=zipfile.ZIP_STORED)
            print("Adding Windows Rust toolchain and locked dependencies", flush=True)
            add_toolchain(bundle)
            add_registry(bundle)
        archive.replace(dest)
    print("Offline source kit:", dest, flush=True)


if __name__ == "__main__":
    create(*(Path(arg).resolve() for arg in sys.argv[1:]))
