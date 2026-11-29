use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use blocking::unblock;
use futures::stream::{self, StreamExt};
use gix::bstr::{BString, ByteSlice};
use gix::diff::blob::pipeline::{Mode, WorktreeRoots};
use gix::diff::blob::platform::prepare_diff::Operation;
use gix::diff::blob::{Diff, ResourceKind};
use gix::object::tree::EntryKind;

use crate::{DiffStats, ProjectInfo, ProjectRepository, Result, Worktree, dir_name};

fn git_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// The main worktree first, then every linked worktree git knows about.
fn worktree_entries(main: &Path) -> Result<Vec<Worktree>> {
    ProjectRepository::open(main)?.worktrees()
}

/// Resolve a project from any path inside a git repository or a marcgit root.
pub fn detect_project(path: &Path) -> Result<ProjectInfo> {
    if path.join("trunk").join(".git").exists() {
        return detect_project(&path.join("trunk"));
    }
    if !path.is_dir() {
        return Err(format!("{} is not a directory", path.display()));
    }
    let repo = gix::discover(path)
        .map_err(|_| format!("{} is not inside a git repository", path.display()))?;
    let main = repo
        .main_repo()
        .map_err(git_error)?
        .workdir()
        .ok_or("bare repositories have no worktree")?
        .to_path_buf();

    let root = match (main.file_name(), main.parent()) {
        (Some(name), Some(parent)) if name == "trunk" => parent.to_path_buf(),
        _ => main.clone(),
    };
    Ok(ProjectInfo {
        name: dir_name(&root),
        root,
        main,
    })
}

/// Whether `root` still looks like a project, without invoking git.
pub fn project_exists(root: &Path) -> bool {
    root.join(".git").exists() || root.join("trunk").join(".git").exists()
}

/// List the repository's worktrees, main first, skipping hidden rows' diff stats.
pub async fn list_worktrees(
    main: PathBuf,
    skip_diffs: Vec<String>,
    skip_all_diffs: bool,
) -> Result<Vec<Worktree>> {
    let started = Instant::now();
    tracing::info!(main = %main.display(), skip_all_diffs, "Worktree refresh requested");
    let (mut worktrees, commit_times, skip_diffs) = unblock(move || {
        let discovery_started = Instant::now();
        tracing::info!(main = %main.display(), "Worktree discovery started");
        let worktrees = worktree_entries(&main)?;
        tracing::info!(main = %main.display(), count = worktrees.len(), elapsed_ms = discovery_started.elapsed().as_millis() as u64, "Worktree discovery finished");

        let commits_started = Instant::now();
        tracing::info!(main = %main.display(), "Branch timestamps started");
        let commit_times = branch_commit_times(&main);
        tracing::info!(main = %main.display(), count = commit_times.len(), elapsed_ms = commits_started.elapsed().as_millis() as u64, "Branch timestamps finished");
        Ok::<_, String>((worktrees, commit_times, skip_diffs))
    })
    .await?;

    for worktree in &mut worktrees {
        worktree.last_commit = worktree
            .branch
            .as_ref()
            .and_then(|branch| commit_times.get(branch))
            .copied();
    }
    if !skip_all_diffs {
        Worktree::refresh_diffs(&mut worktrees, &skip_diffs).await;
    }
    tracing::info!(
        worktrees = worktrees.len(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "Worktree refresh finished"
    );
    Ok(worktrees)
}

impl Worktree {
    pub async fn refresh_diffs(worktrees: &mut [Self], skip_diffs: &[String]) {
        let diff_requests: Vec<_> = worktrees
            .iter()
            .map(|worktree| (!skip_diffs.contains(&worktree.name)).then(|| worktree.path.clone()))
            .collect();
        tracing::info!(
            worktrees = worktrees.len(),
            requested_diffs = diff_requests.iter().flatten().count(),
            "Worktree diff batch started"
        );
        let diffs: Vec<Option<DiffStats>> = stream::iter(diff_requests)
            .map(|path| async move {
                match path {
                    Some(path) => Some(unblock(move || diff_stats(&path)).await),
                    None => None,
                }
            })
            .buffered(4)
            .collect()
            .await;

        for (worktree, diff) in worktrees.iter_mut().zip(diffs) {
            worktree.diff = diff;
        }
    }
}

/// Committer time of every local branch's tip.
fn branch_commit_times(main: &Path) -> HashMap<String, SystemTime> {
    let times = || -> Option<HashMap<String, SystemTime>> {
        let repo = gix::open(main).ok()?;
        let references = repo.references().ok()?;
        let branches = references.local_branches().ok()?;
        Some(
            branches
                .flatten()
                .filter_map(|mut branch| {
                    let name = branch.name().shorten().to_string();
                    let seconds = branch.peel_to_commit().ok()?.time().ok()?.seconds;
                    let seconds = u64::try_from(seconds).ok()?;
                    Some((name, UNIX_EPOCH + Duration::from_secs(seconds)))
                })
                .collect(),
        )
    };
    times().unwrap_or_default()
}

/// Lines added/removed against HEAD (including untracked files, binary files ignored).
fn diff_stats(worktree: &Path) -> DiffStats {
    let span = tracing::info_span!("worktree_diff", worktree = %worktree.display());
    let _entered = span.enter();
    let started = Instant::now();
    tracing::info!("Diff started");
    let stats = || -> Option<DiffStats> {
        let repo = gix::open(worktree).ok()?;
        let head = match repo.head() {
            Ok(head) if head.is_unborn() => None,
            Ok(_) => Some(repo.head_tree().ok()?),
            Err(_) => return None,
        };
        tracing::info!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            "Repository and HEAD loaded"
        );
        let status_started = Instant::now();
        tracing::info!("Status scan started");
        let mut changes = repo
            .status(gix::progress::Discard)
            .ok()?
            .untracked_files(gix::status::UntrackedFiles::Files)
            .tree_index_track_renames(gix::status::tree_index::TrackRenames::Disabled)
            .index_worktree_rewrites(None)
            .index_worktree_options_mut(|options| options.thread_limit = Some(4))
            .into_iter(Vec::new())
            .ok()?;
        let mut paths: HashSet<BString> = HashSet::new();
        for change in changes.by_ref() {
            match change {
                Ok(change) => {
                    paths.insert(change.location().to_owned());
                }
                Err(error) => {
                    tracing::warn!(%error, "Status scan failed");
                    return None;
                }
            }
        }

        tracing::info!(
            changed_paths = paths.len(),
            elapsed_ms = status_started.elapsed().as_millis() as u64,
            "Status scan finished"
        );

        if let Some(mut outcome) = changes.into_outcome()
            && outcome.has_changes()
        {
            let write_started = Instant::now();
            tracing::info!("Index metadata refresh started");
            if let Some(result) = outcome.write_changes() {
                match result {
                    Ok(()) => {
                        tracing::info!(
                            elapsed_ms = write_started.elapsed().as_millis() as u64,
                            "Index metadata refresh finished"
                        );
                    }
                    Err(error) => {
                        tracing::warn!(%error, "Could not refresh index metadata");
                    }
                }
            }
        }

        let roots = WorktreeRoots {
            old_root: None,
            new_root: Some(worktree.to_path_buf()),
        };
        let mut cache = repo.diff_resource_cache(Mode::ToGit, roots).ok()?;
        let null = gix::ObjectId::null(repo.object_hash());

        let mut stats = DiffStats::default();
        for path in paths {
            let file_started = Instant::now();
            tracing::info!(path = %path, "File HEAD lookup started");
            let entry = match &head {
                Some(head) => head
                    .lookup_entry_by_path(gix::path::from_bstr(path.as_bstr()).ok()?)
                    .ok()?,
                None => None,
            };
            let (id, kind) = match entry {
                Some(entry) => (entry.id().detach(), entry.mode().kind()),
                None => (null, EntryKind::Blob),
            };
            tracing::info!(path = %path, "File source load started");
            let Ok(()) =
                cache.set_resource(id, kind, path.as_bstr(), ResourceKind::OldOrSource, &repo)
            else {
                tracing::info!(path = %path, "File source unavailable, skipping");
                continue;
            };
            tracing::info!(path = %path, "File destination load started");
            let Ok(()) = cache.set_resource(
                null,
                EntryKind::Blob,
                path.as_bstr(),
                ResourceKind::NewOrDestination,
                &repo,
            ) else {
                tracing::info!(path = %path, "File destination unavailable, skipping");
                continue;
            };
            tracing::info!(path = %path, "File diff preparation started");
            let Ok(outcome) = cache.prepare_diff() else {
                tracing::info!(path = %path, "File diff preparation failed, skipping");
                continue;
            };
            let Operation::InternalDiff { algorithm } = outcome.operation else {
                tracing::info!(path = %path, "File has no internal text diff, skipping");
                continue;
            };
            tracing::info!(path = %path, "File diff computation started");
            let diff = Diff::compute(algorithm, &outcome.interned_input());
            stats.added += diff.count_additions();
            stats.removed += diff.count_removals();
            tracing::info!(path = %path, elapsed_ms = file_started.elapsed().as_millis() as u64, "File diff finished");
        }
        Some(stats)
    };
    let result = stats();
    tracing::info!(
        success = result.is_some(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "Diff finished"
    );
    result.unwrap_or_default()
}
