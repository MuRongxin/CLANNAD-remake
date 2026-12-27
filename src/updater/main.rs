//! Standalone desktop self-updater for CLANNAD remake.
//! Copied into a temporary directory before execution so the game directory can be
//! replaced cleanly after the parent game process exits, with automatic rollback if
//! the updated executable fails to confirm healthy startup.
//!
//! On macOS the unit of replacement is the whole `CLANNAD.app` bundle: the install
//! directory is the directory containing the `.app`, and stale bundle files are
//! removed so the new ad-hoc signature seal stays valid.
use anyhow::{Context, Result, ensure};
use clannad_update::self_update::{
    UpdatePlan, build_desktop_plan, execute_desktop_plan, reverify_staged_update,
};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(target_os = "macos")]
    {
        // macOS has no /proc; kill(pid, 0) reports whether a signal could be sent.
        // EPERM means the process exists but belongs to another user.
        let Some(pid) = rustix::process::Pid::from_raw(pid as i32) else {
            return false;
        };
        match rustix::process::test_kill_process(pid) {
            Ok(()) => true,
            Err(err) => err == rustix::io::Errno::PERM,
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        false
    }
}

fn wait_for_parent_exit(pid: u32, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while pid_alive(pid) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(120));
    }
    // Brief grace window for OS file-handle teardown.
    thread::sleep(Duration::from_millis(250));
}

fn launch_executable(
    exe: &Path,
    health_marker: Option<&Path>,
) -> Result<Option<std::process::Child>> {
    let mut cmd = Command::new(exe);
    if let Some(marker) = health_marker {
        cmd.arg("--verify-update").arg(marker);
    }
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("无法启动 {}", exe.display()))?;
    Ok(Some(child))
}

fn plan_from_args() -> Option<PathBuf> {
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--plan" {
            return args.next().map(PathBuf::from);
        }
    }
    None
}

fn parse_plan_arg() -> Result<PathBuf> {
    if env::args_os().skip(1).any(|arg| arg == "--plan") {
        return plan_from_args().context("缺少 --plan 路径参数");
    }
    anyhow::bail!("用法：clannad-updater --plan <update-plan.json>")
}

fn write_error_log(message: &str) -> Option<PathBuf> {
    let plan = plan_from_args()?;
    let dir = plan.parent().filter(|dir| !dir.as_os_str().is_empty())?;
    let path = dir.join("update-error.txt");
    let mut text = format!("clannad-updater 失败\n\n更新计划：{}\n错误：{message}\n", plan.display());
    if let Ok(since) = SystemTime::now().duration_since(UNIX_EPOCH) {
        text.push_str(&format!("时间（Unix 秒）：{}\n", since.as_secs()));
    }
    fs::write(&path, text).ok().map(|_| path)
}

#[cfg(target_os = "macos")]
fn show_failure_dialog(message: &str, log_path: Option<&Path>) {
    let mut text = format!(
        "更新未能完成：\n{message}\n\n请重新启动游戏；如果仍无法正常运行，请从发布页重新下载完整安装包。"
    );
    if let Some(path) = log_path {
        text.push_str(&format!("\n\n错误记录：{}", path.display()));
    }
    // The updater is launched from the game while a GUI session is active. Keep a
    // failed dialog from blocking exit if AppKit is unavailable (for example over SSH).
    let _ = std::panic::catch_unwind(|| {
        rfd::MessageDialog::new()
            .set_title("CLANNAD 更新失败")
            .set_description(&text)
            .set_level(rfd::MessageLevel::Error)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    });
}

fn report_failure(message: &str) {
    let log_path = write_error_log(message);
    #[cfg(target_os = "macos")]
    if env::args_os().skip(1).any(|arg| arg == "--plan") {
        show_failure_dialog(message, log_path.as_deref());
    }
    #[cfg(not(target_os = "macos"))]
    let _ = log_path;
}

fn run() -> Result<()> {
    let plan_path = parse_plan_arg()?;
    let bytes = fs::read(&plan_path).context("无法读取更新计划文件")?;
    let plan: UpdatePlan = serde_json::from_slice(&bytes).context("更新计划格式无效")?;
    ensure!(!plan.managed_files.is_empty(), "更新计划缺少替换文件列表");

    wait_for_parent_exit(plan.parent_pid, Duration::from_secs(30));

    ensure!(!pid_alive(plan.parent_pid), "旧版游戏尚未退出，已取消更新");
    let dir = plan_path.parent().context("缺少暂存目录")?;
    // The game spawns the updater with the installation root as its working
    // directory (for macOS this is the directory containing CLANNAD.app).
    let install = env::current_dir()?;
    let staged = reverify_staged_update(dir, &Default::default())?;
    ensure!(
        staged.platform == clannad_update::current_platform_key(),
        "更新平台不匹配"
    );
    // `prepare_desktop_install` already resolved the executable path relative to
    // the installation root; on macOS it points inside `CLANNAD.app/Contents/MacOS`
    // and the managed list only covers the app bundle.
    let exe_rel = plan.executable_rel.clone();
    let mut trusted = build_desktop_plan(dir, &staged, &install, exe_rel, &plan.previous_version)?;
    ensure!(
        plan.target_version == staged.version
            && plan.managed_files.iter().eq(plan.expected_hashes.keys())
            && plan
                .expected_hashes
                .contains_key(plan.executable_rel.to_str().context("启动文件名无效")?),
        "更新计划与暂存版本不匹配"
    );
    // Re-check the game-scoped subset against the signed staged inventory before
    // trusting it. macOS replaces only files inside the app bundle, so release
    // notices outside it are intentionally not installed.
    for (rel, expected) in &plan.expected_hashes {
        ensure!(
            staged.files.get(rel) == Some(expected),
            "更新计划与签名清单不匹配：{rel}"
        );
    }
    trusted.managed_files = plan.managed_files.clone();
    trusted.expected_hashes = plan.expected_hashes.clone();
    trusted.stale_files = plan.stale_files.clone();
    let ok = execute_desktop_plan(&trusted, Duration::from_secs(60), launch_executable)?;
    if ok {
        let _ = fs::remove_file(&plan_path);
        // The new build is running. Release the staged payload and metadata; on Unix
        // the helper image was already unlinked by the game, so remove the empty directory.
        let _ = fs::remove_dir_all(dir.join(&staged.payload_rel));
        let _ = fs::remove_file(dir.join("staged.json"));
        let _ = fs::remove_file(dir.join(&staged.manifest_envelope_file));
        let _ = fs::remove_file(dir.join("update-error.txt"));
        #[cfg(unix)]
        let _ = fs::remove_dir(dir);
        Ok(())
    } else {
        anyhow::bail!("新版启动自检未通过，已自动回退到上一版本");
    }
}

fn main() {
    if let Err(err) = run() {
        let message = format!("{err:#}");
        eprintln!("clannad-updater 失败：{message}");
        report_failure(&message);
        std::process::exit(1);
    }
}
