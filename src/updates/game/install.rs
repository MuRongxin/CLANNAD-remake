//! Install into a new sibling version. Never unpack into the running game.
use super::*;
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};

const EXE: &str = "clannad-remake.exe";
const MARKER: &str = ".remake-version";
const MAX_EXPANDED: u64 = 16 * GIB;

fn check_space(folder: &Path, required: u64) -> Result<()> {
    #[cfg(not(windows))]
    let _ = (folder, required);
    #[cfg(windows)]
    {
        use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let dir: Vec<_> = folder.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut free = 0;
        if unsafe { GetDiskFreeSpaceExW(dir.as_ptr(), &mut free, null_mut(), null_mut()) } != 0 {
            ensure!(
                free >= required,
                "磁盘空间不足，请再释放 {:.1} GB 后重试。",
                (required - free) as f64 / 1e9
            );
        }
    }
    Ok(())
}

fn regular(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() > 0)
}

pub(super) fn installed(path: &Path, tag: &str) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
        && regular(&path.join(EXE))
        && regular(&path.join("standard.pak"))
        && fs::read_to_string(path.join(MARKER)).is_ok_and(|s| s == tag)
}

#[cfg(windows)]
fn tar() -> Result<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = [0u16; 512];
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    ensure!(len > 0 && len < buf.len(), "无法定位 Windows 解压工具。");
    Ok(PathBuf::from(OsString::from_wide(&buf[..len])).join("tar.exe"))
}
#[cfg(not(windows))]
fn tar() -> Result<PathBuf> {
    bail!("仅支持 Windows 版本")
}

fn copy(mut reader: impl Read, target: &Path, limit: u64, progress: &Progress) -> Result<u64> {
    let mut output = File::create_new(target)?;
    let mut buf = vec![0; BLOCK];
    let mut size = 0;
    loop {
        progress.check()?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        ensure!(size <= limit, "解压大小超出限制。");
        output.write_all(&buf[..n])?;
    }
    output.sync_all()?;
    Ok(size)
}

// The public 7z volumes contain one ZIP. Only read that entry on stdout;
// the archiver never chooses a filesystem destination.
fn unwrap_7z(archive: &Path, zip: &Path, tag: &str, progress: &Progress) -> Result<()> {
    let mut command = Command::new(tar()?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    let mut child = command
        .arg("-xOf")
        .arg(archive)
        .arg("--")
        .arg(format!("clannad-remake-{tag}-windows-x64.zip"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("无法启动 Windows 解压工具，请前往发布页下载。")?;
    let result = copy(child.stdout.take().unwrap(), zip, MAX_DOWNLOAD, progress);
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    ensure!(
        result? > 0 && status.success(),
        "无法读取分卷中的 Windows 安装包。"
    );
    Ok(())
}

fn unpack(zip: &Path, stage: &Path, progress: &Progress) -> Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(zip)?)?;
    ensure!(archive.len() <= 4096, "安装包文件过多。");
    if let Some(total) = archive.decompressed_size() {
        ensure!(total <= MAX_EXPANDED as u128, "安装包解压后过大。");
        check_space(stage, total as u64)?;
    }
    let mut remaining = MAX_EXPANDED;
    for i in 0..archive.len() {
        progress.check()?;
        let mut entry = archive.by_index(i)?;
        ensure!(
            entry.enclosed_name().is_some() && !entry.is_symlink(),
            "无效的更新路径。"
        );
        let path = entry.name()?;
        let name = path
            .strip_prefix("clannad-remake-windows-x64/")
            .context("无法识别 Windows 安装包目录。")?
            .trim_end_matches('/');
        if entry.is_dir() && name.is_empty() {
            continue;
        }
        ensure!(
            !name.contains(['\\', ':'])
                && name.split('/').all(|s| {
                    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
                    !s.is_empty()
                        && !s.ends_with(['.', ' '])
                        && !matches!(stem.as_str(), "CON" | "NUL" | "PRN" | "AUX")
                        && !(stem.len() == 4
                            && (stem.starts_with("COM") || stem.starts_with("LPT"))
                            && stem.as_bytes()[3].is_ascii_digit())
                }),
            "无效的 Windows 文件名。"
        );
        let target = stage.join(name);
        if entry.is_dir() {
            fs::create_dir_all(target)?;
        } else {
            let expected = entry.size();
            ensure!(expected <= remaining, "安装包解压后过大。");
            fs::create_dir_all(target.parent().unwrap())?;
            ensure!(
                copy(&mut entry, &target, expected, progress)? == expected,
                "文件不完整。"
            );
            remaining -= expected;
        }
    }
    ensure!(
        regular(&stage.join(EXE)) && regular(&stage.join("standard.pak")),
        "游戏程序或标准资源包缺失。"
    );
    Ok(())
}

pub fn install(tag: &str, parts: &[Asset], progress: &Progress) -> Result<()> {
    let first = parts.first().context("缺少安装包。")?;
    let zip_only = first.name.ends_with(".zip");
    let root = root(tag)?;
    fs::create_dir_all(&root).context("无法建立版本目录，请检查游戏目录写入权限。")?;
    ensure!(root.symlink_metadata()?.is_dir(), "版本目录不可用。");
    let target = root.join(tag);
    ensure!(!target.try_exists()?, "同名目录已存在，未覆盖任何文件。");
    let cache = root.join(format!(".{tag}.part"));
    if cache.try_exists()? {
        ensure!(cache.symlink_metadata()?.is_file(), "更新缓存不可用。");
    }
    let mut options = File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ);
    }
    let mut file = options
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&cache)
        .context("无法写入更新缓存，请检查目录权限或其他更新任务。")?;
    let size = parts.iter().map(|p| p.size).sum::<u64>();
    check_space(
        &root,
        size.saturating_sub(file.metadata()?.len()) + if zip_only { 0 } else { size },
    )?;
    let agent = ureq::Agent::new_with_config(
        https_config()
            .max_redirects(5)
            .timeout_connect(Some(Duration::from_secs(8)))
            .timeout_recv_response(Some(Duration::from_secs(20)))
            .timeout_per_read(Some(Duration::from_secs(25)))
            .build(),
    );
    download(&mut file, parts, progress, |part, offset| {
        request(&agent, tag, part, offset)
    })?;
    progress.check()?;
    progress.unpacking.store(true, Relaxed);
    let stage = root.join(format!(".{tag}.install-{}", std::process::id()));
    fs::create_dir(&stage).context("无法建立临时安装目录。")?;
    let result = (|| {
        let game = stage.join("game");
        fs::create_dir(&game)?;
        if zip_only {
            unpack(&cache, &game, progress)?;
        } else {
            let zip = stage.join("package.zip");
            unwrap_7z(&cache, &zip, tag, progress)?;
            unpack(&zip, &game, progress)?;
        }
        progress.check()?;
        File::create_new(game.join(MARKER))?.write_all(tag.as_bytes())?;
        fs::rename(&game, &target).context("无法保存新版，原有版本保持不变。")
    })();
    let _ = fs::remove_dir_all(&stage);
    drop(file);
    if result.is_ok() {
        let _ = fs::remove_file(cache);
    }
    result
}

#[cfg(windows)]
pub fn launch(tag: &str) -> Result<()> {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let dir = root(tag)?.join(tag);
    ensure!(installed(&dir, tag), "安装文件不完整。");
    // Send the usual close request only to our own foreground window, after
    // Windows has accepted the new process. Keep this game open on failure.
    let window = unsafe { GetForegroundWindow() };
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(window, &mut pid);
    }
    ensure!(pid == std::process::id(), "请先切回游戏窗口。");
    Command::new(dir.join(EXE)).current_dir(&dir).spawn()?;
    unsafe {
        PostMessageW(window, WM_CLOSE, 0, 0);
    }
    Ok(())
}
#[cfg(not(windows))]
pub fn launch(_: &str) -> Result<()> {
    bail!("仅支持 Windows 版本")
}
