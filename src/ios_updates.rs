//! UIKit document pickers, exports and release links for the iPad build.
//! Staging directories live inside the app's own Documents folder so the
//! security-scoped system picker can copy user-selected files into them.
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
};

use std::os::unix::ffi::OsStrExt;

unsafe extern "C" {
    fn clannad_ios_pick_patch(path: *const std::ffi::c_char, mode: i32) -> i32;
    fn clannad_ios_pick_folder(out: *mut std::ffi::c_char, capacity: usize) -> i32;
    fn clannad_ios_release_picked_folder();
    fn clannad_ios_open_release(url: *const std::ffi::c_char) -> bool;
}

const PICK_ZIP: i32 = 5;
const PICK_ZIPS: i32 = 6;
const EXPORT_DIRECTORY: i32 = 7;

pub fn open_release(url: &str) -> bool {
    std::ffi::CString::new(url)
        .is_ok_and(|text| unsafe { clannad_ios_open_release(text.as_ptr()) })
}

pub struct Selected {
    dir: PathBuf,
    pub paths: Vec<PathBuf>,
}
impl Drop for Selected {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn call_picker(path: &Path, mode: i32) -> Result<i32> {
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    Ok(unsafe { clannad_ios_pick_patch(path.as_ptr(), mode) })
}

fn staging(scope: &str) -> Result<PathBuf> {
    let dir = crate::updates::data_local_dir()?
        .join("document-staging")
        .join(scope);
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Lets the player pick one or more ZIP files. The system picker copies them
/// into our private staging directory; the selection removes it afterwards.
pub fn pick_zip(scope: &str, multi: bool) -> Result<Option<Selected>> {
    let dir = staging(scope)?;
    let mut batch = Selected {
        dir,
        paths: Vec::new(),
    };
    let status = call_picker(&batch.dir, if multi { PICK_ZIPS } else { PICK_ZIP })?;
    if status == 0 {
        return Ok(None);
    }
    ensure!(
        status > 0 && (status == 1 || multi),
        "无法读取文件，请选择 ZIP 并检查可用空间"
    );
    for file in fs::read_dir(&batch.dir)? {
        let file = file?;
        ensure!(
            file.file_type()?.is_file()
                && file
                    .path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("zip")),
            "请选择 ZIP 文件"
        );
        batch.paths.push(file.path());
    }
    ensure!(batch.paths.len() == status as usize, "文件数量不一致");
    batch.paths.sort();
    Ok(Some(batch))
}

/// Writes one or more files into a private staging directory and hands them to
/// the system export sheet so the player can save them to Files or iCloud Drive.
pub fn export_files<T>(
    scope: &str,
    write: impl FnOnce(&Path) -> Result<T>,
) -> Result<Option<T>> {
    let dir = staging(scope)?;
    let guard = Selected {
        dir,
        paths: Vec::new(),
    };
    let value = write(&guard.dir)?;
    ensure!(
        fs::read_dir(&guard.dir)?.next().is_some(),
        "没有可导出的文件"
    );
    let status = call_picker(&guard.dir, EXPORT_DIRECTORY)?;
    ensure!(status >= 0, "无法导出文件，请检查可用空间");
    Ok((status > 0).then_some(value))
}

/// Opens a folder picker on the UIKit main thread and keeps the security-scoped
/// URL alive until the caller calls `release_picked_folder`.
pub fn choose_folder() -> Result<Option<PathBuf>> {
    let mut buffer = vec![0u8; 4096];
    let status = unsafe {
        clannad_ios_pick_folder(buffer.as_mut_ptr().cast::<std::ffi::c_char>(), buffer.len())
    };
    match status {
        0 => Ok(None),
        1 => {
            let len = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
            let raw = &buffer[..len];
            let path = std::ffi::OsStr::from_bytes(raw);
            Ok(Some(PathBuf::from(path)))
        }
        -2 => bail!("所选目录路径过长"),
        _ => bail!("无法打开「文件」选择器"),
    }
}

pub fn release_picked_folder() {
    unsafe { clannad_ios_release_picked_folder() };
}

/// The install target for iPad: an unsigned IPA and its matching standard.pak.
pub fn export_install_package(ipa: &Path, resource_pack: &Path) -> Result<bool> {
    Ok(export_files("export-install", |dir| {
        for source in [ipa, resource_pack] {
            let name = source
                .file_name()
                .context("安装文件名无效")?;
            let destination = dir.join(name);
            fs::copy(source, &destination)
                .with_context(|| format!("无法准备导出文件：{}", source.display()))?;
        }
        Ok(())
    })?
    .is_some())
}

/// Human-readable signing and installation instructions shown after export.
pub fn install_instructions() -> &'static str {
    "已导出未签名 IPA 与配套 standard.pak。请使用侧载工具（如 AltStore、Sideloadly 或爱思助手）对 IPA 重新签名并安装；将 standard.pak 放到「我的 iPad / CLANNAD」后重新打开游戏。存档、设置、追加篇章及已导入的高清素材会保留。"
}
