#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]
#[cfg(not(target_os = "android"))]
include!("game_modules.rs");

#[cfg(not(target_os = "android"))]
fn main() -> anyhow::Result<()> {
    runtime::desktop_main()
}

// The APK loads the native library through ANativeActivity_onCreate.
#[cfg(target_os = "android")]
fn main() {}
