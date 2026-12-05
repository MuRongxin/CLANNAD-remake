//! SAF owns the ZIP descriptors; only one requested WebP crosses JNI at a time.
use super::zip_reader::Archive;
use super::{INSTALLED, MAX_FILE_BYTES, Pack};
use anyhow::{Context, Result, ensure};
use jni::{
    JNIEnv, JavaVM,
    objects::{GlobalRef, JByteArray, JClass, JObject, JString, JValue},
    sys::{jboolean, jlong},
};
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::{
    collections::HashMap,
    fs::File,
    os::fd::BorrowedFd,
    sync::{LazyLock, atomic::AtomicI64},
};

type OpenZip = Arc<Mutex<Archive<File>>>;
static ZIPS: LazyLock<Mutex<HashMap<i64, OpenZip>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_ZIP: AtomicI64 = AtomicI64::new(1);

fn zip_handle(id: i64) -> Result<OpenZip> {
    ZIPS.lock()
        .map_err(|_| anyhow::anyhow!("ZIP registry lock poisoned"))?
        .get(&id)
        .cloned()
        .context("ZIP is closed")
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_openHdZip(
    mut env: JNIEnv,
    _class: JClass,
    descriptor: jni::sys::jint,
) -> jlong {
    let result = (|| -> Result<i64> {
        ensure!(descriptor >= 0, "Invalid ZIP descriptor");
        // SAF grants access to this open descriptor, not to its filesystem path.
        // dup keeps those rights without reopening /proc/self/fd or copying data.
        let file = File::from(unsafe { BorrowedFd::borrow_raw(descriptor) }.try_clone_to_owned()?);
        let zip = Archive::new(file)?;
        let id = NEXT_ZIP.fetch_add(1, Ordering::Relaxed);
        ZIPS.lock()
            .map_err(|_| anyhow::anyhow!("ZIP registry lock poisoned"))?
            .insert(id, Arc::new(Mutex::new(zip)));
        Ok(id)
    })();
    match result {
        Ok(id) => id,
        Err(error) => {
            let _ = env.throw_new("java/io/IOException", error.to_string());
            0
        }
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_hdZipEntrySize(
    mut env: JNIEnv,
    _class: JClass,
    id: jlong,
    name: JString,
) -> jlong {
    let result = (|| -> Result<i64> {
        let name: String = env.get_string(&name)?.into();
        let handle = zip_handle(id)?;
        let mut zip = handle
            .lock()
            .map_err(|_| anyhow::anyhow!("ZIP read lock poisoned"))?;
        Ok(zip
            .size(&name)?
            .map_or(-1, |size| i64::try_from(size).unwrap_or(-1)))
    })();
    match result {
        Ok(size) => size,
        Err(error) => {
            let _ = env.throw_new("java/io/IOException", error.to_string());
            -1
        }
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_readHdZip(
    mut env: JNIEnv,
    _class: JClass,
    id: jlong,
    name: JString,
    limit: jni::sys::jint,
) -> jni::sys::jbyteArray {
    let result = (|| -> Result<jni::sys::jbyteArray> {
        ensure!(
            (1..=MAX_FILE_BYTES as i32).contains(&limit),
            "Invalid ZIP read limit"
        );
        let name: String = env.get_string(&name)?.into();
        let handle = zip_handle(id)?;
        let mut zip = handle
            .lock()
            .map_err(|_| anyhow::anyhow!("ZIP read lock poisoned"))?;
        let bytes = zip.read(&name, limit as usize)?;
        Ok(env.byte_array_from_slice(&bytes)?.into_raw())
    })();
    match result {
        Ok(bytes) => bytes,
        Err(error) => {
            let _ = env.throw_new("java/io/IOException", error.to_string());
            std::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_closeHdZip(
    _env: JNIEnv,
    _class: JClass,
    id: jlong,
) {
    if let Ok(mut zips) = ZIPS.lock() {
        zips.remove(&id);
    }
}

struct Bridge {
    vm: JavaVM,
    activity: GlobalRef,
}
static BRIDGE: OnceLock<Bridge> = OnceLock::new();
static BUSY: AtomicBool = AtomicBool::new(false);
static NOTICE: Mutex<Option<Notice>> = Mutex::new(None);

pub(crate) struct Notice {
    pub enable: bool,
    pub text: String,
}

pub(crate) fn busy() -> bool {
    BUSY.load(Ordering::Acquire)
}

pub(crate) fn take_notice() -> Option<Notice> {
    NOTICE.lock().ok()?.take()
}

fn notice(enable: bool, text: String) {
    BUSY.store(false, Ordering::Release);
    if enable || !text.is_empty() {
        if let Ok(mut slot) = NOTICE.lock() {
            *slot = Some(Notice { enable, text });
        }
    }
    crate::runtime::wake_android();
}

fn with_env<T>(f: impl FnOnce(&mut JNIEnv, &GlobalRef) -> Result<T>) -> Result<T> {
    let bridge = BRIDGE.get().context("Android activity is unavailable")?;
    let mut env = bridge.vm.attach_current_thread()?;
    let result = env.with_local_frame(16, |env| f(env, &bridge.activity));
    // A failed Java read must not poison the attached background thread.
    if env.exception_check()? {
        env.exception_clear()?;
    }
    result
}

pub(crate) fn init(app: &android_activity::AndroidApp) -> Result<()> {
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast())? };
    let activity = {
        let env = vm.attach_current_thread()?;
        // Copy the activity's borrowed global reference; never delete the original.
        let object = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
        env.new_global_ref(object)?
    };
    let _ = BRIDGE.set(Bridge { vm, activity });
    BUSY.store(true, Ordering::Release);
    with_env(|env, activity| {
        env.call_method(activity, "restoreHdPacks", "()V", &[])?;
        Ok(())
    })
    .inspect_err(|_| {
        BUSY.store(false, Ordering::Release);
    })
}

pub(crate) fn request_import(supplement: bool) -> Result<()> {
    if BUSY.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    with_env(|env, activity| {
        env.call_method(
            activity,
            "chooseHdPacks",
            "(Z)V",
            &[JValue::Bool(supplement.into())],
        )?;
        Ok(())
    })
    .inspect_err(|_| {
        BUSY.store(false, Ordering::Release);
    })
}

pub(super) fn read(generation: i64, path: &str, bytes: u64) -> Result<Vec<u8>> {
    ensure!(
        (1..=MAX_FILE_BYTES).contains(&bytes),
        "Invalid HD file length"
    );
    with_env(|env, activity| {
        let name = env.new_string(path)?;
        let value = env
            .call_method(
                activity,
                "readHdAsset",
                "(JLjava/lang/String;I)[B",
                &[
                    JValue::Long(generation),
                    JValue::Object(&name),
                    JValue::Int(bytes as i32),
                ],
            )?
            .l()?;
        ensure!(!value.is_null(), "HD ZIP is no longer accessible");
        Ok(env.convert_byte_array(JByteArray::from(value))?)
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_mountHdPack(
    env: JNIEnv,
    _class: JClass,
    generation: jlong,
    bytes: JByteArray,
    activate: jboolean,
) -> jboolean {
    let result = (|| -> Result<usize> {
        ensure!(
            generation > 0 && env.get_array_length(&bytes)? <= 16 * 1024 * 1024,
            "Invalid HD import"
        );
        let mut pack = Pack::from_manifest(Default::default(), &env.convert_byte_array(bytes)?)?;
        pack.generation = generation;
        let count = pack.entries.len();
        *INSTALLED
            .write()
            .map_err(|_| anyhow::anyhow!("HD pack lock poisoned"))? = Some(Arc::new(pack));
        Ok(count)
    })();
    match result {
        Ok(count) => {
            notice(
                activate != 0,
                if activate != 0 {
                    format!("已导入高清包（{count} 张）")
                } else {
                    String::new()
                },
            );
            1
        }
        Err(error) => {
            eprintln!("Android HD import: {error:#}");
            0
        }
    }
}

#[unsafe(no_mangle)]
extern "system" fn Java_org_springhill_clannadremake_GameActivity_hdPackResult(
    mut env: JNIEnv,
    _class: JClass,
    message: JString,
) {
    let text = env
        .get_string(&message)
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "高清包导入失败".into());
    notice(false, text);
}
