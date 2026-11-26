use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

mod ordering;

#[cfg(feature = "host")]
mod host;
#[cfg(feature = "host")]
mod repository;
#[cfg(feature = "host")]
pub use host::*;
#[cfg(feature = "host")]
pub use repository::ProjectRepository;

pub type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "worktrees", rename_all = "snake_case")]
pub enum ArchiveOutcome {
    Completed(Vec<PathBuf>),
    NeedsConfirmation(Vec<PathBuf>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Branch {
    pub name: String,
    pub worktree: Option<PathBuf>,
    pub last_commit: Option<SystemTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DiffStats {
    pub added: u32,
    pub removed: u32,
}

impl DiffStats {
    pub fn is_clean(&self) -> bool {
        self.added == 0 && self.removed == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PullRequestStatus {
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestInfo {
    pub number: u64,
    pub status: PullRequestStatus,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worktree {
    pub name: String,
    pub path: PathBuf,
    pub is_main: bool,
    pub branch: Option<String>,
    pub diff: Option<DiffStats>,
    pub last_commit: Option<SystemTime>,
    pub pull_request: Option<PullRequestInfo>,
}

impl Worktree {
    pub fn branch_prefix(&self) -> &str {
        &self.name[..self.name.find(['/', '-', '_']).unwrap_or(self.name.len())]
    }
    pub fn placeholder(path: PathBuf) -> Self {
        Self {
            name: dir_name(&path),
            path,
            is_main: false,
            branch: None,
            diff: None,
            last_commit: None,
            pull_request: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub root: PathBuf,
    pub main: PathBuf,
    pub name: String,
}

pub fn dir_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}
