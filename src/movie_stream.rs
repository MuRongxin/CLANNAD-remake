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

/// Document-tree URIs are opaque. Only ordinary file paths can be joined.
#[derive(Default)]
pub(crate) struct Files {
    by_name: std::collections::HashMap<String, PathBuf>,
    pub(crate) tree_stamp: Option<String>,
    pub(crate) audio: Option<std::io::Result<crate::audio::original::OriginalAudio>>,
}
impl Files {
    pub fn find(root: &Path, _cancel: &AtomicBool) -> Result<Self> {
        let mut files = Self::default();
        #[cfg(target_os = "android")]
        if crate::audio::documents::is_uri(root) {
            use sha2::{Digest, Sha256};
            // Use the same SAF traversal for access, resolution and change detection.
            let mut tree = std::collections::BTreeMap::new();
            let mut complete = true;
            let mut audio = Vec::new();
            crate::audio::documents::walk_with_metadata(root, _cancel, false, |name, uri, stamp| {
                if let Some(stamp) = stamp {
                    tree.insert((name.to_owned(), uri.clone()), stamp);
                } else {
                    complete = false;
                }
                if crate::audio::original::is_audio_candidate(name) {
                    audio.push((name.to_owned(), uri.clone()));
                }
                let key = name.to_string_lossy().to_ascii_lowercase();
                if (key.ends_with(".dbs") || key.ends_with(".g00")
                    || key == "op00_high.wmv" || key == "szzc.omv")
                    && files.by_name.insert(key, uri).is_some()
                {
                    return Err(std::io::Error::other("所选目录包含重名原版文件"));
                }
                Ok(())
            })?;
            anyhow::ensure!(!files.by_name.is_empty(), "所选目录缺少原版文本和影片");
            // Preserve duplicate-name errors until an original audio provider is actually needed.
            files.audio = Some(crate::audio::original::OriginalAudio::from_documents(root, audio));
            if complete {
                let entries: Vec<_> = tree.into_iter().collect();
                files.tree_stamp = Some(format!("{:x}", Sha256::digest(serde_json::to_vec(&entries)?)));
            }
        }
        Ok(files)
    }
    pub fn file(&self, root: &Path, name: &str) -> Result<PathBuf> {
        if !self.by_name.is_empty() {
            let key = name.rsplit('/').next().unwrap().to_ascii_lowercase();
            return self
                .by_name
                .get(&key)
                .cloned()
                .with_context(|| format!("缺少 {name}"));
        }
        let normal = root.join(name);
        if name == "mov/OP00_HIGH.wmv" && !normal.exists() {
            return Ok(root.join("OP00_HIGH.wmv"));
        }
        Ok(normal)
    }
    fn movie(&self, root: &Path, id: &str) -> Result<PathBuf> {
        self.file(root, clannad_remake::movies::frame_file(id, 0))
    }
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

#[cfg(not(target_os = "android"))]
fn embedded_tv_ending_path() -> Result<&'static Path> {
    static PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(path) = PATH.get() {
        return Ok(path.as_path());
    }
    let bytes = clannad_remake::asset_data::resolve(clannad_remake::assets::TV_ENDING_VIDEO);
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
    #[cfg(target_os = "android")]
    let mut cmd = std::process::Command::new(crate::audio::documents::helper()?);
    #[cfg(not(target_os = "android"))]
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args(["-nostdin", "-v", "error", "-threads", "4"]);
    #[cfg(target_os = "android")]
    let (stdin, input) = {
        let (apk_file, start, end) =
            clannad_remake::asset_data::open_range(clannad_remake::assets::TV_ENDING_VIDEO)?;
        cmd.args(["-protocol_whitelist", "file,pipe,fd,subfile", "-f", "mov"])
            .arg("-start")
            .arg(start.to_string())
            .arg("-end")
            .arg(end.to_string());
        (Stdio::from(apk_file), std::ffi::OsString::from("subfile:fd:"))
    };
    #[cfg(not(target_os = "android"))]
    let (stdin, input) = {
        cmd.args(["-protocol_whitelist", "file,pipe", "-f", "mov"]);
        (
            Stdio::null(),
            embedded_tv_ending_path()?.as_os_str().to_os_string(),
        )
    };
    if start_index != 0 {
        cmd.arg("-ss")
            .arg(format!("{:.6}", start_index as f64 * 1001.0 / 24000.0));
    }
    cmd.arg("-i").arg(input).args([
        "-map",
        "0:v:0",
        "-an",
        "-filter_threads",
        "4",
        "-vf",
        "fps=24000/1001,tpad=stop_mode=clone:stop_duration=1",
        "-pix_fmt",
        "rgba",
        "-threads",
        "4",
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

fn open(path: PathBuf, id: &str, index: usize, probe: bool) -> Result<Stream> {
    #[cfg(target_os = "android")]
    let mut cmd = std::process::Command::new(crate::audio::documents::helper()?);
    #[cfg(not(target_os = "android"))]
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args([
        "-nostdin",
        "-v",
        "error",
        "-threads",
        "2",
        "-protocol_whitelist",
        "file,pipe,fd",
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
            crate::audio::original::open_file(&path)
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
    cmd.stdin(Stdio::null());
    #[cfg(target_os = "android")]
    if crate::audio::documents::is_uri(&path) {
        // FFmpeg's fd protocol keeps seeking on regular SAF descriptors.
        cmd.args(["-fd", "0", "-i", "fd:"])
            .stdin(Stdio::from(crate::audio::original::open_file(&path)?));
    } else {
        cmd.arg("-i").arg(&path);
    }
    #[cfg(not(target_os = "android"))]
    cmd.arg("-i").arg(&path);
    cmd.args([
        "-map", "0:v:0", "-an", "-vf", filters, "-pix_fmt", "rgba", "-threads", "1", "-vcodec",
        "rawvideo",
    ]);
    if probe {
        cmd.args(["-frames:v", "1", "-abort_on", "empty_output"]);
    }
    let mut child = cmd
        .args(["-f", "rawvideo", "pipe:1"])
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

pub fn verify(files: &Files, root: &Path, cancel: &AtomicBool) -> Result<()> {
    for id in ["OP00", "SZZC"] {
        let stream = open(files.movie(root, id)?, id, 0, true)?;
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
    pub fn image(
        &mut self,
        files: &Files,
        root: &Path,
        id: &str,
        index: usize,
    ) -> Result<image::RgbaImage> {
        let path = files.movie(root, id)?;
        let key = StreamKey::Original(path.clone());
        if self
            .0
            .as_ref()
            .is_none_or(|s| s.key != key || index < s.next || index - s.next > 30)
        {
            self.0 = Some(open(path, id, index, false)?);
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
        verify(&Files::default(), &root, &AtomicBool::new(false)).unwrap();
        let mut player = Player::default();
        for (id, count, size) in [
            ("OP00", OPENING_COUNT, (960, 720)),
            ("SZZC", MEMORY_COUNT, (640, 480)),
        ] {
            for frame in [0, 1, count / 2, count - 1, 0] {
                let image = player.image(&Files::default(), &root, id, frame).unwrap();
                assert_eq!(image.dimensions(), size);
            }
            player.stop();
        }
    }
}
