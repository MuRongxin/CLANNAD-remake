//! Crash-safe persistence for download tasks and verified artifacts across restarts.
use crate::{atomic_write, manifest::ArtifactFile, sha256_bytes};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use super::{Route, RoutePolicy};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedTask {
    pub task_id: String,
    pub label: String,
    pub route_policy: RoutePolicy,
    pub last_route: Option<Route>,
    /// Files already downloaded, SHA-256 verified, and committed (e.g., HD parts already imported).
    pub committed_files: BTreeSet<String>,
    /// True if task was paused by the player or interrupted before completion.
    pub paused: bool,
    pub completed: bool,
    pub last_error: Option<String>,
}

impl PersistedTask {
    pub fn new(task_id: String, label: String, route_policy: RoutePolicy) -> Self {
        Self {
            task_id,
            label,
            route_policy,
            last_route: None,
            committed_files: BTreeSet::new(),
            paused: false,
            completed: false,
            last_error: None,
        }
    }

    pub fn load(task_dir: &Path) -> Result<Option<Self>> {
        let path = task_dir.join("state.json");
        match fs::read(&path) {
            Ok(bytes) => Ok(Some(
                serde_json::from_slice(&bytes).context("无法解析下载任务状态")?,
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, task_dir: &Path) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(self)?;
        atomic_write(&task_dir.join("state.json"), &bytes)
    }
}

/// Computes a deterministic fingerprint over an ordered set of expected files.
/// Two routes share a staging directory ONLY when they target the exact same
/// content-identical files (`artifact_set_id` matches). A full archive layout
/// and a multi-volume `.7z.001..N` layout ALWAYS produce distinct IDs.
pub fn artifact_set_id(files: &[ArtifactFile]) -> String {
    let mut entries: Vec<String> = files
        .iter()
        .map(|f| format!("{}:{}:{}", f.name, f.bytes, f.sha256.to_ascii_lowercase()))
        .collect();
    entries.sort();
    sha256_bytes(entries.join("\n").as_bytes())[..16].to_owned()
}

pub fn sanitize_task_dir_name(task_id: &str) -> String {
    let clean: String = task_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        "task".to_owned()
    } else {
        clean
    }
}

pub fn task_dir(downloads_root: &Path, task_id: &str) -> PathBuf {
    downloads_root
        .join("tasks")
        .join(sanitize_task_dir_name(task_id))
}

pub fn artifact_set_dir(task_dir: &Path, files: &[ArtifactFile]) -> PathBuf {
    task_dir.join("sets").join(artifact_set_id(files))
}
