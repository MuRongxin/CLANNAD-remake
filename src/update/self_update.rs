//! Self-update staging, deferred-install re-verification, atomic desktop replacement,
//! and first-boot health-check rollback.
use crate::{
    atomic_write,
    manifest::{InstallKind, TrustStore},
    sha256_file, validate_safe_rel_path,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StagedGameUpdate {
    pub version: String,
    pub tag: String,
    pub platform: String,
    pub install_kind: InstallKind,
    /// Relative payload root inside `staged_dir` (e.g., `payload` directory or raw file path).
    pub payload_rel: PathBuf,
    pub is_raw_file: bool,
    /// Map of relative file path (under `payload_rel`, or single filename for raw) -> (bytes, sha256).
    pub files: BTreeMap<String, (u64, String)>,
    /// Original signed manifest envelope bytes (base64 or raw file `manifest.json` sibling) for re-verification.
    pub manifest_envelope_file: String,
    pub staged_at: String,
}

impl StagedGameUpdate {
    /// Same version can be republished with a different signed inventory.
    pub fn matches_payload(&self, version: &str, platform: &str, digest: &str) -> bool {
        self.version == version
            && self.platform == platform
            && !self.is_raw_file
            && !self.files.is_empty()
            && digest.eq_ignore_ascii_case(&inventory_digest(&self.files))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdatePlan {
    pub parent_pid: u32,
    pub install_dir: PathBuf,
    pub staged_payload_dir: PathBuf,
    pub backup_dir: PathBuf,
    pub executable_rel: PathBuf,
    /// Exact whitelist of files to swap inside `install_dir`.
    /// User saves, settings, custom art, original game dirs, HD packs, and expansions
    /// are NEVER listed here and are NEVER touched.
    pub managed_files: Vec<String>,
    /// Stale files to remove after the swap (relative to `install_dir`). Used for
    /// full macOS `.app` bundle replacement so old resources cannot break the
    /// new code signature; backed up and restored on rollback.
    #[serde(default)]
    pub stale_files: Vec<String>,
    pub health_marker: PathBuf,
    pub target_version: String,
    pub previous_version: String,
    /// Expected SHA-256 of every file in `staged_payload_dir` re-checked by updater before swap.
    pub expected_hashes: BTreeMap<String, (u64, String)>,
}

pub fn staged_root(downloads_root: &Path, version: &str) -> PathBuf {
    downloads_root.join("staged-game").join(version)
}

/// Finds the actual application root inside an unpacked desktop release directory.
/// Release tarballs/zips wrap files inside a single top-level directory like
/// `clannad-remake-v2.3.0-linux-x86_64/`.
pub fn unwrap_single_top_dir(dir: &Path) -> PathBuf {
    if let Ok(mut entries) = fs::read_dir(dir)
        && let Some(Ok(first)) = entries.next()
        && entries.next().is_none()
        && first.file_type().is_ok_and(|t| t.is_dir())
    {
        return first.path();
    }
    dir.to_path_buf()
}

fn collect_relative_hashes(
    root: &Path,
    cur: &Path,
    out: &mut BTreeMap<String, (u64, String)>,
) -> Result<()> {
    for entry in fs::read_dir(cur)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        ensure!(!ty.is_symlink(), "发行包禁止包含符号链接");
        let path = entry.path();
        if ty.is_dir() {
            collect_relative_hashes(root, &path, out)?;
        } else if ty.is_file() {
            let rel = path
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            validate_safe_rel_path(&rel)?;
            let (len, hash) = sha256_file(&path)?;
            out.insert(rel, (len, hash));
        }
    }
    Ok(())
}

/// Persists a verified downloaded & unpacked release for immediate or deferred ("稍后安装") install.
pub fn stage_verified_update(
    downloads_root: &Path,
    version: &str,
    tag: &str,
    platform: &str,
    install_kind: InstallKind,
    manifest_envelope_bytes: &[u8],
    payload_source: &Path,
    is_raw_file: bool,
) -> Result<(PathBuf, StagedGameUpdate)> {
    ensure!(
        crate::parse_semver(version).is_some() && tag == format!("v{version}"),
        "安装版本无效"
    );
    let dir = staged_root(downloads_root, version);
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    fs::create_dir_all(&dir)?;

    let mut files = BTreeMap::new();
    let payload_rel = if is_raw_file {
        let fname = payload_source
            .file_name()
            .and_then(|s| s.to_str())
            .context("暂存文件名无效")?;
        let dst = dir.join(fname);
        fs::copy(payload_source, &dst)?;
        let (len, hash) = sha256_file(&dst)?;
        files.insert(fname.to_owned(), (len, hash));
        PathBuf::from(fname)
    } else {
        let src_root = unwrap_single_top_dir(payload_source);
        let dst_dir = dir.join("payload");
        copy_tree(&src_root, &dst_dir)?;
        collect_relative_hashes(&dst_dir, &dst_dir, &mut files)?;
        ensure!(!files.is_empty(), "暂存的游戏安装包为空");
        PathBuf::from("payload")
    };

    let env_name = "manifest.envelope.json".to_owned();
    atomic_write(&dir.join(&env_name), manifest_envelope_bytes)?;

    let staged = StagedGameUpdate {
        version: version.to_owned(),
        tag: tag.to_owned(),
        platform: platform.to_owned(),
        install_kind,
        payload_rel,
        is_raw_file,
        files,
        manifest_envelope_file: env_name,
        staged_at: chrono::Utc::now().to_rfc3339(),
    };
    atomic_write(
        &dir.join("staged.json"),
        &serde_json::to_vec_pretty(&staged)?,
    )?;
    Ok((dir, staged))
}

fn inventory_digest(files: &BTreeMap<String, (u64, String)>) -> String {
    let mut inventory = String::new();
    for (name, (_, sha)) in files {
        inventory.push_str(&format!("{sha}  {name}\n"));
    }
    crate::sha256_bytes(inventory.as_bytes())
}

fn reject_links(base: &Path, rel: &Path) -> Result<()> {
    let mut p = base.to_owned();
    for component in rel.components() {
        p.push(component);
        match fs::symlink_metadata(&p) {
            Ok(m) => ensure!(!m.is_symlink(), "更新路径中包含符号链接：{}", p.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Re-verifies a deferred staged update before installing:
/// checks Ed25519 signature of the saved manifest AND exact size + SHA-256 of every staged file.
pub fn reverify_staged_update(staged_dir: &Path, trust: &TrustStore) -> Result<StagedGameUpdate> {
    let meta_bytes = fs::read(staged_dir.join("staged.json")).context("未找到已暂存的游戏更新")?;
    let staged: StagedGameUpdate = serde_json::from_slice(&meta_bytes)?;
    ensure!(
        staged.manifest_envelope_file == "manifest.envelope.json",
        "无效的暂存清单路径"
    );
    let env_bytes = fs::read(staged_dir.join(&staged.manifest_envelope_file))
        .context("暂存更新缺少签名清单")?;
    let verified = trust.verify_envelope(&env_bytes)?;
    let (release, artifact) = verified
        .manifest
        .game_for_platform(&staged.platform)
        .context("签名清单中缺少目标平台")?;
    ensure!(
        release.tag == staged.tag
            && release.tag == format!("v{}", staged.version)
            && staged_dir.file_name() == Some(std::ffi::OsStr::new(&staged.version))
            && artifact.install_kind == staged.install_kind,
        "暂存更新与签名清单不匹配"
    );
    ensure!(!staged.files.is_empty(), "暂存更新文件列表为空");
    if staged.is_raw_file {
        let file = artifact
            .inner
            .as_ref()
            .or_else(|| artifact.files.first())
            .context("缺少安装文件")?;
        ensure!(
            staged.files.len() == 1
                && staged.payload_rel == Path::new(&file.name)
                && staged
                    .files
                    .get(&file.name)
                    .is_some_and(|(len, sha)| (file.bytes == 0 || file.bytes == *len)
                        && sha.eq_ignore_ascii_case(&file.sha256)),
            "安装包与签名清单不匹配"
        );
    } else {
        ensure!(
            staged.payload_rel == Path::new("payload")
                && artifact
                    .payload_sha256
                    .as_ref()
                    .is_some_and(|d| d.eq_ignore_ascii_case(&inventory_digest(&staged.files))),
            "安装文件列表与签名清单不匹配，请重新下载或手动安装"
        );
    }
    for (rel, (expected_len, expected_sha)) in &staged.files {
        let mut relative = validate_safe_rel_path(rel)?;
        if !staged.is_raw_file {
            relative = staged.payload_rel.join(relative);
        }
        reject_links(staged_dir, &relative)?;
        let path = staged_dir.join(relative);
        let (actual_len, actual_sha) =
            sha256_file(&path).with_context(|| format!("暂存文件缺失：{rel}"))?;
        ensure!(
            actual_len == *expected_len && actual_sha.eq_ignore_ascii_case(expected_sha),
            "暂存更新文件校验失败（已损坏或被修改）：{rel}"
        );
    }
    Ok(staged)
}

/// Builds a desktop `UpdatePlan` from a re-verified staged update.
pub fn build_desktop_plan(
    staged_dir: &Path,
    staged: &StagedGameUpdate,
    install_dir: &Path,
    executable_rel: PathBuf,
    previous_version: &str,
) -> Result<UpdatePlan> {
    ensure!(!staged.is_raw_file, "桌面更新需要解压后的目录载荷");
    let payload_dir = staged_dir.join(&staged.payload_rel);
    ensure!(
        payload_dir.join(&executable_rel).is_file(),
        "新版安装包缺少可执行程序 {}",
        executable_rel.display()
    );
    let managed_files: Vec<String> = staged.files.keys().cloned().collect();
    let backup_dir = install_dir.join(".previous-version");
    let health_marker = staged_dir.join("boot-healthy.marker");
    let _ = fs::remove_file(&health_marker);

    Ok(UpdatePlan {
        parent_pid: std::process::id(),
        install_dir: install_dir.to_path_buf(),
        staged_payload_dir: payload_dir,
        backup_dir,
        executable_rel,
        managed_files,
        stale_files: Vec::new(),
        health_marker,
        target_version: staged.version.clone(),
        previous_version: previous_version.to_owned(),
        expected_hashes: staged.files.clone(),
    })
}

/// Called by the newly launched game binary once startup self-checks pass.
pub fn confirm_update_boot_healthy(health_marker: &Path, version: &str) -> Result<()> {
    atomic_write(health_marker, version.as_bytes())
}

/// Executes the transactional desktop swap + relaunch + boot-health check + rollback.
/// Used by `clannad-updater` and directly unit-testable via `launch_app` injection.
pub fn execute_desktop_plan<F>(
    plan: &UpdatePlan,
    health_timeout: Duration,
    mut launch_app: F,
) -> Result<bool>
where
    F: FnMut(&Path, Option<&Path>) -> Result<Option<std::process::Child>>,
{
    ensure!(
        plan.managed_files.iter().eq(plan.expected_hashes.keys())
            && plan
                .expected_hashes
                .contains_key(plan.executable_rel.to_str().context("启动文件名无效")?)
            && plan.backup_dir == plan.install_dir.join(".previous-version"),
        "更新计划与安装文件不符"
    );
    // Stale-file pruning is restricted to the macOS application bundle that
    // contains the executable. It must never remove unrelated files from the
    // installation directory (for example /Applications).
    let bundle = plan
        .executable_rel
        .components()
        .next()
        .and_then(|component| component.as_os_str().to_str())
        .filter(|name| name.ends_with(".app"));
    ensure!(
        plan.stale_files.is_empty() || bundle.is_some(),
        "更新计划包含无效的清理范围"
    );
    for rel in &plan.stale_files {
        let relative = validate_safe_rel_path(rel)?;
        ensure!(
            bundle.is_some_and(|name| rel.split('/').next() == Some(name)),
            "更新计划包含无效的清理路径：{rel}"
        );
        ensure!(
            !plan.expected_hashes.contains_key(rel)
                && !relative.starts_with(".previous-version"),
            "更新计划包含保留路径：{rel}"
        );
        reject_links(&plan.install_dir, &relative)?;
    }
    // 1. Re-verify every staged file before touching install_dir!
    for (rel, (expected_len, expected_sha)) in &plan.expected_hashes {
        let relative = validate_safe_rel_path(rel)?;
        ensure!(!relative.starts_with(".previous-version"), "保留的更新路径");
        reject_links(&plan.install_dir, &relative)?;
        reject_links(&plan.staged_payload_dir, &relative)?;
        let src = plan.staged_payload_dir.join(rel);
        let (len, sha) =
            sha256_file(&src).with_context(|| format!("安装前校验失败，缺少文件：{rel}"))?;
        ensure!(
            len == *expected_len && sha.eq_ignore_ascii_case(expected_sha),
            "安装前校验失败：{rel}"
        );
    }

    // 2. Verify write access to install_dir without modifying existing files yet.
    let probe = plan
        .install_dir
        .join(format!(".update-write-probe-{}", std::process::id()));
    fs::File::create_new(&probe).context("游戏安装目录不可写，请检查目录权限")?;
    let _ = fs::remove_file(&probe);

    // 3. Back up ONLY the managed files that currently exist in install_dir.
    if plan.backup_dir.exists() {
        fs::remove_dir_all(&plan.backup_dir)?;
    }
    fs::create_dir_all(&plan.backup_dir)?;
    let mut backed_up = Vec::new();
    let mut newly_created = Vec::new();
    let mut stale_backed_up = Vec::new();

    for rel in &plan.managed_files {
        let cur = plan.install_dir.join(rel);
        if cur.is_file() {
            let bak = plan.backup_dir.join(rel);
            if let Some(p) = bak.parent() {
                fs::create_dir_all(p)?;
            }
            fs::copy(&cur, &bak)?;
            backed_up.push(rel.clone());
        } else {
            newly_created.push(rel.clone());
        }
    }
    for rel in &plan.stale_files {
        let cur = plan.install_dir.join(rel);
        if cur.is_file() {
            let bak = plan.backup_dir.join(rel);
            if let Some(p) = bak.parent() {
                fs::create_dir_all(p)?;
            }
            fs::copy(&cur, &bak)?;
            stale_backed_up.push(rel.clone());
        }
    }

    let replace = |src: &Path, dst: &Path, expected: Option<&(u64, String)>| -> Result<()> {
        let tmp = dst.with_file_name(format!(".clannad-update-{}.tmp", std::process::id()));
        fs::File::create_new(&tmp)?;
        let result = (|| -> Result<()> {
            fs::copy(src, &tmp)?;
            if let Some(hash) = expected {
                ensure!(
                    &sha256_file(&tmp)? == hash,
                    "写入后校验失败：{}",
                    dst.display()
                );
            }
            fs::rename(&tmp, dst)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    };
    let rollback = || -> Result<()> {
        for rel in &newly_created {
            let path = plan.install_dir.join(rel);
            if path.is_file() {
                fs::remove_file(path)?;
            }
        }
        for rel in &backed_up {
            replace(
                &plan.backup_dir.join(rel),
                &plan.install_dir.join(rel),
                None,
            )
            .with_context(|| {
                format!(
                    "恢复旧文件失败，备份位于 {}：{rel}",
                    plan.backup_dir.display()
                )
            })?;
        }
        for rel in &stale_backed_up {
            replace(
                &plan.backup_dir.join(rel),
                &plan.install_dir.join(rel),
                None,
            )
            .with_context(|| {
                format!(
                    "恢复旧版本文件失败，备份位于 {}：{rel}",
                    plan.backup_dir.display()
                )
            })?;
        }
        Ok(())
    };

    // 4. Copy staged files into install_dir via per-file atomic rename.
    for rel in &plan.managed_files {
        let src = plan.staged_payload_dir.join(rel);
        let dst = plan.install_dir.join(rel);
        let res: Result<()> = (|| {
            if let Some(p) = dst.parent() {
                fs::create_dir_all(p)?;
            }
            replace(&src, &dst, plan.expected_hashes.get(rel))
        })();
        if let Err(err) = res {
            rollback()?;
            return Err(err).context("替换程序文件失败，已自动回退到旧版本");
        }
    }

    // 4b. Remove stale files belonging to the old application bundle.
    for rel in &plan.stale_files {
        let path = plan.install_dir.join(rel);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                rollback()?;
                return Err(err)
                    .with_context(|| format!("清理旧版本文件失败：{rel}"))
                    .context("清理旧版本文件失败，已自动回退到旧版本");
            }
        }
        // Best-effort pruning of now-empty directories inside the bundle.
        if let Some(root) = bundle {
            let bundle_root = plan.install_dir.join(root);
            let mut parent = path.parent();
            while let Some(dir) = parent {
                if dir == bundle_root || !dir.starts_with(&bundle_root) {
                    break;
                }
                if fs::remove_dir(dir).is_err() {
                    break;
                }
                parent = dir.parent();
            }
        }
    }

    // 5. Launch the new executable with `--verify-update <health_marker>` and wait for confirmation.
    let _ = fs::remove_file(&plan.health_marker);
    let exe = plan.install_dir.join(&plan.executable_rel);
    let Ok(mut child) = launch_app(&exe, Some(&plan.health_marker)) else {
        rollback()?;
        launch_app(&exe, None).context("恢复后无法启动旧版")?;
        return Ok(false);
    };

    let deadline = Instant::now() + health_timeout;
    let healthy = loop {
        if let Ok(text) = fs::read_to_string(&plan.health_marker)
            && text.trim() == plan.target_version
        {
            break true;
        }
        if let Some(proc) = child.as_mut()
            && proc.try_wait()?.is_some()
        {
            break false;
        }
        if Instant::now() >= deadline {
            if let Some(proc) = child.as_mut() {
                if let Err(err) = proc.kill()
                    && proc.try_wait()?.is_none()
                {
                    return Err(err).context("新版仍在运行，无法安全回退");
                }
                proc.wait()?;
            }
            break false;
        }
        std::thread::sleep(Duration::from_millis(50));
    };

    if healthy {
        let _ = fs::remove_dir_all(&plan.backup_dir);
        let _ = fs::remove_file(&plan.health_marker);
        Ok(true)
    } else {
        // First boot failed or crashed before confirming healthy -> automatic rollback!
        rollback()?;
        launch_app(&exe, None).context("恢复后无法启动旧版")?;
        Ok(false)
    }
}

fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        ensure!(!ty.is_symlink(), "禁止复制符号链接");
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_tree(&entry.path(), &dst_path)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), &dst_path)?;
            #[cfg(unix)]
            if let Ok(meta) = entry.metadata() {
                let _ = fs::set_permissions(&dst_path, meta.permissions());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::sign_payload_pkcs8;
    use ring::{rand::SystemRandom, signature::KeyPair};

    fn test_signed_env() -> (Vec<u8>, TrustStore) {
        let rng = SystemRandom::new();
        let pkcs8 = ring::signature::Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pub_bytes: [u8; 32] = kp.public_key().as_ref().try_into().unwrap();
        let trust = TrustStore::with_key("k1", pub_bytes);
        let mut m = crate::manifest::tests::sample_manifest();
        let digest = inventory_digest(&BTreeMap::from([
            (
                "clannad-remake".into(),
                (16, crate::sha256_bytes(b"NEW-BINARY-2.3.0")),
            ),
            (
                "README-Linux.txt".into(),
                (6, crate::sha256_bytes(b"readme")),
            ),
        ]));
        m.releases
            .get_mut("v2.3.0")
            .unwrap()
            .artifacts
            .get_mut("linux-x86_64")
            .unwrap()
            .payload_sha256 = Some(digest);
        let env =
            sign_payload_pkcs8("k1", pkcs8.as_ref(), serde_json::to_string(&m).unwrap()).unwrap();
        (env, trust)
    }

    #[test]
    fn deferred_install_reverify_swap_rollback_and_user_data_preservation() {
        let root = std::env::temp_dir().join(format!("clannad-selfupd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let install_dir = root.join("install");
        let downloads_dir = root.join("downloads");
        let unpacked = root.join("unpacked/clannad-remake-v2.3.0-linux-x86_64");
        fs::create_dir_all(&install_dir).unwrap();
        fs::create_dir_all(&unpacked).unwrap();

        // Existing install + user files that MUST NOT be touched!
        fs::write(install_dir.join("clannad-remake"), b"OLD-BINARY-2.2.1").unwrap();
        fs::create_dir_all(install_dir.join("saves")).unwrap();
        fs::write(install_dir.join("saves/slot-1.json"), b"PLAYER-SAVE").unwrap();

        // New release payload.
        fs::write(unpacked.join("clannad-remake"), b"NEW-BINARY-2.3.0").unwrap();
        fs::write(unpacked.join("README-Linux.txt"), b"readme").unwrap();

        let (env, trust) = test_signed_env();
        let (staged_dir, _) = stage_verified_update(
            &downloads_dir,
            "2.3.0",
            "v2.3.0",
            "linux-x86_64",
            InstallKind::DesktopLinux,
            &env,
            &root.join("unpacked"),
            false,
        )
        .unwrap();

        // Deferred install: re-verifies cleanly.
        let verified = reverify_staged_update(&staged_dir, &trust).unwrap();
        let current = inventory_digest(&verified.files);
        assert!(verified.matches_payload("2.3.0", "linux-x86_64", &current));
        assert!(!verified.matches_payload("2.3.0", "linux-x86_64", &"a".repeat(64)));
        assert!(!verified.matches_payload("2.3.0", "windows-x64", &current));
        let plan = build_desktop_plan(
            &staged_dir,
            &verified,
            &install_dir,
            PathBuf::from("clannad-remake"),
            "2.2.1",
        )
        .unwrap();

        // Case 1: New binary crashes before writing health marker -> MUST roll back to OLD-BINARY!
        let ok = execute_desktop_plan(&plan, Duration::from_millis(120), |_, _| Ok(None)).unwrap();
        assert!(!ok);
        assert_eq!(
            fs::read(install_dir.join("clannad-remake")).unwrap(),
            b"OLD-BINARY-2.2.1"
        );
        assert_eq!(
            fs::read(install_dir.join("saves/slot-1.json")).unwrap(),
            b"PLAYER-SAVE"
        );
        assert!(!install_dir.join("README-Linux.txt").exists());

        #[cfg(target_os = "linux")]
        {
            let mut timed = plan.clone();
            let exe = staged_dir.join("payload/clannad-remake");
            fs::copy("/bin/sleep", &exe).unwrap();
            timed
                .expected_hashes
                .insert("clannad-remake".into(), sha256_file(&exe).unwrap());
            let mut pid = None;
            assert!(
                !execute_desktop_plan(&timed, Duration::from_millis(80), |path, marker| {
                    if marker.is_none() {
                        return Ok(None);
                    }
                    let child = std::process::Command::new(path).arg("5").spawn()?;
                    pid = Some(child.id());
                    Ok(Some(child))
                })
                .unwrap()
            );
            assert!(!Path::new(&format!("/proc/{}", pid.unwrap())).exists());
            assert_eq!(
                fs::read(install_dir.join("clannad-remake")).unwrap(),
                b"OLD-BINARY-2.2.1"
            );
            fs::write(exe, b"NEW-BINARY-2.3.0").unwrap();
        }
        // Case 2: New binary starts and confirms boot healthy -> swap completes!
        let ok2 = execute_desktop_plan(&plan, Duration::from_secs(2), |_, marker| {
            if let Some(m) = marker {
                confirm_update_boot_healthy(m, "2.3.0")?;
            }
            Ok(None)
        })
        .unwrap();
        assert!(ok2);
        assert_eq!(
            fs::read(install_dir.join("clannad-remake")).unwrap(),
            b"NEW-BINARY-2.3.0"
        );
        assert_eq!(
            fs::read(install_dir.join("saves/slot-1.json")).unwrap(),
            b"PLAYER-SAVE"
        );
        assert!(!plan.backup_dir.exists());

        // Case 3: Tampered staged file must be rejected by deferred re-verification!
        fs::write(staged_dir.join("payload/clannad-remake"), b"TAMPERED").unwrap();
        assert!(reverify_staged_update(&staged_dir, &trust).is_err());

        let mut altered = verified;
        altered.files.insert(
            "clannad-remake".into(),
            (8, crate::sha256_bytes(b"TAMPERED")),
        );
        fs::write(
            staged_dir.join("staged.json"),
            serde_json::to_vec(&altered).unwrap(),
        )
        .unwrap();
        assert!(reverify_staged_update(&staged_dir, &trust).is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn macos_bundle_plan_prunes_stale_files_and_restores_them_on_rollback() {
        let root = std::env::temp_dir().join(format!("clannad-selfupd-bundle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let install = root.join("install");
        let staged = root.join("staged");
        let payload = staged.join("payload");
        let bundle = "CLANNAD.app";
        let exe_rel = "CLANNAD.app/Contents/MacOS/clannad-remake";
        let keep_rel = "CLANNAD.app/Contents/Resources/keep.png";
        let stale_rel = "CLANNAD.app/Contents/Resources/old.png";
        fs::create_dir_all(install.join("CLANNAD.app/Contents/MacOS")).unwrap();
        fs::create_dir_all(install.join("CLANNAD.app/Contents/Resources")).unwrap();
        fs::create_dir_all(payload.join("CLANNAD.app/Contents/MacOS")).unwrap();
        fs::create_dir_all(payload.join("CLANNAD.app/Contents/Resources")).unwrap();

        fs::write(install.join(exe_rel), b"OLD-EXE").unwrap();
        fs::write(install.join(keep_rel), b"old-keep").unwrap();
        fs::write(install.join(stale_rel), b"old-stale").unwrap();
        // Unrelated file outside the bundle must survive.
        fs::write(install.join("notes.txt"), b"user notes").unwrap();

        fs::write(payload.join(exe_rel), b"NEW-EXE").unwrap();
        fs::write(payload.join(keep_rel), b"new-keep").unwrap();
        let expected = BTreeMap::from([
            (
                exe_rel.to_owned(),
                sha256_file(&payload.join(exe_rel)).unwrap(),
            ),
            (
                keep_rel.to_owned(),
                sha256_file(&payload.join(keep_rel)).unwrap(),
            ),
        ]);
        let make_plan = || UpdatePlan {
            parent_pid: 0,
            install_dir: install.clone(),
            staged_payload_dir: payload.clone(),
            backup_dir: install.join(".previous-version"),
            executable_rel: PathBuf::from(exe_rel),
            managed_files: expected.keys().cloned().collect(),
            stale_files: vec![stale_rel.to_owned()],
            health_marker: staged.join("boot-healthy.marker"),
            target_version: "2.3.0".into(),
            previous_version: "2.2.1".into(),
            expected_hashes: expected.clone(),
        };

        // Failure before the new app confirms healthy rolls back the executable, the
        // replaced resource and the removed stale file, leaving unrelated data alone.
        let plan = make_plan();
        let ok = execute_desktop_plan(&plan, Duration::from_millis(80), |_, _| Ok(None)).unwrap();
        assert!(!ok);
        assert_eq!(fs::read(install.join(exe_rel)).unwrap(), b"OLD-EXE");
        assert_eq!(fs::read(install.join(keep_rel)).unwrap(), b"old-keep");
        assert_eq!(fs::read(install.join(stale_rel)).unwrap(), b"old-stale");
        assert_eq!(fs::read(install.join("notes.txt")).unwrap(), b"user notes");

        // Success replaces the bundle files, prunes the stale file, and removes the backup.
        let plan = make_plan();
        let ok = execute_desktop_plan(&plan, Duration::from_secs(2), |_, marker| {
            if let Some(marker) = marker {
                confirm_update_boot_healthy(marker, "2.3.0")?;
            }
            Ok(None)
        })
        .unwrap();
        assert!(ok);
        assert_eq!(fs::read(install.join(exe_rel)).unwrap(), b"NEW-EXE");
        assert_eq!(fs::read(install.join(keep_rel)).unwrap(), b"new-keep");
        assert!(!install.join(stale_rel).exists());
        assert_eq!(fs::read(install.join("notes.txt")).unwrap(), b"user notes");
        assert!(!plan.backup_dir.exists());

        // Stale paths must stay inside the app bundle that contains the executable.
        let mut bad = make_plan();
        bad.stale_files = vec!["notes.txt".into()];
        bad.managed_files = bad.expected_hashes.keys().cloned().collect();
        assert!(execute_desktop_plan(&bad, Duration::from_millis(10), |_, _| Ok(None)).is_err());
        assert_eq!(fs::read(install.join("notes.txt")).unwrap(), b"user notes");
        let _ = fs::remove_dir_all(root);
    }
}
