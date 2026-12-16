//! NativeActivity has no editable view for IME composition. Keep the submitted
//! query separate from window focus: the dialog itself releases game focus.
use super::{Ui, View};
use jni::{
    JNIEnv,
    objects::{JClass, JString, JValue},
};
use std::sync::Mutex;

static SUBMITTED: Mutex<Option<String>> = Mutex::new(None);

pub(super) fn open(query: &str, select_all: bool) -> anyhow::Result<()> {
    crate::android_bridge::with_env(|env, activity| {
        let query = env.new_string(query)?;
        env.call_method(
            activity,
            "editTimelineSearch",
            "(Ljava/lang/String;Z)V",
            &[JValue::Object(&query), JValue::Bool(select_all.into())],
        )?;
        Ok(())
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_submitTimelineSearch(
    mut env: JNIEnv,
    _: JClass,
    query: JString,
) {
    if let Ok(text) = env.get_string(&query) {
        *SUBMITTED.lock().unwrap() = Some(text.into());
        crate::runtime::wake_android();
    }
}

impl Ui {
    pub(in crate::ui) fn poll_timeline_search(&mut self) {
        let submitted = SUBMITTED.lock().unwrap().take();
        if let Some(query) = submitted
            && self.view == View::Timeline
        {
            self.timeline.explore.select_all = true;
            self.timeline_insert(&query);
            self.timeline_blur();
        }
    }
}
