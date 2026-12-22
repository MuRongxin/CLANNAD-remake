//! The system picker copies only the selected documents into our private staging
//! directory. Keep it alive until the installer has validated the entire batch.
use super::*;

pub(super) struct Selection {
    dir: PathBuf,
    pub paths: Vec<PathBuf>,
}

impl Drop for Selection {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub(super) fn pick(progress: &Progress) -> Result<Selection> {
    let selection = select(None)?;
    progress.advance(0, 1)?;
    Ok(selection)
}

// None allows ZIP or images for updates and settings. Scene editing takes images only.
pub(super) fn select(many: Option<bool>) -> Result<Selection> {
    let dir = location()?.join(".selection");
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    fs::create_dir_all(&dir)?;
    let mut selected = Selection { dir, paths: vec![] };
    let status = choose(&selected.dir, many)?;
    ensure!(status != 0, "已取消选择");
    if status == -2 && many.is_some() {
        anyhow::bail!("请选择保留原编号的 PNG 或 WebP 图片，不要选择重复文件");
    }
    ensure!(
        status != -2,
        "请选择一个 ZIP 或一组原文件名的 PNG、WebP 图片"
    );
    ensure!(status != -3, "所选文件超过美术更新大小限制");
    ensure!(status > 0, "无法读取所选文件，请检查文件权限和可用空间");
    for item in fs::read_dir(&selected.dir)? {
        let item = item?;
        ensure!(item.file_type()?.is_file(), "请选择美术文件");
        selected.paths.push(item.path());
    }
    ensure!(selected.paths.len() == status as usize, "美术文件不完整");
    selected.paths.sort();
    Ok(selected)
}
unsafe extern "C" {
    fn clannad_ios_pick_patch(path: *const std::ffi::c_char, mode: i32) -> i32;
}
fn choose(dir: &Path, many: Option<bool>) -> Result<i32> {
    let mode = match many {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    let path = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes())?;
    Ok(unsafe { clannad_ios_pick_patch(path.as_ptr(), mode) })
}

pub(super) fn publish(file: &Path) -> Result<()> {
    let path = std::ffi::CString::new(file.as_os_str().as_encoded_bytes())?;
    let status = unsafe { clannad_ios_pick_patch(path.as_ptr(), 3) };
    ensure!(status != 0, "已取消导出");
    ensure!(status > 0, "无法保存文件，请检查可用空间");
    Ok(())
}
