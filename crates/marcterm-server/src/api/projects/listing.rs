use std::collections::HashSet;
use std::path::PathBuf;

use marcterm_projects::{Worktree, list_worktrees};

use crate::api::ApiError;
use crate::github::GitHubRepository;
use crate::workspaces::SessionState;

impl SessionState {
    pub(super) async fn worktree_listing(
        &self,
        main: PathBuf,
        skip_diffs: Vec<String>,
        skip_all: bool,
    ) -> Result<Vec<Worktree>, ApiError> {
        let mut worktrees = list_worktrees(main, skip_diffs, skip_all)
            .await
            .map_err(ApiError::bad_request)?;

        if let Some(main) = worktrees
            .iter()
            .find(|worktree| worktree.is_main)
            .map(|worktree| worktree.path.clone())
        {
            let branches = worktrees
                .iter()
                .filter(|worktree| !worktree.is_main)
                .filter_map(|worktree| worktree.branch.clone())
                .collect::<Vec<_>>();
            let result = GitHubRepository::fetch(&main, &branches).await;
            self.pull_requests
                .apply(&main, &mut worktrees, result)
                .await;
        }

        let awake = self.awake_worktrees(&worktrees).await?;
        Worktree::sort_for_workspace(&mut worktrees, &awake);

        Ok(worktrees)
    }

    async fn awake_worktrees(&self, worktrees: &[Worktree]) -> Result<HashSet<PathBuf>, ApiError> {
        let sessions = self.sessions.lock().await;
        let mut awake = HashSet::new();
        for session in sessions.values() {
            let directory = session.info().map_err(ApiError::internal)?.cwd;
            if let Some(worktree) = worktrees
                .iter()
                .filter(|worktree| directory.starts_with(&worktree.path))
                .max_by_key(|worktree| worktree.path.components().count())
            {
                awake.insert(worktree.path.clone());
            }
        }

        Ok(awake)
    }
}
