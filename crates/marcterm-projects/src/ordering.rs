use std::cmp::Reverse;
use std::collections::HashSet;
use std::path::PathBuf;

use crate::{PullRequestStatus, Worktree};

impl Worktree {
    /// Main first, then PR status, awake state, changes, commit recency, and branch type.
    pub fn sort_for_workspace(worktrees: &mut [Self], awake: &HashSet<PathBuf>) {
        worktrees.sort_by_cached_key(|worktree| {
            let pull_request_rank = match worktree
                .pull_request
                .as_ref()
                .map(|pull_request| pull_request.status)
            {
                Some(PullRequestStatus::Open) => 0,
                Some(PullRequestStatus::Draft) => 1,
                Some(PullRequestStatus::Merged) => 2,
                Some(PullRequestStatus::Closed) => 3,
                None => 4,
            };
            let branch_rank = match worktree.branch_prefix() {
                "fix" | "bugfix" | "hotfix" => 0,
                "feat" | "feature" => 1,
                "chore" => 2,
                _ => 3,
            };

            (
                !worktree.is_main,
                pull_request_rank,
                !awake.contains(&worktree.path),
                worktree.diff.is_none_or(|diff| diff.is_clean()),
                Reverse(worktree.last_commit),
                branch_rank,
                worktree.name.clone(),
                worktree.path.clone(),
            )
        });
    }
}
