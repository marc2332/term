use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use marcterm_server::api::{ServerState, router};
use marcterm_server::auth::{Auth, random_id};
use marcterm_server::keys::ApiKeys;
use serde_json::{Value, json};
use tower::ServiceExt;

async fn call(
    application: &Router,
    token: &str,
    method: &str,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json");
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
        "POST",
        "/api/login",
        json!({"api_key": secret}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    body["token"].as_str().unwrap().into()
}

#[tokio::test]
async fn corrupt_workspace_layout_prevents_startup_without_overwriting_it() {
    let directory = tempfile::tempdir().unwrap();
    let layout = directory.path().join("host-workspace").join("layout.json");
    std::fs::create_dir_all(layout.parent().unwrap()).unwrap();
    std::fs::write(&layout, "broken").unwrap();

    let restarted = ServerState::new(Auth::new(directory.path().into()), random_id());
    assert!(restarted.restore_workspace().await.is_err());
    assert_eq!(std::fs::read_to_string(layout).unwrap(), "broken");
}

#[cfg(unix)]
#[tokio::test]
async fn failed_layout_commit_cleans_up_the_uncommitted_terminal() {
    let directory = tempfile::tempdir().unwrap();
    let (_, secret) = ApiKeys::new(directory.path().into())
        .create("Layout commit test")
        .unwrap();
    let state = ServerState::new(Auth::new(directory.path().into()), random_id());
    std::fs::create_dir_all(directory.path().join("host-workspace").join("layout.json")).unwrap();
    let application = router(state.clone());
    let token = login(&application, &secret).await;
    let (status, _) = call(
        &application,
        &token,
        "POST",
        "/api/sessions",
        json!({"command": ["/bin/sh"]}),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(state.sessions.lock().await.is_empty());
    let (status, terminals) = call(&application, &token, "GET", "/api/sessions", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(terminals, json!([]));
    state.shutdown().await;
}
