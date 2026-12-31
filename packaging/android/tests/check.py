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
        subprocess.run(["java", "-cp", temp + os.pathsep + str(android), "org.springhill.clannadremake.AccessibilityTest"], check=True)
    with tempfile.TemporaryDirectory(prefix="clannad-hd-unit-") as temp:
        crate = Path(temp)
        (crate / "src").mkdir()
        (crate / "Cargo.toml").write_text('''[package]
name="clannad-hd-unit"
version="0.1.0"
edition="2024"
[dependencies]
clannad_remake={path="stub"}
clannad_update={path="stub_update"}
anyhow="1"
libwebp-sys={version="0.14.5",default-features=false}
image={version="0.25",default-features=false,features=["webp"]}
rustix={version="1",features=["fs"]}
serde={version="1",features=["derive"]}
serde_json="1"
sha2="0.10"
flate2="1"
zip={version="=9.9.0",default-features=false,features=["deflate-flate2"]}
''')
        shutil.copyfile(ROOT / "Cargo.lock", crate / "Cargo.lock")
        stub = crate / "stub"
        (stub / "src").mkdir(parents=True)
        (stub / "Cargo.toml").write_text('''[package]
name="clannad_remake"
version="0.1.0"
edition="2024"
[lib]
name="clannad_remake"
''')
        (stub / "src/lib.rs").write_text('''pub mod content {
    use std::collections::HashMap;
    pub struct Art {
        pub texture: usize,
        pub path: &'static str,
    }
    pub struct Content {
        pub art: Vec<Art>,
        pub art_sources: HashMap<usize, (String, [u32; 2])>,
    }
    pub fn select(_: bool) {}
    pub fn active() -> Option<&'static Content> { None }
    pub fn active_work() -> crate::overlay::WorkId { crate::overlay::WorkId::Main }
}
pub mod overlay {
    #[derive(Clone, Copy)]
    pub enum WorkId { Main }
    pub fn standard_art_hash(_: &WorkId, _: &str) -> Option<String> { None }
}
''')
        update_stub = crate / "stub_update"
        (update_stub / "src").mkdir(parents=True)
        (update_stub / "Cargo.toml").write_text('''[package]
name="clannad_update"
version="0.1.0"
edition="2024"
''')
        (update_stub / "src/lib.rs").write_text('''pub mod manifest {
    #[derive(Clone)]
    pub struct HdPartEntry {
        pub source_hashes: Vec<String>,
    }
    pub struct HdPackRelease {
        pub scale: u32,
        pub version: String,
        pub parts: Vec<HdPartEntry>,
    }
    impl HdPackRelease {
        pub fn pack_date(&self) -> Option<u32> { None }
    }
}
''')
        # Keep the real loader and decoder. The separate patch installer depends on
        # the game's generated asset tables, which are absent from this fixture.
        render = ROOT / "src/render"
        hd = crate / "src/hd_art"
        hd.mkdir()
        shutil.copyfile(render / "hd_art.rs", crate / "src/hd_art.rs")
        # The Android build reads online HD layers through JNI. The host fixture
        # still compiles the shared loader, so give its Android-only branch a stub.
        with (crate / "src/hd_art.rs").open("a") as file:
            file.write('''
#[cfg(not(target_os = "android"))]
mod android {
    pub(super) fn read(
        _generation: i64,
        _scale: u32,
        _path: &str,
        _bytes: u64,
        _cancelled: &impl Fn() -> bool,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        unreachable!()
    }
}
''')
        for module in ("webp.rs", "downscale.rs", "import.rs"):
            shutil.copyfile(render / "hd_art" / module, hd / module)
        (hd / "patch.rs").write_text("""pub struct Layer;
pub fn restore() -> Option<std::sync::Arc<Layer>> { None }
impl Layer {
    pub fn custom_hash(&self, _: &str) -> Option<&str> { unreachable!() }
    pub fn compatible(&self, _: &str, _: &str) -> bool { unreachable!() }
    pub fn hash(&self, _: &str) -> Option<&str> { unreachable!() }
}
""")
        source = '''#![allow(dead_code)]
mod hd_art;
#[path = "file_lock.rs"]
mod file_lock;
mod textures {
    pub fn background_decode<T>(decode: impl FnOnce() -> T) -> T { decode() }
}
mod updates {
    pub fn data_local_dir() -> anyhow::Result<std::path::PathBuf> {
        Ok(std::env::temp_dir().join("clannad-hd-unit"))
    }
    pub fn date_number(date: &str) -> Option<u32> {
        if date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) { return None; }
        let year: u32 = date[0..4].parse().ok()?;
        let month: u32 = date[4..6].parse().ok()?;
        let day: u32 = date[6..8].parse().ok()?;
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => return None,
        };
        (1..=days).contains(&day).then_some(date.parse().ok()?)
    }
}
'''
        for name, path in (("hd_request", "textures/hd_request.rs"), ("zip_reader", "hd_art/zip_reader.rs")):
            source += f'#[path="{(render / path).as_posix()}"]\nmod {name};\n'
        (crate / "src/lib.rs").write_text(source)
        shutil.copyfile(ROOT / "src/file_lock.rs", crate / "src/file_lock.rs")
        # This isolated crate has no game build script or bundled portraits.
        (crate / "q98-hashes.rs").write_text("&[]")
        (crate / "hd_sources.rs").write_text(
            "pub static HD_SOURCES: &[(&str, &str, [u32; 2])] = &[];\n"
        )
        env = dict(os.environ, OUT_DIR=str(crate))
        env.setdefault("CARGO_TARGET_DIR", str(ROOT / "target/hd-loader-tests"))
        env.setdefault("CARGO_NET_OFFLINE", "true")
        subprocess.run(["cargo", "test", "--manifest-path", str(crate / "Cargo.toml")], env=env, check=True)


if __name__ == "__main__":
    main()
