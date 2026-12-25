#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use marcterm_protocol::TabId;
use marcterm_server::api::{ServerState, router};
use marcterm_server::auth::{Auth, random_id};
use marcterm_server::keys::ApiKeys;
use serde_json::{Value, json};
use tower::ServiceExt;

struct Fixture {
    directory: tempfile::TempDir,
    state: ServerState,
    token: String,
    workspace: String,
}

impl Fixture {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let (_, secret) = ApiKeys::new(directory.path().into())
            .create("bots test")
            .unwrap();
        let state = ServerState::new(Auth::new(directory.path().into()), random_id());
        let token = state.auth.login_api_key(&secret).await.unwrap();
        let workspace = state
            .create_workspace_session("Bots test")
            .await
            .unwrap()
            .id;
        Self {
            directory,
            state,
            token,
            workspace,
        }
    }

    async fn request(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("x-marcterm-session", &self.workspace);
        if !self.token.is_empty() {
            request = request.header("authorization", format!("Bearer {}", self.token));
        }
        let response = router(self.state.clone())
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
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
