//! Public release catalogue & unified in-game update orchestrator.
//! Neither local paths nor player data ever leave the machine.
use anyhow::{Context, Result, ensure};
use chrono::Local;
use clannad_update::{
    WorkId,
    archive::{ExtractLimits, UnpackOutput, unpack_declared},
    download::{
        DownloadManager, FileTarget, Route, RoutePlan, RoutePolicy, TaskSnapshot, TaskSpec,
    },
    expansion::{ExpansionStatus, ExpansionStore},
    manifest::{
        ArtifactFile, ContentGroupSummary, ContentPatchRelease, EffectiveTiming,
        ExpansionCatalogEntry, GameRelease, HdPackRelease, HdPartEntry, ManifestV2, Packaging,
        PlatformArtifact, SignedManifest, TrustStore, V1_API_URL, V1_FEED_URL,
        fetch_signed_manifest,
    },
    self_update::{
        StagedGameUpdate, build_desktop_plan, reverify_staged_update, stage_verified_update,
        staged_root,
    },
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, atomic::AtomicBool, mpsc},
    time::Duration,
};

pub(crate) const REPO: &str = clannad_update::REPO;
pub const PATCH_LIMIT: u64 = clannad_update::manifest::MAX_PATCH_BYTES;
const FEED: &str = V1_FEED_URL;
const API_FEED: &str = V1_API_URL;
const LIMIT: u64 = clannad_update::manifest::MAX_V1_BYTES;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
pub enum Kind {
    Game,
    Content,
    HdArt,
    Expansions,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Game, Self::Content, Self::HdArt, Self::Expansions];
    pub fn label(self) -> &'static str {
        match self {
            Self::Game => "游戏程序",
            Self::Content => "内容更新",
            Self::HdArt => "高清素材",
            Self::Expansions => "追加篇章",
        }
    }
}

pub fn date_number(date: &str) -> Option<u32> {
    clannad_update::manifest::date_number(date)
}

pub(crate) fn version(text: &str) -> Option<[u32; 3]> {
    clannad_update::parse_semver(text)
}

pub fn data_local_dir() -> Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("org", "springhill", "clannad-remake")
        .context("无法定位游戏数据目录")?;
    Ok(dirs.data_local_dir().to_path_buf())
}

pub fn downloads_dir() -> Result<PathBuf> {
    Ok(data_local_dir()?.join("downloads"))
}

pub fn expansion_store() -> Result<ExpansionStore> {
    Ok(ExpansionStore::new(data_local_dir()?))
}

/// Process-wide unified downloader shared by Check Updates, Display HD Clarity, and Expansions.
pub fn downloader() -> &'static Arc<DownloadManager> {
    static MANAGER: LazyLock<Arc<DownloadManager>> = LazyLock::new(|| {
        let root = downloads_dir()
            .unwrap_or_else(|_| std::env::temp_dir().join("clannad-remake-downloads"));
        Arc::new(DownloadManager::new(root))
    });
    &MANAGER
}

/// Stops all active downloads & P2P sharing immediately on game exit.
pub fn shutdown() {
    downloader().shutdown_all();
}

pub fn game_task_id(tag: &str) -> String {
    format!("game:{tag}")
}

pub fn content_task_id(work: &WorkId) -> String {
    format!("content:{}", work.as_str())
}

pub fn hd_task_id(work: &WorkId, scale: u32) -> String {
    format!("hd:{}:{scale}x", work.as_str())
}

pub fn expansion_task_id(work: &WorkId) -> String {
    format!("expansion:{}", work.as_str())
}

/// Legacy-compatible release entry preserved for art patch planning and existing UI helpers.
#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    pub tag: String,
    pub published_at: String,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub parts: u32,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(skip)]
    pub delta: bool,
    #[serde(skip)]
    pub pending: Vec<Release>,
}

impl Release {
    pub fn revision(&self) -> Option<u32> {
        let s = self.tag.strip_prefix(&format!("patch-v{VERSION}-"))?;
        let n: u32 = s.parse().ok()?;
        (n > 0 && n.to_string() == s).then_some(n)
    }
    pub fn link(&self) -> String {
        format!("https://github.com/{REPO}/releases/tag/{}", self.tag)
    }
    pub fn newer_game(&self, installed: &str) -> bool {
        version(installed)
            .zip(self.tag.strip_prefix('v').and_then(version))
            .is_some_and(|(a, b)| b > a)
    }
    pub fn pack_date(&self) -> Option<u32> {
        date_number(self.tag.rsplit('-').next()?)
    }
}

/// Unified catalogue combining signed Manifest v2 (preferred) with automatic legacy v1 fallback.
#[derive(Debug, Clone, Default)]
pub struct Catalogue {
    pub signed_v2: Option<Vec<u8>>,
    pub game: Option<Release>,
    pub game_v2: Option<(GameRelease, PlatformArtifact)>,
    pub legacy_patch: Option<Release>,
    pub content_series: BTreeMap<WorkId, Vec<ContentPatchRelease>>,
    pub hd_2x: Option<Release>,
    pub hd_4x: Option<Release>,
    pub hd_v2: BTreeMap<WorkId, BTreeMap<u32, HdPackRelease>>,
    pub expansions: BTreeMap<WorkId, ExpansionCatalogEntry>,
}

impl Catalogue {
    pub fn has_entry(&self, kind: Kind) -> bool {
        match kind {
            Kind::Game => self.game.is_some(),
            Kind::Content => true, // Always available for offline local import as well
            Kind::HdArt => self.hd_2x.is_some() || self.hd_4x.is_some() || !self.hd_v2.is_empty(),
            Kind::Expansions => true,
        }
    }

    pub fn default_expansions() -> BTreeMap<WorkId, ExpansionCatalogEntry> {
        BTreeMap::from([
            (
                WorkId::TomoyoAfter,
                ExpansionCatalogEntry {
                    work: WorkId::TomoyoAfter,
                    story_id: WorkId::TomoyoAfter.story_id().to_owned(),
                    title: "智代 After".into(),
                    subtitle: "It's a Wonderful Life".into(),
                    original_requirement:
                        "必须先结束本篇智代故事，之后才能进入《智代 After》。首次进入时需要自备含 SEEN.TXT 的《智代 After》RealLive 原版安装目录。"
                            .into(),
                    unlock_flag: Some("@智代シナリオをクリアした".into()),
                    min_engine_version: VERSION.to_owned(),
                    latest_revision: 0,
                    published_at: None,
                    notes: vec![
                        "本篇与追加篇章各自独立保存存档、已读记录、时间线与鉴赏进度。".into(),
                        "卸载后仍保留全部游玩进度，重装即可继续。".into(),
                    ],
                    full_package: None,
                    deltas: vec![],
                },
            ),
            (
                WorkId::Hikari,
                ExpansionCatalogEntry {
                    work: WorkId::Hikari,
                    story_id: WorkId::Hikari.story_id().to_owned(),
                    title: "被光守望着的坡道".into(),
                    subtitle: "光見守る坂道で".into(),
                    original_requirement: "需要自备《被光守望着的坡道》原版游戏资源目录。".into(),
                    unlock_flag: None,
                    min_engine_version: "2.3.0".into(),
                    latest_revision: 0,
                    published_at: None,
                    notes: vec!["独立资源包筹备中，发布后可在此直接安装与增量更新。".into()],
                    full_package: None,
                    deltas: vec![],
                },
            ),
        ])
    }

    pub fn from_signed_v2(signed: SignedManifest) -> Self {
        let m: ManifestV2 = signed.manifest;
        let platform = clannad_update::current_platform_key();
        let game_v2 = m
            .game_for_platform(platform)
            .map(|(r, a)| (r.clone(), a.clone()));
        let game = game_v2.as_ref().map(|(r, a)| Release {
            tag: r.tag.clone(),
            published_at: r.formatted_date(),
            notes: r.notes.clone(),
            parts: a.files.len() as u32,
            bytes: a.total_download_bytes(),
            sha256: a
                .inner
                .as_ref()
                .map(|i| i.sha256.clone())
                .unwrap_or_else(|| a.files[0].sha256.clone()),
            paths: vec![],
            delta: false,
            pending: vec![],
        });

        let mut hd_v2: BTreeMap<WorkId, BTreeMap<u32, HdPackRelease>> = BTreeMap::new();
        for (work, scales) in m.artwork {
            for (_, pack) in scales {
                hd_v2
                    .entry(work.clone())
                    .or_default()
                    .insert(pack.scale, pack);
            }
        }
        let to_hd_release = |p: &HdPackRelease| Release {
            tag: p.tag.clone(),
            published_at: clannad_update::manifest::format_rfc3339_date(&p.published_at),
            notes: p.notes.clone(),
            parts: p.parts.len() as u32,
            bytes: p.total_bytes(),
            sha256: String::new(),
            paths: vec![],
            delta: false,
            pending: vec![],
        };
        let hd_2x = hd_v2
            .get(&WorkId::Main)
            .and_then(|s| s.get(&2))
            .map(to_hd_release);
        let hd_4x = hd_v2
            .get(&WorkId::Main)
            .and_then(|s| s.get(&4))
            .map(to_hd_release);

        // Extract any legacy art patches into `legacy_patch` so existing incremental patch flow stays seamless.
        let mut legacy_pending = Vec::new();
        if let Some(series) = m.content_series.get(&WorkId::Main) {
            for p in series {
                if p.legacy_art_patch
                    && p.files.len() == 1
                    && clannad_update::version_satisfies(
                        VERSION,
                        Some(&p.min_engine_version),
                        p.max_engine_version.as_deref(),
                    )
                {
                    let mut paths = Vec::new();
                    for g in &p.groups {
                        paths.extend(g.paths.iter().cloned());
                    }
                    legacy_pending.push(Release {
                        tag: p.tag.clone(),
                        published_at: clannad_update::manifest::format_rfc3339_date(
                            &p.published_at,
                        ),
                        notes: p.notes.clone(),
                        parts: 1,
                        bytes: p.files[0].bytes,
                        sha256: p.files[0].sha256.clone(),
                        paths,
                        delta: true,
                        pending: vec![],
                    });
                }
            }
        }
        let legacy_patch = legacy_pending.first().cloned().map(|mut summary| {
            summary.bytes = legacy_pending.iter().map(|p| p.bytes).sum();
            summary.pending = legacy_pending;
            summary
        });

        let mut expansions = Self::default_expansions();
        for (k, v) in m.expansions {
            expansions.insert(k, v);
        }

        Self {
            signed_v2: Some(signed.raw_envelope),
            game,
            // Older manifests lack a signed inventory of extracted desktop files.
            game_v2: game_v2.filter(|(_, a)| a.payload_sha256.is_some()),
            legacy_patch,
            content_series: m.content_series,
            hd_2x,
            hd_4x,
            hd_v2,
            expansions,
        }
    }

    pub fn pending_content_for(&self, work: &WorkId) -> Vec<ContentPatchRelease> {
        let state = clannad_remake::overlay::installed_state(work);
        let local_rev = if work.is_expansion() {
            expansion_store()
                .map(|s| s.installed_revision(work))
                .unwrap_or_default()
        } else {
            state.highest_revision
        };
        if *work == WorkId::TomoyoAfter {
            return self
                .expansions
                .get(work)
                .filter(|entry| local_rev >= entry.latest_revision && local_rev > 0)
                .map(|entry| expansion_pending(entry, local_rev))
                .unwrap_or_default();
        }
        self.content_series
            .get(work)
            .map(|list| {
                list.iter()
                    .filter(|p| {
                        if p.legacy_art_patch {
                            return self.signed_v2.is_some()
                                && *work == WorkId::Main
                                && self.legacy_patch.as_ref().is_some_and(|summary| {
                                    summary.pending.iter().any(|item| item.tag == p.tag)
                                });
                        }
                        p.revision > local_rev || state.incomplete_revisions.contains(&p.revision)
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[derive(Deserialize)]
struct FeedV1 {
    schema: u32,
    repository: String,
    platforms: BTreeMap<String, String>,
    releases: BTreeMap<String, Release>,
    artwork: BTreeMap<String, Release>,
    #[serde(default)]
    patch_series: BTreeMap<String, Vec<Release>>,
}

fn parse_v1(bytes: &[u8]) -> Result<Catalogue> {
    ensure!(bytes.len() as u64 <= LIMIT, "oversized update index");
    let mut feed: FeedV1 = serde_json::from_slice(bytes)?;
    ensure!(
        feed.schema == 1 && feed.repository == REPO,
        "unexpected update index"
    );
    let tag = feed
        .platforms
        .get("macos-arm64")
        .context("missing platform version")?;
    ensure!(
        tag.strip_prefix('v').and_then(version).is_some(),
        "invalid version"
    );
    let mut game = feed.releases.remove(tag).context("missing game release")?;
    ensure!(game.tag == *tag, "mismatched game release");
    prepare(&mut game)?;

    let base = format!("v{VERSION}");
    let mut pending = feed.patch_series.remove(&base).unwrap_or_default();
    for patch in &mut pending {
        patch.delta = true;
    }
    let mut last = None;
    for patch in &mut pending {
        let n = patch.revision().context("invalid art patch tag")?;
        ensure!(
            last.is_none_or(|previous| n < previous)
                && (1..=PATCH_LIMIT).contains(&patch.bytes)
                && patch.sha256.len() == 64
                && patch.sha256.bytes().all(|c| c.is_ascii_hexdigit())
                && patch.paths.len() <= 1024
                && patch.paths.iter().all(|p| p.starts_with("assets/art/")
                    && p.ends_with(".png")
                    && !p.contains("..")
                    && !p.contains('\\'))
                && patch
                    .paths
                    .iter()
                    .collect::<std::collections::HashSet<_>>()
                    .len()
                    == patch.paths.len(),
            "invalid art patch"
        );
        last = Some(n);
        prepare(patch)?;
    }

    let mut hd_2x = None;
    let mut hd_4x = None;
    for (key, target) in [("2x", &mut hd_2x), ("4x", &mut hd_4x)] {
        if let Some(mut pack) = feed.artwork.remove(key) {
            ensure!(
                pack.tag
                    .strip_prefix(&format!("art-{key}-"))
                    .and_then(date_number)
                    .is_some()
                    && pack.parts > 0
                    && pack.bytes > 0,
                "invalid pack"
            );
            prepare(&mut pack)?;
            *target = Some(pack);
        }
    }

    let legacy_patch = pending.first().map(|latest| {
        let mut summary = latest.clone();
        summary.bytes = pending.iter().map(|p| p.bytes).sum();
        summary.pending = pending.clone();
        summary
    });

    let mut content_series = BTreeMap::new();
    if !pending.is_empty() {
        let converted = pending
            .iter()
            .filter_map(|p| {
                let rev = p.revision()?;
                Some(ContentPatchRelease {
                    tag: p.tag.clone(),
                    work: WorkId::Main,
                    revision: rev,
                    min_engine_version: VERSION.to_owned(),
                    max_engine_version: Some(VERSION.to_owned()),
                    required_capabilities: vec!["art_group_v1".into()],
                    published_at: p.published_at.clone(),
                    notes: p.notes.clone(),
                    packaging: Packaging::Zip,
                    effective_timing: EffectiveTiming::NextRenderAfterTransition,
                    disk_required_bytes: p.bytes.saturating_mul(2),
                    files: vec![ArtifactFile {
                        name: format!("clannad-remake-{}.zip", p.tag),
                        bytes: p.bytes,
                        sha256: p.sha256.clone(),
                        url_override: None,
                    }],
                    p2p: None,
                    groups: vec![ContentGroupSummary {
                        id: format!("legacy-art-{rev}"),
                        effective_timing: EffectiveTiming::NextRenderAfterTransition,
                        paths: p.paths.clone(),
                    }],
                    legacy_art_patch: true,
                })
            })
            .collect();
        content_series.insert(WorkId::Main, converted);
    }

    Ok(Catalogue {
        signed_v2: None,
        game: Some(game),
        game_v2: None,
        legacy_patch,
        content_series,
        hd_2x,
        hd_4x,
        hd_v2: BTreeMap::new(),
        expansions: Catalogue::default_expansions(),
    })
}

fn prepare(release: &mut Release) -> Result<()> {
    let published = chrono::DateTime::parse_from_rfc3339(&release.published_at)?;
    release.published_at = published
        .with_timezone(&Local)
        .format("%Y.%m.%d")
        .to_string();
    ensure!(
        release.notes.len() <= 8
            && release
                .notes
                .iter()
                .all(|note| note.chars().count() <= 180 && !note.chars().any(char::is_control)),
        "invalid release notes"
    );
    Ok(())
}

// The two authorities for file digests are both GitHub endpoints. Never let
// an asset proxy supply the expected hash for its own response.
fn fetch_v1_index(mut read: impl FnMut(&str) -> Result<String>) -> Result<Catalogue> {
    let mut from = |url: &str| parse_v1(read(url)?.as_bytes());
    from(FEED).or_else(|_| from(API_FEED))
}

// ureq's rustls-no-provider feature needs an explicit provider, even when
// rustls itself has ring enabled. Both the index and art downloads use it.
pub(crate) fn https_config() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(rustls::crypto::ring::default_provider().into())
        .build();
    ureq::Agent::config_builder()
        .https_only(true)
        .tls_config(tls)
}

/// Signed builds require a verified v2 manifest. Unpinned builds use v1 `updates.json`.
pub fn check() -> Result<Catalogue> {
    let user_agent = concat!("clannad-remake/", env!("CARGO_PKG_VERSION"));
    let trust = TrustStore::default();
    if trust.configured() {
        return fetch_signed_manifest(&trust, user_agent).map(Catalogue::from_signed_v2);
    }
    let config = https_config()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(6)))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    fetch_v1_index(|url| {
        let request = agent.get(url).header("User-Agent", user_agent);
        let mut response = if url == API_FEED {
            request.header("Accept", "application/vnd.github.raw+json")
        } else {
            request
        }
        .call()?;
        ensure!(response.status() == 200, "unexpected feed response");
        Ok(String::from_utf8(
            response
                .body_mut()
                .with_config()
                .limit(LIMIT)
                .read_to_vec()?,
        )?)
    })
}

/// Checks whether a verified game update for `version` has already been staged for deferred install.
pub fn find_staged_game(target_version: &str, digest: &str) -> Option<(PathBuf, StagedGameUpdate)> {
    let dir = staged_root(&downloads_dir().ok()?, target_version);
    let bytes = fs::read(dir.join("staged.json")).ok()?;
    let staged: StagedGameUpdate = serde_json::from_slice(&bytes).ok()?;
    staged
        .matches_payload(
            target_version,
            clannad_update::current_platform_key(),
            digest,
        )
        .then_some((dir, staged))
}

/// Re-verifies a staged game update and builds a desktop `UpdatePlan` ready for `clannad-updater`.
pub fn prepare_desktop_install(target_version: &str, digest: &str) -> Result<PathBuf> {
    let dir = staged_root(&downloads_dir()?, target_version);
    let staged = reverify_staged_update(&dir, &TrustStore::default())
        .and_then(|staged| {
            ensure!(
                staged.matches_payload(
                    target_version,
                    clannad_update::current_platform_key(),
                    digest
                ),
                "暂存版本已被替换"
            );
            Ok(staged)
        })
        .inspect_err(|_| {
            // A failed deferred install must offer Download again.
            let _ = fs::remove_file(dir.join("staged.json"));
        })
        .context("安装前重新校验失败，请重新下载安装包")?;
    let exe = std::env::current_exe().context("无法定位当前游戏程序路径")?;
    let (install_dir, exe_rel) = desktop_install_layout(&exe)?;
    let plan = build_desktop_plan(&dir, &staged, &install_dir, exe_rel, VERSION)?;
    #[cfg(target_os = "macos")]
    let plan = macos_bundle_plan(plan, &install_dir)?;
    let plan_path = dir.join("update-plan.json");
    clannad_update::atomic_write(&plan_path, &serde_json::to_vec_pretty(&plan)?)?;
    Ok(plan_path)
}

/// 返回安装根目录与相对于安装根目录的可执行文件路径。
///
/// macOS 的发布包是完整的 `CLANNAD.app`，安装根目录为 `.app` 所在目录，
/// 可执行文件位于 `CLANNAD.app/Contents/MacOS/clannad-remake`。更新时以整个
/// 应用包为替换单位，这样下载到的 ad-hoc 签名与 `_CodeSignature` 封印保持完整。
/// 其他平台沿用可执行文件所在目录。
pub fn desktop_install_layout(exe: &Path) -> Result<(PathBuf, PathBuf)> {
    #[cfg(target_os = "macos")]
    {
        let macos_dir = exe.parent().context("无法定位应用可执行文件目录")?;
        if macos_dir.file_name().is_some_and(|name| name == "MacOS")
            && let Some(contents) = macos_dir.parent()
            && contents.file_name().is_some_and(|name| name == "Contents")
            && let Some(app) = contents.parent()
            && app.extension().is_some_and(|ext| ext == "app")
        {
            let install_dir = app.parent().context("无法定位应用包所在目录")?;
            let mut exe_rel = PathBuf::from(app.file_name().context("无效的应用包名称")?);
            exe_rel.push("Contents");
            exe_rel.push("MacOS");
            exe_rel.push(exe.file_name().context("无效的可执行文件名")?);
            return Ok((install_dir.to_path_buf(), exe_rel));
        }
        // 非 .app 布局（例如开发时直接运行 target 下的二进制）无法校验签名封印，
        // 按普通桌面安装目录处理，由发布清单决定是否允许更新。
    }
    let install_dir = exe.parent().context("无法定位安装目录")?.to_path_buf();
    let exe_rel = PathBuf::from(exe.file_name().context("无效的可执行文件名")?);
    Ok((install_dir, exe_rel))
}

/// macOS 整包更新：只替换 `.app` 内的文件，并列出旧包中已不存在于新包的文件。
/// 发布目录里与 `.app` 平级的 `licenses/` 等不写入用户安装位置，避免在
/// `/Applications` 等目录产生无关文件；旧包残留文件会被清走以保证签名有效。
#[cfg(target_os = "macos")]
fn macos_bundle_plan(
    mut plan: clannad_update::self_update::UpdatePlan,
    install_dir: &Path,
) -> Result<clannad_update::self_update::UpdatePlan> {
    let bundle = plan
        .executable_rel
        .components()
        .next()
        .and_then(|part| part.as_os_str().to_str())
        .context("无法定位应用包名称")?
        .to_owned();
    ensure!(bundle.ends_with(".app"), "macOS 更新需要应用包路径");
    let prefix = format!("{bundle}/");
    plan.managed_files.retain(|file| file.starts_with(&prefix));
    plan.expected_hashes.retain(|file, _| file.starts_with(&prefix));
    ensure!(!plan.managed_files.is_empty(), "新版安装包缺少应用包文件");
    ensure!(
        plan.managed_files.iter().eq(plan.expected_hashes.keys()),
        "应用包更新清单不一致"
    );
    let root = install_dir.join(&bundle);
    let mut stale = Vec::new();
    collect_bundle_stale(&bundle, &root, &root, &plan.expected_hashes, &mut stale)?;
    stale.sort();
    plan.stale_files = stale;
    Ok(plan)
}

#[cfg(target_os = "macos")]
fn collect_bundle_stale(
    bundle: &str,
    root: &Path,
    dir: &Path,
    managed: &BTreeMap<String, (u64, String)>,
    out: &mut Vec<String>,
) -> Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    for entry in entries {
        let entry = entry?;
        let kind = entry.file_type()?;
        ensure!(
            !kind.is_symlink(),
            "应用包内不允许符号链接：{}",
            entry.path().display()
        );
        let path = entry.path();
        if kind.is_dir() {
            collect_bundle_stale(bundle, root, &path, managed, out)?;
        } else if kind.is_file() {
            let relative = path
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            let key = format!("{bundle}/{relative}");
            if !managed.contains_key(&key) {
                out.push(key);
            }
        }
    }
    Ok(())
}

/// Removes staged game directories for the running version and older builds. A
/// successful update leaves a helper copy/marker behind until the updater exits;
/// normal startup clears that directory. Newer staged versions are kept because
/// they may be a deferred install.
pub fn cleanup_stale_staged_games(current_version: &str) -> Result<()> {
    prune_staged_games(&downloads_dir()?.join("staged-game"), current_version)
}

fn prune_staged_games(root: &Path, current_version: &str) -> Result<()> {
    let Some(current) = clannad_update::parse_semver(current_version) else {
        return Ok(());
    };
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(version) = name.to_str().and_then(clannad_update::parse_semver) else {
            continue;
        };
        if version > current {
            continue;
        }
        let dir = entry.path();
        let ours = ["clannad-updater.exe", "clannad-updater", "staged.json"]
            .iter()
            .any(|marker| dir.join(marker).is_file());
        if ours {
            // Staging only holds downloaded release files, never player saves.
            // Deletion is best effort; the next normal launch retries if a helper
            // process still holds its own executable.
            let _ = fs::remove_dir_all(dir);
        }
    }
    Ok(())
}

/// Starts (or attaches to) an online Game Program download via the unified downloader.
/// Once download completes, automatically verifies & unpacks (full or multi-volume 7z)
/// and stages the release for 「立即安装」 or 「稍后安装」.
pub fn start_game_download(
    release: &GameRelease,
    artifact: &PlatformArtifact,
    signed_envelope: Vec<u8>,
    route_policy: RoutePolicy,
) -> Result<TaskSnapshot> {
    let task_id = game_task_id(&release.tag);
    let target_version = release.tag.trim_start_matches('v').to_owned();
    let plan = RoutePlan {
        http_files: artifact
            .files
            .iter()
            .cloned()
            .map(|a| FileTarget {
                artifact: a,
                release_tag: release.tag.clone(),
            })
            .collect(),
        p2p: artifact.p2p.clone(),
        inner: artifact.inner.clone(),
        file_magnets: Default::default(),
        stream_each_file: false,
    };
    ensure!(release.newer_than(VERSION), "当前游戏已是最新版本");
    ensure!(
        artifact.payload_sha256.is_some(),
        "此版本请前往发布页手动安装"
    );
    let packaging = artifact.packaging;
    let inner = artifact.inner.clone();
    let install_kind = artifact.install_kind;
    let tag = release.tag.clone();
    let platform = clannad_update::current_platform_key().to_owned();
    downloader().start_with_install(
        TaskSpec {
            task_id,
            label: format!("游戏程序 {}", tag),
            plan,
            disk_required_bytes: artifact.disk_required_bytes,
            route_policy,
        },
        |_, _| Ok(()),
        move |done| {
            let root = downloads_dir()?;
            let tmp = root.join(format!("unpack-game-{target_version}"));
            with_unpacked(done, packaging, inner.as_ref(), &tmp, |dir| {
                let (staged_dir, _) = stage_verified_update(
                    &root,
                    &target_version,
                    &tag,
                    &platform,
                    install_kind,
                    &signed_envelope,
                    dir,
                    false,
                )?;
                if let Err(err) = reverify_staged_update(&staged_dir, &TrustStore::default()) {
                    let _ = fs::remove_dir_all(&staged_dir);
                    return Err(err);
                }
                Ok(())
            })
        },
    )
}

fn with_unpacked<T>(
    done: &clannad_update::download::CompletedDownload,
    packaging: Packaging,
    inner: Option<&ArtifactFile>,
    tmp: &Path,
    install: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    let (packaging, inner) = if done.used_inner_layout {
        (
            match packaging {
                Packaging::MultiVolume7zThenZip => Packaging::Zip,
                Packaging::MultiVolume7zThenTarGz => Packaging::TarGz,
                Packaging::MultiVolume7zThenRaw => Packaging::Raw,
                p => p,
            },
            None,
        )
    } else {
        (packaging, inner)
    };
    if tmp.exists() {
        fs::remove_dir_all(tmp)?;
    }
    let result = (|| {
        let unpacked = unpack_declared(
            packaging,
            &done.output_dir,
            &done.files,
            inner,
            tmp,
            ExtractLimits::default(),
            |_| {},
        )?;
        let UnpackOutput::Directory { dir, .. } = unpacked else {
            anyhow::bail!("此平台要求目录形式的安装包");
        };
        install(&dir)
    })();
    let _ = fs::remove_dir_all(tmp);
    result
}

pub fn hd_space(needed: &[HdPartEntry], torrent: bool) -> u64 {
    let mut total = 0u64;
    let mut largest = 0;
    let mut installed = 0u64;
    for part in needed {
        total = total.saturating_add(part.bytes);
        largest = largest.max(part.bytes);
        installed = installed.saturating_add(
            part.disk_required_bytes
                .saturating_sub(part.bytes)
                .max(part.bytes),
        );
    }
    installed.saturating_add(if torrent { total } else { largest })
}

/// Starts (or attaches to) an online HD Pack download via the unified downloader.
/// Downloads ONLY missing/outdated parts and pipelines each ZIP through `hd_art::import_zips`,
/// immediately deleting each downloaded ZIP cache after successful commit.
pub fn start_hd_download(pack: &HdPackRelease, route_policy: RoutePolicy) -> Result<TaskSnapshot> {
    ensure!(
        pack.work == clannad_remake::content::active_work(),
        "高清包所属作品不匹配"
    );
    let needed: Vec<HdPartEntry> = crate::render::hd_art::installed().select_needed_parts(pack);
    ensure!(!needed.is_empty(), "所选高清素材已全部为最新版本，无需下载");

    let task_id = hd_task_id(&pack.work, pack.scale);
    let mut torrent = pack.p2p.is_some()
        && needed.len() == pack.parts.len()
        && matches!(
            route_policy,
            RoutePolicy::Auto | RoutePolicy::Manual(Route::P2pMagnet)
        );
    let root = downloads_dir()?;
    fs::create_dir_all(&root)?;
    if route_policy == RoutePolicy::Auto
        && torrent
        && clannad_update::check_disk_space(&root, hd_space(&needed, true)).is_err()
    {
        torrent = false;
    }
    ensure!(
        torrent || route_policy != RoutePolicy::Manual(Route::P2pMagnet),
        "磁力线路提供全集，补下载请切换为自动选线或 HTTP 线路"
    );
    let max_part_disk = hd_space(&needed, torrent);
    let plan = RoutePlan {
        http_files: needed
            .iter()
            .map(|p| FileTarget {
                artifact: p.as_artifact_file(),
                release_tag: pack.tag.clone(),
            })
            .collect(),
        p2p: pack.p2p.clone().filter(|_| torrent),
        inner: None,
        file_magnets: Default::default(),
        stream_each_file: true,
    };

    let work = pack.work.clone();
    downloader().start_or_attach(
        TaskSpec {
            task_id,
            label: format!("{} · {}× 高清素材", work.title(), pack.scale),
            plan,
            disk_required_bytes: max_part_disk,
            route_policy,
        },
        move |_file, zip_path| {
            clannad_remake::content::select_work(&work);
            let cancel = AtomicBool::new(false);
            let (tx, _rx) = mpsc::channel();
            let report =
                crate::render::hd_art::import_zips(&[zip_path.to_path_buf()], &cancel, &tx)?;
            ensure!(
                report.added + report.skipped > 0,
                "此分包与当前美术版本不匹配，请检查内容更新"
            );
            Ok(())
        },
    )
}

/// Tracks completion messages of background content/expansion installs.
type InstallEvent = (String, Result<String, String>);
static INSTALL_EVENTS: LazyLock<Mutex<VecDeque<InstallEvent>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));

pub fn take_install_event() -> Option<InstallEvent> {
    INSTALL_EVENTS.lock().unwrap().pop_front()
}

fn finish_install(id: String, result: Result<String>) -> Result<()> {
    let event = result
        .as_ref()
        .map(Clone::clone)
        .map_err(|e| format!("{e:#}"));
    INSTALL_EVENTS.lock().unwrap().push_back((id, event));
    result.map(|_| ())
}

pub fn content_revision(work: &WorkId, art_revision: u32) -> u32 {
    if *work == WorkId::TomoyoAfter {
        return expansion_store()
            .map(|s| s.installed_revision(work))
            .unwrap_or_default();
    }
    art_revision.max(clannad_remake::overlay::highest_revision(work))
}

pub fn content_space(patches: &[ContentPatchRelease]) -> u64 {
    let staging = if patches.iter().any(|p| p.work == WorkId::TomoyoAfter) {
        512u64 << 20
    } else {
        0
    };
    patches.iter().fold(staging, |total, p| {
        total.saturating_add(p.disk_required_bytes.max(p.total_bytes().saturating_mul(2)))
    })
}

// Each release has its own infohash. A missing magnet only affects that ZIP
// in automatic mode. Never apply one torrent to an entire revision chain.
fn patch_magnets(
    patches: &[ContentPatchRelease],
) -> BTreeMap<String, clannad_update::manifest::P2pSource> {
    patches.iter().filter_map(|patch| {
        let [file] = patch.files.as_slice() else { return None };
        Some((file.name.clone(), patch.p2p.clone()?))
    }).collect()
}

pub fn start_content_download(
    work: WorkId,
    patches: Vec<ContentPatchRelease>,
    story_save_dir: PathBuf,
    route_policy: RoutePolicy,
) -> Result<TaskSnapshot> {
    if work == WorkId::TomoyoAfter {
        ensure!(
            clannad_remake::content::active_work() != work,
            "请先返回本篇再更新《智代 After》"
        );
        ensure!(!local_installing(), "正在导入本地篇章，请稍后再试");
    }
    let task = if work.is_expansion() {
        expansion_task_id(&work)
    } else {
        content_task_id(&work)
    };
    ensure!(!patches.is_empty(), "当前没有需要下载的内容更新");
    let mut http_files = Vec::new();
    for p in &patches {
        ensure!(
            p.work == work
                && clannad_update::version_satisfies(
                    VERSION,
                    Some(&p.min_engine_version),
                    p.max_engine_version.as_deref()
                )
                && clannad_update::engine_supports_capabilities(&p.required_capabilities)
                    .is_empty(),
            "当前程序无法应用 {}，请先检查游戏版本",
            p.tag
        );
        for f in &p.files {
            http_files.push(FileTarget {
                artifact: f.clone(),
                release_tag: p.tag.clone(),
            });
        }
    }
    let plan = RoutePlan {
        http_files,
        p2p: if patches.len() == 1 {
            patches[0].p2p.clone()
        } else {
            None
        },
        inner: None,
        file_magnets: if patches.len() > 1 {
            patch_magnets(&patches)
        } else {
            Default::default()
        },
        stream_each_file: false,
    };
    ensure!(
        plan.has_complete_p2p() || route_policy != RoutePolicy::Manual(Route::P2pMagnet),
        "部分文件没有磁力链接，请切换为自动选线"
    );
    downloader().start_with_install(
        TaskSpec {
            task_id: task.clone(),
            label: format!("{} · 内容更新", work.title()),
            plan,
            disk_required_bytes: content_space(&patches),
            route_policy,
        },
        |_, _| Ok(()),
        move |done| {
            if work == WorkId::TomoyoAfter {
                return finish_install(task, install_tomoyo(None, &patches, &done.output_dir));
            }
            clannad_remake::content::select_work(&work);
            finish_install(
                task,
                apply_downloaded_content(&work, &patches, &done.output_dir, &story_save_dir),
            )
        },
    )
}

fn apply_downloaded_content(
    work: &WorkId,
    patches: &[ContentPatchRelease],
    download_dir: &Path,
    story_save_dir: &Path,
) -> Result<String> {
    // Apply oldest-to-newest so higher revisions cleanly supersede lower ones.
    let mut ordered = patches.to_vec();
    ordered.sort_by_key(|p| p.revision);
    let mut applied_groups = 0usize;
    let mut needs_title = false;
    let mut skipped = Vec::new();
    let dl_root = downloads_dir()?;
    let legacy: Vec<_> = ordered
        .iter()
        .filter(|p| p.legacy_art_patch)
        .map(|p| download_dir.join(&p.files[0].name))
        .collect();
    if !legacy.is_empty() {
        let prog = crate::render::hd_art::patch::Progress::default();
        crate::render::hd_art::patch::install(
            crate::render::hd_art::patch::Source::Archives(legacy),
            &prog,
        )?;
        applied_groups += 1;
    }
    for patch in ordered.iter().filter(|p| !p.legacy_art_patch) {
        let tmp = dl_root.join(format!(
            "unpack-content-{}-r{}",
            work.as_str(),
            patch.revision
        ));
        if tmp.exists() {
            fs::remove_dir_all(&tmp)?;
        }
        let report = (|| {
            let unpacked = unpack_declared(
                patch.packaging,
                download_dir,
                &patch.files,
                None,
                &tmp,
                ExtractLimits::default(),
                |_| {},
            )?;
            let UnpackOutput::Directory { dir, .. } = unpacked else {
                anyhow::bail!("内容更新包必须解包为目录");
            };
            let manifest: clannad_update::content_pack::ContentPackManifest =
                serde_json::from_slice(&fs::read(dir.join("content.json"))?)?;
            ensure!(
                manifest.work == *work && manifest.revision == patch.revision,
                "内容包的作品或修订号与签名清单不符"
            );
            clannad_remake::overlay::apply_content_pack(
                work.clone(),
                None,
                story_save_dir,
                &dir,
                VERSION,
                crate::ui::validate_update_asset,
            )
        })();
        let _ = fs::remove_dir_all(&tmp);
        let report = report?;
        skipped.extend(report.skipped_groups.iter().map(|g| {
            format!(
                "{}（{}）",
                g.group_id,
                g.reason.as_deref().unwrap_or("校验失败")
            )
        }));
        applied_groups += report.applied_groups.len();
        needs_title |= report.needs_title_switch;
    }
    if clannad_remake::content::active_work() == WorkId::Main
        || clannad_remake::content::active().is_some()
    {
        crate::render::hd_art::reload_after_overlay();
    }
    if !skipped.is_empty() {
        anyhow::bail!(
            "已安装 {applied_groups} 组，以下内容未生效，可重试：{}",
            skipped.join("、")
        );
    }
    if needs_title {
        Ok(format!(
            "已安装 {applied_groups} 组内容更新，回到标题页后生效。"
        ))
    } else {
        Ok(format!("已应用 {applied_groups} 组内容更新。"))
    }
}

static LOCAL_INSTALLING: AtomicBool = AtomicBool::new(false);

pub fn local_installing() -> bool {
    LOCAL_INSTALLING.load(std::sync::atomic::Ordering::Acquire)
}

pub fn tomoyo_busy() -> bool {
    local_installing()
        || downloader()
            .snapshot(&expansion_task_id(&WorkId::TomoyoAfter))
            .is_some_and(|s| s.is_active())
}

pub fn import_tomoyo_zip(path: PathBuf) -> Result<()> {
    use crate::tomoyo_after::bundle::{self, Package};
    use std::sync::atomic::Ordering;
    ensure!(
        clannad_remake::content::active_work() != WorkId::TomoyoAfter,
        "请先返回本篇再导入《智代 After》"
    );
    ensure!(
        !tomoyo_busy() && !LOCAL_INSTALLING.swap(true, Ordering::AcqRel),
        "篇章正在安装，请稍后再试"
    );
    let worker = std::thread::Builder::new()
        .name("import-tomoyo-zip".into())
        .spawn(move || {
            let result = bundle::install(&[Package {
                path,
                expected: None,
            }]);
            LOCAL_INSTALLING.store(false, Ordering::Release);
            let _ = finish_install(expansion_task_id(&WorkId::TomoyoAfter), result);
        });
    if worker.is_err() {
        LOCAL_INSTALLING.store(false, Ordering::Release);
    }
    worker?;
    Ok(())
}

fn install_tomoyo(
    full: Option<(&ArtifactFile, u32)>,
    patches: &[ContentPatchRelease],
    dir: &Path,
) -> Result<String> {
    use crate::tomoyo_after::bundle::{self, Package};
    let mut packages = Vec::new();
    if let Some((file, rev)) = full {
        packages.push(Package {
            path: dir.join(&file.name),
            expected: Some((rev, true)),
        });
    }
    let mut sorted: Vec<_> = patches.iter().collect();
    sorted.sort_by_key(|p| p.revision);
    for p in sorted {
        ensure!(
            p.work == WorkId::TomoyoAfter && p.files.len() == 1 && p.packaging == Packaging::Zip,
            "篇章差分文件格式无效"
        );
        packages.push(Package {
            path: dir.join(&p.files[0].name),
            expected: Some((p.revision, false)),
        });
    }
    bundle::install(&packages)
}

pub fn expansion_pending(
    entry: &ExpansionCatalogEntry,
    installed_rev: u32,
) -> Vec<ContentPatchRelease> {
    let base = installed_rev.max(entry.latest_revision);
    let state = clannad_remake::overlay::installed_state(&entry.work);
    entry
        .deltas
        .iter()
        .filter(|d| {
            d.revision > base
                || (entry.work != WorkId::TomoyoAfter
                    && d.revision > entry.latest_revision
                    && state.incomplete_revisions.contains(&d.revision))
        })
        .cloned()
        .collect()
}

pub fn expansion_available(entry: &ExpansionCatalogEntry, installed_rev: u32) -> bool {
    entry.full_package.is_some()
        && clannad_update::version_satisfies(VERSION, Some(&entry.min_engine_version), None)
        && (installed_rev < entry.latest_revision
            || !expansion_pending(entry, installed_rev).is_empty())
}

pub fn start_expansion_download(
    entry: &ExpansionCatalogEntry,
    route_policy: RoutePolicy,
) -> Result<TaskSnapshot> {
    let store = expansion_store()?;
    let installed_rev = store.installed_revision(&entry.work);
    let task_id = expansion_task_id(&entry.work);
    let full = entry
        .full_package
        .as_ref()
        .context("该追加篇章暂未发布可下载的资源包")?
        .clone();
    ensure!(
        clannad_update::version_satisfies(VERSION, Some(&entry.min_engine_version), None),
        "请先将游戏更新至 v{} 或以上",
        entry.min_engine_version
    );
    ensure!(
        expansion_available(entry, installed_rev),
        "当前篇章已是最新版本"
    );
    let needed = expansion_pending(entry, installed_rev);
    if entry.work == WorkId::TomoyoAfter {
        ensure!(
            clannad_remake::content::active_work() != entry.work,
            "请先返回本篇再更新《智代 After》"
        );
        ensure!(!local_installing(), "正在导入本地篇章，请稍后再试");
        if installed_rev < entry.latest_revision {
            ensure!(
                full.packaging == Packaging::Zip && full.files.len() == 1 && full.inner.is_none(),
                "智代 After 需要完整的篇章 ZIP"
            );
        }
    }
    if installed_rev >= entry.latest_revision && !needed.is_empty() {
        let save_dir = clannad_remake::persistence::save_directory()?.join(entry.work.story_id());
        return start_content_download(entry.work.clone(), needed, save_dir, route_policy);
    }
    ensure!(
        clannad_remake::content::active_work() != entry.work,
        "请先返回本篇再更新追加篇章"
    );
    let mut plan = RoutePlan {
        http_files: full
            .files
            .iter()
            .cloned()
            .map(|f| FileTarget {
                artifact: f,
                release_tag: full.tag.clone(),
            })
            .collect(),
        p2p: full.p2p.clone(),
        inner: full.inner.clone(),
        file_magnets: Default::default(),
        stream_each_file: false,
    };
    if !needed.is_empty() {
        if plan.inner.is_none() {
            plan.file_magnets = patch_magnets(&needed);
            if let ([file], Some(source)) = (full.files.as_slice(), &full.p2p)
                && source.layout == clannad_update::manifest::P2pLayout::Files
            {
                plan.file_magnets.insert(file.name.clone(), source.clone());
            }
        }
        plan.p2p = None;
        for patch in &needed {
            ensure!(
                clannad_update::version_satisfies(
                    VERSION,
                    Some(&patch.min_engine_version),
                    patch.max_engine_version.as_deref()
                ) && clannad_update::engine_supports_capabilities(&patch.required_capabilities)
                    .is_empty(),
                "当前版本不支持追加篇章补丁 {}",
                patch.tag
            );
            plan.http_files
                .extend(patch.files.iter().cloned().map(|artifact| FileTarget {
                    artifact,
                    release_tag: patch.tag.clone(),
                }));
        }
    }
    ensure!(
        plan.has_complete_p2p() || route_policy != RoutePolicy::Manual(Route::P2pMagnet),
        "部分文件没有磁力链接，请切换为自动选线"
    );
    let work = entry.work.clone();
    let title = entry.title.clone();
    let rev = entry.latest_revision;
    downloader().start_with_install(
        TaskSpec {
            task_id: task_id.clone(),
            label: format!("追加篇章 · {title}"),
            plan,
            disk_required_bytes: full
                .disk_required_bytes
                .max(full.total_bytes().saturating_mul(3))
                .saturating_add(content_space(&needed)),
            route_policy,
        },
        |_, _| Ok(()),
        move |done| {
            if work == WorkId::TomoyoAfter {
                return finish_install(
                    task_id,
                    install_tomoyo(Some((&full.files[0], rev)), &needed, &done.output_dir),
                );
            }
            let tmp = downloads_dir()?.join(format!("unpack-exp-{}", work.as_str()));
            let mut base = done.clone();
            if !done.used_inner_layout {
                base.files = full.files.clone();
            }
            finish_install(
                task_id,
                with_unpacked(&base, full.packaging, full.inner.as_ref(), &tmp, |dir| {
                    expansion_store()?.install_full_from_dir(&work, rev, &full.tag, dir)?;
                    clannad_remake::overlay::init_work(work.clone(), None)?;
                    if !needed.is_empty() {
                        clannad_remake::content::select_work(&work);
                        let save_dir =
                            clannad_remake::persistence::save_directory()?.join(work.story_id());
                        apply_downloaded_content(&work, &needed, &done.output_dir, &save_dir)?;
                    }
                    Ok(format!("《{title}》安装完成，重启游戏后生效。"))
                }),
            )
        },
    )
}

pub fn uninstall_expansion(work: &WorkId) -> Result<()> {
    ensure!(
        clannad_remake::content::active_work() != *work,
        "请先返回本篇再卸载追加篇章"
    );
    for id in [
        expansion_task_id(work),
        hd_task_id(work, 2),
        hd_task_id(work, 4),
    ] {
        ensure!(
            !downloader().snapshot(&id).is_some_and(|s| s.is_active()),
            "请先等待下载或安装结束"
        );
    }
    ensure!(
        *work != WorkId::TomoyoAfter || !local_installing(),
        "正在安装篇章，请稍后再试"
    );
    let _lock = (*work == WorkId::TomoyoAfter)
        .then(crate::tomoyo_after::bundle::lock)
        .transpose()?;
    let store = expansion_store()?;
    ensure!(
        matches!(store.status(work, &[]), ExpansionStatus::InstalledManaged(_)),
        "未找到已安装的扩展包"
    );
    // Imported HD art is a separate optional package, not part of this removal.
    store.uninstall(work, false)?;
    if *work == WorkId::TomoyoAfter {
        crate::tomoyo_after::bundle::changed();
    }
    clannad_remake::overlay::init_work(work.clone(), None)?;
    clannad_remake::content::unload_extra(work);
    Ok(())
}

pub fn expansion_status(work: &WorkId) -> ExpansionStatus {
    let fallbacks = if *work == WorkId::TomoyoAfter {
        crate::tomoyo_after::bundle::dev_dirs()
    } else {
        Vec::new()
    };
    expansion_store()
        .map(|s| s.status(work, &fallbacks))
        .unwrap_or(ExpansionStatus::NotInstalled)
}

/// Formats byte rates or sizes concisely for UI display.
pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1e9)
    } else if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1e6)
    } else if bytes >= 1_000 {
        format!("{:.0} KB", bytes as f64 / 1e3)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_eta(seconds: Option<u64>) -> String {
    match seconds {
        None => "计算中".into(),
        Some(s) if s < 60 => format!("{s} 秒"),
        Some(s) if s < 3600 => format!("{} 分 {:02} 秒", s / 60, s % 60),
        Some(s) => format!("{} 小时 {:02} 分", s / 3600, (s % 3600) / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn updates_https_has_an_explicit_provider() {
        let config = https_config().build();
        assert!(config.https_only());
        assert!(
            config
                .tls_config()
                .unversioned_rustls_crypto_provider()
                .is_some()
        );
    }

    #[test]
    fn updates_hd_disk_counts_retained_images_and_active_downloads() {
        let parts: Vec<HdPartEntry> = [10, 20, 15]
            .into_iter()
            .map(|n| {
                serde_json::from_value(
            serde_json::json!({"name":format!("{n}.zip"), "bytes":n, "sha256":"a".repeat(64),
                "disk_required_bytes":2*n,"source_hashes":[]})
        ).unwrap()
            })
            .collect();
        assert_eq!(hd_space(&parts, false), 65);
        assert_eq!(hd_space(&parts, true), 90);
    }

    #[test]
    fn updates_expansion_distinguishes_full_and_delta_revisions() {
        let mut entry = Catalogue::default_expansions()
            .remove(&WorkId::TomoyoAfter)
            .unwrap();
        assert!(!expansion_available(&entry, 0));
        entry.latest_revision = 2;
        entry.full_package = Some(serde_json::from_value(serde_json::json!({
            "tag":"expansion-tomoyo-after-r2", "packaging":"zip", "disk_required_bytes":10, "files":[]
        })).unwrap());
        assert!(expansion_available(&entry, 0));
        assert!(!expansion_available(&entry, 2));
        entry.deltas = [3, 2]
            .into_iter()
            .map(|n| {
                serde_json::from_value(serde_json::json!({
                    "tag":format!("content-tomoyo-after-r{n}"), "revision":n,"work":"tomoyo-after",
                    "min_engine_version":"2.2.0", "published_at":"2026-12-14T10:13:14Z",
                    "packaging":"zip","effective_timing":"next_view_open","files":[]
                }))
                .unwrap()
            })
            .collect();
        assert_eq!(expansion_pending(&entry, 0).len(), 1);
        assert!(expansion_available(&entry, 2));
        assert!(!expansion_available(&entry, 3));
        entry.min_engine_version = "99.0.0".into();
        assert!(!expansion_available(&entry, 2));
    }

    fn index() -> String {
        json!({
            "schema": 1, "repository": REPO,
            "platforms": {"macos-arm64":"v2.10.0", "different-platform":"v3.0.0"},
            "releases": {"v2.10.0":{"tag":"v2.10.0","published_at":"2026-12-14T10:13:14Z",
                "url":"https://example.invalid/other","notes":["调整设置"]}},
            "artwork": {"2x":{"tag":"art-2x-20261214", "version":"20261214",
                "published_at":"2026-12-14T02:52:48Z","parts":3,"bytes":5682413368u64}}
        })
        .to_string()
    }

    #[test]
    fn updates_platform_version_is_numeric_and_links_are_local_to_the_repository() {
        let catalogue = parse_v1(index().as_bytes()).unwrap();
        let game = catalogue.game.as_ref().unwrap();
        assert!(game.newer_game("2.9.9"));
        assert!(!game.newer_game("2.10.0"));
        assert!(!game.newer_game("3.0.0"));
        assert_eq!(
            game.link(),
            format!("https://github.com/{REPO}/releases/tag/v2.10.0")
        );
        assert_eq!(
            catalogue.hd_2x.as_ref().unwrap().pack_date(),
            Some(20261214)
        );
        assert!(catalogue.hd_4x.is_none());
    }

    #[test]
    fn updates_reject_invalid_or_unrelated_catalogues() {
        for (from, to) in [
            ("v2.10.0", "v2.10.0-rc1"),
            ("v2.10.0", "v2.10.0/../../other"),
            ("20261214", "20260229"),
            ("art-2x-", "art-4x-"),
            (REPO, "test/other"),
            ("macos-arm64", "absent"),
            ("调整设置", "第一行\\n第二行"),
        ] {
            assert!(
                parse_v1(index().replace(from, to).as_bytes()).is_err(),
                "{to}"
            );
        }
        assert!(parse_v1(format!("{}{}", index(), " ".repeat(LIMIT as usize)).as_bytes()).is_err());
    }

    #[test]
    fn updates_ignore_old_cumulative_feed_and_validate_every_delta() {
        let mut feed: serde_json::Value = serde_json::from_str(&index()).unwrap();
        let key = format!("v{VERSION}");
        let part = |n| {
            json!({"tag":format!("patch-{key}-{n}"),"bytes":123,
            "sha256":"a".repeat(64),"published_at":"2026-12-20T10:20:30Z"})
        };
        feed["patches"][&key] = part(1);
        feed["patch_series"][&key] = json!([part(4), part(2)]);
        feed["patch_series"][&key][0]["paths"] = json!(["assets/art/chapter-one/BG001.png"]);
        let read = |v: &serde_json::Value| parse_v1(v.to_string().as_bytes());
        let catalogue = read(&feed).unwrap();
        let parts = &catalogue.legacy_patch.as_ref().unwrap().pending;
        assert_eq!(
            parts
                .iter()
                .map(|p| (p.revision().unwrap(), p.delta))
                .collect::<Vec<_>>(),
            [(4, true), (2, true)]
        );
        for invalid in [part(4), part(0), part(9), json!({"tag":"bad"})] {
            feed["patch_series"][&key][1] = invalid;
            assert!(read(&feed).is_err());
        }
        feed["patch_series"][&key][1] = part(2);
        feed["patch_series"][&key][1]["paths"] = json!(["../saves/slot.png"]);
        assert!(read(&feed).is_err());
    }

    #[test]
    fn updates_art_revisions_are_scoped_to_the_running_build() {
        let mut feed: serde_json::Value = serde_json::from_str(&index()).unwrap();
        let key = format!("v{VERSION}");
        let read = |v: &serde_json::Value| parse_v1(v.to_string().as_bytes());
        assert!(read(&feed).unwrap().legacy_patch.is_none());
        let patch = json!({"tag":format!("patch-{key}-12"),"bytes":1234,
            "sha256":"a".repeat(64),"published_at":"2026-12-20T10:20:30Z"});
        feed["patch_series"] = json!({"v0.0.0":[patch]});
        assert!(read(&feed).unwrap().legacy_patch.is_none());
        feed["patch_series"][&key] = json!([patch]);
        assert_eq!(
            read(&feed).unwrap().legacy_patch.unwrap().revision(),
            Some(12)
        );
        feed["patch_series"][&key][0]["sha256"] = json!("short");
        assert!(read(&feed).is_err());
        feed["patch_series"][&key][0]["sha256"] = json!("b".repeat(64));
        feed["patch_series"][&key][0]["tag"] = json!("patch-v0.0.0-12");
        assert!(read(&feed).is_err());
    }

    #[test]
    fn updates_use_only_github_for_the_index_and_fall_back_on_invalid_data() {
        let mut requests = vec![];
        let data = fetch_v1_index(|url| {
            requests.push(url.to_owned());
            Ok(if url == FEED {
                "<html>".to_owned()
            } else {
                index()
            })
        })
        .unwrap();
        assert_eq!(requests, [FEED, API_FEED]);
        assert_eq!(data.game.unwrap().tag, "v2.10.0");
        assert!(fetch_v1_index(|_| anyhow::bail!("offline")).is_err());
    }

    #[test]
    fn stale_staged_games_are_pruned_but_deferred_updates_survive() -> anyhow::Result<()> {
        let root =
            std::env::temp_dir().join(format!("clannad-staged-prune-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let stage = root.join("staged-game");
        for (name, marker) in [
            ("2.2.0", "clannad-updater"),
            ("2.2.1", "clannad-updater"),
            ("2.2.2", "staged.json"),
            ("bad", "clannad-updater"),
            ("2.2.0-other", "notes.txt"),
        ] {
            let dir = stage.join(name);
            fs::create_dir_all(&dir)?;
            fs::write(dir.join(marker), b"stub")?;
        }
        prune_staged_games(&stage, "2.2.1")?;
        let left: Vec<String> = fs::read_dir(&stage)?
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(!left.contains(&"2.2.0".to_owned()));
        assert!(!left.contains(&"2.2.1".to_owned()));
        assert!(left.contains(&"2.2.2".to_owned()));
        assert!(left.contains(&"bad".to_owned()));
        assert!(left.contains(&"2.2.0-other".to_owned()));
        fs::remove_dir_all(&root)?;
        Ok(())
    }
}
