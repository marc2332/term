use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use marcgit::{Marcgit, RemovalOutcome};

use crate::{ArchiveOutcome, Branch, Result, Worktree};

pub struct ProjectRepository {
    client: Marcgit,
    main: PathBuf,
}

impl ProjectRepository {
    pub fn open(path: &Path) -> Result<Self> {
        let repository = gix::discover(path).map_err(|error| error.to_string())?;
        let main = repository
            .main_repo()
            .map_err(|error| error.to_string())?
            .workdir()
            .ok_or("bare repositories have no worktree")?
            .to_path_buf();
        let client = Marcgit::open(&main).map_err(|error| error.to_string())?;
        Ok(Self { client, main })
    }

    pub fn worktrees(&self) -> Result<Vec<Worktree>> {
        let mut worktrees: Vec<_> = self
            .client
            .list()
            .map_err(|error| error.to_string())?
            .into_iter()
            .filter(|worktree| !worktree.bare && !worktree.prunable)
            .map(|worktree| Worktree {
                is_main: worktree.path == self.main,
                branch: worktree.branch,
                ..Worktree::placeholder(worktree.path)
            })
            .collect();
        worktrees.sort_by_key(|worktree| !worktree.is_main);
        Ok(worktrees)
    }

    pub fn archive(&self, paths: &[PathBuf], force: bool, preview: bool) -> Result<ArchiveOutcome> {
        let outcome = self
            .client
            .archive_worktrees(paths, force, preview)
            .map_err(|error| error.to_string())?;
        Ok(match outcome {
            RemovalOutcome::Completed(worktrees) => ArchiveOutcome::Completed(
                worktrees
                    .into_iter()
                    .map(|worktree| worktree.path)
                    .collect(),
            ),
            RemovalOutcome::NeedsConfirmation(worktrees) => ArchiveOutcome::NeedsConfirmation(
                worktrees
                    .into_iter()
                    .map(|worktree| worktree.path)
                    .collect(),
            ),
        })
    }

    pub fn branches(&self) -> Result<Vec<Branch>> {
        let worktrees = self.client.list().map_err(|error| error.to_string())?;
        let repository = gix::open(&self.main).map_err(|error| error.to_string())?;
        let references = repository.references().map_err(|error| error.to_string())?;
        let mut branches = Vec::new();
        for branch in references
            .local_branches()
            .map_err(|error| error.to_string())?
        {
            let mut branch = branch.map_err(|error| error.to_string())?;
            let name = branch.name().shorten().to_string();
            let last_commit = branch
                .peel_to_commit()
                .ok()
                .and_then(|commit| commit.time().ok())
                .and_then(|time| u64::try_from(time.seconds).ok())
                .map(|seconds| UNIX_EPOCH + Duration::from_secs(seconds));
            let worktree = worktrees
                .iter()
                .find(|worktree| worktree.branch.as_deref() == Some(&name))
                .map(|worktree| worktree.path.clone());
            branches.push(Branch {
                name,
                worktree,
                last_commit,
            });
        }
        branches.sort_by(|first, second| {
            second
                .last_commit
                .cmp(&first.last_commit)
                .then_with(|| first.name.cmp(&second.name))
        });
        Ok(branches)
    }

    pub fn create_worktree(&self, branch: &str) -> Result<PathBuf> {
        self.client
            .work(branch, true)
            .map(|navigation| navigation.path)
            .map_err(|error| error.to_string())
    }
}
