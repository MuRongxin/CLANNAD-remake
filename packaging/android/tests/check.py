"""Run focused Android HD checks without linking the full embedded desktop game."""
import os
import shutil
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[3]


def main():
    subprocess.run([sys.executable, "-B", ROOT / "packaging/android/test_build_policy.py"], check=True)
    sdk = Path(os.getenv("ANDROID_HOME") or os.getenv("ANDROID_SDK_ROOT") or Path.home() / "android-sdk")
    android = sdk / "platforms/android-35/android.jar"
    with tempfile.TemporaryDirectory(prefix="clannad-hd-java-") as temp:
        sources = sorted((ROOT / "packaging/android").glob("*.java"))
        sources += sorted((ROOT / "packaging/android/tests").glob("*.java"))
        subprocess.run(["javac", "--release", "8", "-classpath", str(android), "-d", temp, *map(str, sources)], check=True)
        subprocess.run(["java", "-cp", temp + os.pathsep + str(android), "org.springhill.clannadremake.HdArtworkTest"], check=True)
        subprocess.run(["java", "-cp", temp + os.pathsep + str(android), "org.springhill.clannadremake.SubscreenTest"], check=True)
    with tempfile.TemporaryDirectory(prefix="clannad-hd-unit-") as temp:
        crate = Path(temp)
        (crate / "src").mkdir()
        (crate / "Cargo.toml").write_text('''[package]
name="clannad-hd-unit"
version="0.1.0"
edition="2024"
[dependencies]
anyhow="1"
image={version="0.25",default-features=false,features=["webp"]}
serde={version="1",features=["derive"]}
serde_json="1"
sha2="0.10"
flate2="1"
zip={version="=9.9.0",default-features=false,features=["deflate-flate2"]}
''')
        shutil.copyfile(ROOT / "Cargo.lock", crate / "Cargo.lock")
        source = '#![allow(dead_code)]\n'
        for name, path in (("hd_art", "src/render/hd_art.rs"), ("zip_reader", "src/render/hd_art/zip_reader.rs")):
            source += f'#[path="{(ROOT / path).as_posix()}"]\nmod {name};\n'
        (crate / "src/lib.rs").write_text(source)
        # This isolated crate has no game build script or bundled portraits.
        (crate / "q98-hashes.rs").write_text("&[]")
        env = dict(os.environ, OUT_DIR=str(crate), CARGO_TARGET_DIR=str(ROOT / "target/hd-loader-tests"))
        env.setdefault("CARGO_NET_OFFLINE", "true")
        subprocess.run(["cargo", "test", "--manifest-path", str(crate / "Cargo.toml")], env=env, check=True)


if __name__ == "__main__":
    main()
