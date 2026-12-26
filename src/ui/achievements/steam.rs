//! One session per game UI thread, even when importing progress replaces State.
use super::{Ui, Unlocks, View};
use crate::settings::{read_json, write_json};
use std::{
    cell::{Cell, OnceCell},
    env, fs,
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::Duration,
};
use windows_sys::Win32::{System::Threading::CREATE_NO_WINDOW, UI::WindowsAndMessaging::*};

struct Session {
    sent: Cell<u32>,
    changes: Sender<u32>,
    status: Receiver<&'static str>,
}

fn mask(records: &Unlocks) -> u32 {
    let bits = records
        .iter()
        .filter(|(id, date)| (1..=22).contains(*id) && date.is_none_or(|ms| ms > 0))
        .fold(0u32, |bits, (&id, _)| bits | (1 << (id - 1)));
    // An incomplete imported collection cannot award the completion achievement.
    if bits.count_ones() == 22 {
        bits
    } else {
        bits & !(1 << (super::COMPLETION - 1))
    }
}

pub(super) fn update(ui: &Ui) -> Option<&'static str> {
    thread_local! { static SESSION: OnceCell<Session> = const { OnceCell::new() }; }
    let state = &ui.achievements;
    if cfg!(test) || state.repair || !state.pending.is_empty() || ui.view == View::LegacyImport {
        return None;
    }
    SESSION.with(|slot| {
        if slot.get().is_none() {
            let sources = crate::audio::sources::current();
            let root = sources.original_path.as_ref()?;
            let session = Session::start(
                root.clone(),
                ui.settings.original_art_directory.clone(),
                mask(&state.records.unlocked),
            );
            let _ = slot.set(session);
        }
        let session = slot.get()?;
        let bits = session.sent.get() | mask(&state.records.unlocked);
        if bits != session.sent.replace(bits) {
            let _ = session.changes.send(bits);
        }
        session.status.try_recv().ok()
    })
}

impl Session {
    fn start(root: PathBuf, original: Option<PathBuf>, initial: u32) -> Self {
        let (changes, updates) = mpsc::channel();
        let (notify, status) = mpsc::channel();
        thread::spawn(move || {
            if let Err(error) = run(root, original, initial, updates, &notify) {
                eprintln!("Steam: {error:#}");
                let _ = notify.send("Steam 同步不可用，已继续本地游玩");
            }
        });
        Self {
            sent: Cell::new(initial),
            changes,
            status,
        }
    }
}

fn run(
    root: PathBuf,
    original: Option<PathBuf>,
    initial: u32,
    updates: Receiver<u32>,
    notify: &Sender<&'static str>,
) -> anyhow::Result<()> {
    if env::args_os()
        .any(|a| a == "--no-steam" || a == "--smoke-test" || a == "--shot" || a == "--preview")
    {
        return Ok(());
    }
    // A local audio import can replace the audio root. The art setting retains
    // the original game directory in that case.
    let Some(dll) = [Some(root), original]
        .into_iter()
        .flatten()
        .map(|dir| dir.join("steam_api.dll"))
        .find(|p| p.is_file())
    else {
        return Ok(());
    };
    let dir = clannad_remake::persistence::save_directory()?.with_file_name("steam");
    fs::create_dir_all(&dir)?;
    let mut child = Command::new(
        env::current_exe()?
            .with_file_name("tools")
            .join("RemakeSteam.exe"),
    )
    .arg(dll.canonicalize()?)
    .env("SteamAppId", "324160")
    .creation_flags(CREATE_NO_WINDOW)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("session.log"))?,
    )
    .spawn()?;
    let mut account = [0; 8];
    let mut pipe = child.stdin.take().unwrap();
    if child
        .stdout
        .take()
        .unwrap()
        .read_exact(&mut account)
        .is_ok()
    {
        let account = u64::from_le_bytes(account);
        anyhow::ensure!(account != 0, "invalid Steam account");
        if let Some(excluded) = consent(&dir, account, initial)? {
            let _ = notify.send("Steam 已连接，成就同步已开启");
            pipe.write_all(&(initial & !excluded).to_le_bytes())?;
            loop {
                match updates.recv_timeout(Duration::from_secs(1)) {
                    Ok(bits) => pipe.write_all(&(bits & !excluded).to_le_bytes())?,
                    Err(RecvTimeoutError::Timeout) if child.try_wait()?.is_none() => continue,
                    _ => break,
                }
            }
        }
    }
    drop(pipe);
    anyhow::ensure!(child.wait()?.success(), "Steam session failed");
    Ok(())
}

// Store the exact set declined at first connection, separately per Steam account.
// Later unlocks, including ones earned offline, remain eligible on the next run.
fn consent(dir: &Path, account: u64, initial: u32) -> anyhow::Result<Option<u32>> {
    let file = dir.join(format!("{account}.json"));
    let configure = env::args_os().any(|a| a == "--configure-steam");
    if !configure && let Some(bits) = read_json(&file)? {
        return Ok(Some(bits));
    }
    let mut excluded = 0;
    if initial != 0 || configure {
        let text: Vec<u16> = format!(
            "当前 Steam 账号尾号 {:04}。是否同步 Remake 已有的 {} 项成就（含导入记录）？\n\n\
             是　同步已有和今后获得的成就\n否　只同步今后获得的成就\n取消　本次仅在本地游玩\n\n\
             选择按账号保存。已提交的成就无法撤回。\0",
            account % 10000,
            initial.count_ones()
        )
        .encode_utf16()
        .collect();
        let title: Vec<u16> = "CLANNAD Remake · Steam\0".encode_utf16().collect();
        match unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_ICONQUESTION | MB_YESNOCANCEL | MB_DEFBUTTON2 | MB_SETFOREGROUND,
            )
        } {
            IDYES => (),
            IDNO => excluded = initial,
            _ => return Ok(None),
        }
    }
    write_json(&file, &excluded)?;
    Ok(Some(excluded))
}
