//! Generalized content hot-update overlay store with atomic groups,
//! add/replace/retract operations, capability gating, GC, and first-load rollback.
use crate::{
    WorkId, atomic_write, engine_supports_capabilities, manifest::EffectiveTiming, sha256_bytes,
    sha256_file, valid_sha256_hex, validate_safe_rel_path, version_satisfies,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    StandardArt,
    ArtQ98,
    ArtThumbnail,
    ArtLayout,
    UiAsset,
    UiText,
    CgGalleryCatalog,
    CgGalleryPeople,
    MusicRoomCatalog,
    AchievementCatalog,
    CreditsData,
    Captions,
    AlbumCovers,
    TextOverride,
    AudioBinding,
    AudioFile,
    MovieFile,
    MovieSubtitle,
    DirectionScript,
    StoryScript,
    Checkpoints,
    TimelineCatalog,
    TimelineScenes,
    TimelineLayout,
}

impl AssetKind {
    pub fn default_timing(self) -> EffectiveTiming {
        match self {
            Self::StandardArt | Self::ArtQ98 | Self::ArtThumbnail | Self::ArtLayout => {
                EffectiveTiming::NextRenderAfterTransition
            }
            Self::UiAsset
            | Self::UiText
            | Self::CgGalleryCatalog
            | Self::CgGalleryPeople
            | Self::MusicRoomCatalog
            | Self::AchievementCatalog
            | Self::CreditsData
            | Self::TimelineLayout => EffectiveTiming::NextViewOpen,
            Self::Captions
            | Self::AlbumCovers
            | Self::TextOverride
            | Self::AudioBinding
            | Self::AudioFile
            | Self::MovieFile
            | Self::MovieSubtitle => EffectiveTiming::NextSceneOrPlayback,
            Self::DirectionScript
            | Self::StoryScript
            | Self::Checkpoints
            | Self::TimelineCatalog
            | Self::TimelineScenes => EffectiveTiming::ReturnToTitleAfterSaveCheck,
        }
    }

    pub fn requires_save_gate(self) -> bool {
        matches!(
            self,
            Self::DirectionScript
                | Self::StoryScript
                | Self::Checkpoints
                | Self::TimelineCatalog
                | Self::TimelineScenes
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationKind {
    Add,
    Replace,
    Retract,
}

/// Optional metadata required when adding a brand-new artwork resource dynamically.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtMetadata {
    pub resource: String,
    pub size: [u32; 2],
    pub sprite_rect: [f32; 4],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentOperation {
    pub op: OperationKind,
    pub kind: AssetKind,
    /// Canonical relative asset path (e.g., `assets/art/chapter-one/CGNG10.png`
    /// or `assets/story/native-captions.json`).
    pub path: String,
    /// Required for `Add` and `Replace`; omitted or null for `Retract`.
    #[serde(default)]
    pub sha256: Option<String>,
    /// Optional source PNG hash for HD cache re-matching (e.g., when updating Q98 alongside PNG).
    #[serde(default)]
    pub source_sha256: Option<String>,
    #[serde(default)]
    pub art_meta: Option<ArtMetadata>,
    #[serde(default)]
    pub effective_timing: Option<EffectiveTiming>,
}

impl ContentOperation {
    pub fn timing(&self) -> EffectiveTiming {
        self.effective_timing
            .map_or(self.kind.default_timing(), |t| {
                t.max(self.kind.default_timing())
            })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentGroup {
    pub id: String,
    #[serde(default)]
    pub description: String,
    pub operations: Vec<ContentOperation>,
}

impl ContentGroup {
    pub fn effective_timing(&self) -> EffectiveTiming {
        self.operations
            .iter()
            .map(ContentOperation::timing)
            .max()
            .unwrap_or(EffectiveTiming::NextRenderAfterTransition)
    }

    pub fn requires_save_gate(&self) -> bool {
        self.operations
            .iter()
            .any(|op| op.kind.requires_save_gate())
    }
}

/// Inner `content.json` manifest shipped inside every content patch archive.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentPackManifest {
    pub schema: u32,
    pub work: WorkId,
    pub revision: u32,
    pub min_engine_version: String,
    #[serde(default)]
    pub max_engine_version: Option<String>,
    #[serde(default)]
    pub required_capabilities: Vec<String>,
    pub groups: Vec<ContentGroup>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveEntry {
    pub kind: AssetKind,
    pub path: String,
    pub revision: u32,
    pub group_id: String,
    pub sha256: String,
    #[serde(default)]
    pub source_sha256: Option<String>,
    #[serde(default)]
    pub art_meta: Option<ArtMetadata>,
    pub effective_timing: EffectiveTiming,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ActiveContentState {
    pub schema: u32,
    pub work: Option<WorkId>,
    pub highest_revision: u32,
    #[serde(default)]
    pub incomplete_revisions: std::collections::BTreeSet<u32>,
    /// Downloaded and verified, but no attempt to activate on title yet.
    #[serde(default)]
    pub awaiting_title: bool,
    /// An inactive expansion cannot be tested until its first frame is requested.
    #[serde(default)]
    pub awaiting_work: bool,
    /// Per-path highest seen revision (including retractions so older patches cannot resurrect retracted fixes).
    #[serde(default)]
    pub path_revisions: BTreeMap<String, u32>,
    #[serde(default)]
    pub entries: BTreeMap<String, ActiveEntry>,
    /// Watchdog flag: set true on commit, cleared after first successful load.
    #[serde(default)]
    pub pending_verify: bool,
}

#[derive(Debug, Clone)]
pub struct GroupReport {
    pub group_id: String,
    pub applied: bool,
    pub timing: EffectiveTiming,
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ApplyReport {
    pub work: WorkId,
    pub revision: u32,
    pub applied_groups: Vec<GroupReport>,
    pub skipped_groups: Vec<GroupReport>,
    pub latest_timing: Option<EffectiveTiming>,
    pub needs_title_switch: bool,
}

/// Rejects executable payloads (ELF, PE/MZ, Mach-O, shebang scripts) inside content packs.
fn ensure_non_executable_payload(path: &str, bytes: &[u8]) -> Result<()> {
    let bad = bytes.starts_with(b"\x7fELF")
        || bytes.starts_with(b"MZ")
        || bytes.starts_with(b"\xfe\xed\xfa\xce")
        || bytes.starts_with(b"\xfe\xed\xfa\xcf")
        || bytes.starts_with(b"\xce\xfa\xed\xfe")
        || bytes.starts_with(b"\xcf\xfa\xed\xfe")
        || bytes.starts_with(b"\xca\xfe\xba\xbe")
        || bytes.starts_with(b"#!");
    ensure!(!bad, "内容包禁止包含可执行程序或脚本：{path}");
    Ok(())
}

pub struct ContentOverlayStore {
    root: PathBuf,
    work: WorkId,
}

pub enum TitleActivation<T> {
    Ready(T),
    Rejected {
        previous: ActiveContentState,
        error: anyhow::Error,
    },
}

impl ContentOverlayStore {
    pub fn new(content_root: &Path, work: WorkId) -> Self {
        Self {
            root: content_root.join(work.as_str()),
            work,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.root
    }

    fn active_path(&self) -> PathBuf {
        self.root.join("active.json")
    }

    fn previous_path(&self) -> PathBuf {
        self.root.join("previous.json")
    }

    fn blobs_dir(&self) -> PathBuf {
        self.root.join("blobs")
    }

    pub fn blob_path(&self, sha256: &str) -> PathBuf {
        self.blobs_dir().join(sha256)
    }

    pub fn previous_verified(&self) -> Result<ActiveContentState> {
        let previous: ActiveContentState =
            serde_json::from_slice(&fs::read(self.previous_path())?)?;
        ensure!(
            previous.work.as_ref() == Some(&self.work) && self.verify_state_blobs(&previous)?,
            "旧内容清单损坏"
        );
        Ok(previous)
    }

    pub fn begin_activation(&self, state: &ActiveContentState) -> Result<()> {
        let mut next = state.clone();
        next.awaiting_title = false;
        next.awaiting_work = false;
        next.pending_verify = true;
        atomic_write(&self.active_path(), &serde_json::to_vec_pretty(&next)?)
    }

    /// Only arm crash recovery after the runtime is ready. An I/O error leaves
    /// the candidate awaiting the next title visit, on disk and in memory.
    pub fn finish_title_preparation<T>(
        &self,
        candidate: &ActiveContentState,
        prepared: Result<T>,
    ) -> Result<TitleActivation<T>> {
        ensure!(
            candidate.awaiting_title && candidate.work.as_ref() == Some(&self.work),
            "剧情更新与当前作品不匹配"
        );
        match prepared {
            Ok(runtime) => {
                self.begin_activation(candidate)?;
                Ok(TitleActivation::Ready(runtime))
            }
            Err(error) if error.is::<std::io::Error>() => Err(error),
            Err(error) => {
                let previous = self.previous_verified()?;
                atomic_write(&self.active_path(), &serde_json::to_vec_pretty(&previous)?)?;
                Ok(TitleActivation::Rejected { previous, error })
            }
        }
    }

    fn read_state(&self, path: &Path) -> Result<Option<ActiveContentState>> {
        match fs::read(path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn empty_state(&self) -> ActiveContentState {
        ActiveContentState {
            schema: 1,
            work: Some(self.work.clone()),
            ..Default::default()
        }
    }

    /// Loads current active content state; if the previous boot failed before
    /// `confirm_healthy()` ran, automatically rolls back to `previous.json`.
    pub fn load_with_recovery(&self) -> Result<(ActiveContentState, bool)> {
        match self.read_state(&self.active_path()) {
            Ok(None) => return Ok((self.empty_state(), false)),
            Ok(Some(state))
                if (!state.pending_verify || state.awaiting_title || state.awaiting_work)
                    && self.verify_state_blobs(&state)? =>
            {
                return Ok((state, false));
            }
            Err(e) if e.is::<std::io::Error>() => return Err(e),
            _ => {}
        }
        // A failed launch or corrupt content is recoverable. A busy or
        // unreadable filesystem must not overwrite either manifest.
        let mut previous = match self.read_state(&self.previous_path()) {
            Ok(Some(state)) if self.verify_state_blobs(&state)? => state,
            Err(e) if e.is::<std::io::Error>() => return Err(e),
            _ => self.empty_state(),
        };
        previous.pending_verify = false;
        atomic_write(&self.active_path(), &serde_json::to_vec_pretty(&previous)?)?;
        Ok((previous, true))
    }

    pub fn recorded_revision(&self) -> u32 {
        fs::read(self.active_path())
            .ok()
            .and_then(|b| serde_json::from_slice::<ActiveContentState>(&b).ok())
            .filter(|s| s.work.as_ref() == Some(&self.work))
            .map_or(0, |s| s.highest_revision)
    }

    pub fn load_checked(&self) -> Result<ActiveContentState> {
        let Some(state) = self.read_state(&self.active_path())? else {
            return Ok(self.empty_state());
        };
        ensure!(self.verify_state_blobs(&state)?, "当前内容清单损坏");
        Ok(state)
    }

    pub fn load_readonly(&self) -> ActiveContentState {
        self.load_checked().unwrap_or_else(|_| self.empty_state())
    }

    pub fn confirm_healthy(&self) -> Result<()> {
        let mut state = self.load_checked()?;
        if state.pending_verify && !state.awaiting_title && !state.awaiting_work {
            state.pending_verify = false;
            atomic_write(&self.active_path(), &serde_json::to_vec_pretty(&state)?)?;
        }
        Ok(())
    }

    pub fn read_entry_bytes(
        &self,
        state: &ActiveContentState,
        path: &str,
    ) -> Result<Option<Vec<u8>>> {
        let Some(entry) = state.entries.get(path) else {
            return Ok(None);
        };
        let blob = self.blob_path(&entry.sha256);
        let bytes = fs::read(&blob).with_context(|| format!("内容资源缺失：{path}"))?;
        ensure!(
            sha256_bytes(&bytes).eq_ignore_ascii_case(&entry.sha256),
            "内容资源校验失败：{path}"
        );
        Ok(Some(bytes))
    }

    fn verify_state_blobs(&self, state: &ActiveContentState) -> Result<bool> {
        if state.work.as_ref() != Some(&self.work) {
            return Ok(false);
        }
        for entry in state.entries.values() {
            if !valid_sha256_hex(&entry.sha256) {
                return Ok(false);
            }
            match sha256_file(&self.blob_path(&entry.sha256)) {
                Ok((_, hash)) if hash.eq_ignore_ascii_case(&entry.sha256) => {}
                Err(e)
                    if !e
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
                {
                    return Err(e);
                }
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    /// Validates and applies an unpacked content pack directory (`content.json` + payload files).
    ///
    /// - Groups are committed atomically: if a group fails validation (missing file,
    ///   bad hash, or rejected by `group_gate` such as save compatibility check), that
    ///   group stays on its previous version while independent valid groups still commit.
    /// - Sets `pending_verify = true` so a crash on first load triggers automatic rollback.
    pub fn apply_unpacked_pack<F>(
        &self,
        unpacked_dir: &Path,
        engine_version: &str,
        mut group_gate: F,
    ) -> Result<ApplyReport>
    where
        F: FnMut(&ContentGroup, &ActiveContentState, &BTreeMap<String, Vec<u8>>) -> Result<()>,
    {
        let manifest_bytes =
            fs::read(unpacked_dir.join("content.json")).context("内容更新包缺少 content.json")?;
        let manifest: ContentPackManifest =
            serde_json::from_slice(&manifest_bytes).context("content.json 格式无效")?;
        ensure!(manifest.schema == 1, "不支持的内容包 schema 版本");
        ensure!(manifest.work == self.work, "内容包不适用于当前作品");
        ensure!(manifest.revision > 0, "内容包修订号无效");
        ensure!(
            version_satisfies(
                engine_version,
                Some(&manifest.min_engine_version),
                manifest.max_engine_version.as_deref()
            ),
            "此内容更新需要游戏程序 v{} 及以上版本，请先升级游戏本体",
            manifest.min_engine_version
        );
        let missing_caps = engine_supports_capabilities(&manifest.required_capabilities);
        ensure!(
            missing_caps.is_empty(),
            "当前游戏程序缺少所需能力（{}），请升级游戏本体",
            missing_caps.join(", ")
        );
        ensure!(!manifest.groups.is_empty(), "内容包不包含任何更新组");

        fs::create_dir_all(self.blobs_dir())?;
        let current = self.load_checked()?;
        let mut next = current.clone();
        next.schema = 1;
        next.work = Some(self.work.clone());

        let mut applied_groups = Vec::new();
        let mut skipped_groups = Vec::new();

        for group in &manifest.groups {
            let timing = group.effective_timing();
            let result = self.evaluate_group(
                unpacked_dir,
                manifest.revision,
                group,
                &next,
                &mut group_gate,
            );
            match result {
                Ok((updated_state, new_blobs)) => {
                    next = updated_state;
                    // Later groups can reference accepted blobs, but the active
                    // manifest stays unchanged until all groups have been checked.
                    for (hash, bytes) in new_blobs {
                        let dest = self.blob_path(&hash);
                        if !sha256_file(&dest).is_ok_and(|(_, actual)| actual == hash) {
                            atomic_write(&dest, &bytes)?;
                        }
                    }
                    applied_groups.push(GroupReport {
                        group_id: group.id.clone(),
                        applied: true,
                        timing,
                        reason: None,
                    });
                }
                Err(err) => {
                    skipped_groups.push(GroupReport {
                        group_id: group.id.clone(),
                        applied: false,
                        timing,
                        reason: Some(err.to_string()),
                    });
                }
            }
        }

        if applied_groups.is_empty() {
            let reasons: Vec<_> = skipped_groups
                .iter()
                .filter_map(|g| g.reason.as_deref())
                .collect();
            bail!(
                "未能启用任何内容更新组：{}",
                if reasons.is_empty() {
                    "全部组被跳过".to_owned()
                } else {
                    reasons.join("；")
                }
            );
        }

        // Keep the last activated state across a series of deferred patches.
        let mut prev_saved = if current.pending_verify {
            self.previous_verified()?
        } else {
            current
        };
        prev_saved.pending_verify = false;
        atomic_write(
            &self.previous_path(),
            &serde_json::to_vec_pretty(&prev_saved)?,
        )?;

        next.highest_revision = next.highest_revision.max(manifest.revision);
        if skipped_groups.is_empty() {
            next.incomplete_revisions.remove(&manifest.revision);
        } else {
            next.incomplete_revisions.insert(manifest.revision);
        }
        let latest_timing = applied_groups.iter().map(|g| g.timing).max();
        next.awaiting_title |=
            latest_timing.is_some_and(|t| t >= EffectiveTiming::ReturnToTitleAfterSaveCheck);
        let needs_title_switch = next.awaiting_title;
        next.awaiting_work = self.work != WorkId::Main;
        next.pending_verify = true;
        atomic_write(&self.active_path(), &serde_json::to_vec_pretty(&next)?)?;
        self.gc_blobs(&next, &prev_saved);

        Ok(ApplyReport {
            work: self.work.clone(),
            revision: manifest.revision,
            applied_groups,
            skipped_groups,
            latest_timing,
            needs_title_switch,
        })
    }

    fn evaluate_group<F>(
        &self,
        unpacked_dir: &Path,
        revision: u32,
        group: &ContentGroup,
        base_state: &ActiveContentState,
        group_gate: &mut F,
    ) -> Result<(ActiveContentState, Vec<(String, Vec<u8>)>)>
    where
        F: FnMut(&ContentGroup, &ActiveContentState, &BTreeMap<String, Vec<u8>>) -> Result<()>,
    {
        ensure!(
            !group.id.is_empty() && !group.operations.is_empty(),
            "无效的更新组"
        );
        let group_timing = group.effective_timing();
        let mut candidate = base_state.clone();
        let mut payloads: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut blobs: Vec<(String, Vec<u8>)> = Vec::new();
        let mut seen_paths = HashSet::new();

        for op in &group.operations {
            let rel = validate_safe_rel_path(&op.path)?;
            ensure!(
                seen_paths.insert(op.path.clone()),
                "同组内存在重复路径：{}",
                op.path
            );

            // Never downgrade a path that already has a strictly newer revision.
            if let Some(&existing_rev) = candidate.path_revisions.get(&op.path)
                && existing_rev > revision
            {
                continue;
            }

            match op.op {
                OperationKind::Add | OperationKind::Replace => {
                    let expected_hash = op
                        .sha256
                        .as_deref()
                        .filter(|h| valid_sha256_hex(h))
                        .with_context(|| format!("缺少有效哈希：{}", op.path))?;
                    if op.op == OperationKind::Add && op.kind == AssetKind::StandardArt {
                        let meta = op.art_meta.as_ref().with_context(|| {
                            format!("新增美术缺少索引与尺寸元数据：{}", op.path)
                        })?;
                        ensure!(
                            !meta.resource.is_empty()
                                && meta.size[0] > 0
                                && meta.size[1] > 0
                                && meta.sprite_rect[2] > 0.
                                && meta.sprite_rect[3] > 0.,
                            "新增美术元数据无效：{}",
                            op.path
                        );
                    }
                    let src_file = unpacked_dir.join(&rel);
                    let meta = fs::symlink_metadata(&src_file)
                        .with_context(|| format!("更新组缺少文件：{}", op.path))?;
                    ensure!(
                        meta.is_file() && !meta.file_type().is_symlink(),
                        "更新文件无效：{}",
                        op.path
                    );
                    let bytes = fs::read(&src_file)?;
                    ensure_non_executable_payload(&op.path, &bytes)?;
                    ensure!(
                        sha256_bytes(&bytes).eq_ignore_ascii_case(expected_hash),
                        "组内文件哈希校验失败：{}",
                        op.path
                    );

                    candidate.path_revisions.insert(op.path.clone(), revision);
                    candidate.entries.insert(
                        op.path.clone(),
                        ActiveEntry {
                            kind: op.kind,
                            path: op.path.clone(),
                            revision,
                            group_id: group.id.clone(),
                            sha256: expected_hash.to_ascii_lowercase(),
                            source_sha256: op.source_sha256.clone(),
                            art_meta: op.art_meta.clone(),
                            effective_timing: group_timing,
                        },
                    );
                    payloads.insert(op.path.clone(), bytes.clone());
                    blobs.push((expected_hash.to_ascii_lowercase(), bytes));
                }
                OperationKind::Retract => {
                    // Retract removes the broken override (restoring embedded default)
                    // or reverts to an explicitly referenced prior valid blob if sha256 is supplied.
                    candidate.path_revisions.insert(op.path.clone(), revision);
                    if let Some(fallback_hash) = op.sha256.as_deref() {
                        ensure!(valid_sha256_hex(fallback_hash), "撤回目标哈希无效");
                        let src_file = unpacked_dir.join(&rel);
                        let bytes = if src_file.is_file() {
                            let b = fs::read(&src_file)?;
                            ensure!(
                                sha256_bytes(&b).eq_ignore_ascii_case(fallback_hash),
                                "撤回恢复文件哈希不符"
                            );
                            b
                        } else {
                            let existing = self.blob_path(fallback_hash);
                            let b = fs::read(&existing)
                                .with_context(|| format!("撤回缺少目标有效文件：{}", op.path))?;
                            ensure!(
                                sha256_bytes(&b).eq_ignore_ascii_case(fallback_hash),
                                "撤回目标文件已损坏"
                            );
                            b
                        };
                        candidate.entries.insert(
                            op.path.clone(),
                            ActiveEntry {
                                kind: op.kind,
                                path: op.path.clone(),
                                revision,
                                group_id: group.id.clone(),
                                sha256: fallback_hash.to_ascii_lowercase(),
                                source_sha256: op.source_sha256.clone(),
                                art_meta: op.art_meta.clone(),
                                effective_timing: group_timing,
                            },
                        );
                        payloads.insert(op.path.clone(), bytes.clone());
                        blobs.push((fallback_hash.to_ascii_lowercase(), bytes));
                    } else {
                        candidate.entries.remove(&op.path);
                    }
                }
            }
        }

        // Caller validation gate (e.g., PNG decode check, save-compatibility gate for story/direction).
        group_gate(group, &candidate, &payloads)?;
        Ok((candidate, blobs))
    }

    fn gc_blobs(&self, active: &ActiveContentState, previous: &ActiveContentState) {
        let mut live: HashSet<&str> = HashSet::new();
        for e in active.entries.values() {
            live.insert(e.sha256.as_str());
        }
        for e in previous.entries.values() {
            live.insert(e.sha256.as_str());
        }
        if let Ok(entries) = fs::read_dir(self.blobs_dir()) {
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str()
                    && !live.contains(name)
                {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "clannad-content-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn inactive_expansion_waits_for_its_own_first_frame() {
        let root = temp_dir("inactive-work");
        let store = ContentOverlayStore::new(&root, WorkId::TomoyoAfter);
        let dir = root.join("update");
        fs::create_dir_all(&dir).unwrap();
        for revision in [1, 2] {
            let meta = serde_json::json!({
                "schema":1, "work":"tomoyo-after", "revision":revision, "min_engine_version":"2.2.0",
                "groups":[{"id":"art", "operations":[{
                    "op":"retract","kind":"standard_art","path":"assets/art/c1/test.png"
                }]}]
            });
            fs::write(dir.join("content.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
            store
                .apply_unpacked_pack(&dir, "2.2.1", |_, _, _| Ok(()))
                .unwrap();
            store.confirm_healthy().unwrap();
            let (pending, failed) = store.load_with_recovery().unwrap();
            assert!(!failed && pending.awaiting_work && pending.pending_verify);
            assert_eq!(pending.highest_revision, revision);
        }
        store.begin_activation(&store.load_readonly()).unwrap();
        let (prev, failed) = store.load_with_recovery().unwrap();
        assert!(failed);
        assert_eq!(prev.highest_revision, 0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn title_activation_retries_io_and_rejects_incompatible_saves_without_arming_rollback()
    -> Result<()> {
        use std::io::{Error, ErrorKind};
        let root = temp_dir("title-retry");
        let store = ContentOverlayStore::new(&root, WorkId::Main);
        let previous = ActiveContentState {
            highest_revision: 3,
            ..store.empty_state()
        };
        let next = ActiveContentState {
            highest_revision: 4,
            pending_verify: true,
            awaiting_title: true,
            ..store.empty_state()
        };
        atomic_write(&store.previous_path(), &serde_json::to_vec(&previous)?)?;
        let staged = serde_json::to_vec(&next)?;
        atomic_write(&store.active_path(), &staged)?;
        let busy = Err::<(), _>(Error::from(ErrorKind::WouldBlock)).context("读取存档失败");
        assert!(store.finish_title_preparation(&next, busy).is_err());
        assert_eq!(fs::read(store.active_path())?, staged);
        let (retry, rolled_back) = store.load_with_recovery()?;
        assert!(retry.awaiting_title && !rolled_back);

        // A failed disk commit must never publish the prepared runtime.
        let blocker = store
            .dir()
            .join(format!(".active.json.tmp-{}", std::process::id()));
        fs::create_dir(&blocker)?;
        assert!(store.finish_title_preparation(&retry, Ok(())).is_err());
        assert!(
            store
                .finish_title_preparation::<()>(&retry, Err(anyhow::anyhow!("不兼容")))
                .is_err()
        );
        assert_eq!(fs::read(store.active_path())?, staged);
        fs::remove_dir(blocker)?;
        let rejected =
            store.finish_title_preparation::<()>(&retry, Err(anyhow::anyhow!("不兼容")))?;
        assert!(
            matches!(rejected, TitleActivation::Rejected { previous, .. } if previous.highest_revision == 3)
        );
        let (old, rolled_back) = store.load_with_recovery()?;
        assert!(!old.awaiting_title && !rolled_back);
        assert_eq!(old.highest_revision, 3);

        atomic_write(&store.active_path(), &staged)?;
        let ready = store.finish_title_preparation(&next, Ok(42))?;
        assert!(matches!(ready, TitleActivation::Ready(42)));
        assert!(!store.load_checked()?.awaiting_title);
        store.confirm_healthy()?;
        let (live, rolled_back) = store.load_with_recovery()?;
        assert_eq!(live.highest_revision, 4);
        assert!(!live.pending_verify && !rolled_back);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn deferred_activation_is_not_a_failed_boot() {
        let root = temp_dir("defer");
        let store = ContentOverlayStore::new(&root, WorkId::Main);
        let dir = root.join("update");
        fs::create_dir_all(&dir).unwrap();
        for revision in [1, 2] {
            let meta = serde_json::json!({
                "schema":1, "work":"main", "revision":revision, "min_engine_version":"2.2.0",
                "groups":[{"id":"story", "operations":[{
                    "op":"retract","kind":"story_script","path":"assets/story/opening.json",
                    "effective_timing":"next_view_open"
                }]}]
            });
            fs::write(dir.join("content.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
            assert!(
                store
                    .apply_unpacked_pack(&dir, "2.2.1", |_, _, _| Ok(()))
                    .unwrap()
                    .needs_title_switch
            );
        }
        let (pending, failed) = store.load_with_recovery().unwrap();
        assert!(!failed && pending.awaiting_title);
        assert_eq!(pending.highest_revision, 2);
        store.begin_activation(&pending).unwrap();
        let (prev, failed) = store.load_with_recovery().unwrap();
        assert!(failed);
        assert_eq!(prev.highest_revision, 0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn atomic_groups_partial_failure_retraction_gc_and_boot_rollback() {
        let root = temp_dir("groups");
        let store = ContentOverlayStore::new(&root.join("content"), WorkId::Main);

        // Pack rev 1: Group A (good captions) + Group B (missing one sprite in group -> must NOT commit!)
        let pack1 = root.join("pack1");
        fs::create_dir_all(pack1.join("assets/story")).unwrap();
        fs::create_dir_all(pack1.join("assets/art/c1")).unwrap();
        let cap_bytes = r#"{"K1":{"chinese":"修正字幕","japanese":"修正"}}"#.as_bytes();
        let sprite1 = b"fake-png-body-1";
        fs::write(pack1.join("assets/story/native-captions.json"), cap_bytes).unwrap();
        fs::write(pack1.join("assets/art/c1/CG1.png"), sprite1).unwrap();
        // Deliberately omit CG2.png in Group B!
        let m1 = ContentPackManifest {
            schema: 1,
            work: WorkId::Main,
            revision: 1,
            min_engine_version: "2.2.0".into(),
            max_engine_version: None,
            required_capabilities: vec!["overlay_text_v1".into()],
            groups: vec![
                ContentGroup {
                    id: "caption-fix".into(),
                    description: "修正字幕".into(),
                    operations: vec![ContentOperation {
                        op: OperationKind::Replace,
                        kind: AssetKind::Captions,
                        path: "assets/story/native-captions.json".into(),
                        sha256: Some(sha256_bytes(cap_bytes)),
                        source_sha256: None,
                        art_meta: None,
                        effective_timing: None,
                    }],
                },
                ContentGroup {
                    id: "broken-sprite-group".into(),
                    description: "缺件立绘组".into(),
                    operations: vec![
                        ContentOperation {
                            op: OperationKind::Replace,
                            kind: AssetKind::StandardArt,
                            path: "assets/art/c1/CG1.png".into(),
                            sha256: Some(sha256_bytes(sprite1)),
                            source_sha256: None,
                            art_meta: None,
                            effective_timing: None,
                        },
                        ContentOperation {
                            op: OperationKind::Replace,
                            kind: AssetKind::StandardArt,
                            path: "assets/art/c1/CG2.png".into(),
                            sha256: Some(sha256_bytes(b"missing")),
                            source_sha256: None,
                            art_meta: None,
                            effective_timing: None,
                        },
                    ],
                },
            ],
        };
        fs::write(pack1.join("content.json"), serde_json::to_vec(&m1).unwrap()).unwrap();

        let r1 = store
            .apply_unpacked_pack(&pack1, "2.2.1", |_, _, _| Ok(()))
            .unwrap();
        assert_eq!(r1.applied_groups.len(), 1);
        assert_eq!(r1.applied_groups[0].group_id, "caption-fix");
        assert_eq!(r1.skipped_groups.len(), 1);
        assert!(store.load_readonly().incomplete_revisions.contains(&1));
        assert_eq!(r1.skipped_groups[0].group_id, "broken-sprite-group");
        store.confirm_healthy().unwrap();

        let state = store.load_readonly();
        assert!(
            state
                .entries
                .contains_key("assets/story/native-captions.json")
        );
        assert!(!state.entries.contains_key("assets/art/c1/CG1.png"));

        fs::write(pack1.join("assets/art/c1/CG2.png"), b"missing").unwrap();
        store
            .apply_unpacked_pack(&pack1, "2.2.1", |_, _, _| Ok(()))
            .unwrap();
        store.confirm_healthy().unwrap();
        let repaired = store.load_readonly();
        assert!(repaired.incomplete_revisions.is_empty());
        assert!(repaired.entries.contains_key("assets/art/c1/CG2.png"));

        // Pack rev 2: Retract rev 1 caption fix!
        let pack2 = root.join("pack2");
        fs::create_dir_all(&pack2).unwrap();
        let m2 = ContentPackManifest {
            schema: 1,
            work: WorkId::Main,
            revision: 2,
            min_engine_version: "2.2.0".into(),
            max_engine_version: None,
            required_capabilities: vec![],
            groups: vec![ContentGroup {
                id: "retract-caption".into(),
                description: "撤回有问题的字幕".into(),
                operations: vec![ContentOperation {
                    op: OperationKind::Retract,
                    kind: AssetKind::Captions,
                    path: "assets/story/native-captions.json".into(),
                    sha256: None,
                    source_sha256: None,
                    art_meta: None,
                    effective_timing: None,
                }],
            }],
        };
        fs::write(pack2.join("content.json"), serde_json::to_vec(&m2).unwrap()).unwrap();
        store
            .apply_unpacked_pack(&pack2, "2.2.1", |_, _, _| Ok(()))
            .unwrap();

        // Simulate first-load crash BEFORE confirm_healthy -> load_with_recovery rolls back to rev 1!
        let (recovered, rolled_back) = store.load_with_recovery().unwrap();
        assert!(rolled_back);
        assert!(
            recovered
                .entries
                .contains_key("assets/story/native-captions.json")
        );

        // Re-apply rev 2 and confirm healthy -> caption override cleanly removed!
        store
            .apply_unpacked_pack(&pack2, "2.2.1", |_, _, _| Ok(()))
            .unwrap();
        store.confirm_healthy().unwrap();
        let (final_state, rb2) = store.load_with_recovery().unwrap();
        assert!(!rb2);
        assert!(
            !final_state
                .entries
                .contains_key("assets/story/native-captions.json")
        );

        // Capability gate rejects unsupported engine capability!
        let pack3 = root.join("pack3");
        fs::create_dir_all(&pack3).unwrap();
        let mut m3 = m2;
        m3.revision = 3;
        m3.required_capabilities = vec!["future_shader_v99".into()];
        fs::write(pack3.join("content.json"), serde_json::to_vec(&m3).unwrap()).unwrap();
        assert!(
            store
                .apply_unpacked_pack(&pack3, "2.2.1", |_, _, _| Ok(()))
                .is_err()
        );

        // Executable payload rejected!
        let pack4 = root.join("pack4");
        fs::create_dir_all(pack4.join("assets/ui")).unwrap();
        let elf = b"\x7fELF\x02\x01\x01\x00";
        fs::write(pack4.join("assets/ui/evil.bin"), elf).unwrap();
        let m4 = ContentPackManifest {
            schema: 1,
            work: WorkId::Main,
            revision: 4,
            min_engine_version: "2.2.0".into(),
            max_engine_version: None,
            required_capabilities: vec![],
            groups: vec![ContentGroup {
                id: "evil".into(),
                description: "bad".into(),
                operations: vec![ContentOperation {
                    op: OperationKind::Replace,
                    kind: AssetKind::UiAsset,
                    path: "assets/ui/evil.bin".into(),
                    sha256: Some(sha256_bytes(elf)),
                    source_sha256: None,
                    art_meta: None,
                    effective_timing: None,
                }],
            }],
        };
        fs::write(pack4.join("content.json"), serde_json::to_vec(&m4).unwrap()).unwrap();
        assert!(
            store
                .apply_unpacked_pack(&pack4, "2.2.1", |_, _, _| Ok(()))
                .is_err()
        );

        let _ = fs::remove_dir_all(root);
    }
}
