//! SAF and installer calls. Only game-owned staging paths are sent to Java.
use crate::android_bridge::with_env;
use anyhow::{Context, Result, ensure};
use jni::objects::{JString, JValue};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn path_text(path: &Path) -> Result<&str> {
    path.to_str().context("路径编码不正确")
}
fn launch(method: &str, value: &str) -> Result<bool> {
    with_env(|env, activity| {
        let text = env.new_string(value)?;
        Ok(env
            .call_method(
                activity,
                method,
                "(Ljava/lang/String;)Z",
                &[JValue::Object(&text)],
            )?
            .z()?)
    })
}
/// False means the per-app permission screen was opened.
pub fn request_install_permission() -> Result<bool> {
    let status = with_env(|env, activity| {
        Ok(env
            .call_method(activity, "requestInstallPermission", "()I", &[])?
            .i()?)
    })
    .context("无法检查安装权限")?;
    match status {
        1 => Ok(true),
        0 => Ok(false),
        _ => anyhow::bail!(
            "无法打开权限设置。请在系统设置中允许 remake 安装未知应用，再点击「立即安装」。"
        ),
    }
}

pub fn install(path: &Path) -> Result<()> {
    ensure!(
        launch("installVerifiedApk", path_text(path)?)?,
        "无法打开系统安装器，请检查安装权限或前往发布页下载"
    );
    Ok(())
}
pub fn open_release(url: &str) -> Result<bool> {
    launch("openRelease", url)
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
pub fn pick_zip(scope: &str, multi: bool) -> Result<Option<Selected>> {
    let dir = crate::updates::data_local_dir()?
        .join("document-staging")
        .join(scope);
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    fs::create_dir_all(&dir)?;
    let mut batch = Selected { dir, paths: vec![] };
    let count = with_env(|env, activity| {
        let path = env.new_string(path_text(&batch.dir)?)?;
        Ok(env
            .call_method(
                activity,
                "pickArtPatch",
                "(Ljava/lang/String;I)I",
                &[
                    JValue::Object(&path),
                    JValue::Int(if multi { 6 } else { 5 }),
                ],
            )?
            .i()?)
    })?;
    if count == 0 {
        return Ok(None);
    }
    ensure!(
        count > 0 && (count == 1 || multi),
        "无法读取文件，请选择 ZIP 并检查可用空间"
    );
    for file in fs::read_dir(&batch.dir)? {
        let file = file?;
        ensure!(
            file.file_type()?.is_file()
                && file
                    .path()
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("zip")),
            "请选择 ZIP 文件"
        );
        batch.paths.push(file.path());
    }
    ensure!(batch.paths.len() == count as usize, "文件数量不一致");
    batch.paths.sort();
    Ok(Some(batch))
}
pub fn export_backup(
    name: &str,
    write: impl FnOnce(&Path) -> Result<usize>,
) -> Result<Option<usize>> {
    let dir = crate::updates::data_local_dir()?.join("document-staging/export");
    fs::create_dir_all(&dir)?;
    let guard = Selected { dir, paths: vec![] };
    let path = guard.dir.join(name);
    let count = write(&path)?;
    let result = with_env(|env, activity| {
        let path = env.new_string(path_text(&path)?)?;
        Ok(env
            .call_method(
                activity,
                "exportArtFile",
                "(Ljava/lang/String;)I",
                &[JValue::Object(&path)],
            )?
            .i()?)
    })?;
    ensure!(result >= 0, "无法写入所选存档位置");
    Ok((result == 1).then_some(count))
}

pub fn choose_original() -> Result<Option<PathBuf>> {
    let uri = with_env(|env, activity| {
        let data = env
            .call_method(activity, "pickChapterTree", "()Ljava/lang/String;", &[])?
            .l()?;
        ensure!(!data.is_null(), "无法打开系统文件选择器");
        Ok(String::from(env.get_string(&JString::from(data))?))
    })?;
    if uri.is_empty() {
        return Ok(None);
    }
    ensure!(uri.starts_with("content://"), "请选择游戏目录");
    Ok(Some(PathBuf::from(uri)))
}
pub fn chapter_entries(uri: &Path) -> Result<Vec<(String, PathBuf, bool)>> {
    let text = with_env(|env, activity| {
        let path = env.new_string(path_text(uri)?)?;
        let data = env
            .call_method(
                activity,
                "listChapterFiles",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&path)],
            )?
            .l()?;
        Ok(String::from(env.get_string(&JString::from(data))?))
    })
    .context("无法打开原版目录，请重新授权")?;
    Ok(serde_json::from_str(&text)?)
}
