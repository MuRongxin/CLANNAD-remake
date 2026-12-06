//! Recover interrupted FAT replacements and migrate an NRO save directory once per user.
use std::{fs, io, path::Path};

pub(super) fn recover(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            recover(&path)?;
        } else if path.extension().is_some_and(|ext| ext == "cln-prev") {
            let target = path.with_extension("");
            if target.try_exists()? {
                fs::remove_file(path)?;
            } else {
                fs::rename(path, target)?;
            }
        }
    }
    Ok(())
}

pub(super) fn import(
    from: &Path,
    to: &Path,
    commit: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    const MARKER: &str = ".cln-sd-import";
    if !from.is_dir() {
        return Ok(());
    }
    let marker = to.join(MARKER);
    if !marker.try_exists()? {
        if fs::read_dir(to)?.next().transpose()?.is_some() {
            return Ok(());
        }
        fs::write(&marker, [])?;
        commit()?;
    }
    fn copy(from: &Path, to: &Path, commit: &impl Fn() -> io::Result<()>) -> io::Result<()> {
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            let dest = to.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                fs::create_dir_all(&dest)?;
                copy(&entry.path(), &dest, commit)?;
            } else if entry.file_type()?.is_file() && !dest.try_exists()? {
                let tmp = to.join(".cln-import-part");
                fs::copy(entry.path(), &tmp)?;
                fs::rename(&tmp, &dest)?;
                commit()?;
            }
        }
        Ok(())
    }
    copy(from, to, &commit)?;
    fs::remove_file(marker)?;
    commit()
}
