mod auth;
mod cache;
mod query;

pub use cache::PullRequestCache;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use marcterm_projects::PullRequestInfo;
use octocrab::Octocrab;

use crate::github::auth::RepositoryAuth;
use crate::github::query::{PullRequestData, PullRequestQuery};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitHubError {
    RepositoryUnavailable,
    AuthenticationUnavailable,
    RequestFailed,
    InvalidResponse,
}

impl std::fmt::Display for GitHubError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::RepositoryUnavailable => "GitHub repository could not be resolved",
            Self::AuthenticationUnavailable => {
                "GitHub authentication is unavailable. Run gh auth login on the server"
            }
            Self::RequestFailed => "GitHub request failed",
            Self::InvalidResponse => "GitHub returned an invalid response",
        })
    }
}

impl std::error::Error for GitHubError {}

pub struct GitHubRepository {
    owner: String,
    name: String,
    client: Octocrab,
}

impl GitHubRepository {
    const BATCH_SIZE: usize = 20;
    const TIMEOUT: Duration = Duration::from_secs(15);

    pub fn new(owner: String, name: String, client: Octocrab) -> Self {
        Self {
            owner,
            name,
            client,
        }
    }

    pub async fn connect(main: &Path) -> Result<Self, GitHubError> {
        Self::connect_with_gh(main, Path::new("gh")).await
    }

    pub async fn connect_with_gh(main: &Path, executable: &Path) -> Result<Self, GitHubError> {
        let auth = RepositoryAuth::load(main, executable).await?;
        Ok(Self::new(auth.owner, auth.name, auth.client))
    }

    pub async fn fetch(
        main: &Path,
        branches: &[String],
    ) -> Result<HashMap<String, Option<PullRequestInfo>>, GitHubError> {
        let mut seen = HashSet::new();
        let branches: Vec<_> = branches
            .iter()
            .filter(|branch| seen.insert(branch.as_str()))
            .cloned()
            .collect();
        if branches.is_empty() {
            return Ok(HashMap::new());
        }
        let mut pull_requests = tokio::time::timeout(Self::TIMEOUT, async {
            let repository = Self::connect(main).await?;
            repository.pull_requests(&branches).await
        })
        .await
        .map_err(|_| GitHubError::RequestFailed)??;
        Ok(branches
            .into_iter()
            .map(|branch| {
                let info = pull_requests.remove(&branch);
                (branch, info)
            })
            .collect())
    }

    async fn pull_requests(
        &self,
        branches: &[String],
    ) -> Result<HashMap<String, PullRequestInfo>, GitHubError> {
        let mut pull_requests = HashMap::new();
        for batch in branches.chunks(Self::BATCH_SIZE) {
            let query = PullRequestQuery::new(&self.owner, &self.name, batch);
            let response: PullRequestData = self
                .client
                .graphql(&query)
                .await
                .map_err(|_| GitHubError::RequestFailed)?;
            response.append(batch, &mut pull_requests)?;
        }
        Ok(pull_requests)
    }
}
