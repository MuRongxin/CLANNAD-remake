// UIKit owns the scoped URL. The runtime owns the checked audio provider.
use crate::audio::setup::{self, Event};
use std::{
    ffi::{CStr, CString, c_char},
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

static READY: AtomicBool = AtomicBool::new(false);
static PRESENTED: AtomicBool = AtomicBool::new(false);

unsafe extern "C" {
    fn clannad_ios_resource_prompt() -> bool;
    fn clannad_ios_resource_status(state: i32, message: *const c_char);
}

pub fn ready() -> bool {
    READY.load(Ordering::Acquire)
}

pub fn after_present() {
    if !PRESENTED.load(Ordering::Acquire) && unsafe { clannad_ios_resource_prompt() } {
        PRESENTED.store(true, Ordering::Release);
    }
}

pub fn reopen() {
    READY.store(false, Ordering::Release);
    PRESENTED.store(false, Ordering::Release);
}

fn status(state: i32, text: &str) {
    let message = CString::new(text.replace('\0', "")).unwrap();
    unsafe { clannad_ios_resource_status(state, message.as_ptr()) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clannad_ios_check_directory(path: *const c_char) {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let root = PathBuf::from(OsStr::from_bytes(
        unsafe { CStr::from_ptr(path) }.to_bytes(),
    ));
    std::thread::spawn(move || {
        let config = crate::asset_data::documents()
            .ok()
            .map(|p| p.join("saves/settings.json"));
        let job = setup::check(Some(root), true, false, config.as_deref());
        let mut last = String::new();
        for event in &job.receiver {
            match event {
                Event::Progress(p) if p.message != last => {
                    status(0, &p.message);
                    last = p.message;
                }
                Event::Finished(Ok(verified)) => {
                    setup::install(verified);
                    READY.store(true, Ordering::Release);
                    status(1, "");
                    return;
                }
                Event::Finished(Err(p)) => {
                    let reason = p.errors.first().map_or("", String::as_str);
                    status(-1, &format!("{}\n{}", p.message, reason));
                    return;
                }
                _ => {}
            }
        }
        status(-1, "资源核验中断，请重新选择。");
    });
}
