#![cfg(unix)]

use std::path::PathBuf;

use marcterm_server::github::{GitHubError, GitHubRepository};
use serde_json::json;

struct CliFixture {
    directory: tempfile::TempDir,
    executable: PathBuf,
    calls: PathBuf,
}

impl CliFixture {
    fn new(url: &str, token: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join("gh");
        let calls = directory.path().join("calls");
        std::fs::write(
            directory.path().join("identity"),
            json!({"nameWithOwner":"owner/project", "url":url}).to_string(),
        )
        .unwrap();
        std::fs::write(directory.path().join("credential"), token).unwrap();
        std::fs::write(&executable, "#!/bin/sh\ncase \"$1 $2\" in\n'repo view') cat identity ;;\n'auth token') printf '%s\\n' \"$@\" > calls; cat credential ;;\n*) exit 1 ;;\nesac\n").unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            directory,
            executable,
            calls,
        }
    }
}

#[tokio::test]
async fn reuses_the_active_gh_account_for_the_exact_repository_host() {
    for (url, hostname) in [
        ("https://github.com/owner/project", "github.com"),
        (
            "https://github.enterprise.example/owner/project",
            "github.enterprise.example",
        ),
    ] {
        let fixture = CliFixture::new(url, "fixture-token\n");
        let _repository =
            GitHubRepository::connect_with_gh(fixture.directory.path(), &fixture.executable)
                .await
                .unwrap();
        assert_eq!(
            std::fs::read_to_string(&fixture.calls).unwrap(),
            format!("auth\ntoken\n--hostname\n{hostname}\n")
        );
    }
}

#[tokio::test]
async fn invalid_repository_urls_are_rejected_before_reading_credentials() {
    for url in [
        "http://github.com/owner/project",
        "https://user@github.com/owner/project",
        "https://github.com/different/project",
        "https://github.com/owner/project?redirect=other",
    ] {
        let fixture = CliFixture::new(url, "fixture-token\n");
        let result =
            GitHubRepository::connect_with_gh(fixture.directory.path(), &fixture.executable).await;
        assert!(matches!(result, Err(GitHubError::RepositoryUnavailable)));
        assert!(!fixture.calls.exists());
    }
}

#[tokio::test]
async fn credentials_are_validated_without_being_exposed_in_errors() {
    for token in ["", "fixture-token\ninjected-header"] {
        let fixture = CliFixture::new("https://github.com/owner/project", token);
        let result =
            GitHubRepository::connect_with_gh(fixture.directory.path(), &fixture.executable).await;
        assert!(matches!(
            result,
            Err(GitHubError::AuthenticationUnavailable)
        ));
    }
}
