#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use marcterm_protocol::TabId;
use marcterm_server::api::{ServerState, router};
use marcterm_server::auth::{Auth, random_id};
use marcterm_server::keys::ApiKeys;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tower::ServiceExt;

struct Fixture {
    directory: tempfile::TempDir,
    state: ServerState,
    token: String,
}

impl Fixture {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let (_, secret) = ApiKeys::new(directory.path().into())
            .create("bots test")
            .unwrap();
        let state = ServerState::new(Auth::new(directory.path().into()), random_id());
        let token = state.auth.login_api_key(&secret).await.unwrap();
        Self {
            directory,
            state,
            token,
        }
    }

    async fn request(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let response = self.response(method, path, body).await;
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (
            status,
            if bytes.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&bytes).unwrap()
            },
        )
    }

    async fn response(&self, method: Method, path: &str, body: Value) -> axum::response::Response {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json");
        if !self.token.is_empty() {
            request = request.header("authorization", format!("Bearer {}", self.token));
        }
        router(self.state.clone())
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn agent_launch_standalone_is_private_and_deduplicated() {
    let fixture = Fixture::new().await;
    let executable = fixture.directory.path().join("bot fixture");
    std::fs::write(
        &executable,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > observed.tmp\n/bin/mv observed.tmp observed\nexec /bin/sh\n",
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (status, catalog) = fixture
        .request(Method::GET, "/api/sessions/agents", Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(catalog, json!({"profiles": []}));
    let (status, definition) = fixture.request(Method::POST, "/api/agent-profiles", json!({
        "name": "Reviewer", "icon": "shield", "executable": executable, "args": ["--append-system-prompt", "literal value with spaces"]
    })).await;
    assert_eq!(status, StatusCode::CREATED);
    let panel_id = TabId::new();
    let launch = json!({"target": {"type": "standalone"}, "panel_id": panel_id, "profile_id": definition["id"]});
    let (first, second) = tokio::join!(
        fixture.request(Method::POST, "/api/sessions/agents", launch.clone()),
        fixture.request(Method::POST, "/api/sessions/agents", launch),
    );
    let (created, duplicate) = if first.0 == StatusCode::CREATED {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(created.0, StatusCode::CREATED);
    assert_eq!(duplicate.0, StatusCode::CONFLICT);
    assert_eq!(created.1["snapshot"]["projects"], json!([]));
    let leaf = &created.1["snapshot"]["loose_tabs"][0]["layout"]["Leaf"];
    assert_eq!(
        leaf["agent"],
        json!({"panel_id": panel_id, "profile": {"id": definition["id"], "name": "Reviewer", "icon": "shield"}})
    );
    assert!(!created.1.to_string().contains("literal value with spaces"));
    let cwd = std::path::Path::new(leaf["cwd"].as_str().unwrap());
    assert_eq!(cwd.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    assert!(!cwd.join(".git").exists());
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Ok(value) = tokio::fs::read_to_string(cwd.join("observed")).await
                && !value.is_empty()
            {
                assert_eq!(value, "--append-system-prompt\nliteral value with spaces\n");
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(fixture.state.sessions.lock().await.len(), 1);
    fixture.state.shutdown().await;
}

#[tokio::test]
async fn discarded_launch_response_is_recoverable_without_a_second_pty() {
    let fixture = Fixture::new().await;
    let (status, profile) = fixture
        .request(
            Method::POST,
            "/api/agent-profiles",
            json!({"name": "Reviewer", "executable": "/bin/sh", "args": []}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let panel_id = TabId::new();
    let launch = json!({"target": {"type": "standalone"}, "panel_id": panel_id, "profile_id": profile["id"]});
    drop(
        fixture
            .response(Method::POST, "/api/sessions/agents", launch.clone())
            .await,
    );
    assert_eq!(
        fixture
            .request(Method::POST, "/api/sessions/agents", launch)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (status, layout) = fixture
        .request(Method::GET, "/api/workspace/layout", Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    let tabs = layout["snapshot"]["loose_tabs"].as_array().unwrap();
    assert_eq!(tabs.len(), 1);
    assert_eq!(
        tabs[0]["layout"]["Leaf"]["agent"]["panel_id"],
        json!(panel_id)
    );
    assert_eq!(fixture.state.sessions.lock().await.len(), 1);
    fixture.state.shutdown().await;
}

fn git(directory: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .current_dir(directory)
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn create_checkouts(directory: &Path) -> (PathBuf, PathBuf) {
    let root = directory.join("project");
    let checkout = directory.join("checkout");
    std::fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(
        &root,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Initial commit",
        ],
    );
    git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature",
            checkout.to_str().unwrap(),
        ],
    );
    (root, checkout)
}

#[tokio::test]
async fn stale_source_and_archive_do_not_misplace_bot() {
    let fixture = Fixture::new().await;
    let (root, checkout) = create_checkouts(fixture.directory.path());

    let (status, profile) = fixture
        .request(
            Method::POST,
            "/api/agent-profiles",
            json!({"name": "Reviewer", "executable": "/bin/sh", "args": []}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, shell) = fixture
        .request(Method::POST, "/api/sessions", json!({"cwd": checkout}))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let snapshot = json!({"revision": 1, "snapshot": {
        "projects": [{"root": root, "tabs": [{"id": TabId::new(), "worktree": checkout,
            "layout": {"Leaf": {"cwd": checkout, "session_id": shell["id"]}}, "active_leaf": 0}]}],
        "loose_tabs": [], "active_tab": 0
    }});
    let (status, saved) = fixture
        .request(Method::PUT, "/api/workspace/layout", snapshot)
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    let panel_id = TabId::new();
    let launch = |target_session_id| {
        json!({"target": {"type": "worktree_split", "project": root, "worktree": checkout,
        "target_session_id": target_session_id, "vertical": false}, "panel_id": panel_id, "profile_id": profile["id"]})
    };
    let (status, error) = fixture
        .request(
            Method::POST,
            "/api/sessions/agents",
            launch("closed-source"),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert!(error.to_string().contains("Source panel is no longer open"));
    assert_eq!(fixture.state.sessions.lock().await.len(), 1);
    assert_eq!(
        fixture
            .request(Method::GET, "/api/workspace/layout", Value::Null)
            .await
            .1,
        saved
    );

    let (launched, archived) = tokio::join!(
        fixture.request(
            Method::POST,
            "/api/sessions/agents",
            launch(shell["id"].as_str().unwrap())
        ),
        fixture.request(
            Method::POST,
            "/api/projects/archive",
            json!({"main": root, "worktrees": [checkout], "force": true})
        ),
    );
    match (launched.0, archived.0) {
        (StatusCode::CREATED, StatusCode::CONFLICT) => {
            assert!(checkout.is_dir());
            assert!(launched.1.to_string().contains(&panel_id.to_string()));
            assert_eq!(fixture.state.sessions.lock().await.len(), 2);
        }
        (StatusCode::BAD_REQUEST, StatusCode::OK) => {
            assert!(!checkout.exists());
            assert_eq!(fixture.state.sessions.lock().await.len(), 1);
        }
        _ => panic!("Invalid launch/archive outcome: {launched:?}, {archived:?}"),
    }
    fixture.state.shutdown().await;
}

async fn reporting_shell(fixture: &Fixture) -> (Value, String) {
    let executable = fixture.directory.path().join("reporting-shell");
    std::fs::write(&executable, "#!/bin/sh\nprintf '%s' \"$MARCTERM_CHECKOUT_SOCKET\" > socket.tmp\n/bin/mv socket.tmp socket\nexec /bin/sh\n").unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (status, shell) = fixture
        .request(
            Method::POST,
            "/api/sessions",
            json!({"shell": executable, "cwd": fixture.directory.path()}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{shell}");
    let socket = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Ok(path) =
                tokio::fs::read_to_string(fixture.directory.path().join("socket")).await
            {
                break path;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    (shell, socket)
}

async fn report_panel(socket: &str, report: Value) -> String {
    let mut stream = UnixStream::connect(socket).await.unwrap();
    stream
        .write_all(report.to_string().as_bytes())
        .await
        .unwrap();
    stream.shutdown().await.unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).await.unwrap();
    reply
}

async fn two_panel_tabs(fixture: &Fixture) -> (String, String, String) {
    let (shell, socket) = reporting_shell(fixture).await;
    let (status, other) = fixture
        .request(Method::POST, "/api/sessions", json!({"shell": "/bin/sh"}))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let snapshot = json!({"projects": [], "loose_tabs": [
        {"id": TabId::new(), "layout": {"Leaf": {"session_id": shell["id"]}}},
        {"id": TabId::new(), "layout": {"Leaf": {"session_id": other["id"]}}}
    ]});
    let (status, _) = fixture
        .request(
            Method::PUT,
            "/api/workspace/layout",
            json!({"revision": 2, "snapshot": snapshot}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    (
        socket,
        shell["id"].as_str().unwrap().to_owned(),
        other["id"].as_str().unwrap().to_owned(),
    )
}

async fn split_below(socket: &str, cwd: &Path, target: &str) -> String {
    report_panel(
        socket,
        json!({"panel": {
            "action": "split", "command": ["/bin/sh"], "direction": "below",
            "target_panel_id": target, "cwd": cwd
        }}),
    )
    .await
}

#[tokio::test]
async fn panel_actions_are_scoped_to_the_callers_tab() {
    let fixture = Fixture::new().await;
    let (socket, caller, other) = two_panel_tabs(&fixture).await;
    let send = |panel: Value| report_panel(&socket, json!({"panel": panel}));
    for action in ["focus", "close"] {
        assert_eq!(
            send(json!({"action": action, "panel_id": other})).await,
            "Panel is not in this tab"
        );
    }
    assert_eq!(
        send(json!({"action": "close", "panel_id": caller})).await,
        "Cannot close the calling panel"
    );
    assert_eq!(
        split_below(&socket, fixture.directory.path(), &other).await,
        "Panel is not in this tab"
    );
    let list: Value = serde_json::from_str(&send(json!({"action": "list"})).await).unwrap();
    assert_eq!(list["panels"].as_array().unwrap().len(), 1);
    assert_eq!(list["panels"][0]["panel_id"], caller);
    assert_eq!(list["panels"][0]["caller"], true);
    assert_eq!(list["can_split"], true);
    let sessions = fixture.state.sessions.lock().await;
    assert_eq!(sessions.len(), 2);
    assert!(sessions[&other].is_running());
    drop(sessions);
    fixture.state.shutdown().await;
}

#[tokio::test]
async fn panel_split_runs_literal_arguments_in_the_requested_directory() {
    let fixture = Fixture::new().await;
    let (socket, _, _) = two_panel_tabs(&fixture).await;
    let cwd = fixture.directory.path();
    let split = |command: Value| {
        report_panel(
            &socket,
            json!({"panel": {"action": "split", "command": command, "direction": "below", "cwd": cwd}}),
        )
    };
    assert!(
        split(json!(["/not/a/real/program"]))
            .await
            .contains("not found")
    );
    assert_eq!(fixture.state.sessions.lock().await.len(), 2);
    let argument = "literal $(echo not-expanded)";
    let reply = split(json!([
        "sh",
        "-c",
        "printf '%s' \"$1\" > result && exec /bin/sh",
        "sh",
        argument
    ]))
    .await;
    let created: Value = serde_json::from_str(&reply).unwrap();
    assert!(created["panel_id"].is_string());
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while tokio::fs::read_to_string(cwd.join("result"))
            .await
            .as_deref()
            .ok()
            != Some(argument)
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    fixture.state.shutdown().await;
}

#[tokio::test]
async fn panel_split_targets_a_sibling_and_rejects_it_after_close() {
    let fixture = Fixture::new().await;
    let (socket, caller, other) = two_panel_tabs(&fixture).await;
    let cwd = fixture.directory.path();
    let send = |panel: Value| report_panel(&socket, json!({"panel": panel}));
    let reply =
        send(json!({"action": "split", "command": ["/bin/sh"], "direction": "below", "cwd": cwd}))
            .await;
    let created: Value = serde_json::from_str(&reply).unwrap();
    let child = created["panel_id"].as_str().unwrap();
    let list: Value = serde_json::from_str(&send(json!({"action": "list"})).await).unwrap();
    let panels = list["panels"].as_array().unwrap();
    assert_eq!(panels.len(), 2);
    assert_eq!(panels[0]["panel_id"], caller);
    assert_eq!(panels[0]["caller"], true);
    assert_eq!(panels[1]["panel_id"], child);
    let (_, document) = fixture
        .request(Method::GET, "/api/workspace/layout", Value::Null)
        .await;
    assert_eq!(
        document["snapshot"]["loose_tabs"][0]["layout"]["Vertical"][1]["Leaf"]["session_id"],
        child
    );
    let nested: Value = serde_json::from_str(&split_below(&socket, cwd, child).await).unwrap();
    let nested_id = nested["panel_id"].as_str().unwrap();
    let (_, document) = fixture
        .request(Method::GET, "/api/workspace/layout", Value::Null)
        .await;
    let layout = &document["snapshot"]["loose_tabs"][0]["layout"]["Vertical"];
    assert_eq!(layout[0]["Leaf"]["session_id"], caller);
    assert_eq!(layout[1]["Vertical"][0]["Leaf"]["session_id"], child);
    assert_eq!(layout[1]["Vertical"][1]["Leaf"]["session_id"], nested_id);
    assert_eq!(
        send(json!({"action": "close", "panel_id": nested_id}))
            .await
            .trim(),
        r#"{"closed":true}"#
    );
    assert_eq!(
        split_below(&socket, cwd, nested_id).await,
        "Panel is not in this tab"
    );

    assert_eq!(
        send(json!({"action": "close", "panel_id": child}))
            .await
            .trim(),
        r#"{"closed":true}"#
    );
    let sessions = fixture.state.sessions.lock().await;
    assert_eq!(sessions.len(), 2);
    assert!(sessions[&other].is_running());
    drop(sessions);
    fixture.state.shutdown().await;
}

#[tokio::test]
async fn regular_terminal_can_move_and_report_identity_without_a_profile() {
    let fixture = Fixture::new().await;
    let (root, checkout) = create_checkouts(fixture.directory.path());
    let (shell, socket) = reporting_shell(&fixture).await;
    let tab_id = TabId::new();
    let snapshot = json!({"projects": [{"root": root, "tabs": []}], "loose_tabs": [{"id": tab_id, "layout": {"Leaf": {"session_id": shell["id"]}}}]});
    let (status, _) = fixture
        .request(
            Method::PUT,
            "/api/workspace/layout",
            json!({"revision": 1, "snapshot": snapshot}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    assert_eq!(
        report_panel(&socket, json!({"worktree": root})).await,
        "moved\n"
    );
    let (_, document) = fixture
        .request(Method::GET, "/api/workspace/layout", Value::Null)
        .await;
    assert_eq!(document["snapshot"]["loose_tabs"], json!([]));
    let tab = &document["snapshot"]["projects"][0]["tabs"][0];
    let moved_tab_id = tab["id"].clone();
    assert_eq!(tab["worktree"], json!(root));
    assert_eq!(tab["layout"]["Leaf"]["session_id"], shell["id"]);
    assert!(tab["layout"]["Leaf"].get("agent").is_none());

    let mut previous_id = None;
    for (report, title, role) in [
        (json!({"role": "researcher"}), None, Some("researcher")),
        (
            json!({"title": "Review the sidebar", "role": "reviewer"}),
            Some("Review the sidebar"),
            Some("reviewer"),
        ),
        (
            json!({"title": "Review the tests"}),
            Some("Review the tests"),
            Some("reviewer"),
        ),
        (
            json!({"role": "builder"}),
            Some("Review the tests"),
            Some("builder"),
        ),
        (
            json!({"title": "Back to general work", "role": null}),
            Some("Back to general work"),
            None,
        ),
    ] {
        assert_eq!(report_panel(&socket, report).await, "titled\n");
        let (_, document) = fixture
            .request(Method::GET, "/api/workspace/layout", Value::Null)
            .await;
        let tab = &document["snapshot"]["projects"][0]["tabs"][0];
        let leaf = &tab["layout"]["Leaf"];
        assert_eq!(tab["id"], moved_tab_id);
        assert_eq!(leaf["session_id"], shell["id"]);
        assert_eq!(leaf["agent"]["title"].as_str(), title);
        assert_eq!(leaf["agent"]["role"].as_str(), role);
        assert!(leaf["agent"].get("profile").is_none());
        let panel_id = leaf["agent"]["panel_id"].as_str().unwrap().to_owned();
        if let Some(previous_id) = &previous_id {
            assert_eq!(previous_id, &panel_id);
        }
        previous_id = Some(panel_id);
    }
    assert_eq!(
        report_panel(&socket, json!({"worktree": checkout})).await,
        "moved\n"
    );
    let (_, document) = fixture
        .request(Method::GET, "/api/workspace/layout", Value::Null)
        .await;
    let tabs = document["snapshot"]["projects"][0]["tabs"]
        .as_array()
        .unwrap();
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0]["worktree"], json!(checkout));
    let leaf = &tabs[0]["layout"]["Leaf"];
    assert_eq!(leaf["session_id"], shell["id"]);
    assert_eq!(leaf["agent"]["panel_id"].as_str(), previous_id.as_deref());
    assert_eq!(leaf["agent"]["title"], "Back to general work");

    assert_eq!(
        report_panel(&socket, json!({"lifecycle": "quit"})).await,
        "identity-cleared\n"
    );
    let (status, document) = fixture
        .request(Method::GET, "/api/workspace/layout", Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    let tab = &document["snapshot"]["projects"][0]["tabs"][0];
    assert_eq!(tab["id"], tabs[0]["id"]);
    assert_eq!(tab["worktree"], json!(checkout));
    let leaf = &tab["layout"]["Leaf"];
    assert_eq!(leaf["session_id"], shell["id"]);
    assert!(leaf.get("agent").is_none());
    let sessions = fixture.state.sessions.lock().await;
    assert_eq!(sessions.len(), 1);
    assert!(sessions[shell["id"].as_str().unwrap()].is_running());
    drop(sessions);
    fixture.state.shutdown().await;
}

#[tokio::test]
async fn agent_profiles_require_authentication_but_no_host_opt_in() {
    let mut fixture = Fixture::new().await;
    let draft = json!({"name": "Reviewer", "executable": "/bin/sh", "args": []});
    let (status, definition) = fixture
        .request(Method::POST, "/api/agent-profiles", draft.clone())
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let path = format!("/api/agent-profiles/{}", definition["id"].as_str().unwrap());
    let (status, updated) = fixture.request(Method::PUT, &path, json!({
        "revision": definition["revision"], "name": "Builder", "executable": "/bin/sh", "args": []
    })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["name"], "Builder");
    let (status, _) = fixture.request(Method::PUT, &path, json!({
        "revision": definition["revision"], "name": "Stale editor", "executable": "/bin/sh", "args": []
    })).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let remove_path = format!("{path}?revision={}", updated["revision"]);

    let token = std::mem::take(&mut fixture.token);
    for (method, endpoint, body) in [
        (Method::POST, "/api/agent-profiles", draft),
        (Method::GET, path.as_str(), Value::Null),
        (Method::DELETE, remove_path.as_str(), Value::Null),
    ] {
        let (status, _) = fixture.request(method, endpoint, body).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    fixture.token = token;
    let (status, saved) = fixture.request(Method::GET, &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved, updated);
    let (status, _) = fixture
        .request(Method::DELETE, &remove_path, Value::Null)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}
