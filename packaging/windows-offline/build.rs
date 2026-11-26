// The kit producer already converted the movies, built the timeline and indexed the media.
use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let prepared = PathBuf::from("prepared");
    println!("cargo:rerun-if-changed=prepared");
    println!("cargo:rustc-env=CLANNAD_BUILD_DIR={}", out.parent().unwrap().file_name().unwrap().to_str().unwrap());
    for name in ["chapter_assets.rs", "voice_assets.rs", "pack_id.rs", "timeline-layout.json"] {
        fs::copy(prepared.join(name), out.join(name))?;
    }
    // NTFS can share the 4+ GiB pack between builds. exFAT needs a separate copy.
    let source = prepared.join("standard.pak");
    let temp = out.join("standard.pak.tmp");
    if temp.try_exists()? {
        fs::remove_file(&temp)?;
    }
    if fs::hard_link(&source, &temp).is_err() {
        fs::copy(source, &temp)?;
    }
    fs::rename(temp, out.join("standard.pak"))
}
