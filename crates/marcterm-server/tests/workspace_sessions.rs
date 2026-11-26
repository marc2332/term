use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use marcterm_protocol::TabId;
use marcterm_server::api::{ServerState, router};
use marcterm_server::auth::{Auth, random_id};
use marcterm_server::keys::ApiKeys;
use serde_json::{Value, json};
use tower::ServiceExt;

async fn call(
    application: &Router,
    token: &str,
    session: Option<&str>,
    method: &str,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json");
    if let Some(session) = session {
        request = request.header("x-marcterm-session", session);
    }
    let response = application
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (
        status,
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        },
    )
}

async fn login(application: &Router, secret: &str) -> String {
    let (status, body) = call(
        application,
        "",
        None,
        "POST",
        "/api/login",
        json!({"api_key": secret}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    body["token"].as_str().unwrap().into()
}

#[tokio::test]
async fn sessions_isolate_layouts_files_and_terminal_ownership_and_survive_restart() {
    let directory = tempfile::tempdir().unwrap();
    let (_, secret) = ApiKeys::new(directory.path().into())
        .create("Sessions test")
        .unwrap();
    let state = ServerState::new(Auth::new(directory.path().into()), random_id());
    let application = router(state.clone());
    let token = login(&application, &secret).await;
    assert_eq!(
        call(
            &application,
            &token,
            None,
            "GET",
            "/api/workspace/layout",
            Value::Null
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let mut ids = Vec::new();
    for name in ["Work", "Personal"] {
        let (status, body) = call(
            &application,
            &token,
            None,
            "POST",
            "/api/workspaces",
            json!({"name": name}),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body["name"], name);
        ids.push(body["id"].as_str().unwrap().to_owned());
    }
    let (status, terminal) = call(
        &application,
        &token,
        Some(&ids[0]),
        "POST",
        "/api/sessions",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let terminal_id = terminal["id"].as_str().unwrap();
    let snapshot = json!({
        "started_at": 0, "saved_at": 0, "projects": [], "active_tab": 0,
        "loose_tabs": [{"id": TabId::new(), "custom_title": "Work terminal", "layout": {"Leaf": {"session_id": terminal_id, "cwd": terminal["cwd"]}}, "active_leaf": 0}]
    });
    let (status, layout) = call(
        &application,
        &token,
        Some(&ids[0]),
        "PUT",
        "/api/workspace/layout",
        json!({"revision": 1, "snapshot": snapshot}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        layout["snapshot"]["loose_tabs"][0]["custom_title"],
        "Work terminal"
    );
    assert_eq!(
        call(
            &application,
            &token,
            Some(&ids[0]),
            "PUT",
            "/api/workspace/projects.json",
            json!(["work-project"])
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );

    let other_token = login(&application, &secret).await;
    let (_, same_layout) = call(
        &application,
        &other_token,
        Some(&ids[0]),
        "GET",
        "/api/workspace/layout",
        Value::Null,
    )
    .await;
    assert_eq!(same_layout, layout);
    let (_, other_layout) = call(
        &application,
        &token,
        Some(&ids[1]),
        "GET",
        "/api/workspace/layout",
        Value::Null,
    )
    .await;
    assert!(other_layout["snapshot"].is_null());
    let (status, _) = call(
        &application,
        &token,
        Some(&ids[1]),
        "PUT",
        "/api/workspace/layout",
        json!({"revision": 0, "snapshot": layout["snapshot"]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (_, other_files) = call(
        &application,
        &token,
        Some(&ids[1]),
        "GET",
        "/api/workspace",
        Value::Null,
    )
    .await;
    assert_eq!(other_files, json!({}));
    let (_, terminals) = call(
        &application,
        &token,
        Some(&ids[1]),
        "GET",
        "/api/sessions",
        Value::Null,
    )
    .await;
    assert_eq!(terminals, json!([]));
    assert_eq!(
        call(
            &application,
            &token,
            Some(&ids[1]),
            "GET",
            &format!("/api/sessions/{terminal_id}"),
            Value::Null
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &application,
            &token,
            Some("missing"),
            "GET",
            "/api/workspace/layout",
            Value::Null
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (status, _) = call(
        &application,
        &token,
        Some(&ids[0]),
        "PATCH",
        "/api/workspaces/name",
        json!({"name": "   "}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, renamed) = call(
        &application,
        &other_token,
        Some(&ids[0]),
        "PATCH",
        "/api/workspaces/name",
        json!({"name": "  Release work  "}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(renamed["id"], ids[0]);
    assert_eq!(renamed["name"], "Release work");
    state.shutdown().await;

    let plugins = directory.path().join("plugins");
    std::fs::create_dir(&plugins).unwrap();
    std::fs::write(plugins.join("init.lua"), "return { plugins = {} }\n").unwrap();
    let restarted = ServerState::new(Auth::new(directory.path().into()), random_id());
    restarted
        .initialize_plugins(Some(plugins), None)
        .await
        .unwrap();
    let application = router(restarted.clone());
    let token = login(&application, &secret).await;
    let (_, sessions) = call(
        &application,
        &token,
        None,
        "GET",
        "/api/workspaces",
        Value::Null,
    )
    .await;
    let sessions = sessions.as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    for (id, name) in ids.iter().zip(["Release work", "Personal"]) {
        assert!(
            sessions
                .iter()
                .any(|session| session["id"] == *id && session["name"] == name)
        );
    }
    let (_, recovered) = call(
        &application,
        &token,
        Some(&ids[0]),
        "GET",
        "/api/workspace/layout",
        Value::Null,
    )
    .await;
    assert_eq!(
        recovered["snapshot"]["loose_tabs"][0]["custom_title"],
        "Work terminal"
    );
    let (_, terminals) = call(
        &application,
        &token,
        Some(&ids[0]),
        "GET",
        "/api/sessions",
        Value::Null,
    )
    .await;
    assert_eq!(terminals.as_array().unwrap().len(), 1);
    assert_eq!(
        recovered["snapshot"]["loose_tabs"][0]["layout"]["Leaf"]["session_id"],
        terminals[0]["id"]
    );
    let (_, files) = call(
        &application,
        &token,
        Some(&ids[0]),
        "GET",
        "/api/workspace",
        Value::Null,
    )
    .await;
    assert_eq!(files["projects.json"], json!(["work-project"]));

    let terminal_id = terminals[0]["id"].as_str().unwrap();
    let terminal = restarted
        .sessions
        .lock()
        .await
        .get(terminal_id)
        .cloned()
        .unwrap();
    let (status, _) = call(
        &application,
        &token,
        Some(&ids[0]),
        "DELETE",
        "/api/workspaces",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!restarted.sessions.lock().await.contains_key(terminal_id));
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !terminal.info().unwrap().exited {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(
        !directory
            .path()
            .join("session-workspaces")
            .join(&ids[0])
            .exists()
    );
    let (status, _) = call(
        &application,
        &token,
        Some(&ids[0]),
        "PUT",
        "/api/workspace/projects.json",
        json!([]),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    restarted.shutdown().await;

    let restarted = ServerState::new(Auth::new(directory.path().into()), random_id());
    restarted.initialize_plugins(None, None).await.unwrap();
    let application = router(restarted.clone());
    let token = login(&application, &secret).await;
    let (_, sessions) = call(
        &application,
        &token,
        None,
        "GET",
        "/api/workspaces",
        Value::Null,
    )
    .await;
    assert_eq!(sessions.as_array().unwrap().len(), 1);
    assert_eq!(sessions[0]["id"], ids[1]);
    restarted.shutdown().await;
}

#[tokio::test]
async fn can_save_more_than_thirty_two_workspaces() {
    let directory = tempfile::tempdir().unwrap();
    let state = ServerState::new(Auth::new(directory.path().into()), random_id());
    for index in 0..33 {
        state
            .create_workspace_session(&format!("Workspace {index}"))
            .await
            .unwrap();
    }
    assert_eq!(
        std::fs::read_dir(directory.path().join("session-workspaces"))
            .unwrap()
            .count(),
        33
    );
}
