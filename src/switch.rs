//! Nintendo Switch (Atmosphère homebrew) glue: data folders, the asset banks, and the
//! controllers. The C side is switch/nxshim/nxshim.c; window, touch and applet events come
//! from the patched winit (switch/patches/winit.patch).
use std::time::{Duration, Instant};

/// Everything the game writes lives here on the SD card.
pub const SD_ROOT: &str = "sdmc:/switch/clannad-remake";

unsafe extern "C" {
    fn nxshim_pad_init();
    fn nxshim_pad_buttons() -> u64;
    fn nxshim_is_docked() -> bool;
}

/// libnx `HidNpadButton` bits.
pub mod button {
    pub const A: u64 = 1 << 0;
    pub const B: u64 = 1 << 1;
    pub const X: u64 = 1 << 2;
    pub const Y: u64 = 1 << 3;
    pub const L: u64 = 1 << 6;
    pub const R: u64 = 1 << 7;
    pub const ZL: u64 = 1 << 8;
    pub const ZR: u64 = 1 << 9;
    pub const PLUS: u64 = 1 << 10;
    pub const MINUS: u64 = 1 << 11;
    pub const LEFT: u64 = 1 << 12 | 1 << 16;
    pub const UP: u64 = 1 << 13 | 1 << 17;
    pub const RIGHT: u64 = 1 << 14 | 1 << 18;
    pub const DOWN: u64 = 1 << 15 | 1 << 19;
    /// Directions repeat while held, like a keyboard's arrow keys.
    pub const DIRECTIONS: u64 = LEFT | UP | RIGHT | DOWN;
}

/// Creates the SD folders and opens the asset banks. Call before the UI is built.
pub fn init() -> anyhow::Result<()> {
    let _ = std::fs::create_dir_all(format!("{SD_ROOT}/saves"));
    crate::asset_data::mount()
}

pub fn docked() -> bool {
    // SAFETY: a plain applet query.
    unsafe { nxshim_is_docked() }
}

/// Player 1's controller (handheld Joy-Con, detached pair or Pro Controller), as edges.
pub struct Pad {
    held: u64,
    repeat_at: Option<Instant>,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct PadEdges {
    pub pressed: u64,
    pub released: u64,
    /// Held directions due an auto-repeat this frame.
    pub repeated: u64,
}

impl Pad {
    pub fn new() -> Self {
        // SAFETY: libnx hid/pad setup (hid is reference counted, winit also opens it).
        unsafe { nxshim_pad_init() };
        Self {
            held: 0,
            repeat_at: None,
        }
    }

    /// Reads the pad once; call once per frame.
    pub fn poll(&mut self) -> PadEdges {
        const DELAY: Duration = Duration::from_millis(400);
        const RATE: Duration = Duration::from_millis(110);
        // SAFETY: reads the state padUpdate keeps.
        let now_held = unsafe { nxshim_pad_buttons() };
        let pressed = now_held & !self.held;
        let released = self.held & !now_held;
        self.held = now_held;
        let now = Instant::now();
        let mut repeated = 0;
        if pressed & button::DIRECTIONS != 0 {
            self.repeat_at = Some(now + DELAY);
        } else if now_held & button::DIRECTIONS == 0 {
            self.repeat_at = None;
        } else if let Some(at) = self.repeat_at
            && now >= at
        {
            repeated = now_held & button::DIRECTIONS;
            self.repeat_at = Some(now + RATE);
        }
        PadEdges {
            pressed,
            released,
            repeated,
        }
    }
}

impl Default for Pad {
    fn default() -> Self {
        Self::new()
    }
}
