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

fn open_tv_ending(index: usize, probe: bool) -> Result<Stream> {
    let count = clannad_remake::movies::TV_ENDING_COUNT;
    ensure!(index < count, "影片帧编号超出范围");
    let start_index = index.min(count.saturating_sub(31));
    let mut cmd = crate::audio::original::ffmpeg();
    cmd.args(["-nostdin", "-v", "error", "-threads", "4"]);
    let mut stdin = Stdio::null();
    let input: std::ffi::OsString;
    #[cfg(target_os = "linux")]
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
    #[cfg(not(target_os = "linux"))]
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

fn open(root: &Path, id: &str, index: usize, probe: bool) -> Result<Stream> {
    let path = path(root, id);
    let mut cmd = crate::audio::original::ffmpeg();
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
