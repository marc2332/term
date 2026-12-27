use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use marcterm_projects::{DiffStats, PullRequestInfo, PullRequestStatus, Worktree};

#[test]
fn server_order_prioritizes_pr_status_awake_changes_and_commit_recency() {
    let mut awake = HashSet::new();
    let mut worktrees: Vec<_> = [
        ("unknown", None, false, false, 1),
        ("closed", Some(PullRequestStatus::Closed), true, true, 1),
        ("merged", Some(PullRequestStatus::Merged), true, true, 1),
        ("draft", Some(PullRequestStatus::Draft), true, true, 1),
        (
            "open-sleep-clean",
            Some(PullRequestStatus::Open),
            false,
            false,
            90,
        ),
        (
            "open-sleep-dirty",
            Some(PullRequestStatus::Open),
            false,
            true,
            100,
        ),
        (
            "open-awake-clean",
            Some(PullRequestStatus::Open),
            true,
            false,
            1,
        ),
        (
            "open-awake-dirty-old",
            Some(PullRequestStatus::Open),
            true,
            true,
            10,
        ),
        (
            "open-awake-dirty-new",
            Some(PullRequestStatus::Open),
            true,
            true,
            20,
        ),
        ("main", None, false, false, 0),
    ]
    .into_iter()
    .map(|(name, status, is_awake, dirty, seconds)| {
        let mut worktree = Worktree::placeholder(PathBuf::from("/project").join(name));
        if is_awake {
            awake.insert(worktree.path.clone());
        }
        worktree.is_main = name == "main";
        worktree.last_commit = Some(UNIX_EPOCH + Duration::from_secs(seconds));
        worktree.diff = Some(DiffStats {
            added: u32::from(dirty),
            removed: 0,
        });
        worktree.pull_request = status.map(|status| PullRequestInfo {
            number: 1,
            status,
            url: String::new(),
        });
        worktree
    })
    .collect();

    Worktree::sort_for_workspace(&mut worktrees, &awake);

    assert_eq!(
        worktrees
            .iter()
            .map(|worktree| worktree.name.as_str())
            .collect::<Vec<_>>(),
        [
            "main",
            "open-awake-dirty-new",
            "open-awake-dirty-old",
            "open-awake-clean",
            "open-sleep-dirty",
            "open-sleep-clean",
            "draft",
            "merged",
            "closed",
            "unknown",
        ]
    );
}

#[test]
fn equal_statuses_use_commit_time_then_branch_type_and_stable_name_ties() {
    let mut worktrees: Vec<_> = [
        "unknown",
        "fix-old",
        "misc-new",
        "feat-tie",
        "chore-tie",
        "fix-tie",
        "alpha-tie",
        "beta-tie",
    ]
    .into_iter()
    .map(|name| {
        let mut worktree = Worktree::placeholder(PathBuf::from("/project").join(name));
        worktree.last_commit = match name {
            "unknown" => None,
            "fix-old" => Some(UNIX_EPOCH),
            "misc-new" => Some(UNIX_EPOCH + Duration::from_secs(2)),
            _ => Some(UNIX_EPOCH + Duration::from_secs(1)),
        };
        worktree
    })
    .collect();
    let awake = HashSet::new();
    let expected = [
        "misc-new",
        "fix-tie",
        "feat-tie",
        "chore-tie",
        "alpha-tie",
        "beta-tie",
        "fix-old",
        "unknown",
    ];
    Worktree::sort_for_workspace(&mut worktrees, &awake);
    assert_eq!(
        worktrees
            .iter()
            .map(|worktree| worktree.name.as_str())
            .collect::<Vec<_>>(),
        expected
    );

    worktrees.reverse();
    Worktree::sort_for_workspace(&mut worktrees, &awake);
    assert_eq!(
        worktrees
            .iter()
            .map(|worktree| worktree.name.as_str())
            .collect::<Vec<_>>(),
        expected
    );
}
