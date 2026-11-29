use std::collections::HashSet;
use std::path::PathBuf;

use marcterm_projects::Worktree;

use crate::api::ApiError;
use crate::api::projects::WorktreeCache;
use crate::workspaces::SessionState;

impl SessionState {
    pub(super) async fn worktree_listing(
        &self,
        main: PathBuf,
        skip_diffs: Vec<String>,
        skip_all: bool,
    ) -> Result<Vec<Worktree>, ApiError> {
        self.ensure_running()?;
        let main = WorktreeCache::key(main).await;
        let mut worktrees = self.worktrees.read(main).await?;
        for worktree in &mut worktrees {
            if skip_all || skip_diffs.contains(&worktree.name) {
                worktree.diff = None;
            }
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
