//! Sequential, bounded FFmpeg reader. No frame files or soundtracks are written.
mod playback;
pub(crate) use playback::Playback;
use std::sync::{Arc, Mutex};
use anyhow::{Context, Result, ensure};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub fn path(root: &Path, id: &str) -> PathBuf {
    let normal = root.join(clannad_remake::movies::frame_file(id, 0));
    if id == "OP00" && !normal.exists() {
        return root.join("OP00_HIGH.wmv");
    }
    normal
}

#[derive(PartialEq, Eq)]
enum StreamKey {
    Original(PathBuf),
    TvEnding,
}

struct Stream {
    child: Arc<Mutex<Child>>,
    pipe: Option<std::process::ChildStdout>,
    key: StreamKey,
    next: usize,
    width: u32,
    height: u32,
}
impl Drop for Stream {
    fn drop(&mut self) {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(target_os = "linux")]
fn embedded_tv_ending_fd() -> Result<Option<(std::fs::File, u64, u64)>> {
    use std::io::{Seek, SeekFrom};
    let video = clannad_remake::assets::TV_ENDING_VIDEO;
    let len = video.len() as u64;
    ensure!(len >= 12 && &video[4..8] == b"ftyp", "TV 片尾视频数据损坏");
    let addr = video.as_ptr() as usize;
    let end_addr = addr.checked_add(video.len()).context("TV 片尾视频地址溢出")?;
    let Ok(maps) = std::fs::read_to_string("/proc/self/maps") else {
        return Ok(None);
    };
    for line in maps.lines() {
        let mut parts = line.split_whitespace();
        let (Some(range), Some(_perms), Some(offset_hex)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Some((lo, hi)) = range.split_once('-') else {
            continue;
        };
        let (Ok(lo), Ok(hi), Ok(file_offset)) = (
            usize::from_str_radix(lo, 16),
            usize::from_str_radix(hi, 16),
            u64::from_str_radix(offset_hex, 16),
        ) else {
            continue;
        };
        if addr >= lo && end_addr <= hi {
            let start = file_offset
                .checked_add((addr - lo) as u64)
                .context("TV 片尾视频偏移溢出")?;
            let end = start.checked_add(len).context("TV 片尾视频结束偏移溢出")?;
            let mut exe = std::fs::File::open("/proc/self/exe")?;
            let mut header = [0u8; 12];
            exe.seek(SeekFrom::Start(start))?;
            exe.read_exact(&mut header)?;
            if header == video[..12] {
                exe.seek(SeekFrom::Start(0))?;
                return Ok(Some((exe, start, end)));
            }
        }
    }
    Ok(None)
}

#[cfg(target_os = "macos")]
fn embedded_tv_ending_fd() -> Result<Option<(std::fs::File, u64, u64)>> {
    use std::{
        ffi::{CStr, OsStr, c_char, c_int, c_void},
        io::{Seek, SeekFrom},
        os::unix::ffi::OsStrExt,
    };
    #[repr(C)]
    struct DlInfo {
        dli_fname: *const c_char,
        dli_fbase: *const c_void,
        dli_sname: *const c_char,
        dli_saddr: *const c_void,
    }
    unsafe extern "C" {
        fn dladdr(addr: *const c_void, info: *mut DlInfo) -> c_int;
    }
    let video = clannad_remake::assets::TV_ENDING_VIDEO;
    let len = video.len() as u64;
    ensure!(len >= 12 && &video[4..8] == b"ftyp", "TV 片尾视频数据损坏");
    let mut info = DlInfo {
        dli_fname: std::ptr::null(),
        dli_fbase: std::ptr::null(),
        dli_sname: std::ptr::null(),
        dli_saddr: std::ptr::null(),
    };
    let (base, image_path) = unsafe {
        if dladdr(video.as_ptr().cast(), &mut info) == 0 || info.dli_fbase.is_null() {
            return Ok(None);
        }
        let path = if !info.dli_fname.is_null() {
            PathBuf::from(OsStr::from_bytes(CStr::from_ptr(info.dli_fname).to_bytes()))
        } else {
            std::env::current_exe()?
        };
        (info.dli_fbase as *const u8, path)
    };
    let Some(delta) = (video.as_ptr() as usize).checked_sub(base as usize) else {
        return Ok(None);
    };
    let header = unsafe { std::slice::from_raw_parts(base, 32) };
    let u32_le = |slice: &[u8], off: usize| u32::from_le_bytes(slice[off..off + 4].try_into().unwrap());
    let u64_le = |slice: &[u8], off: usize| u64::from_le_bytes(slice[off..off + 8].try_into().unwrap());
    const MH_MAGIC_64: u32 = 0xfeed_facf;
    const LC_SEGMENT_64: u32 = 0x19;
    if u32_le(header, 0) != MH_MAGIC_64 {
        return Ok(None);
    }
    let ncmds = u32_le(header, 16) as usize;
    let sizeofcmds = u32_le(header, 20) as usize;
    if sizeofcmds > 16 * 1024 * 1024 {
        return Ok(None);
    }
    let cmds = unsafe { std::slice::from_raw_parts(base.add(32), sizeofcmds) };
    let mut text_vmaddr = None;
    let mut segments = Vec::new();
    let mut pos = 0usize;
    for _ in 0..ncmds {
        if pos + 8 > cmds.len() {
            break;
        }
        let cmd = u32_le(cmds, pos);
        let cmdsize = u32_le(cmds, pos + 4) as usize;
        if cmdsize < 8 || pos + cmdsize > cmds.len() {
            break;
        }
        if cmd == LC_SEGMENT_64 && cmdsize >= 72 {
            let vmaddr = u64_le(cmds, pos + 24);
            let fileoff = u64_le(cmds, pos + 40);
            let filesize = u64_le(cmds, pos + 48);
            if fileoff == 0 && filesize > 0 && text_vmaddr.is_none() {
                text_vmaddr = Some(vmaddr);
            }
            segments.push((vmaddr, fileoff, filesize));
        }
        pos += cmdsize;
    }
    let Some(text_vmaddr) = text_vmaddr else {
        return Ok(None);
    };
    let Some(unslid) = text_vmaddr.checked_add(delta as u64) else {
        return Ok(None);
    };
    let Some(unslid_end) = unslid.checked_add(len) else {
        return Ok(None);
    };
    for (vmaddr, fileoff, filesize) in segments {
        if unslid >= vmaddr && unslid_end <= vmaddr.saturating_add(filesize) {
            let start = fileoff
                .checked_add(unslid - vmaddr)
                .context("TV 片尾视频偏移溢出")?;
            let end = start.checked_add(len).context("TV 片尾视频结束偏移溢出")?;
            let mut exe = std::fs::File::open(&image_path)?;
            let mut magic = [0u8; 12];
            exe.seek(SeekFrom::Start(start))?;
            exe.read_exact(&mut magic)?;
            if magic == video[..12] {
                exe.seek(SeekFrom::Start(0))?;
                return Ok(Some((exe, start, end)));
            }
        }
    }
    Ok(None)
}

fn embedded_tv_ending_path() -> Result<&'static Path> {
    static PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(path) = PATH.get() {
        return Ok(path.as_path());
    }
    let bytes = clannad_remake::assets::TV_ENDING_VIDEO;
    ensure!(bytes.len() >= 12 && &bytes[4..8] == b"ftyp", "TV 片尾视频数据损坏");
    let path = std::env::temp_dir().join(format!("clannad-tv-ending-{}.mp4", std::process::id()));
    std::fs::write(&path, bytes).context("无法准备 TV 片尾视频缓存")?;
    let _ = PATH.set(path);
    Ok(PATH.get().unwrap().as_path())
}

fn spawn_tv_ending(ffmpeg: &Path, start_index: usize, probe: bool) -> Result<Stream> {
    let mut cmd = std::process::Command::new(ffmpeg);
    cmd.args(["-nostdin", "-v", "error", "-threads", "4"]);
    let mut stdin = Stdio::null();
    let input: std::ffi::OsString;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some((exe, start, end)) = embedded_tv_ending_fd()? {
        cmd.args(["-protocol_whitelist", "file,pipe,fd,subfile", "-f", "mov"])
            .arg("-start")
            .arg(start.to_string())
            .arg("-end")
            .arg(end.to_string());
        stdin = Stdio::from(exe);
        input = std::ffi::OsString::from("subfile:fd:");
    } else {
        cmd.args(["-protocol_whitelist", "file,pipe", "-f", "mov"]);
        input = embedded_tv_ending_path()?.as_os_str().to_os_string();
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        cmd.args(["-protocol_whitelist", "file,pipe", "-f", "mov"]);
        input = embedded_tv_ending_path()?.as_os_str().to_os_string();
    }
    if start_index != 0 {
        cmd.arg("-ss")
            .arg(format!("{:.6}", start_index as f64 * 1001.0 / 24000.0));
    }
    cmd.arg("-i").arg(input).args([
        "-map",
        "0:v:0",
        "-an",
        "-vf",
        "fps=24000/1001,tpad=stop_mode=clone:stop_duration=1",
        "-pix_fmt",
        "rgba",
        "-threads",
        "1",
        "-vcodec",
        "rawvideo",
    ]);
    if probe {
        cmd.args(["-frames:v", "1", "-abort_on", "empty_output"]);
    }
    let mut child = cmd
        .args(["-f", "rawvideo", "pipe:1"])
        .stdin(stdin)
        .stdout(if probe { Stdio::null() } else { Stdio::piped() })
        .stderr(Stdio::null())
        .spawn()
        .context("无法启动 TV 片尾影片读取程序")?;
    Ok(Stream {
        pipe: child.stdout.take(),
        child: Arc::new(Mutex::new(child)),
        key: StreamKey::TvEnding,
        next: start_index,
        width: 1920,
        height: 1080,
    })
}

fn select_tv_ending_ffmpeg() -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        static SELECTED: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        if let Some(path) = SELECTED.get() {
            return Ok(path.clone());
        }
        let candidates = crate::audio::original::ffmpeg_candidates();
        let mut last_error = None;
        for candidate in &candidates {
            let stream = match spawn_tv_ending(candidate, 0, true) {
                Ok(stream) => stream,
                Err(error) => {
                    last_error = Some(error);
                    continue;
                }
            };
            let started = Instant::now();
            loop {
                if started.elapsed() >= Duration::from_secs(5) {
                    last_error = Some(anyhow::anyhow!("{} 探测超时", candidate.display()));
                    break;
                }
                match stream
                    .child
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .try_wait()
                {
                    Ok(Some(status)) if status.success() => {
                        let _ = SELECTED.set(candidate.clone());
                        return Ok(candidate.clone());
                    }
                    Ok(Some(status)) => {
                        last_error = Some(anyhow::anyhow!("{} 退出状态 {status}", candidate.display()));
                        break;
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(15)),
                    Err(error) => {
                        last_error = Some(error.into());
                        break;
                    }
                }
            }
        }
        Err(last_error.unwrap_or_else(|| {
            anyhow::anyhow!("未找到可解码 1080p H.264 TV 片尾的 FFmpeg（请确认应用内 Helpers 或已安装 ffmpeg）")
        }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        crate::audio::original::ffmpeg_candidates()
            .into_iter()
            .next()
            .context("未找到 FFmpeg")
    }
}

fn open_tv_ending(index: usize, probe: bool) -> Result<Stream> {
    let count = clannad_remake::movies::TV_ENDING_COUNT;
    ensure!(index < count, "影片帧编号超出范围");
    let start_index = index.min(count.saturating_sub(31));
    let ffmpeg = select_tv_ending_ffmpeg()?;
    spawn_tv_ending(&ffmpeg, start_index, probe)
}

fn open(root: &Path, id: &str, index: usize, probe: bool) -> Result<Stream> {
    let path = path(root, id);
    let mut cmd = crate::audio::original::ffmpeg(
        &self::path(root, "OP00"),
        &AtomicBool::new(false),
        crate::audio::original::FfmpegPurpose::Decode,
    )?;
    cmd.args([
        "-nostdin",
        "-v",
        "error",
        "-threads",
        "2",
        "-protocol_whitelist",
        "file,pipe",
    ]);
    let (width, height, rate, filters) = match id {
        "OP00" => {
            cmd.args(["-f", "asf"]);
            (
                960,
                720,
                30000. / 1001.,
                "scale=960:720,fps=30000/1001,tpad=stop_mode=clone:stop_duration=1",
            )
        }
        "SZZC" => {
            // The local OMV container wraps a standard Theora stream.
            let mut prefix = Vec::new();
            std::fs::File::open(&path)
                .with_context(|| format!("无法打开回忆影片 {}", path.display()))?
                .take(1 << 20)
                .read_to_end(&mut prefix)?;
            let offset = prefix
                .windows(6)
                .position(|v| v == b"OggS\0\x02")
                .context("未找到回忆影片视频流")?;
            cmd.arg("-skip_initial_bytes")
                .arg(offset.to_string())
                .args(["-f", "ogg"]);
            (
                640,
                480,
                30.,
                "scale=640:480,fps=30,tpad=stop_mode=clone:stop_duration=1",
            )
        }
        _ => anyhow::bail!("未知影片"),
    };
    // Accurate input seeking can report EOF in the last GOP, even when
    // decoding sequentially would reach it. Seek earlier and drain the tail.
    let count = match id {
        "OP00" => clannad_remake::movies::OPENING_COUNT,
        _ => clannad_remake::movies::MEMORY_COUNT,
    };
    ensure!(index < count, "影片帧编号超出范围");
    let index = index.min(count.saturating_sub(31));
    if index != 0 {
        cmd.arg("-ss").arg(format!("{:.6}", index as f64 / rate));
    }
    cmd.arg("-i").arg(&path).args([
        "-map", "0:v:0", "-an", "-vf", filters, "-pix_fmt", "rgba", "-threads", "1", "-vcodec",
        "rawvideo",
    ]);
    if probe {
        cmd.args(["-frames:v", "1", "-abort_on", "empty_output"]);
    }
    let mut child = cmd
        .args(["-f", "rawvideo", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(if probe { Stdio::null() } else { Stdio::piped() })
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("无法启动影片读取程序 {}", path.display()))?;
    Ok(Stream {
        pipe: child.stdout.take(),
        child: Arc::new(Mutex::new(child)),
        key: StreamKey::Original(path),
        next: index,
        width,
        height,
    })
}

pub fn verify(root: &Path, cancel: &AtomicBool) -> Result<()> {
    for id in ["OP00", "SZZC"] {
        let stream = open(root, id, 0, true)?;
        let start = Instant::now();
        loop {
            ensure!(!cancel.load(Ordering::Relaxed), "检查已取消");
            ensure!(
                start.elapsed() < Duration::from_secs(15),
                "检查影片超时 {id}"
            );
            if let Some(status) = stream.child.lock().unwrap_or_else(|e| e.into_inner()).try_wait()? {
                let StreamKey::Original(ref movie_path) = stream.key else {
                    unreachable!()
                };
                ensure!(
                    status.success(),
                    "影片不可读 {}，请重新选择原版安装目录",
                    movie_path.display()
                );
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    Ok(())
}

pub fn verify_tv_ending() -> Result<()> {
    ensure!(clannad_remake::movies::tv_ending_available(), "缺少 TV 片尾视频资源");
    let mut player = Player::default();
    let count = clannad_remake::movies::TV_ENDING_COUNT;
    for index in [0, 3542, 3543, count - 1] {
        let image = player.tv_ending_image(index)?;
        ensure!(
            image.dimensions() == (1920, 1080),
            "TV 片尾第 {index} 帧尺寸异常: {:?}",
            image.dimensions()
        );
    }
    Ok(())
}

#[derive(Default)]
struct Player(Option<Stream>, Arc<Mutex<playback::Cancel>>);
impl Player {
    #[cfg(test)]
    pub fn stop(&mut self) {
        self.0 = None;
    }
    pub fn tv_ending_image(&mut self, index: usize) -> Result<image::RgbaImage> {
        if self
            .0
            .as_ref()
            .is_none_or(|s| s.key != StreamKey::TvEnding || index < s.next || index - s.next > 30)
        {
            self.0 = Some(open_tv_ending(index, false)?);
        }
        self.read_frame(clannad_remake::movies::TV_ENDING, index)
    }
    pub fn image(&mut self, root: &Path, id: &str, index: usize) -> Result<image::RgbaImage> {
        let key = StreamKey::Original(path(root, id));
        if self
            .0
            .as_ref()
            .is_none_or(|s| s.key != key || index < s.next || index - s.next > 30)
        {
            self.0 = Some(open(root, id, index, false)?);
        }
        self.read_frame(id, index)
    }
    fn read_frame(&mut self, id: &str, index: usize) -> Result<image::RgbaImage> {
        let stream = self.0.as_mut().context("影片未打开")?;
        self.1.lock().unwrap_or_else(|e| e.into_inner()).attach(&stream.child)?;
        let mut pixels = image::RgbaImage::new(stream.width, stream.height);
        let pipe = stream.pipe.as_mut().context("影片读取管道已关闭")?;
        while stream.next <= index {
            pipe.read_exact(&mut pixels)
                .with_context(|| format!("无法读取影片 {id} 第 {} 帧", stream.next))?;
            stream.next += 1;
        }
        Ok(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clannad_remake::movies::{MEMORY_COUNT, OPENING_COUNT};

    #[test]
    #[ignore = "requires CLANNAD_TEST_ORIGINAL and the local FFmpeg reader"]
    fn original_movies_can_seek_to_last_frame_and_restart() {
        let root = PathBuf::from(std::env::var_os("CLANNAD_TEST_ORIGINAL").unwrap());
        verify(&root, &AtomicBool::new(false)).unwrap();
        let mut player = Player::default();
        for (id, count, size) in [
            ("OP00", OPENING_COUNT, (960, 720)),
            ("SZZC", MEMORY_COUNT, (640, 480)),
        ] {
            for frame in [0, 1, count / 2, count - 1, 0] {
                let image = player.image(&root, id, frame).unwrap();
                assert_eq!(image.dimensions(), size);
            }
            player.stop();
        }
    }
}
