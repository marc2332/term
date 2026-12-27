use std::path::{Path, PathBuf};

use marcterm_projects::{ArchiveOutcome, Branch};
use serde_json::json;

use crate::Connection;

impl Connection {
    pub async fn archive_worktrees(
        &self,
        main: &Path,
        worktrees: &[PathBuf],
        force: bool,
        preview: bool,
    ) -> Result<ArchiveOutcome, String> {
        self.post(
            "/api/projects/archive",
            json!({"main": main, "worktrees": worktrees, "force": force, "preview": preview}),
        )
        .await
    }

    pub async fn branches(&self, main: &Path) -> Result<Vec<Branch>, String> {
        self.post("/api/projects/branches", json!({"main": main}))
            .await
    }

    pub async fn create_worktree(&self, main: &Path, branch: &str) -> Result<PathBuf, String> {
        self.post(
            "/api/projects/create-worktree",
            json!({"main": main, "branch": branch}),
        )
        .await
    }
}
