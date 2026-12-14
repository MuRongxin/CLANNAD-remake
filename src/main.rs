#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]
#[cfg(not(target_os = "android"))]
include!("game_modules.rs");

#[cfg(not(target_os = "android"))]
fn main() -> anyhow::Result<()> {
    if let Some(code) = clannad_remake::legacy_cli::run(std::env::args_os().skip(1))? {
        std::process::exit(code);
    }
    if std::env::args().any(|arg| arg == "--version" || arg == "-V") {
        println!(
            "CLANNAD {} — {}",
            env!("CARGO_PKG_VERSION"),
            env!("CARGO_PKG_AUTHORS")
        );
        return Ok(());
    }
    if std::env::args().any(|arg| arg == "--audio-policy") {
        println!(
            r#"{{"schema":1,"policy":"CLANNAD_AUDIO_POLICY_EXTERNAL_ORIGINAL_V1","original_audio_embedded":false,"content_policy":"CLANNAD_EXTERNAL_CONTENT_V1"}}"#
        );
        return Ok(());
    }
    let args: Vec<_> = std::env::args_os().collect();
    let source = args
        .iter()
        .position(|v| v == "--original-audio")
        .map(|i| {
            args.get(i + 1)
                .map(std::path::PathBuf::from)
                .ok_or_else(|| anyhow::anyhow!("请选择原版游戏安装目录"))
        })
        .transpose()?;
    let force = args
        .iter()
        .any(|v| v == "--force-original-audio" || v == "--check-original-audio");
    if args.iter().any(|v| v == "--check-audio-setup") {
        return audio::setup::check_headless(source, force);
    }
    audio::configure_sources(source, force)?;
    if args.iter().any(|v| v == "--check-original-audio") {
        return audio::check_original_audio();
    }
    if args.iter().any(|v| v == "--check-audio-playback") {
        return audio::check_audio_playback();
    }
    runtime::desktop_main()
}

// The APK loads the native library through ANativeActivity_onCreate.
#[cfg(target_os = "android")]
fn main() {}
