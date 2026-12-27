use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use futures::{StreamExt, stream};
use marcterm_projects::{ProjectRepository, Worktree, list_worktrees};
use tokio::sync::{Mutex, Notify, OnceCell, Semaphore, watch};
use tokio::task::AbortHandle;

use crate::api::ApiError;
use crate::github::{GitHubRepository, PullRequestCache};

pub(crate) struct WorktreeCache {
    repositories: Mutex<HashMap<PathBuf, RepositoryEntry>>,
    discovery: Arc<Semaphore>,
    worker: OnceLock<Option<AbortHandle>>,
    wake: Arc<Notify>,
    changes: watch::Sender<()>,
}

#[derive(Default)]
struct Snapshot {
    discovered: OnceCell<()>,
    worktrees: Mutex<Vec<Worktree>>,
}

impl Snapshot {
    async fn replace(&self, mut worktrees: Vec<Worktree>, keep_commit_times: bool) -> bool {
        let mut previous = self.worktrees.lock().await;
        let by_path: HashMap<_, _> = previous.iter().map(|tree| (&tree.path, tree)).collect();
        for tree in &mut worktrees {
            if let Some(old) = by_path
                .get(&tree.path)
                .filter(|old| old.branch == tree.branch)
            {
                tree.diff = old.diff;
                tree.pull_request.clone_from(&old.pull_request);
                if keep_commit_times {
                    tree.last_commit = old.last_commit;
                }
            }
        }

        if *previous == worktrees {
            return false;
        }
        *previous = worktrees;
        true
    }
}

struct RefreshJob {
    main: PathBuf,
    snapshot: Arc<Snapshot>,
    pull_requests: bool,
}

struct RepositoryEntry {
    snapshot: Arc<Snapshot>,
    last_used: Instant,
    last_pr_refresh: Option<Instant>,
    refresh_requested: bool,
    changes: watch::Sender<()>,
}

impl Default for RepositoryEntry {
    fn default() -> Self {
        Self {
            snapshot: Arc::default(),
            last_used: Instant::now(),
            last_pr_refresh: None,
            refresh_requested: false,
            changes: watch::Sender::new(()),
        }
    }
}

pub(crate) struct WorktreeSubscription {
    changes: watch::Receiver<()>,
}

impl WorktreeSubscription {
    pub(crate) fn take_change(&mut self) -> bool {
        if self.changes.has_changed().unwrap_or(false) {
            self.changes.borrow_and_update();
            true
        } else {
            false
        }
    }
}

impl Default for WorktreeCache {
    fn default() -> Self {
        Self {
            repositories: Mutex::default(),
            discovery: Arc::new(Semaphore::new(4)),
            worker: OnceLock::new(),
            wake: Arc::default(),
            changes: watch::Sender::new(()),
        }
    }
}

impl Drop for WorktreeCache {
    fn drop(&mut self) {
        self.stop();
    }
}

impl WorktreeCache {
    const MAX_REPOSITORIES: usize = 64;
    const REFRESH_INTERVAL: Duration = Duration::from_secs(30);
    const PR_REFRESH_INTERVAL: Duration = Duration::from_secs(60);

    pub(super) async fn key(main: PathBuf) -> PathBuf {
        tokio::fs::canonicalize(&main).await.unwrap_or(main)
    }

    pub(super) async fn read(&self, main: PathBuf) -> Result<Vec<Worktree>, ApiError> {
        let snapshot = {
            let mut repositories = self.repositories.lock().await;
            let entry = Self::entry(&mut repositories, main.clone());
            entry.last_used = Instant::now();
            entry.snapshot.clone()
        };

        snapshot
            .discovered
            .get_or_try_init(|| async {
                let permit = self
                    .discovery
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(ApiError::internal)?;
                let worktrees = tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    ProjectRepository::open(&main)?.worktrees()
                })
                .await
                .map_err(ApiError::internal)?
                .map_err(ApiError::bad_request)?;
                snapshot.replace(worktrees, true).await;
                Ok::<_, ApiError>(())
            })
            .await?;

        Ok(snapshot.worktrees.lock().await.clone())
    }

    fn entry(
        repositories: &mut HashMap<PathBuf, RepositoryEntry>,
        main: PathBuf,
    ) -> &mut RepositoryEntry {
        if !repositories.contains_key(&main) {
            Self::trim(repositories, Self::MAX_REPOSITORIES - 1);
        }
        repositories.entry(main).or_default()
    }

    fn trim(repositories: &mut HashMap<PathBuf, RepositoryEntry>, limit: usize) {
        while repositories.len() > limit {
            let Some(oldest) = repositories
                .iter()
                .filter(|(_, entry)| entry.changes.receiver_count() == 0)
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(path, _)| path.clone())
            else {
                break;
            };
            repositories.remove(&oldest);
        }
    }

    pub(crate) fn changes(&self) -> watch::Receiver<()> {
        self.changes.subscribe()
    }

    pub(crate) async fn subscribe(
        self: &Arc<Self>,
        main: PathBuf,
        pull_requests: &Arc<PullRequestCache>,
    ) -> WorktreeSubscription {
        let key = Self::key(main).await;
        let mut repositories = self.repositories.lock().await;
        let entry = Self::entry(&mut repositories, key);
        entry.last_used = Instant::now();
        if entry.changes.receiver_count() == 0 {
            entry.refresh_requested = true;
            self.wake.notify_one();
        }
        let subscription = WorktreeSubscription {
            changes: entry.changes.subscribe(),
        };
        drop(repositories);
        self.start(pull_requests.clone());
        subscription
    }

    pub(super) async fn invalidate(&self, main: &Path) {
        let mut repositories = self.repositories.lock().await;
        if let Some(entry) = repositories.get_mut(main) {
            let worktrees = entry.snapshot.worktrees.lock().await.clone();
            entry.snapshot = Arc::new(Snapshot {
                discovered: OnceCell::new(),
                worktrees: Mutex::new(worktrees),
            });
            entry.last_pr_refresh = None;
            entry.refresh_requested = true;
            entry.changes.send_replace(());
            self.changes.send_replace(());
            self.wake.notify_one();
        }
    }

    pub(crate) fn stop(&self) {
        if let Some(worker) = self.worker.get_or_init(|| None) {
            worker.abort();
        }
    }

    fn start(self: &Arc<Self>, pull_requests: Arc<PullRequestCache>) {
        self.worker.get_or_init(|| {
            let cache = Arc::downgrade(self);
            let wake = self.wake.clone();
            let worker = tokio::spawn(async move {
                let mut interval = tokio::time::interval_at(
                    tokio::time::Instant::now() + Self::REFRESH_INTERVAL,
                    Self::REFRESH_INTERVAL,
                );
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    let periodic = tokio::select! {
                        _ = interval.tick() => true,
                        _ = wake.notified() => false,
                    };
                    let Some(active_cache) = cache.upgrade() else {
                        break;
                    };
                    let jobs = active_cache.refresh_jobs(periodic).await;
                    drop(active_cache);
                    stream::iter(jobs)
                        .map(|job| job.refresh(&cache, &pull_requests))
                        .buffer_unordered(2)
                        .for_each(|()| async {})
                        .await;
                }
            });
            Some(worker.abort_handle())
        });
    }

    async fn refresh_jobs(&self, periodic: bool) -> Vec<RefreshJob> {
        let mut repositories = self.repositories.lock().await;
        Self::trim(&mut repositories, Self::MAX_REPOSITORIES);
        repositories
            .iter_mut()
            .filter(|(_, entry)| {
                entry.changes.receiver_count() > 0 && (periodic || entry.refresh_requested)
            })
            .map(|(main, entry)| {
                entry.refresh_requested = false;
                let pull_requests = entry
                    .last_pr_refresh
                    .is_none_or(|time| time.elapsed() >= Self::PR_REFRESH_INTERVAL);
                if pull_requests {
                    entry.last_pr_refresh = Some(Instant::now());
                }
                RefreshJob {
                    main: main.clone(),
                    snapshot: entry.snapshot.clone(),
                    pull_requests,
                }
            })
            .collect()
    }
}

impl RefreshJob {
    async fn notify(&self, cache: &std::sync::Weak<WorktreeCache>) {
        let Some(cache) = cache.upgrade() else { return };
        let repositories = cache.repositories.lock().await;
        if let Some(entry) = repositories.get(&self.main)
            && Arc::ptr_eq(&entry.snapshot, &self.snapshot)
            && entry.changes.receiver_count() > 0
        {
            entry.changes.send_replace(());
            cache.changes.send_replace(());
        }
    }

    async fn refresh(
        self,
        cache: &std::sync::Weak<WorktreeCache>,
        pull_requests: &PullRequestCache,
    ) {
        let Some(active_cache) = cache.upgrade() else {
            return;
        };
        let active = active_cache
            .repositories
            .lock()
            .await
            .get(&self.main)
            .is_some_and(|entry| {
                Arc::ptr_eq(&entry.snapshot, &self.snapshot) && entry.changes.receiver_count() > 0
            });
        drop(active_cache);
        if !active {
            return;
        }

        let mut worktrees = match list_worktrees(self.main.clone(), Vec::new(), true).await {
            Ok(worktrees) => worktrees,
            Err(error) => {
                tracing::warn!(main = %self.main.display(), %error, "Worktree snapshot refresh failed");
                return;
            }
        };
        worktrees.sort_unstable_by(|left, right| left.path.cmp(&right.path));

        let mut discovered = false;
        self.snapshot
            .discovered
            .get_or_init(|| async {
                self.snapshot.replace(worktrees.clone(), false).await;
                discovered = true;
            })
            .await;
        if discovered || self.snapshot.replace(worktrees.clone(), false).await {
            self.notify(cache).await;
        }

        let refresh_diffs = async {
            let mut updated = worktrees.clone();
            Worktree::refresh_diffs(&mut updated, &[]).await;
            let changed = {
                let mut snapshot = self.snapshot.worktrees.lock().await;
                snapshot
                    .iter_mut()
                    .zip(updated)
                    .fold(false, |changed, (tree, updated)| {
                        let differs = tree.diff != updated.diff;
                        tree.diff = updated.diff;
                        changed || differs
                    })
            };
            if changed {
                self.notify(cache).await;
            }
        };
        let refresh_prs = async {
            if self.pull_requests {
                let branches: Vec<_> = worktrees
                    .iter()
                    .filter(|tree| !tree.is_main)
                    .filter_map(|tree| tree.branch.clone())
                    .collect();
                let result = GitHubRepository::fetch(&self.main, &branches).await;
                let mut updated = worktrees.clone();
                pull_requests.apply(&self.main, &mut updated, result).await;
                let changed = {
                    let mut snapshot = self.snapshot.worktrees.lock().await;
                    snapshot
                        .iter_mut()
                        .zip(updated)
                        .fold(false, |changed, (tree, updated)| {
                            let differs = tree.pull_request != updated.pull_request;
                            tree.pull_request = updated.pull_request;
                            changed || differs
                        })
                };
                if changed {
                    self.notify(cache).await;
                }
            }
        };
        tokio::join!(refresh_diffs, refresh_prs);
    }
}
