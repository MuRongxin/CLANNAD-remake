//! Keep the ContentResolver's URI intact, including provider-specific document IDs.
use crate::android_bridge::with_env;
use anyhow::{Result, ensure};
use jni::{
    JNIEnv,
    objects::{JClass, JString, JValue},
};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

type Pick = Result<Option<PathBuf>, String>;
static RESULT: Mutex<Option<Pick>> = Mutex::new(None);

pub(super) fn directory(candidate: Option<&Path>) -> Result<PathBuf> {
    with_env(|env, activity| {
        let hint = env.new_string(candidate.and_then(Path::to_str).unwrap_or_default())?;
        let value = env
            .call_method(
                activity,
                "originalArtDirectory",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&hint)],
            )?
            .l()?;
        let uri = String::from(env.get_string(&JString::from(value))?);
        ensure!(uri.starts_with("content://"), "请选择手机上的原版游戏目录");
        Ok(uri.into())
    })
}
pub(super) fn choose() -> Result<()> {
    with_env(|env, activity| {
        env.call_method(activity, "chooseOriginalArtDirectory", "()V", &[])?;
        Ok(())
    })
}
pub(super) fn remember(path: &Path) -> Result<()> {
    with_env(|env, activity| {
        let uri = env.new_string(path.to_string_lossy())?;
        env.call_method(
            activity,
            "rememberOriginalArtDirectory",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&uri)],
        )?;
        Ok(())
    })
}
#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_originalArtPicked(
    mut env: JNIEnv,
    _: JClass,
    uri: JString,
    error: JString,
) {
    let result = (|| -> anyhow::Result<_> {
        let error = String::from(env.get_string(&error)?);
        ensure!(error.is_empty(), "{error}");
        let uri = String::from(env.get_string(&uri)?);
        Ok((!uri.is_empty()).then(|| PathBuf::from(uri)))
    })()
    .map_err(|e| e.to_string());
    *RESULT.lock().unwrap() = Some(result);
    crate::runtime::wake_android();
}
pub(super) fn take() -> Option<Pick> {
    RESULT.lock().unwrap().take()
}
