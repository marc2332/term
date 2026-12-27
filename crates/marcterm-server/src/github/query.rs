use std::collections::HashMap;

use marcterm_projects::{PullRequestInfo, PullRequestStatus};
use serde::{Deserialize, Serialize};

use crate::github::GitHubError;

#[derive(Serialize)]
pub(super) struct PullRequestQuery {
    query: String,
    variables: HashMap<String, String>,
}

impl PullRequestQuery {
    pub fn new(owner: &str, name: &str, branches: &[String]) -> Self {
        let mut variables =
            HashMap::from([("owner".into(), owner.into()), ("repo".into(), name.into())]);
        let mut declarations = vec!["$owner: String!".to_owned(), "$repo: String!".to_owned()];
        let mut selections = Vec::new();
        for (index, branch) in branches.iter().enumerate() {
            let alias = format!("branch{index}");
            declarations.push(format!("${alias}: String!"));
            variables.insert(alias.clone(), branch.clone());
            selections.push(format!("{alias}: pullRequests(headRefName: ${alias}, states: [OPEN, CLOSED, MERGED], first: 1, orderBy: {{field: CREATED_AT, direction: DESC}}) {{ nodes {{ number headRefName state isDraft url }} }}"));
        }
        let query = format!(
            "query({}) {{ repository(owner: $owner, name: $repo) {{ {} }} }}",
            declarations.join(", "),
            selections.join(" ")
        );
        Self { query, variables }
    }
}

#[derive(Deserialize)]
pub(super) struct PullRequestData {
    repository: Option<HashMap<String, PullRequestConnection>>,
}

impl PullRequestData {
    pub fn append(
        self,
        branches: &[String],
        results: &mut HashMap<String, PullRequestInfo>,
    ) -> Result<(), GitHubError> {
        let mut repository = self.repository.ok_or(GitHubError::InvalidResponse)?;
        for (index, branch) in branches.iter().enumerate() {
            let connection = repository
                .remove(&format!("branch{index}"))
                .ok_or(GitHubError::InvalidResponse)?;
            if let Some(pull_request) = connection
                .nodes
                .into_iter()
                .flatten()
                .find(|pull_request| pull_request.head_ref_name == *branch)
                && let Some(info) = pull_request.info()
            {
                results.insert(branch.clone(), info);
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct PullRequestConnection {
    nodes: Vec<Option<PullRequest>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRequest {
    number: u64,
    head_ref_name: String,
    state: PullRequestState,
    is_draft: bool,
    url: String,
}

impl PullRequest {
    fn info(self) -> Option<PullRequestInfo> {
        let status = match self.state {
            PullRequestState::Open if self.is_draft => PullRequestStatus::Draft,
            PullRequestState::Open => PullRequestStatus::Open,
            PullRequestState::Merged => PullRequestStatus::Merged,
            PullRequestState::Closed => PullRequestStatus::Closed,
            PullRequestState::Unknown => return None,
        };
        Some(PullRequestInfo {
            number: self.number,
            status,
            url: self.url,
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum PullRequestState {
    Open,
    Merged,
    Closed,
    #[serde(other)]
    Unknown,
}
