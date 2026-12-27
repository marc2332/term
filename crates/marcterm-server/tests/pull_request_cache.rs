use std::collections::HashMap;
use std::path::{Path, PathBuf};

use marcterm_projects::{PullRequestInfo, PullRequestStatus, Worktree};
use marcterm_server::github::{GitHubError, PullRequestCache};

#[tokio::test]
async fn failed_lookups_keep_last_known_status_without_crossing_repository_or_branch_boundaries() {
    let cache = PullRequestCache::default();
    let mut worktree = Worktree::placeholder(PathBuf::from("/project/topic"));
    worktree.branch = Some("topic".to_string());
    let merged = PullRequestInfo {
        number: 42,
        status: PullRequestStatus::Merged,
        url: "https://github.com/owner/project/pull/42".to_string(),
    };
    let mut worktrees = vec![worktree];
    cache
        .apply(
            Path::new("/project"),
            &mut worktrees,
            Ok(HashMap::from([("topic".to_string(), Some(merged.clone()))])),
        )
        .await;
    worktrees[0].pull_request = None;

    cache
        .apply(
            Path::new("/project"),
            &mut worktrees,
            Err(GitHubError::RequestFailed),
        )
        .await;
    assert_eq!(worktrees[0].pull_request, Some(merged.clone()));

    cache
        .apply(
            Path::new("/other"),
            &mut worktrees,
            Err(GitHubError::AuthenticationUnavailable),
        )
        .await;
    assert!(worktrees[0].pull_request.is_none());
    worktrees[0].branch = Some("different".to_string());
    cache
        .apply(
            Path::new("/project"),
            &mut worktrees,
            Err(GitHubError::RequestFailed),
        )
        .await;
    assert!(worktrees[0].pull_request.is_none());

    worktrees[0].branch = Some("topic".to_string());
    cache
        .apply(
            Path::new("/project"),
            &mut worktrees,
            Ok(HashMap::from([("topic".to_string(), None)])),
        )
        .await;
    cache
        .apply(
            Path::new("/project"),
            &mut worktrees,
            Err(GitHubError::RequestFailed),
        )
        .await;
    assert!(worktrees[0].pull_request.is_none());
}
