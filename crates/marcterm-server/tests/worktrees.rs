use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest},
};
use tower::ServiceExt;

use marcterm_protocol::CONTROL_PROTOCOL;

use marcterm_server::api::{ServerState, router};
use marcterm_server::auth::{Auth, random_id};
use marcterm_server::keys::ApiKeys;

struct ControlSocket(WebSocketStream<MaybeTlsStream<TcpStream>>);

impl ControlSocket {
    async fn watch(&mut self, main: &Path) {
        let command = json!({"type": "watch_worktrees", "projects": [main]});
        self.0
            .send(Message::Text(command.to_string().into()))
            .await
            .unwrap();
    }

    async fn changes(&mut self) -> Vec<PathBuf> {
        loop {
            match self.0.next().await.unwrap().unwrap() {
                Message::Text(text) => {
                    let event: Value = serde_json::from_str(&text).unwrap();
                    if event["type"] == "worktrees_changed" {
                        return serde_json::from_value(event["projects"].clone()).unwrap();
                    }
                    assert_ne!(event["type"], "error", "{event}");
                }
                Message::Ping(bytes) => self.0.send(Message::Pong(bytes)).await.unwrap(),
                message => panic!("Unexpected control frame: {message:?}"),
            }
        }
    }

    async fn expect_change(&mut self, main: &Path) {
        let changed = tokio::time::timeout(Duration::from_secs(5), self.changes())
            .await
            .unwrap();
        assert_eq!(changed, [main]);
    }
}

struct Fixture {
    directory: tempfile::TempDir,
    main: PathBuf,
    application: Router,
    state: ServerState,
    token: String,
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
        };
        let (status, login) = fixture.call("/api/login", json!({"api_key": key})).await;
        assert_eq!(status, StatusCode::OK);
        fixture.token = login["token"].as_str().unwrap().to_string();
        fixture
    }

    async fn serve(&self) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/api/control", listener.local_addr().unwrap());
        let application = self.application.clone();
        let task = tokio::spawn(async move {
            axum::serve(listener, application).await.unwrap();
        });
        (url, task)
    }

    async fn control(&self, url: &str) -> ControlSocket {
        let mut request = url.into_client_request().unwrap();
        let headers = request.headers_mut();
        headers.insert(
            "authorization",
            format!("Bearer {}", self.token).parse().unwrap(),
        );
        headers.insert("sec-websocket-protocol", CONTROL_PROTOCOL.parse().unwrap());
        let (socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        ControlSocket(socket)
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
async fn listing_omits_prunable_worktrees_without_removing_their_registration() {
    let fixture = Fixture::new().await;
    let missing = fixture.worktree("missing");
    let locked = fixture.worktree("locked");
    Fixture::git(
        &fixture.main,
        &["worktree", "lock", locked.to_str().unwrap()],
    );
    std::fs::remove_dir_all(&missing).unwrap();

    let (status, listing) = fixture
        .call("/api/projects/worktrees", json!({"main": fixture.main}))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listing.as_array().unwrap().len(), 2);
    assert_eq!(listing[0]["path"], json!(fixture.main));
    assert_eq!(listing[1]["path"], json!(locked));

    let registered = Fixture::git(&fixture.main, &["worktree", "list", "--porcelain"]);
    assert!(
        registered
            .lines()
            .any(|line| line == format!("worktree {}", missing.display()))
    );
}

#[tokio::test]
async fn archive_requires_confirmation_preserves_branches_and_supports_recreation() {
    let fixture = Fixture::new().await;
    let clean = fixture.worktree("clean");
    let dirty = fixture.worktree("dirty");
    std::fs::write(dirty.join("unfinished.txt"), "keep me").unwrap();
    let listing = json!({"main": fixture.main, "skip_all": true});
    let (status, initial) = fixture
        .call("/api/projects/worktrees", listing.clone())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        initial
            .as_array()
            .unwrap()
            .iter()
            .any(|tree| tree["path"] == json!(dirty))
    );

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
    let (status, archived) = fixture
        .call("/api/projects/worktrees", listing.clone())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(archived.as_array().unwrap().len(), 1);
    assert_eq!(archived[0]["path"], json!(fixture.main));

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
    let (status, recreated) = fixture.call("/api/projects/worktrees", listing).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(recreated[1]["path"], restored);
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
async fn clients_share_background_metadata_and_keep_it_after_archive() {
    let fixture = Fixture::new().await;
    let topic = fixture.worktree("topic");
    let clean = fixture.worktree("a-clean");
    let archived = fixture.worktree("archive");
    std::fs::write(topic.join("change.txt"), "first line\n").unwrap();
    let request = json!({"main": fixture.main});

    let (status, first) = fixture
        .call("/api/projects/worktrees", request.clone())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first[3]["path"], json!(topic));
    assert!(first[3]["diff"].is_null());

    let (url, server) = fixture.serve().await;
    let mut subscriber = fixture.control(&url).await;
    subscriber.watch(&fixture.main).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            assert_eq!(subscriber.changes().await, [fixture.main.clone()]);
            let (status, listing) = fixture
                .call("/api/projects/worktrees", request.clone())
                .await;
            assert_eq!(status, StatusCode::OK);
            if listing[1]["diff"] == json!({"added": 1, "removed": 0}) {
                break;
            }
        }
    })
    .await
    .expect("background diff refresh did not notify the subscriber");

    std::fs::write(topic.join("change.txt"), "first line\nsecond line\n").unwrap();
    let (status, shared) = fixture
        .call("/api/projects/worktrees", request.clone())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(shared[1]["path"], json!(topic));
    assert_eq!(shared[1]["diff"], json!({"added": 1, "removed": 0}));
    assert!(!shared[1]["last_commit"].is_null());

    let (status, filtered) = fixture
        .call(
            "/api/projects/worktrees",
            json!({"main": fixture.main, "skip_diffs": ["topic"]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!filtered[0]["diff"].is_null());
    assert!(
        filtered
            .as_array()
            .unwrap()
            .iter()
            .any(|worktree| { worktree["path"] == json!(topic) && worktree["diff"].is_null() })
    );

    let other = fixture.directory.path().join("other");
    std::fs::create_dir(&other).unwrap();
    Fixture::git(&other, &["init", "-q", "-b", "main"]);
    subscriber.watch(&other).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while subscriber.changes().await != [other.clone()] {}
    })
    .await
    .expect("subscription did not switch repositories");

    let (status, outcome) = fixture
        .call(
            "/api/projects/archive",
            json!({"main": fixture.main, "worktrees": [archived]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        outcome,
        json!({"status": "completed", "worktrees": [archived]})
    );

    let (status, listing) = fixture.call("/api/projects/worktrees", request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listing.as_array().unwrap().len(), 3);
    assert_eq!(listing[1], shared[1]);
    assert_eq!(listing[2]["path"], json!(clean));

    fixture.state.shutdown().await;
    server.abort();
}

#[tokio::test]
async fn worktree_mutations_notify_only_current_subscribers() {
    let fixture = Fixture::new().await;
    let other = fixture.directory.path().join("other");
    std::fs::create_dir(&other).unwrap();
    Fixture::git(&other, &["init", "-q", "-b", "main"]);
    Fixture::git(&fixture.main, &["branch", "topic"]);
    let (url, server) = fixture.serve().await;
    let mut subscribed = fixture.control(&url).await;
    let mut switched = fixture.control(&url).await;
    for socket in [&mut subscribed, &mut switched] {
        socket.watch(&fixture.main).await;
        socket.expect_change(&fixture.main).await;
    }
    switched.watch(&other).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while switched.changes().await != [other.clone()] {}
    })
    .await
    .expect("subscription did not switch repositories");

    let (status, created) = fixture
        .call(
            "/api/projects/create-worktree",
            json!({"main": fixture.main, "branch": "topic"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let listing_request = json!({"main": fixture.main, "skip_all": true});
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            assert_eq!(subscribed.changes().await, [fixture.main.clone()]);
            let (status, listing) = fixture
                .call("/api/projects/worktrees", listing_request.clone())
                .await;
            assert_eq!(status, StatusCode::OK);
            if listing
                .as_array()
                .unwrap()
                .iter()
                .any(|tree| tree["path"] == created)
            {
                break;
            }
        }
    })
    .await
    .expect("creation did not notify the subscriber");
    let result: Result<(), _> = tokio::time::timeout(Duration::from_millis(200), async {
        loop {
            let projects = switched.changes().await;
            assert!(!projects.contains(&fixture.main));
        }
    })
    .await;
    assert!(result.is_err());

    subscribed.0.close(None).await.unwrap();
    let mut reconnected = fixture.control(&url).await;
    reconnected.watch(&fixture.main).await;
    reconnected.expect_change(&fixture.main).await;
    fixture.state.shutdown().await;
    server.abort();
}

#[tokio::test]
async fn every_listing_sorts_using_the_hosts_awake_worktrees() {
    let fixture = Fixture::new().await;
    let sleeping = fixture.worktree("a-sleeping");
    let awake = fixture.worktree("z-awake");
    let directory = awake.join("subdirectory");
    std::fs::create_dir(&directory).unwrap();
    let request = json!({"main": fixture.main, "skip_all": true});
    let (status, initial) = fixture
        .call("/api/projects/worktrees", request.clone())
        .await;
    assert_eq!(status, StatusCode::OK);
    let assert_sleeping_order = |listing: &Value| {
        assert_eq!(listing.as_array().unwrap().len(), 3);
        assert_eq!(listing[0]["path"], json!(fixture.main));
        assert_eq!(listing[1]["path"], json!(sleeping));
        assert_eq!(listing[2]["path"], json!(awake));
    };
    assert_sleeping_order(&initial);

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

    let response = fixture
        .application
        .clone()
        .oneshot(
            Request::delete(format!(
                "/api/sessions/{}",
                terminal["id"].as_str().unwrap()
            ))
            .header("authorization", format!("Bearer {}", fixture.token))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let (status, sleeping_again) = fixture.call("/api/projects/worktrees", request).await;
    assert_eq!(status, StatusCode::OK);
    assert_sleeping_order(&sleeping_again);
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
