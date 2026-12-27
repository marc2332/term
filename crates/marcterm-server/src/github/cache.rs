use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use marcterm_projects::{PullRequestInfo, Worktree};
use tokio::sync::Mutex;

use crate::github::GitHubError;

struct CachedPullRequests {
    updated: Instant,
    branches: HashMap<String, Option<PullRequestInfo>>,
}

#[derive(Default)]
pub struct PullRequestCache {
    repositories: Mutex<HashMap<PathBuf, CachedPullRequests>>,
}

impl PullRequestCache {
    const MAX_REPOSITORIES: usize = 64;

    /// Apply fresh PR statuses or retain the last successful lookup on failure.
    pub async fn apply(
        &self,
        main: &Path,
        worktrees: &mut [Worktree],
        result: Result<HashMap<String, Option<PullRequestInfo>>, GitHubError>,
    ) {
        let mut repositories = self.repositories.lock().await;
        match result {
            Ok(branches) => {
                if !repositories.contains_key(main) && repositories.len() >= Self::MAX_REPOSITORIES
                {
                    let oldest = repositories
                        .iter()
                        .min_by_key(|(_, cached)| cached.updated)
                        .map(|(path, _)| path.clone());
                    if let Some(oldest) = oldest {
                        repositories.remove(&oldest);
                    }
                }

                repositories.insert(
                    main.to_path_buf(),
                    CachedPullRequests {
                        updated: Instant::now(),
                        branches,
                    },
                );
            }
            Err(error) => {
                tracing::warn!(main = %main.display(), %error, "PR lookup unavailable, using cached statuses");
            }
        }

        let cached = repositories.get(main);
        for worktree in worktrees {
            worktree.pull_request = if worktree.is_main {
                None
            } else {
                worktree
                    .branch
                    .as_ref()
                    .and_then(|branch| cached?.branches.get(branch)?.as_ref())
                    .cloned()
            };
        }
    }
}
