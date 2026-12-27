use super::import::{Files, Progress};
use crate::{audio::original, render::original_art::g00};
use anyhow::{Context, Result, ensure};
use clannad_remake::content::Voices;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone)]
struct Clip {
    path: Arc<PathBuf>,
    offset: u64,
    size: usize,
    ogg: bool,
}
pub struct Bank(HashMap<String, Clip>);

impl Voices for Bank {
    fn file(&self, id: &str) -> Option<&Path> {
        self.0.get(id).map(|clip| clip.path.as_path())
    }
    fn read(&self, id: &str) -> Result<Vec<u8>> {
        let c = self.0.get(id).context("找不到外传语音")?;
        let mut f = File::open(c.path.as_ref())?;
        f.seek(SeekFrom::Start(c.offset))?;
        let mut bytes = vec![0; c.size];
        f.read_exact(&mut bytes)?;
        if c.ogg {
            ensure!(bytes.starts_with(b"OggS"), "OVK 语音格式无效");
            Ok(bytes)
        } else {
            Ok(original::decode_nwa(&bytes)?)
        }
    }
}

pub fn voices(files: &Files, remake: &Path) -> Result<Bank> {
    let mut clips = HashMap::new();
    for (key, path) in files.iter().filter(|(k, _)| k.starts_with("koe/")) {
        let ogg = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("ovk"));
        let stride = if ogg { 16 } else { 12 };
        let mut f = File::open(path)?;
        let len = f.metadata()?.len();
        let mut header = [0; 4];
        f.read_exact(&mut header)?;
        let count = u32::from_le_bytes(header) as usize;
        ensure!((1..=50000).contains(&count), "语音库目录无效 {key}");
        let mut table = vec![0; stride * count];
        f.read_exact(&mut table)?;
        let path = Arc::new(path.clone());
        let stem = Path::new(key)
            .file_stem()
            .and_then(|s| s.to_str())
            .context("语音库名无效")?;
        for row in table.chunks_exact(stride) {
            let size = u32::from_le_bytes(row[0..4].try_into()?) as usize;
            let offset = u32::from_le_bytes(row[4..8].try_into()?) as u64;
            let number = u32::from_le_bytes(row[8..12].try_into()?);
            ensure!(
                (1..=32 << 20).contains(&size)
                    && offset >= 4 + table.len() as u64
                    && offset + size as u64 <= len,
                "语音库损坏 {key}"
            );
            let clip = Clip {
                path: path.clone(),
                offset,
                size,
                ogg,
            };
            ensure!(
                clips.insert((stem.to_owned(), number), clip).is_none(),
                "语音编号重复 {key}"
            );
        }
    }
    let index: HashMap<String, (String, u32)> =
        serde_json::from_slice(&fs::read(remake.join("clips.json"))?)?;
    let mut selected = HashMap::with_capacity(index.len());
    for (id, key) in index {
        selected.insert(
            id.clone(),
            clips
                .get(&key)
                .with_context(|| format!("原版语音缺失 {id}"))?
                .clone(),
        );
    }
    Ok(Bank(selected))
}

fn opening(source: &Path, out: &Path) -> Result<()> {
    let video = out.join("op00.mjpg");
    let wav = out.join("op00.wav");
    #[cfg(target_os = "ios")]
    let result = {
        use std::ffi::{CString, c_char};
        use std::os::unix::ffi::OsStrExt;
        unsafe extern "C" {
            fn clannad_tomoyo_opening_convert(
                source: *const c_char,
                video: *const c_char,
                wav: *const c_char,
            ) -> i32;
        }
        let path = |p: &Path| -> Result<CString> {
            Ok(CString::new(p.as_os_str().as_bytes())?)
        };
        let (source, video, wav) = (path(source)?, path(&video)?, path(&wav)?);
        unsafe {
            clannad_tomoyo_opening_convert(source.as_ptr(), video.as_ptr(), wav.as_ptr()) == 0
        }
    };
    #[cfg(not(target_os = "ios"))]
    let result = original::ffmpeg()
        .args([
            "-y",
            "-v",
            "error",
            "-nostdin",
            "-c:v",
            "mpeg1video",
            "-c:a",
            "mp2",
            "-i",
        ])
        .arg(source)
        .args([
            "-map", "0:v:0", "-vf", "fps=30", "-c:v", "mjpeg", "-threads", "2", "-q:v", "2", "-f",
            "mjpeg",
        ])
        .arg(&video)
        .args(["-map", "0:a:0", "-c:a", "pcm_s16le"])
        .arg(&wav)
        .status()
        .context("无法启动片头转换工具，请检查 tools/ffmpeg")?
        .success();
    ensure!(
        result,
        "片头转换失败，请检查磁盘空间和原版影片"
    );
    let bytes = fs::read(&video)?;
    let mut sizes = String::new();
    let mut start = 0;
    for (i, w) in bytes.windows(4).enumerate() {
        if w == [0xff, 0xd9, 0xff, 0xd8] {
            sizes.push_str(&format!("{}\n", i + 2 - start));
            start = i + 2;
        }
    }
    sizes.push_str(&format!("{}\n", bytes.len() - start));
    ensure!(
        bytes.starts_with(&[0xff, 0xd8])
            && bytes.ends_with(&[0xff, 0xd9])
            && sizes.lines().count() == clannad_remake::content::TOMOYO_OPENING_FRAMES,
        "片头影片不完整"
    );
    fs::write(out.join("op00.sizes"), sizes)?;
    Ok(())
}

pub fn prepare(
    files: &Files,
    remake: &Path,
    tmp: &Path,
    layout: &mut Value,
    progress: Progress,
) -> Result<()> {
    progress("正在导入《智代 After》画面素材…");
    let images: HashMap<String, (String, usize)> =
        serde_json::from_slice(&fs::read(remake.join("images.json"))?)?;
    for (id, (key, cut)) in images {
        ensure!(
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "画面资源编号无效 {id}"
        );
        let raw = fs::read(files.get(&key).context("画面资源缺失")?)?;
        let mut img = g00::decode(&raw, cut).with_context(|| format!("无法导入画面 {id}"))?;
        if key == "g00/s_tmz01.g00" && img.dimensions() == (800, 2400) {
            ensure!(cut < 4, "画面索引无效");
            img = image::imageops::crop_imm(&img, 0, 600 * cut as u32, 800, 600).to_image();
        }
        img.save(tmp.join("images").join(format!("{id}.png")))?;
    }
    progress("正在导入《智代 After》音乐和音效…");
    for (kind, dir) in [("music", "bgm"), ("effects", "wav")] {
        for (id, value) in layout[kind].as_object_mut().context("音频索引无效")? {
            if id == "OP00" {
                continue;
            }
            let key = value.as_str().context("音频路径无效")?;
            let path = files.get(key).with_context(|| format!("缺少音频 {id}"))?;
            let name = Path::new(key)
                .file_stem()
                .and_then(|s| s.to_str())
                .context("音频名无效")?;
            let dest = format!("{dir}/{name}.wav");
            let data = fs::read(path)?;
            let wav = if key.ends_with(".nwa") {
                original::decode_nwa(&data).with_context(|| format!("无法导入音频 {id}"))?
            } else {
                data
            };
            ensure!(wav.starts_with(b"RIFF"), "音频格式无效 {id}");
            fs::write(tmp.join(&dest), wav)?;
            *value = Value::String(dest);
        }
    }
    progress("正在转换《智代 After》片头，首次导入需要一些时间…");
    opening(
        files.get("mov/op00.mpg").context("缺少片头影片")?,
        &tmp.join("opening"),
    )
}
