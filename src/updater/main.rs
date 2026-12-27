//! Standalone desktop self-updater for CLANNAD remake.
//! Copied into a temporary directory before execution so the game directory can be
//! replaced cleanly after the parent game process exits, with automatic rollback if
//! the updated executable fails to confirm healthy startup.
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
    #[cfg(not(target_os = "linux"))]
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
    let mut text = format!(
        "clannad-updater 失败\n\n更新计划：{}\n错误：{message}\n",
        plan.display()
    );
    if let Ok(since) = SystemTime::now().duration_since(UNIX_EPOCH) {
        text.push_str(&format!("时间（Unix 秒）：{}\n", since.as_secs()));
    }
    fs::write(&path, text).ok().map(|_| path)
}

fn run() -> Result<()> {
    let plan_path = parse_plan_arg()?;
    let bytes = fs::read(&plan_path).context("无法读取更新计划文件")?;
    let plan: UpdatePlan = serde_json::from_slice(&bytes).context("更新计划格式无效")?;
    ensure!(!plan.managed_files.is_empty(), "更新计划缺少替换文件列表");

    wait_for_parent_exit(plan.parent_pid, Duration::from_secs(30));

    ensure!(!pid_alive(plan.parent_pid), "旧版游戏尚未退出，已取消更新");
    let dir = plan_path.parent().context("缺少暂存目录")?;
    let install = env::current_dir()?;
    let exe = format!("clannad-remake{}", env::consts::EXE_SUFFIX);
    let staged = reverify_staged_update(dir, &Default::default())?;
    ensure!(
        staged.platform == clannad_update::current_platform_key(),
        "更新平台不匹配"
    );
    let trusted = build_desktop_plan(dir, &staged, &install, exe.into(), &plan.previous_version)?;
    let ok = execute_desktop_plan(&trusted, Duration::from_secs(60), launch_executable)?;
    if ok {
        let _ = fs::remove_file(&plan_path);
        // The new build is running; release staged payload and metadata.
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
        let _ = write_error_log(&message);
        std::process::exit(1);
    }
}
