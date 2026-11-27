"""Build and sign the offline arm64 APK using Rust and the Linux Android SDK."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import zipfile

from assets import build_banks
from icons import compile_icons

ROOT = Path(__file__).resolve().parents[2]
TARGET = "aarch64-linux-android"
RUNTIME_TEXT = (
    "assets/story/opening.json",
    "assets/story/japanese.json",
    "assets/direction/opening.json",
)


def run(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def native_library(sdk):
    if os.environ.get("ANDROID_NDK_HOME"):
        ndk = Path(os.environ["ANDROID_NDK_HOME"])
    else:
        ndk = max((sdk / "ndk").iterdir(), key=lambda p: tuple(map(int, p.name.split("."))))
    tools = ndk / "toolchains/llvm/prebuilt/linux-x86_64/bin"
    clang = tools / f"{TARGET}24-clang"
    if not clang.is_file():
        raise SystemExit(f"Missing Android NDK compiler: {clang}")
    env = dict(os.environ, CC_aarch64_linux_android=str(clang),
               CXX_aarch64_linux_android=str(clang) + "++",
               AR_aarch64_linux_android=str(tools / "llvm-ar"),
               CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=str(clang))
    cmd = ["cargo", "rustc", "--lib", "--crate-type", "cdylib", "--profile", "android",
           "--locked", "--target", TARGET, "--message-format=json-render-diagnostics",
           "--", "-C", "link-arg=-Wl,-z,max-page-size=16384,-z,defs",
           "-C", "link-arg=-l:libc++.a"]
    result = run(*cmd, cwd=ROOT, env=env, stdout=subprocess.PIPE, text=True)
    manifest = library = None
    for line in result.stdout.splitlines():
        message = json.loads(line)
        if message["reason"] == "build-script-executed":
            path = Path(message["out_dir"]) / "android-assets.txt"
            if path.is_file():
                manifest = path
        if message["reason"] == "compiler-artifact" and message["target"]["name"] == "clannad_remake":
            library = next((Path(p) for p in message["filenames"] if p.endswith(".so")), None)
    if not library or not manifest:
        raise RuntimeError("Cargo did not produce the Android library and asset manifest")
    return library, [Path(p) for p in manifest.read_text().splitlines()]


def signing_key(release, work):
    if release:
        key = os.environ.get("ANDROID_KEYSTORE")
        if not key:
            raise SystemExit("Set ANDROID_KEYSTORE to the release keystore path")
        options = ["--ks", key]
        if alias := os.environ.get("ANDROID_KEY_ALIAS"):
            options += ["--ks-key-alias", alias]
        for variable, flag in [("ANDROID_STORE_PASSWORD", "--ks-pass"), ("ANDROID_KEY_PASSWORD", "--key-pass")]:
            if variable in os.environ:
                options += [flag, "env:" + variable]
        return options
    key = Path.home() / ".android/debug.keystore"
    if not key.is_file():
        key = work / "debug.keystore"
        if not key.is_file():
            run("keytool", "-genkeypair", "-keystore", key, "-alias", "androiddebugkey",
                "-storepass", "android", "-keypass", "android", "-keyalg", "RSA",
                "-validity", "10000", "-dname", "CN=Android Debug")
    return ["--ks", key, "--ks-key-alias", "androiddebugkey", "--ks-pass", "pass:android"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release-key", action="store_true", help="use ANDROID_KEYSTORE")
    args = parser.parse_args()
    sdk = Path(os.getenv("ANDROID_HOME") or os.getenv("ANDROID_SDK_ROOT") or Path.home() / "android-sdk")
    tools = sdk / "build-tools/35.0.0"
    work = ROOT / "target/android-packaging"
    work.mkdir(parents=True, exist_ok=True)
    signing = signing_key(args.release_key, work)
    library, paths = native_library(sdk)

    dist = ROOT / "dist"
    dist.mkdir(exist_ok=True)
    kind = "release" if args.release_key else "debug"
    output = dist / f"clannad-remake-android-arm64-{kind}.apk"
    # The APK ZIP32 fields are unsigned. Python's conservative ZIP64 switch is 2 GiB.
    zipfile.ZIP64_LIMIT = (1 << 32) - 1
    with tempfile.TemporaryDirectory(dir=work) as temporary:
        stage = Path(temporary)
        payloads = build_banks(paths, stage, ROOT / "target/android-art-cache")
        unsigned, aligned, signed = [stage / (name + ".apk") for name in ("unsigned", "aligned", "signed")]
        android_jar = sdk / "platforms/android-35/android.jar"
        run("javac", "--release", "8", "-classpath", android_jar, "-d", stage, Path(__file__).with_name("GameActivity.java"))
        run(tools / "d8", "--min-api", "24", "--lib", android_jar, "--output", stage,
            stage / "org/springhill/clannadremake/GameActivity.class")
        resources = compile_icons(ROOT / "assets/branding/app-icon.png", stage, tools / "aapt2")
        run(tools / "aapt2", "link", "-I", android_jar,
            "--manifest", Path(__file__).with_name("AndroidManifest.xml"), "-o", unsigned, resources)
        with zipfile.ZipFile(unsigned, "a", allowZip64=False) as apk:
            apk.write(stage / "classes.dex", "classes.dex")
            apk.write(library, "lib/arm64-v8a/libclannad_remake.so", zipfile.ZIP_DEFLATED, compresslevel=6)
            apk.write(ROOT / "assets/fonts/OFL.txt", "assets/licenses/OFL.txt", zipfile.ZIP_DEFLATED)
            apk.write(ROOT / "vendor/glyphon/LICENSE-MIT", "assets/licenses/glyphon-MIT.txt", zipfile.ZIP_DEFLATED)
            for path in RUNTIME_TEXT:
                apk.write(ROOT / path, path, zipfile.ZIP_DEFLATED, compresslevel=6)
            for path in payloads:
                apk.write(path, "assets/" + path.name, zipfile.ZIP_STORED)
                path.unlink()
        run(tools / "zipalign", "-P", "16", "4", unsigned, aligned)
        unsigned.unlink()
        run(tools / "apksigner", "sign", *signing, "--v4-signing-enabled", "true", "--out", signed, aligned)
        aligned.unlink()
        run(tools / "apksigner", "verify", "--verbose", signed)
        run(tools / "zipalign", "-c", "-P", "16", "4", signed)
        # Android 11+ can use this optional sidecar for ADB incremental delivery.
        # The APK retains v2/v3 signatures for ordinary installation on API 24+.
        signature = Path(str(signed) + ".idsig")
        if not signature.is_file():
            raise RuntimeError("Signing did not produce the v4 incremental signature")
        signed.replace(output)
        signature.replace(Path(str(output) + ".idsig"))
    print(f"{output} ({output.stat().st_size:,} bytes)")


if __name__ == "__main__":
    main()
