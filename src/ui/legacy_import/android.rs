use crate::android_bridge::with_env;
use crate::audio::documents;
use anyhow::{Context, Result, ensure};
use jni::{
    JNIEnv,
    objects::{JClass, JString, JValue},
};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

type PickerResult = Result<Option<PathBuf>, String>;
static PICKED: Mutex<Option<PickerResult>> = Mutex::new(None);

pub(super) fn choose() -> Result<()> {
    PICKED.lock().unwrap_or_else(|e| e.into_inner()).take();
    with_env(|env, activity| {
        env.call_method(activity, "chooseOriginalSaves", "()V", &[])?;
        Ok(())
    })
}

pub(super) fn picked() -> Option<PickerResult> {
    PICKED.lock().unwrap_or_else(|e| e.into_inner()).take()
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_saveDirectoryPicked(
    mut env: JNIEnv,
    _: JClass,
    uri: JString,
    error: JString,
) {
    let result = (|| {
        let error = String::from(env.get_string(&error).map_err(|e| e.to_string())?);
        if !error.is_empty() {
            return Err(error);
        }
        let uri = String::from(env.get_string(&uri).map_err(|e| e.to_string())?);
        Ok((!uri.is_empty()).then(|| uri.into()))
    })();
    *PICKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
    crate::runtime::wake_android();
}

#[derive(serde::Deserialize)]
struct Entry(String, PathBuf, bool);

fn entries(uri: &Path) -> Result<Vec<Entry>> {
    let data: String = with_env(|env, activity| {
        let uri = env.new_string(uri.to_string_lossy())?;
        let data = env
            .call_method(
                activity,
                "listOriginalSaves",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&uri)],
            )?
            .l()?;
        Ok(String::from(env.get_string(&JString::from(data))?))
    })
    .context("无法读取所选目录，请重新授权")?;
    Ok(serde_json::from_str(&data)?)
}

fn find(entries: &[Entry], name: &str, directory: bool) -> Option<PathBuf> {
    entries
        .iter()
        .find(|entry| entry.2 == directory && entry.0.eq_ignore_ascii_case(name))
        .map(|entry| entry.1.clone())
}

pub(super) struct SourceCopy(PathBuf);

impl SourceCopy {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for SourceCopy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy(uri: &Path, destination: &Path, limit: u64) -> Result<()> {
    let mut input = documents::open(uri)?.take(limit + 1);
    let mut output = File::create(destination)?;
    ensure!(
        io::copy(&mut input, &mut output)? <= limit,
        "文件超过读取上限"
    );
    Ok(())
}

pub(super) fn copy_source(uri: &Path) -> Result<SourceCopy> {
    let files = entries(uri)?;
    let exe = find(&files, clannad_legacy::ENGINE_EXE, false)
        .context("请选择包含 SiglusEngine_Steam.exe 的原版游戏安装目录")?;
    let saves = clannad_legacy::SAVE_DIRS
        .iter()
        .filter_map(|name| find(&files, name, true).map(|uri| (name, uri)))
        .map(|(name, uri)| Ok((name, entries(&uri)?)))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .find(|(_, entries)| find(entries, "global.sav", false).is_some())
        .context("所选游戏目录里没有原版存档")?;

    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = documents::private()?.join(format!(
        ".legacy-preview-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root)?;
    let staged = SourceCopy(root);
    let save_dir = staged.path().join(saves.0);
    fs::create_dir(&save_dir)?;
    copy(
        &exe,
        &staged.path().join(clannad_legacy::ENGINE_EXE),
        64 << 20,
    )?;
    for Entry(name, uri, directory) in saves.1 {
        let name = name.to_ascii_lowercase();
        if directory {
            continue;
        }
        if matches!(name.as_str(), "global.sav" | "read.sav") {
            copy(&uri, &save_dir.join(name), 16 << 20)?;
        } else if name
            .strip_suffix(".sav")
            .is_some_and(|stem| stem.len() == 4 && stem.bytes().all(|byte| byte.is_ascii_digit()))
        {
            let target = save_dir.join(name);
            if copy(&uri, &target, 16 << 20).is_err() {
                // Preserve its row as unreadable while allowing other slots through.
                File::create(target)?;
            }
        }
    }
    if let Some(data) = find(&files, "dat", true)
        && let Some(cg) = find(&entries(&data)?, "mode.cgm", false)
    {
        fs::create_dir(staged.path().join("dat"))?;
        copy(&cg, &staged.path().join("dat/mode.cgm"), 16 << 20)?;
    }
    Ok(staged)
}
