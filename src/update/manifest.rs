//! Signed update manifest v2 (Ed25519 envelope) with strict validation and v1 compatibility.
use crate::{
    REPO, WorkId, parse_semver, sha256_bytes, valid_sha1_hex, valid_sha256_hex, validate_filename,
    validate_safe_rel_path,
};
use anyhow::{Context, Result, ensure};
use base64::Engine as _;
use chrono::{Local, NaiveDate};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};

pub const MANIFEST_DOMAIN: &[u8] = b"clannad-remake-manifest-v2\n";
pub const V2_FEED_URL: &str =
    "https://raw.githubusercontent.com/MuRongxin/CLANNAD-remake/updates/v2/index.json";
pub const V2_API_URL: &str =
    "https://api.github.com/repos/MuRongxin/CLANNAD-remake/contents/v2/index.json?ref=updates";
pub const V1_FEED_URL: &str =
    "https://raw.githubusercontent.com/MuRongxin/CLANNAD-remake/updates/updates.json";
pub const V1_API_URL: &str =
    "https://api.github.com/repos/MuRongxin/CLANNAD-remake/contents/updates.json?ref=updates";
pub const MAX_ENVELOPE_BYTES: u64 = 512 * 1024;
pub const MAX_V1_BYTES: u64 = 64 * 1024;
pub const MAX_PATCH_BYTES: u64 = 512 * 1024 * 1024;

// This is the public half of the repository's long-lived update-signing key.
// Keeping it in the client lets local and manually rebuilt packages use the
// signed v2 catalogue too. CI may override it during a planned key rotation by
// exporting CLANNAD_MANIFEST_PUBLIC_HEX, while the private key remains a GitHub
// Actions secret and is never part of the repository.
const DEFAULT_MANIFEST_PUBLIC_HEX: &str =
    "bb92616940d22c82174e40e4d55f073b3598dd9c18981de43be8c0ea8a1ffddb";

/// Pinned publisher Ed25519 public keys (32 raw bytes each), keyed by `key_id`.
/// Operators configure the corresponding private key in GitHub Secrets using
/// `.github/ci/configure_manifest_key.py` and export its public half at compile time.
#[derive(Clone, Debug)]
pub struct TrustStore {
    pub keys: BTreeMap<String, [u8; 32]>,
}

// The build coordinator can export the public half during a key rotation.
// Local builds use the pinned repository key and therefore keep the same
// verified update behaviour as release builds.
impl Default for TrustStore {
    fn default() -> Self {
        let mut keys = BTreeMap::new();
        let raw = option_env!("CLANNAD_MANIFEST_PUBLIC_HEX")
            .filter(|value| !value.is_empty())
            .unwrap_or(DEFAULT_MANIFEST_PUBLIC_HEX);
        assert!(
            raw.len() == 64 && raw.is_ascii(),
            "invalid manifest public key"
        );
        let key = std::array::from_fn(|i| {
            u8::from_str_radix(&raw[i * 2..i * 2 + 2], 16)
                .expect("invalid manifest public key")
        });
        keys.insert("ed25519-2026-1".to_owned(), key);
        Self { keys }
    }
}

impl TrustStore {
    pub fn configured(&self) -> bool {
        !self.keys.is_empty()
    }

    pub fn with_key(key_id: impl Into<String>, public_key: [u8; 32]) -> Self {
        let mut keys = BTreeMap::new();
        keys.insert(key_id.into(), public_key);
        Self { keys }
    }

    pub fn verify_envelope(&self, envelope_bytes: &[u8]) -> Result<SignedManifest> {
        ensure!(
            !envelope_bytes.is_empty() && envelope_bytes.len() as u64 <= MAX_ENVELOPE_BYTES,
            "更新清单体积异常"
        );
        let env: SignedEnvelope =
            serde_json::from_slice(envelope_bytes).context("更新清单信封格式无效")?;
        ensure!(env.envelope_version == 1, "不支持的清单信封版本");
        let pubkey = self
            .keys
            .get(&env.key_id)
            .with_context(|| format!("未受信任的清单签名密钥：{}", env.key_id))?;
        let sig = base64::engine::general_purpose::STANDARD
            .decode(env.signature.trim())
            .context("清单签名 Base64 格式无效")?;
        ensure!(sig.len() == 64, "清单签名长度无效");

        let mut msg = Vec::with_capacity(MANIFEST_DOMAIN.len() + env.payload.len());
        msg.extend_from_slice(MANIFEST_DOMAIN);
        msg.extend_from_slice(env.payload.as_bytes());
        UnparsedPublicKey::new(&ED25519, pubkey)
            .verify(&msg, &sig)
            .map_err(|_| anyhow::anyhow!("更新清单签名校验失败"))?;

        let manifest: ManifestV2 =
            serde_json::from_str(&env.payload).context("更新清单载荷格式无效")?;
        manifest.validate()?;
        Ok(SignedManifest {
            key_id: env.key_id,
            payload_sha256: sha256_bytes(env.payload.as_bytes()),
            raw_envelope: envelope_bytes.to_vec(),
            manifest,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedEnvelope {
    pub envelope_version: u32,
    pub key_id: String,
    pub signature: String,
    pub payload: String,
}

#[derive(Debug, Clone)]
pub struct SignedManifest {
    pub key_id: String,
    pub payload_sha256: String,
    pub raw_envelope: Vec<u8>,
    pub manifest: ManifestV2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectiveTiming {
    NextRenderAfterTransition,
    NextViewOpen,
    NextSceneOrPlayback,
    ReturnToTitleAfterSaveCheck,
    NextLaunch,
}

impl EffectiveTiming {
    pub fn label(self) -> &'static str {
        match self {
            Self::NextRenderAfterTransition => "下次显示时生效（转场中则等待转场结束）",
            Self::NextViewOpen => "下次打开对应页面时生效",
            Self::NextSceneOrPlayback => "下次载入场景或播放片段时生效",
            Self::ReturnToTitleAfterSaveCheck => "回到标题页并通过旧档兼容检查后生效",
            Self::NextLaunch => "重启游戏后生效",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Packaging {
    Raw,
    Zip,
    TarGz,
    Sevenz,
    #[serde(rename = "multi_volume_7z_then_raw", alias = "multi_volume7z_then_raw")]
    MultiVolume7zThenRaw,
    #[serde(rename = "multi_volume_7z_then_zip", alias = "multi_volume7z_then_zip")]
    MultiVolume7zThenZip,
    #[serde(
        rename = "multi_volume_7z_then_tar_gz",
        alias = "multi_volume7z_then_tar_gz"
    )]
    MultiVolume7zThenTarGz,
    #[serde(
        rename = "ipa_and_multi_volume_7z_raw",
        alias = "ipa_and_multi_volume7z_raw"
    )]
    IpaAndMultiVolume7zRaw,
}

impl Packaging {
    pub fn is_multi_volume(self) -> bool {
        matches!(
            self,
            Self::MultiVolume7zThenRaw
                | Self::MultiVolume7zThenZip
                | Self::MultiVolume7zThenTarGz
                | Self::IpaAndMultiVolume7zRaw
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallKind {
    DesktopLinux,
    DesktopWindows,
    DesktopMacos,
    AndroidApk,
    IosUnsignedIpa,
    SwitchOffline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum P2pLayout {
    /// Torrent distributes the complete unsplit inner package (e.g., .tar.gz or .zip).
    Inner,
    /// Torrent distributes the exact same files array (e.g., .7z.001..N or HD part ZIPs).
    Files,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct P2pSource {
    pub magnet: String,
    pub infohash_v1: String,
    #[serde(default)]
    pub infohash_v2: Option<String>,
    pub layout: P2pLayout,
    #[serde(default)]
    pub trackers: Vec<String>,
    #[serde(default)]
    pub peer_hints_url: Option<String>,
}

impl P2pSource {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.magnet.starts_with("magnet:?")
                && self.magnet.len() <= 2048
                && !self.magnet.chars().any(char::is_control),
            "磁力链接无效"
        );
        ensure!(valid_sha1_hex(&self.infohash_v1), "磁力 v1 哈希无效");
        if let Some(v2) = &self.infohash_v2 {
            ensure!(valid_sha256_hex(v2), "磁力 v2 哈希无效");
        }
        ensure!(self.trackers.len() <= 32, "Tracker 数量超限");
        for tr in &self.trackers {
            ensure!(
                (tr.starts_with("http://")
                    || tr.starts_with("https://")
                    || tr.starts_with("udp://"))
                    && tr.len() <= 512
                    && !tr.chars().any(char::is_control),
                "Tracker 地址无效"
            );
        }
        if let Some(url) = &self.peer_hints_url {
            ensure!(
                url.starts_with("https://")
                    && url.len() <= 512
                    && !url.chars().any(char::is_control),
                "节点提示地址必须使用 HTTPS"
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactFile {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    #[serde(default)]
    pub url_override: Option<String>,
}

impl ArtifactFile {
    pub fn validate(&self) -> Result<()> {
        validate_filename(&self.name)?;
        ensure!(self.bytes > 0, "文件大小无效：{}", self.name);
        ensure!(
            valid_sha256_hex(&self.sha256),
            "文件哈希无效：{}",
            self.name
        );
        if let Some(url) = &self.url_override {
            ensure!(
                url.starts_with("https://") || url.starts_with("http://127.0.0.1:"),
                "无效的下载地址"
            );
        }
        Ok(())
    }

    pub fn github_release_url(&self, tag: &str) -> String {
        if let Some(url) = &self.url_override {
            return url.clone();
        }
        format!(
            "https://github.com/{REPO}/releases/download/{tag}/{}",
            self.name
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlatformArtifact {
    #[serde(default)]
    pub payload_sha256: Option<String>,
    pub install_kind: InstallKind,
    pub packaging: Packaging,
    pub disk_required_bytes: u64,
    #[serde(default)]
    pub inner: Option<ArtifactFile>,
    pub files: Vec<ArtifactFile>,
    #[serde(default)]
    pub p2p: Option<P2pSource>,
}

impl PlatformArtifact {
    pub fn total_download_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    pub fn validate(&self) -> Result<()> {
        if let Some(digest) = &self.payload_sha256 {
            ensure!(valid_sha256_hex(digest), "应用文件清单摘要无效");
        }
        ensure!(
            !self.files.is_empty() && self.files.len() <= 128,
            "发布文件数量异常"
        );
        let mut names = HashSet::new();
        for f in &self.files {
            f.validate()?;
            ensure!(names.insert(&f.name), "重复的发布文件名：{}", f.name);
        }
        if self.packaging.is_multi_volume() {
            let inner = self
                .inner
                .as_ref()
                .context("分卷发布缺少完整包校验信息（ORIGINAL-SHA256SUMS）")?;
            // Older releases signed the inner digest but did not record its size.
            if inner.bytes == 0 {
                validate_filename(&inner.name)?;
                ensure!(
                    valid_sha256_hex(&inner.sha256) && inner.url_override.is_none(),
                    "完整包摘要无效"
                );
            } else {
                inner.validate()?;
            }
        } else if let Some(inner) = &self.inner {
            inner.validate()?;
        }
        if let Some(p2p) = &self.p2p {
            p2p.validate()?;
            if p2p.layout == P2pLayout::Inner {
                ensure!(
                    self.inner.as_ref().is_some_and(|f| f.bytes > 0),
                    "P2P 完整包布局缺少 inner 校验信息"
                );
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameRelease {
    pub tag: String,
    pub published_at: String,
    #[serde(default)]
    pub notes: Vec<String>,
    pub artifacts: BTreeMap<String, PlatformArtifact>,
}

impl GameRelease {
    pub fn newer_than(&self, installed: &str) -> bool {
        parse_semver(installed)
            .zip(self.tag.strip_prefix('v').and_then(parse_semver))
            .is_some_and(|(cur, latest)| latest > cur)
    }

    pub fn release_page_url(&self) -> String {
        format!("https://github.com/{REPO}/releases/tag/{}", self.tag)
    }

    pub fn formatted_date(&self) -> String {
        format_rfc3339_date(&self.published_at)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HdPartEntry {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    #[serde(default)]
    pub disk_required_bytes: u64,
    /// Optional list of `input_sha256` hashes covered by this ZIP part, allowing
    /// the client to skip parts whose images are already installed and valid.
    #[serde(default)]
    pub source_hashes: Vec<String>,
    #[serde(default)]
    pub url_override: Option<String>,
}

impl HdPartEntry {
    pub fn as_artifact_file(&self) -> ArtifactFile {
        ArtifactFile {
            name: self.name.clone(),
            bytes: self.bytes,
            sha256: self.sha256.clone(),
            url_override: self.url_override.clone(),
        }
    }

    pub fn validate(&self) -> Result<()> {
        validate_filename(&self.name)?;
        ensure!(
            self.name.ends_with(".zip"),
            "高清分包必须为 ZIP：{}",
            self.name
        );
        ensure!(self.bytes > 0, "高清分包大小无效");
        ensure!(valid_sha256_hex(&self.sha256), "高清分包哈希无效");
        for h in &self.source_hashes {
            ensure!(valid_sha256_hex(h), "高清分包源图哈希无效");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HdPackRelease {
    pub work: WorkId,
    pub scale: u32,
    pub tag: String,
    pub version: String,
    pub published_at: String,
    #[serde(default)]
    pub notes: Vec<String>,
    pub parts: Vec<HdPartEntry>,
    #[serde(default)]
    pub p2p: Option<P2pSource>,
}

impl HdPackRelease {
    pub fn pack_date(&self) -> Option<u32> {
        date_number(&self.version)
    }

    pub fn total_bytes(&self) -> u64 {
        self.parts.iter().map(|p| p.bytes).sum()
    }

    pub fn release_page_url(&self) -> String {
        format!("https://github.com/{REPO}/releases/tag/{}", self.tag)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(matches!(self.scale, 2 | 4), "不支持的高清倍率");
        ensure!(date_number(&self.version).is_some(), "高清包日期版本无效");
        ensure!(
            !self.parts.is_empty() && self.parts.len() <= 64,
            "高清分包数量异常"
        );
        let mut names = HashSet::new();
        for p in &self.parts {
            p.validate()?;
            ensure!(names.insert(&p.name), "高清分包名称重复");
        }
        if let Some(p2p) = &self.p2p {
            p2p.validate()?;
            ensure!(p2p.layout == P2pLayout::Files, "高清包磁力必须包含独立 ZIP");
        }
        validate_notes(&self.notes)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentGroupSummary {
    pub id: String,
    pub effective_timing: EffectiveTiming,
    #[serde(default)]
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentPatchRelease {
    pub tag: String,
    pub work: WorkId,
    pub revision: u32,
    pub min_engine_version: String,
    #[serde(default)]
    pub max_engine_version: Option<String>,
    #[serde(default)]
    pub required_capabilities: Vec<String>,
    pub published_at: String,
    #[serde(default)]
    pub notes: Vec<String>,
    pub packaging: Packaging,
    pub effective_timing: EffectiveTiming,
    #[serde(default)]
    pub disk_required_bytes: u64,
    pub files: Vec<ArtifactFile>,
    #[serde(default)]
    pub p2p: Option<P2pSource>,
    #[serde(default)]
    pub groups: Vec<ContentGroupSummary>,
    /// Legacy compatibility flag: true if this patch came from v1 art patch_series.
    #[serde(default)]
    pub legacy_art_patch: bool,
}

impl ContentPatchRelease {
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    pub fn release_page_url(&self) -> String {
        format!("https://github.com/{REPO}/releases/tag/{}", self.tag)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.revision > 0, "内容修订号必须大于 0");
        ensure!(
            parse_semver(&self.min_engine_version).is_some(),
            "最低程序版本无效"
        );
        if let Some(max) = &self.max_engine_version {
            ensure!(parse_semver(max).is_some(), "最高程序版本无效");
        }
        ensure!(
            !self.files.is_empty() && self.files.len() <= 32,
            "内容补丁文件数异常"
        );
        for f in &self.files {
            f.validate()?;
            ensure!(f.bytes <= MAX_PATCH_BYTES, "内容补丁单文件超过限制");
        }
        if let Some(p2p) = &self.p2p {
            p2p.validate()?;
        }
        ensure!(
            self.p2p
                .as_ref()
                .is_none_or(|p| p.layout == P2pLayout::Files),
            "内容包磁力布局不匹配"
        );
        for group in &self.groups {
            ensure!(
                !group.id.is_empty() && group.id.len() <= 128,
                "内容组 ID 无效"
            );
            for p in &group.paths {
                validate_safe_rel_path(p)?;
            }
        }
        validate_notes(&self.notes)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpansionPackage {
    pub tag: String,
    pub packaging: Packaging,
    pub disk_required_bytes: u64,
    #[serde(default)]
    pub inner: Option<ArtifactFile>,
    pub files: Vec<ArtifactFile>,
    #[serde(default)]
    pub p2p: Option<P2pSource>,
}

impl ExpansionPackage {
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.files.is_empty() && self.files.len() <= 64,
            "追加篇章文件数异常"
        );
        for f in &self.files {
            f.validate()?;
        }
        if self.packaging.is_multi_volume() {
            self.inner
                .as_ref()
                .context("追加篇章分卷缺少完整包校验信息")?
                .validate()?;
        }
        if let Some(p2p) = &self.p2p {
            p2p.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpansionCatalogEntry {
    pub work: WorkId,
    pub story_id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    pub original_requirement: String,
    #[serde(default)]
    pub unlock_flag: Option<String>,
    pub min_engine_version: String,
    pub latest_revision: u32,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub full_package: Option<ExpansionPackage>,
    #[serde(default)]
    pub deltas: Vec<ContentPatchRelease>,
}

impl ExpansionCatalogEntry {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.work.is_expansion(), "追加篇章不能使用主篇标识");
        ensure!(
            parse_semver(&self.min_engine_version).is_some(),
            "追加篇章程序版本无效"
        );
        ensure!(!self.title.trim().is_empty(), "追加篇章标题为空");
        if let Some(pkg) = &self.full_package {
            pkg.validate()?;
        }
        let mut last_rev = None;
        for delta in &self.deltas {
            ensure!(delta.work == self.work, "追加篇章增量补丁作品不匹配");
            delta.validate()?;
            if let Some(prev) = last_rev {
                ensure!(delta.revision < prev, "追加篇章增量补丁须按修订号降序排列");
            }
            last_rev = Some(delta.revision);
        }
        validate_notes(&self.notes)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestV2 {
    pub schema: u32,
    pub repository: String,
    pub generated_at: String,
    pub platforms: BTreeMap<String, String>,
    pub releases: BTreeMap<String, GameRelease>,
    #[serde(default)]
    pub artwork: BTreeMap<WorkId, BTreeMap<String, HdPackRelease>>,
    #[serde(default)]
    pub content_series: BTreeMap<WorkId, Vec<ContentPatchRelease>>,
    #[serde(default)]
    pub expansions: BTreeMap<WorkId, ExpansionCatalogEntry>,
}

impl ManifestV2 {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.schema == 2, "不支持的清单 schema 版本");
        ensure!(self.repository == REPO, "更新清单仓库不匹配");
        chrono::DateTime::parse_from_rfc3339(&self.generated_at).context("清单生成时间无效")?;
        ensure!(!self.platforms.is_empty(), "清单缺少平台映射");
        for (platform, tag) in &self.platforms {
            ensure!(
                tag.strip_prefix('v').and_then(parse_semver).is_some(),
                "平台 {platform} 版本标签无效：{tag}"
            );
            let rel = self
                .releases
                .get(tag)
                .with_context(|| format!("平台 {platform} 缺少对应 release {tag}"))?;
            ensure!(rel.tag == *tag, "release 标签不匹配");
            ensure!(
                rel.artifacts.contains_key(platform),
                "release {tag} 缺少平台 {platform} 产物"
            );
        }
        for (tag, rel) in &self.releases {
            ensure!(rel.tag == *tag, "release 键与标签不一致");
            chrono::DateTime::parse_from_rfc3339(&rel.published_at).context("发布时间无效")?;
            validate_notes(&rel.notes)?;
            for artifact in rel.artifacts.values() {
                artifact.validate()?;
            }
        }
        for (work, scales) in &self.artwork {
            for (scale_key, pack) in scales {
                ensure!(
                    (scale_key == "2x" && pack.scale == 2)
                        || (scale_key == "4x" && pack.scale == 4),
                    "高清包倍率键不匹配"
                );
                ensure!(pack.work == *work, "高清包作品键不匹配");
                pack.validate()?;
            }
        }
        for (work, series) in &self.content_series {
            // Legacy art revisions are independent of the general content sequence.
            let mut last = [None; 2];
            for patch in series {
                ensure!(patch.work == *work, "内容补丁作品键不匹配");
                patch.validate()?;
                let previous = &mut last[usize::from(patch.legacy_art_patch)];
                if let Some(prev) = *previous {
                    ensure!(patch.revision < prev, "内容补丁须按修订号降序排列");
                }
                *previous = Some(patch.revision);
            }
        }
        for (work, exp) in &self.expansions {
            ensure!(exp.work == *work, "追加篇章作品键不匹配");
            exp.validate()?;
        }
        Ok(())
    }

    pub fn game_for_platform(&self, platform: &str) -> Option<(&GameRelease, &PlatformArtifact)> {
        let tag = self.platforms.get(platform)?;
        let rel = self.releases.get(tag)?;
        let art = rel.artifacts.get(platform)?;
        Some((rel, art))
    }

    pub fn hd_pack(&self, work: &WorkId, scale: u32) -> Option<&HdPackRelease> {
        let key = match scale {
            2 => "2x",
            4 => "4x",
            _ => return None,
        };
        self.artwork.get(work)?.get(key)
    }
}

pub fn date_number(date: &str) -> Option<u32> {
    if date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    NaiveDate::parse_from_str(date, "%Y%m%d").ok()?;
    date.parse().ok()
}

pub fn format_rfc3339_date(rfc3339: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(rfc3339)
        .map(|dt| dt.with_timezone(&Local).format("%Y.%m.%d").to_string())
        .unwrap_or_else(|_| rfc3339.to_owned())
}

fn validate_notes(notes: &[String]) -> Result<()> {
    ensure!(
        notes.len() <= 16
            && notes
                .iter()
                .all(|n| n.chars().count() <= 240 && !n.chars().any(char::is_control)),
        "更新说明格式无效"
    );
    Ok(())
}

/// Fetches the signed v2 manifest from GitHub Raw, falling back to GitHub Contents API.
/// Only GitHub endpoints are trusted as manifest sources.
pub fn fetch_signed_manifest(trust: &TrustStore, user_agent: &str) -> Result<SignedManifest> {
    fetch_signed_manifest_with(trust, |url| {
        http_get_limited(url, user_agent, MAX_ENVELOPE_BYTES)
    })
}

pub fn fetch_signed_manifest_with(
    trust: &TrustStore,
    mut read: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<SignedManifest> {
    let mut from = |url: &str| {
        let bytes = read(url)?;
        trust.verify_envelope(&bytes)
    };
    from(V2_FEED_URL).or_else(|_| from(V2_API_URL))
}

fn http_get_limited(url: &str, user_agent: &str, limit: u64) -> Result<Vec<u8>> {
    let config = ureq::Agent::config_builder()
        .tls_config(crate::tls_config())
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(8)))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut request = agent.get(url).header("User-Agent", user_agent);
    if url.starts_with("https://api.github.com/") {
        request = request.header("Accept", "application/vnd.github.raw+json");
    }
    let mut response = request.call()?;
    ensure!(response.status() == 200, "更新清单响应状态异常");
    Ok(response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()?)
}

/// Signs a serialized `ManifestV2` JSON string into a `SignedEnvelope` using a PKCS#8 Ed25519 key.
/// Used by test suites and local release utilities.
pub fn sign_payload_pkcs8(
    key_id: &str,
    pkcs8_bytes: &[u8],
    payload_json: String,
) -> Result<Vec<u8>> {
    let keypair = ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8_bytes)
        .map_err(|_| anyhow::anyhow!("无效的 Ed25519 PKCS#8 私钥"))?;
    let mut msg = Vec::with_capacity(MANIFEST_DOMAIN.len() + payload_json.len());
    msg.extend_from_slice(MANIFEST_DOMAIN);
    msg.extend_from_slice(payload_json.as_bytes());
    let sig = keypair.sign(&msg);
    let envelope = SignedEnvelope {
        envelope_version: 1,
        key_id: key_id.to_owned(),
        signature: base64::engine::general_purpose::STANDARD.encode(sig.as_ref()),
        payload: payload_json,
    };
    Ok(serde_json::to_vec(&envelope)?)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ring::{rand::SystemRandom, signature::KeyPair};

    pub(crate) fn test_keypair() -> (Vec<u8>, TrustStore) {
        let rng = SystemRandom::new();
        let pkcs8 = ring::signature::Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pub_bytes: [u8; 32] = kp.public_key().as_ref().try_into().unwrap();
        (
            pkcs8.as_ref().to_vec(),
            TrustStore::with_key("test-key-1", pub_bytes),
        )
    }

    pub(crate) fn sample_manifest() -> ManifestV2 {
        let hash = "a".repeat(64);
        let hash2 = "b".repeat(64);
        ManifestV2 {
            schema: 2,
            repository: REPO.to_owned(),
            generated_at: "2026-12-25T15:00:00Z".to_owned(),
            platforms: BTreeMap::from([("linux-x86_64".to_owned(), "v2.3.0".to_owned())]),
            releases: BTreeMap::from([(
                "v2.3.0".to_owned(),
                GameRelease {
                    tag: "v2.3.0".to_owned(),
                    published_at: "2026-12-25T15:00:00Z".to_owned(),
                    notes: vec!["接入统一下载器".to_owned()],
                    artifacts: BTreeMap::from([(
                        "linux-x86_64".to_owned(),
                        PlatformArtifact {
                            payload_sha256: None,
                            install_kind: InstallKind::DesktopLinux,
                            packaging: Packaging::MultiVolume7zThenTarGz,
                            disk_required_bytes: 5_000_000_000,
                            inner: Some(ArtifactFile {
                                name: "clannad-remake-v2.3.0-linux-x86_64.tar.gz".to_owned(),
                                bytes: 2_400_000_000,
                                sha256: hash.clone(),
                                url_override: None,
                            }),
                            files: vec![ArtifactFile {
                                name: "clannad-remake-v2.3.0-linux-x86_64.7z.001".to_owned(),
                                bytes: 2_400_000_128,
                                sha256: hash2.clone(),
                                url_override: None,
                            }],
                            p2p: Some(P2pSource {
                                magnet: format!("magnet:?xt=urn:btih:{}", "1".repeat(40)),
                                infohash_v1: "1".repeat(40),
                                infohash_v2: None,
                                layout: P2pLayout::Inner,
                                trackers: vec![
                                    "udp://tracker.example.org:6969/announce".to_owned(),
                                ],
                                peer_hints_url: Some(
                                    "https://seed.example.org/peers.json".to_owned(),
                                ),
                            }),
                        },
                    )]),
                },
            )]),
            artwork: BTreeMap::from([(
                WorkId::Main,
                BTreeMap::from([(
                    "4x".to_owned(),
                    HdPackRelease {
                        work: WorkId::Main,
                        scale: 4,
                        tag: "art-4x-20261214".to_owned(),
                        version: "20261214".to_owned(),
                        published_at: "2026-12-14T02:52:48Z".to_owned(),
                        notes: vec![],
                        parts: vec![HdPartEntry {
                            name: "clannad-remake-art-4x-20261214-01-of-10.zip".to_owned(),
                            bytes: 1_800_000_000,
                            sha256: hash.clone(),
                            disk_required_bytes: 3_600_000_000,
                            source_hashes: vec![hash2.clone()],
                            url_override: None,
                        }],
                        p2p: None,
                    },
                )]),
            )]),
            content_series: BTreeMap::from([(
                WorkId::Main,
                vec![ContentPatchRelease {
                    tag: "content-main-r2".to_owned(),
                    work: WorkId::Main,
                    revision: 2,
                    min_engine_version: "2.2.1".to_owned(),
                    max_engine_version: None,
                    required_capabilities: vec!["art_group_v1".to_owned()],
                    published_at: "2026-12-25T15:00:00Z".to_owned(),
                    notes: vec!["修正渚表情差分".to_owned()],
                    packaging: Packaging::Zip,
                    effective_timing: EffectiveTiming::NextRenderAfterTransition,
                    disk_required_bytes: 10_000_000,
                    files: vec![ArtifactFile {
                        name: "clannad-remake-content-main-r2.zip".to_owned(),
                        bytes: 5_000_000,
                        sha256: hash.clone(),
                        url_override: None,
                    }],
                    p2p: None,
                    groups: vec![ContentGroupSummary {
                        id: "nagisa-fix".to_owned(),
                        effective_timing: EffectiveTiming::NextRenderAfterTransition,
                        paths: vec!["assets/art/chapter-one/CGNG10.png".to_owned()],
                    }],
                    legacy_art_patch: false,
                }],
            )]),
            expansions: BTreeMap::from([(
                WorkId::TomoyoAfter,
                ExpansionCatalogEntry {
                    work: WorkId::TomoyoAfter,
                    story_id: WorkId::TomoyoAfter.story_id().to_owned(),
                    title: "智代 After".to_owned(),
                    subtitle: "It's a Wonderful Life".to_owned(),
                    original_requirement: "需自备《智代 After》RealLive 原版目录".to_owned(),
                    unlock_flag: Some("@智代シナリオをクリアした".to_owned()),
                    min_engine_version: "2.2.1".to_owned(),
                    latest_revision: 1,
                    published_at: Some("2026-12-25T15:00:00Z".to_owned()),
                    notes: vec!["首次独立发布".to_owned()],
                    full_package: Some(ExpansionPackage {
                        tag: "expansion-tomoyo-after-r1".to_owned(),
                        packaging: Packaging::Zip,
                        disk_required_bytes: 800_000_000,
                        inner: None,
                        files: vec![ArtifactFile {
                            name: "clannad-remake-expansion-tomoyo-after-r1.zip".to_owned(),
                            bytes: 350_000_000,
                            sha256: hash,
                            url_override: None,
                        }],
                        p2p: None,
                    }),
                    deltas: vec![],
                },
            )]),
        }
    }

    #[test]
    fn release_packaging_spelling_roundtrips() {
        for (name, expected) in [
            ("multi_volume_7z_then_zip", Packaging::MultiVolume7zThenZip),
            (
                "multi_volume_7z_then_tar_gz",
                Packaging::MultiVolume7zThenTarGz,
            ),
            ("multi_volume_7z_then_raw", Packaging::MultiVolume7zThenRaw),
            (
                "ipa_and_multi_volume_7z_raw",
                Packaging::IpaAndMultiVolume7zRaw,
            ),
        ] {
            assert_eq!(serde_json::to_value(expected).unwrap(), name);
            assert_eq!(
                serde_json::from_value::<Packaging>(serde_json::json!(name)).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn signed_manifest_verifies_and_rejects_tampering_or_wrong_key() {
        let (pkcs8, trust) = test_keypair();
        let payload = serde_json::to_string(&sample_manifest()).unwrap();
        let envelope = sign_payload_pkcs8("test-key-1", &pkcs8, payload).unwrap();

        let verified = trust.verify_envelope(&envelope).unwrap();
        assert_eq!(verified.key_id, "test-key-1");
        assert_eq!(verified.manifest.platforms["linux-x86_64"], "v2.3.0");
        assert!(verified.manifest.releases["v2.3.0"].newer_than("2.2.1"));

        // Tamper one byte in the payload -> must reject!
        let mut tampered: SignedEnvelope = serde_json::from_slice(&envelope).unwrap();
        tampered.payload = tampered.payload.replace("v2.3.0", "v2.3.1");
        assert!(
            trust
                .verify_envelope(&serde_json::to_vec(&tampered).unwrap())
                .is_err()
        );

        // Wrong trust store key -> must reject!
        let (_, other_trust) = test_keypair();
        assert!(other_trust.verify_envelope(&envelope).is_err());

        // Fallback from raw endpoint failure to API endpoint
        let mut requested = Vec::new();
        let fetched = fetch_signed_manifest_with(&trust, |url| {
            requested.push(url.to_owned());
            if url == V2_FEED_URL {
                Ok(b"<html>bad gateway</html>".to_vec())
            } else {
                Ok(envelope.clone())
            }
        })
        .unwrap();
        assert_eq!(requested, [V2_FEED_URL, V2_API_URL]);
        assert_eq!(fetched.payload_sha256, verified.payload_sha256);
    }

    #[test]
    fn legacy_and_general_revisions_have_separate_sequences() {
        let mut manifest = sample_manifest();
        let series = manifest.content_series.get_mut(&WorkId::Main).unwrap();
        let mut legacy = series[0].clone();
        legacy.tag = format!("patch-v2.3.0-{}", legacy.revision);
        legacy.legacy_art_patch = true;
        series.push(legacy.clone());
        manifest.validate().unwrap();
        manifest
            .content_series
            .get_mut(&WorkId::Main)
            .unwrap()
            .push(legacy);
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn manifest_rejects_path_traversal_and_missing_multi_volume_inner() {
        let (pkcs8, trust) = test_keypair();
        let mut m = sample_manifest();
        m.releases
            .get_mut("v2.3.0")
            .unwrap()
            .artifacts
            .get_mut("linux-x86_64")
            .unwrap()
            .inner = None;
        let env =
            sign_payload_pkcs8("test-key-1", &pkcs8, serde_json::to_string(&m).unwrap()).unwrap();
        assert!(trust.verify_envelope(&env).is_err());

        let mut m2 = sample_manifest();
        m2.content_series.get_mut(&WorkId::Main).unwrap()[0].groups[0]
            .paths
            .push("../saves/slot-1.json".to_owned());
        let env2 =
            sign_payload_pkcs8("test-key-1", &pkcs8, serde_json::to_string(&m2).unwrap()).unwrap();
        assert!(trust.verify_envelope(&env2).is_err());
    }
}
