//! A driver access violation cannot be caught with Result or catch_unwind.
//! Keep the DX12 attempt on disk until the first successful presentation.
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::Path,
};

#[derive(Default)]
pub(super) struct Startup {
    marker: Option<File>,
    pub(super) use_vulkan: bool,
}

impl Startup {
    pub(super) fn begin(dir: &Path, force_dx12: bool) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("graphics-startup.state"))?;
        // A simultaneous launch must not clear the first process's marker.
        file.try_lock()?;
        let mut previous = Vec::new();
        Read::by_ref(&mut file)
            .take(32)
            .read_to_end(&mut previous)?;
        let use_vulkan = !force_dx12 && matches!(previous.as_slice(), b"starting-dx12" | b"vulkan");
        if !use_vulkan {
            record(&mut file, b"starting-dx12")?;
        }
        Ok(Self {
            marker: Some(file),
            use_vulkan,
        })
    }

    pub(super) fn presented(&mut self) {
        if let Some(mut file) = self.marker.take() {
            // Keep a working fallback across launches. --dx12 explicitly retries after a driver update.
            let value: &[u8] = if self.use_vulkan { b"vulkan" } else { b"dx12" };
            if let Err(error) = record(&mut file, value) {
                eprintln!("Cannot save graphics preference: {error}");
            }
        }
    }
}

fn record(file: &mut File, value: &[u8]) -> io::Result<()> {
    file.rewind()?;
    file.write_all(value)?;
    file.set_len(value.len() as u64)?;
    file.sync_data()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_start_uses_vulkan_until_a_successful_explicit_retry() {
        let dir = std::env::temp_dir().join(format!("clannad-gpu-test-{}", std::process::id()));
        let mut first = Startup::begin(&dir, false).unwrap();
        assert!(!first.use_vulkan);
        assert!(Startup::begin(&dir, false).is_err());
        first.presented();
        let crash = Startup::begin(&dir, false).unwrap();
        assert!(!crash.use_vulkan);
        drop(crash);
        let mut fallback = Startup::begin(&dir, false).unwrap();
        assert!(fallback.use_vulkan);
        fallback.presented();
        assert!(Startup::begin(&dir, false).unwrap().use_vulkan);
        let mut retry = Startup::begin(&dir, true).unwrap();
        assert!(!retry.use_vulkan);
        retry.presented();
        let mut clean = Startup::begin(&dir, false).unwrap();
        assert!(!clean.use_vulkan);
        clean.presented();
        fs::remove_file(dir.join("graphics-startup.state")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
