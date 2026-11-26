use std::path::{Path, PathBuf};
use std::process::Command;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use marcterm_server::api::{ServerState, router};
use marcterm_server::auth::{Auth, random_id};
use marcterm_server::keys::ApiKeys;

struct Fixture {
    directory: tempfile::TempDir,
    main: PathBuf,
    application: Router,
    state: ServerState,
    token: String,
    workspace: String,
}

impl Fixture {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let main = directory.path().join("project/trunk");
        std::fs::create_dir_all(&main).unwrap();
        Self::git(&main, &["init", "-q", "-b", "main"]);
        Self::git(
            &main,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
                "commit",
                "--allow-empty",
                "-m",
                "initial",
            ],
        );
        let (_, key) = ApiKeys::new(directory.path().to_path_buf())
            .create("worktrees")
            .unwrap();
        let state = ServerState::new(Auth::new(directory.path().to_path_buf()), random_id());
        let application = router(state.clone());
        let mut fixture = Self {
            directory,
            main,
            application,
            state,
            token: String::new(),
            workspace: String::new(),
        };
        let (status, login) = fixture.call("/api/login", json!({"api_key": key})).await;
        assert_eq!(status, StatusCode::OK);
        fixture.token = login["token"].as_str().unwrap().to_string();
        let (status, workspace) = fixture
            .call("/api/workspaces", json!({"name": "Worktree test"}))
            .await;
        assert_eq!(status, StatusCode::CREATED);
        fixture.workspace = workspace["id"].as_str().unwrap().to_string();
        fixture
    }

    fn git(path: &Path, arguments: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(path)
            .args(arguments)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn worktree(&self, branch: &str) -> PathBuf {
        let path = self.main.parent().unwrap().join(branch);
        Self::git(
            &self.main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                branch,
                path.to_str().unwrap(),
            ],
        );
        path
    }

    async fn call(&self, path: &str, body: Value) -> (StatusCode, Value) {
        let mut request = Request::post(path).header("content-type", "application/json");
        if !self.token.is_empty() {
            request = request.header("authorization", format!("Bearer {}", self.token));
        }
        if !self.workspace.is_empty() {
            request = request.header("x-marcterm-session", &self.workspace);
        }
        let response = self
            .application
            .clone()
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }
}

#[tokio::test]
async fn archive_requires_confirmation_preserves_branches_and_supports_recreation() {
    let fixture = Fixture::new().await;
    let clean = fixture.worktree("clean");
    let dirty = fixture.worktree("dirty");
    std::fs::write(dirty.join("unfinished.txt"), "keep me").unwrap();
    let mut request = json!({"main": fixture.main, "worktrees": [clean, dirty]});
    let (status, result) = fixture.call("/api/projects/archive", request.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        result,
        json!({"status": "needs_confirmation", "worktrees": [dirty]})
    );
    assert!(clean.exists());
    assert_eq!(
        std::fs::read_to_string(dirty.join("unfinished.txt")).unwrap(),
        "keep me"
    );

    let (status, preview) = fixture.call("/api/projects/archive", json!({"main": fixture.main, "worktrees": [clean, dirty], "force": true, "preview": true})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        preview,
        json!({"status": "completed", "worktrees": [clean, dirty]})
    );
    assert!(clean.exists());
    assert!(dirty.exists());

    request["force"] = json!(true);
    let (status, result) = fixture.call("/api/projects/archive", request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        result,
        json!({"status": "completed", "worktrees": [clean, dirty]})
    );
    assert!(!clean.exists());
    assert!(!dirty.exists());
    let (status, branches) = fixture
        .call("/api/projects/branches", json!({"main": fixture.main}))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        branches
            .as_array()
            .unwrap()
            .iter()
            .any(|branch| branch["name"] == "dirty" && branch["worktree"].is_null())
    );
    let (status, restored) = fixture
        .call(
            "/api/projects/create-worktree",
            json!({"main": fixture.main, "branch": "dirty"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(restored, json!(dirty));
    assert!(dirty.exists());
    assert_eq!(
        Fixture::git(&dirty, &["branch", "--show-current"]).trim(),
        "dirty"
    );
    let (_, reused) = fixture
        .call(
            "/api/projects/create-worktree",
            json!({"main": fixture.main, "branch": "dirty"}),
        )
        .await;
    assert_eq!(reused, restored);
}

#[tokio::test]
async fn every_listing_sorts_using_only_the_selected_workspaces_awake_worktrees() {
    let mut fixture = Fixture::new().await;
    let sleeping = fixture.worktree("a-sleeping");
    let awake = fixture.worktree("z-awake");
    let directory = awake.join("subdirectory");
    std::fs::create_dir(&directory).unwrap();
    let request = json!({"main": fixture.main, "skip_all": true});
    let (status, initial) = fixture
        .call("/api/projects/worktrees", request.clone())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        initial
            .as_array()
            .unwrap()
            .iter()
            .map(|worktree| worktree["path"].clone())
            .collect::<Vec<_>>(),
        vec![json!(fixture.main), json!(sleeping), json!(awake)]
    );

    let (status, terminal) = fixture
        .call(
            "/api/sessions",
            json!({"cwd": directory, "rows": 24, "columns": 80}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, ordered) = fixture
        .call("/api/projects/worktrees", request.clone())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ordered[0]["path"], json!(fixture.main));
    assert_eq!(ordered[1]["path"], json!(awake));
    assert_eq!(ordered[2]["path"], json!(sleeping));
    assert!(
        ordered
            .as_array()
            .unwrap()
            .iter()
            .all(|worktree| worktree["pull_request"].is_null())
    );

    let first_workspace = fixture.workspace.clone();
    let (_, other) = fixture
        .call("/api/workspaces", json!({"name": "Other workspace"}))
        .await;
    fixture.workspace = other["id"].as_str().unwrap().to_string();
    let (status, other_order) = fixture
        .call("/api/projects/worktrees", request.clone())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(other_order, initial);

    fixture.workspace = first_workspace;
    let response = fixture
        .application
        .clone()
        .oneshot(
            Request::delete(format!(
                "/api/sessions/{}",
                terminal["id"].as_str().unwrap()
            ))
            .header("authorization", format!("Bearer {}", fixture.token))
            .header("x-marcterm-session", &fixture.workspace)
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let (_, sleeping_again) = fixture.call("/api/projects/worktrees", request).await;
    assert_eq!(sleeping_again, initial);
    fixture.state.shutdown().await;
}

#[tokio::test]
async fn archive_rejects_main_foreign_and_locked_worktrees_before_removing_anything() {
    let fixture = Fixture::new().await;
    let clean = fixture.worktree("clean");
    for endpoint in ["archive", "branches", "create-worktree"] {
        let response = fixture.application.clone().oneshot(
            Request::post(format!("/api/projects/{endpoint}"))
                .header("content-type", "application/json")
                .body(Body::from(json!({"main": fixture.main, "worktrees": [clean], "branch": "clean", "force": true}).to_string()))
                .unwrap(),
        ).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(clean.exists());
    }
    let locked = fixture.worktree("locked");
    Fixture::git(
        &fixture.main,
        &["worktree", "lock", locked.to_str().unwrap()],
    );
    let foreign = fixture.directory.path().join("foreign");
    std::fs::create_dir(&foreign).unwrap();
    for forbidden in [&fixture.main, &foreign, &locked] {
        let (status, _) = fixture
            .call(
                "/api/projects/archive",
                json!({"main": fixture.main, "worktrees": [clean, forbidden], "force": true}),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(clean.exists());
        assert!(forbidden.exists());
    }
    let (_, moved) = fixture
        .call(
            "/api/projects/create-worktree",
            json!({"main": fixture.main, "branch": "clean"}),
        )
        .await;
    assert_eq!(moved, json!(clean));
}
