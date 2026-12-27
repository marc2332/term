use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use freya::prelude::UseId;
use marcterm_projects::{Branch, Worktree};
use marcterm_protocol::TabId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProjectId(pub usize);

impl ProjectId {
    pub fn new() -> Self {
        Self(UseId::<ProjectId>::get_in_hook())
    }
}

#[derive(Clone, Copy)]
pub enum ArchiveWorktrees {
    Merged,
    Closed,
    Inactive(Duration),
    InactiveClean(Duration),
}

/// An open project.
#[derive(Clone, PartialEq)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    /// Stable identity, the marcgit root or the main worktree itself.
    pub root: PathBuf,
    /// The repository's main worktree (trunk for marcgit layouts).
    pub main: PathBuf,
    pub worktrees: Vec<Worktree>,
    pub collapsed: bool,
    /// Search existing worktrees and local branches without a checkout.
    pub filtering: bool,
    pub branches: Vec<Branch>,
    pub pending_branches: HashSet<String>,
    pub(crate) branch_generation: u64,
    /// Named collapsible worktree groups, persisted per project root.
    pub groups: Vec<WorktreeGroup>,
    /// Show only worktrees with an open tab.
    pub only_active_worktrees: bool,
    pub(crate) refresh_generation: u64,
}

impl Project {
    /// Index of the group containing `worktree`, if any.
    pub fn group_of(&self, worktree: &str) -> Option<usize> {
        self.groups
            .iter()
            .position(|group| group.worktrees.iter().any(|name| name == worktree))
    }

    /// Remove `worktree` from every group.
    pub(in crate::workspace) fn ungroup_worktree(&mut self, worktree: &str) {
        for group in &mut self.groups {
            group.worktrees.retain(|name| name != worktree);
        }
    }
}

/// A named collapsible set of worktrees inside a project's sidebar section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorktreeGroup {
    pub name: String,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub worktrees: Vec<String>,
}

impl WorktreeGroup {
    pub fn new(name: String, member: String) -> Self {
        Self {
            name,
            collapsed: false,
            worktrees: vec![member],
        }
    }
}

/// A visible sidebar row for one of a project's worktrees.
#[derive(Clone, PartialEq)]
pub struct WorktreeEntry {
    pub worktree: Worktree,
    pub tab: Option<TabId>,
}
