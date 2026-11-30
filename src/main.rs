#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]
#[cfg(not(target_os = "android"))]
include!("game_modules.rs");

#[cfg(not(target_os = "android"))]
fn main() -> anyhow::Result<()> {
    if std::env::args().any(|arg| arg == "--version" || arg == "-V") {
        println!("CLANNAD {} — {}", env!("CARGO_PKG_VERSION"), env!("CARGO_PKG_AUTHORS"));
        return Ok(());
    }
    runtime::desktop_main()
}

// The APK loads the native library through ANativeActivity_onCreate.
#[cfg(target_os = "android")]
fn main() {}
