use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use octocrab::{Octocrab, ReqwestClientConfig};
use reqwest::{Client, redirect::Policy};
use serde::Deserialize;
use tokio::process::Command;
use url::Url;

use crate::github::{GitHubError, GitHubRepository};

pub(super) struct RepositoryAuth {
    pub owner: String,
    pub name: String,
    pub client: Octocrab,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RepositoryIdentity {
    name_with_owner: String,
    url: String,
}

impl RepositoryAuth {
    pub async fn load(main: &Path, executable: &Path) -> Result<Self, GitHubError> {
        let identity = Self::command(
            main,
            executable,
            &["repo", "view", "--json", "nameWithOwner,url"],
            GitHubError::RepositoryUnavailable,
        )
        .await?;
        let identity: RepositoryIdentity =
            serde_json::from_slice(&identity).map_err(|_| GitHubError::RepositoryUnavailable)?;
        let url = Url::parse(&identity.url).map_err(|_| GitHubError::RepositoryUnavailable)?;
        let (owner, name) = identity
            .name_with_owner
            .split_once('/')
            .ok_or(GitHubError::RepositoryUnavailable)?;
        if owner.is_empty()
            || name.is_empty()
            || name.contains('/')
            || url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !url
                .path()
                .trim_matches('/')
                .eq_ignore_ascii_case(&identity.name_with_owner)
        {
            return Err(GitHubError::RepositoryUnavailable);
        }
        let host = url.host_str().ok_or(GitHubError::RepositoryUnavailable)?;
        let hostname = match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        };
        let base_uri = if host == "github.com" && url.port().is_none() {
            "https://api.github.com".to_owned()
        } else {
            format!("{}/api", url.origin().ascii_serialization())
        };
        let credential = Self::command(
            main,
            executable,
            &["auth", "token", "--hostname", &hostname],
            GitHubError::AuthenticationUnavailable,
        )
        .await?;
        let mut token =
            String::from_utf8(credential).map_err(|_| GitHubError::AuthenticationUnavailable)?;
        while token.ends_with(['\r', '\n']) {
            token.pop();
        }
        if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(GitHubError::AuthenticationUnavailable);
        }

        let http = Client::builder()
            .https_only(true)
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(GitHubRepository::TIMEOUT)
            .build()
            .map_err(|_| GitHubError::RequestFailed)?;
        let client = Octocrab::builder()
            .personal_token(token)
            .base_uri(base_uri)
            .map_err(|_| GitHubError::RepositoryUnavailable)?
            .build_with_reqwest(ReqwestClientConfig::Custom(http))
            .map_err(|_| GitHubError::RequestFailed)?;
        Ok(Self {
            owner: owner.to_owned(),
            name: name.to_owned(),
            client,
        })
    }

    async fn command(
        main: &Path,
        executable: &Path,
        arguments: &[&str],
        failure: GitHubError,
    ) -> Result<Vec<u8>, GitHubError> {
        let output = tokio::time::timeout(
            Duration::from_secs(5),
            Command::new(executable)
                .args(arguments)
                .current_dir(main)
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .output(),
        )
        .await
        .map_err(|_| failure)?
        .map_err(|_| failure)?;
        if !output.status.success() {
            return Err(failure);
        }
        Ok(output.stdout)
    }
}
