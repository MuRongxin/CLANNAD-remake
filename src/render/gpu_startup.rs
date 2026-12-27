//! A driver access violation cannot be caught with Result or catch_unwind.
//! Keep the active backend startup attempt on disk until the first successful presentation.
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::Path,
};

const STATE_DX12: &[u8] = b"dx12-v2";
const STATE_STARTING_DX12: &[u8] = b"starting-dx12-v2";
const STATE_VULKAN: &[u8] = b"vulkan-v2";
const STATE_STARTING_VULKAN: &[u8] = b"starting-vulkan-v2";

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
        // Only enter Vulkan from v2 markers: older builds did not guard Vulkan
        // startup crashes or clear `use_vulkan` when falling back to DX12, so a
        // broken Vulkan driver could permanently trap a working DX12 machine.
        // An interrupted `starting-vulkan-v2` automatically recovers to DX12.
        let use_vulkan =
            !force_dx12 && matches!(previous.as_slice(), STATE_STARTING_DX12 | STATE_VULKAN);
        let starting = if use_vulkan {
            STATE_STARTING_VULKAN
        } else {
            STATE_STARTING_DX12
        };
        record(&mut file, starting)?;
        Ok(Self {
            marker: Some(file),
            use_vulkan,
        })
    }

    pub(super) fn switch_to_dx12(&mut self) {
        self.use_vulkan = false;
        self.record_starting();
    }

    pub(super) fn switch_to_vulkan(&mut self) {
        self.use_vulkan = true;
        self.record_starting();
    }

    fn record_starting(&mut self) {
        if let Some(file) = self.marker.as_mut() {
            let value = if self.use_vulkan {
                STATE_STARTING_VULKAN
            } else {
                STATE_STARTING_DX12
            };
            if let Err(error) = record(file, value) {
                eprintln!("Cannot save graphics startup attempt: {error}");
            }
        }
    }

    pub(super) fn presented(&mut self) {
        if let Some(mut file) = self.marker.take() {
            // Keep a working fallback across launches. --dx12 explicitly retries after a driver update.
            let value = if self.use_vulkan {
                STATE_VULKAN
            } else {
                STATE_DX12
            };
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

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "clannad-gpu-test-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn interrupted_start_uses_vulkan_until_a_successful_explicit_retry() {
        let dir = temp_dir("dx12-to-vulkan");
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
        let mut steady_vulkan = Startup::begin(&dir, false).unwrap();
        assert!(steady_vulkan.use_vulkan);
        steady_vulkan.presented();
        let mut retry = Startup::begin(&dir, true).unwrap();
        assert!(!retry.use_vulkan);
        retry.presented();
        let mut clean = Startup::begin(&dir, false).unwrap();
        assert!(!clean.use_vulkan);
        clean.presented();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn interrupted_vulkan_start_recovers_to_dx12() {
        let dir = temp_dir("vulkan-recovery");
        let dx12_crash = Startup::begin(&dir, false).unwrap();
        assert!(!dx12_crash.use_vulkan);
        drop(dx12_crash);

        let vulkan_crash = Startup::begin(&dir, false).unwrap();
        assert!(vulkan_crash.use_vulkan);
        drop(vulkan_crash);

        let mut recovered = Startup::begin(&dir, false).unwrap();
        assert!(!recovered.use_vulkan);
        recovered.presented();

        let mut steady_dx12 = Startup::begin(&dir, false).unwrap();
        assert!(!steady_dx12.use_vulkan);
        steady_dx12.presented();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn vulkan_runtime_fallback_and_legacy_markers_reset_to_dx12() {
        let dir = temp_dir("fallback-and-legacy");
        fs::create_dir_all(&dir).unwrap();

        // Legacy unguarded markers must not keep a healthy DX12 machine trapped in Vulkan.
        for legacy in [b"starting-dx12".as_slice(), b"vulkan".as_slice()] {
            fs::write(dir.join("graphics-startup.state"), legacy).unwrap();
            let mut next = Startup::begin(&dir, false).unwrap();
            assert!(!next.use_vulkan);
            next.presented();
        }

        // If Vulkan returns Err and falls back to DX12, presented() must persist DX12.
        let dx12_crash = Startup::begin(&dir, false).unwrap();
        drop(dx12_crash);
        let mut fallback = Startup::begin(&dir, false).unwrap();
        assert!(fallback.use_vulkan);
        fallback.switch_to_dx12();
        assert!(!fallback.use_vulkan);
        fallback.presented();

        let mut after = Startup::begin(&dir, false).unwrap();
        assert!(!after.use_vulkan);
        after.presented();

        // If DX12 returns Err and falls back to Vulkan, a subsequent Vulkan crash
        // must still recover back to DX12 instead of sticking in Vulkan.
        let mut dx12_err = Startup::begin(&dir, false).unwrap();
        assert!(!dx12_err.use_vulkan);
        dx12_err.switch_to_vulkan();
        assert!(dx12_err.use_vulkan);
        drop(dx12_err);
        let mut recovered = Startup::begin(&dir, false).unwrap();
        assert!(!recovered.use_vulkan);
        recovered.presented();

        fs::remove_dir_all(dir).unwrap();
    }
}
