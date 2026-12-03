//! Nintendo Switch (Atmosphère homebrew) glue: data folders and save data, the asset banks, the
//! controllers, rumble, the system's button font and applet events. The C side is
//! switch/nxshim/nxshim.c; window and touch come from the patched winit
//! (switch/patches/winit.patch). Controller mapping itself is the portable crate::gamepad.
use crate::gamepad::Raw;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Logs, the optional data folder and (for the .nro) saves live here on the SD card.
pub const SD_ROOT: &str = "sdmc:/switch/clannad-remake";
/// Initial size of the console save data, and its journal. Matches the NACP
/// (switch/scripts/make_nacp.py): a save holds at most `persistence::MAX_SAVE_BYTES` (16 MiB),
/// and every write is committed on its own, so the journal covers the largest single write.
pub const SAVE_SIZE: i64 = 64 << 20;
pub const SAVE_JOURNAL: i64 = 32 << 20;
/// Grow the save data by this much when less than `SAVE_HEADROOM` is left.
const SAVE_GROW: i64 = 64 << 20;
const SAVE_HEADROOM: i64 = 20 << 20;

unsafe extern "C" {
    fn nxshim_pad_init();
    fn nxshim_pad_read(buttons: *mut u64, style: *mut u32, sticks: *mut i32);
    fn nxshim_pad_single(single: bool);
    fn nxshim_rumble(amplitude: f32);
    fn nxshim_is_docked() -> bool;
    fn nxshim_nintendo_ext_font(data: *mut *const u8, size: *mut usize) -> bool;
    fn nxshim_events_init();
    fn nxshim_take_events() -> u32;
    fn nxshim_set_window_size(width: u32, height: u32) -> bool;
    fn nxshim_save_mount(size: i64, journal: i64, rc: *mut u32) -> i32;
    fn nxshim_save_commit() -> u32;
    fn nxshim_save_free() -> i64;
    fn nxshim_save_extend(grow: i64, journal: i64) -> u32;
    fn nxshim_save_unmount();
}

static SAVE_ROOT: OnceLock<PathBuf> = OnceLock::new();
static CONSOLE_SAVE: AtomicBool = AtomicBool::new(false);
static NOTICE: OnceLock<String> = OnceLock::new();

/// Mounts the save data, creates the SD folders and opens the asset banks. Call before the UI
/// is built.
pub fn init() -> anyhow::Result<()> {
    // SAFETY: applet hook registration on the main thread, before the event loop.
    unsafe { nxshim_events_init() };
    let _ = std::fs::create_dir_all(SD_ROOT);
    let sd_saves = PathBuf::from(format!("{SD_ROOT}/saves"));
    let mut rc = 0;
    // SAFETY: account / save-data services, main thread, before anything reads saves.
    let mounted = unsafe { nxshim_save_mount(SAVE_SIZE, SAVE_JOURNAL, &mut rc) };
    let root = if mounted == 1 {
        CONSOLE_SAVE.store(true, Ordering::SeqCst);
        let root = PathBuf::from("save:/");
        import_sd_saves(&sd_saves, &root);
        root
    } else {
        if mounted < 0 {
            let message = format!("无法打开主机存档（0x{rc:x}），本次使用 SD 卡存档");
            eprintln!("{message}");
            let _ = NOTICE.set(message);
        }
        let _ = std::fs::create_dir_all(&sd_saves);
        sd_saves
    };
    let _ = SAVE_ROOT.set(root);
    crate::asset_data::mount()
}

/// Where saves, settings and records go: the console's save data (installed NSP) or the SD
/// card (.nro, or when the save data could not be opened).
pub fn save_root() -> PathBuf {
    SAVE_ROOT
        .get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from(format!("{SD_ROOT}/saves")))
}

/// True when saves are in the console's save data (Data Management, JKSV, Checkpoint).
pub fn console_save() -> bool {
    CONSOLE_SAVE.load(Ordering::SeqCst)
}

/// A message for the player from start-up, if any.
pub fn startup_notice() -> Option<&'static str> {
    NOTICE.get().map(String::as_str)
}

/// Makes everything written to the save data permanent. Nothing written to "save:" survives a
/// crash or power loss until this runs, so every save writer calls it. Grows the save data
/// when it is nearly full.
pub fn commit_saves() {
    if !console_save() {
        return;
    }
    // SAFETY: plain fs calls on the mounted device.
    unsafe {
        let rc = nxshim_save_commit();
        if rc != 0 {
            eprintln!("save commit failed: 0x{rc:x}");
        }
        let free = nxshim_save_free();
        if (0..SAVE_HEADROOM).contains(&free) {
            let rc = nxshim_save_extend(SAVE_GROW, SAVE_JOURNAL);
            if rc != 0 {
                eprintln!("save data could not grow: 0x{rc:x}");
            }
        }
    }
}

/// Commits and unmounts the save data; call on exit.
pub fn close_saves() {
    if console_save() {
        // SAFETY: the game has finished writing.
        unsafe { nxshim_save_unmount() };
    }
}

/// The first launch as an installed title takes over the .nro's saves from the SD card.
fn import_sd_saves(from: &Path, to: &Path) {
    let empty = std::fs::read_dir(to).map_or(true, |mut d| d.next().is_none());
    if !empty || !from.is_dir() {
        return;
    }
    fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let dest = to.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                std::fs::create_dir_all(&dest)?;
                copy(&entry.path(), &dest)?;
            } else {
                std::fs::copy(entry.path(), &dest)?;
                // Commit per file so a large import never overruns the journal.
                // SAFETY: plain fs call on the mounted device.
                unsafe { nxshim_save_commit() };
            }
        }
        Ok(())
    }
    if let Err(error) = copy(from, to) {
        eprintln!("importing SD saves failed: {error}");
    }
    commit_saves();
}

pub fn docked() -> bool {
    // SAFETY: a plain applet query.
    unsafe { nxshim_is_docked() }
}

/// Sets the framebuffer size; only before the EGL surface is created.
pub fn set_window_size(width: u32, height: u32) -> bool {
    // SAFETY: plain libnx window call.
    unsafe { nxshim_set_window_size(width, height) }
}

/// The NintendoExt shared font (button symbols), mapped by the system.
pub fn nintendo_ext_font() -> Option<&'static [u8]> {
    let mut data = std::ptr::null();
    let mut size = 0;
    // SAFETY: the shared font stays mapped for the life of the process.
    unsafe {
        (nxshim_nintendo_ext_font(&mut data, &mut size) && !data.is_null())
            .then(|| std::slice::from_raw_parts(data, size))
    }
}

/// Applet events since the last call.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemEvents {
    pub focus_lost: bool,
    pub focus_gained: bool,
    /// Back from sleep.
    pub resumed: bool,
    /// Docked / handheld changed.
    pub mode_changed: bool,
    pub exit_requested: bool,
}

pub fn take_events() -> SystemEvents {
    // SAFETY: atomic read-and-clear in C.
    let bits = unsafe { nxshim_take_events() };
    SystemEvents {
        focus_lost: bits & 1 != 0,
        focus_gained: bits & 2 != 0,
        resumed: bits & 4 != 0,
        mode_changed: bits & 8 != 0,
        exit_requested: bits & 16 != 0,
    }
}

/// Player 1's controller (handheld, detached pair, Pro Controller or one sideways Joy-Con).
pub struct Pad {
    single: bool,
    rumble_until: Option<Instant>,
}

impl Pad {
    pub fn new() -> Self {
        // SAFETY: libnx hid/pad setup (hid is reference counted, winit also opens it).
        unsafe { nxshim_pad_init() };
        Self {
            single: false,
            rumble_until: None,
        }
    }

    /// Reads the pad once; call once per frame.
    pub fn read(&mut self) -> Raw {
        let (mut buttons, mut style, mut sticks) = (0u64, 0u32, [0i32; 4]);
        // SAFETY: out-pointers to locals; four sticks values.
        unsafe { nxshim_pad_read(&mut buttons, &mut style, sticks.as_mut_ptr()) };
        if let Some(until) = self.rumble_until
            && Instant::now() >= until
        {
            self.rumble_until = None;
            // SAFETY: stops the vibration.
            unsafe { nxshim_rumble(0.) };
        }
        Raw::from_hid(buttons, style, (sticks[0], sticks[1]), (sticks[2], sticks[3]))
    }

    /// A lone Joy-Con counts as a whole controller (the single Joy-Con preset).
    pub fn set_single_joycon(&mut self, single: bool) {
        if single != self.single {
            self.single = single;
            // SAFETY: hid assignment mode for player 1.
            unsafe { nxshim_pad_single(single) };
        }
    }

    /// A short HD Rumble pulse.
    pub fn pulse(&mut self, amplitude: f32, length: Duration) {
        // SAFETY: vibration values for the connected controllers.
        unsafe { nxshim_rumble(amplitude) };
        self.rumble_until = Some(Instant::now() + length);
    }
}

impl Default for Pad {
    fn default() -> Self {
        Self::new()
    }
}
