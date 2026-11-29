use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use marcterm_server::api::{ServerState, router};
use marcterm_server::auth::{Auth, random_id};
use marcterm_server::keys::ApiKeys;

fn setup() -> (tempfile::TempDir, ServerState, Router, String) {
    let directory = tempfile::tempdir().unwrap();
    let (_, secret) = ApiKeys::new(directory.path().to_path_buf())
        .create("API test")
        .unwrap();
    let state = ServerState::new(Auth::new(directory.path().to_path_buf()), random_id());
    let application = router(state.clone());
    (directory, state, application, secret)
}

async fn call(
    application: &Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
        if path.starts_with("/api/sessions")
            || path == "/api/workspace"
            || path.starts_with("/api/workspace/")
        {
            let response = application
                .clone()
                .oneshot(
                    Request::get("/api/workspaces")
                        .header("authorization", format!("Bearer {token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
            let sessions: Value = serde_json::from_slice(&bytes).unwrap();
            if let Some(id) = sessions[0]["id"].as_str() {
                request = request.header("x-marcterm-session", id);
            }
        }
    }
    let response = application
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    assert_eq!(response.headers()["cache-control"], "no-store");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, body)
}

async fn sign_in(application: &Router, secret: &str) -> String {
    let (status, body) = call(
        application,
        "POST",
        "/api/login",
        None,
        json!({"api_key": secret}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let token = body["token"].as_str().unwrap().to_owned();
    let (_, sessions) = call(
        application,
        "GET",
        "/api/workspaces",
        Some(&token),
        Value::Null,
    )
    .await;
    if sessions.as_array().unwrap().is_empty() {
        let (status, _) = call(
            application,
            "POST",
            "/api/workspaces",
            Some(&token),
            json!({"name": "API test"}),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    token
}

#[tokio::test]
async fn public_info_page_shows_current_counts() {
    let (_directory, state, application, secret) = setup();
    for expected_clients in 0..=1 {
        if expected_clients == 1 {
            let token = sign_in(&application, &secret).await;
            let (status, _) = call(
                &application,
                "POST",
                "/api/sessions",
                Some(&token),
                json!({}),
            )
            .await;
            assert_eq!(status, StatusCode::CREATED);
        }
        let response = application
            .clone()
            .oneshot(Request::get("/info").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()["content-type"],
            "text/html; charset=utf-8"
        );
        assert_eq!(response.headers()["cache-control"], "no-store");
        let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
        let html = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(html.contains(&format!("Connected clients: {expected_clients}")));
        assert!(html.contains(&format!("Total PTYs: {expected_clients}")));
    }
    state.shutdown().await;
}

#[tokio::test]
async fn login_errors_do_not_expose_authentication_configuration() {
    let directory = tempfile::tempdir().unwrap();
    let state = ServerState::new(Auth::new(directory.path().to_path_buf()), random_id());
    let application = router(state);
    let (status, body) = call(
        &application,
        "POST",
        "/api/login",
        None,
        json!({"api_key": "invalid"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        body["error"],
        "Invalid credentials or authentication unavailable"
    );
}

#[tokio::test]
async fn legacy_password_requests_are_rejected() {
    let (_directory, _state, application, secret) = setup();
    for body in [
        json!({"password": "legacy test credential"}),
        json!({"api_key": secret, "password": "legacy test credential"}),
    ] {
        let response = application
            .clone()
            .oneshot(
                Request::post("/api/login")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
}

#[tokio::test]
async fn shared_layout_preserves_snapshots_and_rejects_stale_updates() {
    let (directory, _state, application, secret) = setup();
    let token = sign_in(&application, &secret).await;
    let snapshot = json!({"projects": [], "loose_tabs": [], "padding": "x".repeat(70000)});
    let (status, saved) = call(
        &application,
        "PUT",
        "/api/workspace/layout",
        Some(&token),
        json!({"revision": 0, "snapshot": snapshot}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved, json!({"revision": 1, "snapshot": snapshot}));
    let (_, sessions) = call(
        &application,
        "GET",
        "/api/workspaces",
        Some(&token),
        Value::Null,
    )
    .await;
    let session_id = sessions[0]["id"].as_str().unwrap();
    let persisted: Value = serde_json::from_slice(
        &std::fs::read(
            directory
                .path()
                .join("session-workspaces")
                .join(session_id)
                .join("layout.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(persisted["version"], 1);
    assert_eq!(persisted["layout"], saved);
    let (status, loaded) = call(
        &application,
        "GET",
        "/api/workspace/layout",
        Some(&token),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(loaded, saved);
    let (status, conflict) = call(
        &application,
        "PUT",
        "/api/workspace/layout",
        Some(&token),
        json!({"revision": 0, "snapshot": {"projects": [], "loose_tabs": []}}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict, saved);
}

#[tokio::test]
async fn oversized_login_requests_are_rejected() {
    let (_directory, _state, application, _secret) = setup();
    let response = application
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/login")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"api_key": "x".repeat(65536)}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(response.headers()["cache-control"], "no-store");
}

#[cfg(unix)]
#[tokio::test]
async fn sessions_use_the_server_shell_unless_explicitly_overridden() {
    let (_directory, state, _, secret) = setup();
    let state = state.with_shell(Some("/nonexistent-marcterm-test-shell".into()));
    let application = router(state.clone());
    let token = sign_in(&application, &secret).await;
    let (status, _) = call(
        &application,
        "POST",
        "/api/sessions",
        Some(&token),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(state.sessions.lock().await.is_empty());

    let (status, _) = call(
        &application,
        "POST",
        "/api/sessions",
        Some(&token),
        json!({"shell": "/bin/sh"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    state.shutdown().await;
}

#[tokio::test]
async fn authentication_is_required_and_rotation_revokes_tokens() {
    let (directory, _, application, secret) = setup();
    assert_eq!(
        call(&application, "GET", "/api/sessions", None, Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(
            &application,
            "POST",
            "/api/login",
            None,
            json!({"api_key": "wrong"})
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let token = sign_in(&application, &secret).await;
    let (status, info) = call(&application, "GET", "/api/info", Some(&token), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(info["protocol_version"], 2);
    assert_eq!(
        call(
            &application,
            "POST",
            "/api/sessions",
            Some(&token),
            json!({"rows": 0})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let keys = ApiKeys::new(directory.path().to_path_buf());
    keys.remove("API test").unwrap();
    let (_, replacement) = keys.create("Replacement").unwrap();
    assert_eq!(
        call(&application, "GET", "/api/info", Some(&token), Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(
            &application,
            "POST",
            "/api/login",
            None,
            json!({"api_key": replacement})
        )
        .await
        .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn logout_and_browser_origin_are_rejected() {
    let (_directory, _state, application, secret) = setup();
    let token = sign_in(&application, &secret).await;
    let request = Request::builder()
        .uri("/api/info")
        .header("authorization", format!("Bearer {token}"))
        .header("origin", "https://untrusted.invalid")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        application.clone().oneshot(request).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &application,
            "POST",
            "/api/logout",
            Some(&token),
            Value::Null
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&application, "GET", "/api/info", Some(&token), Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn real_shell_streams_resizes_and_survives_detachment() {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

    let (directory, state, application, secret) = setup();
    let (shell, command, exit_command): (&str, &[u8], &[u8]) = if std::env::consts::OS == "windows"
    {
        (
            "powershell.exe",
            b"Write-Output ('server-' + 'ready')\r\n",
            b"exit 7\r\n",
        )
    } else {
        ("/bin/sh", b"printf 'server-%s\\n' ready\n", b"exit 7\n")
    };
    let token = sign_in(&application, &secret).await;
    let (status, info) = call(
        &application,
        "POST",
        "/api/sessions",
        Some(&token),
        json!({
            "shell": shell, "cwd": directory.path(), "rows": 24, "columns": 80
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = info["id"].as_str().unwrap();
    let session = state.sessions.lock().await.get(id).unwrap().clone();
    struct Cleanup(std::sync::Arc<marcterm_server::sessions::Session>);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = self.0.terminate();
        }
    }
    let _cleanup = Cleanup(session.clone());
    let (_, sessions) = call(
        &application,
        "GET",
        "/api/workspaces",
        Some(&token),
        Value::Null,
    )
    .await;
    let workspace_id = sessions[0]["id"].as_str().unwrap().to_owned();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, application).await.unwrap();
    });
    let url = format!("ws://{address}/api/sessions/{id}/stream");
    let make_request = || {
        let mut request = url.clone().into_client_request().unwrap();
        request
            .headers_mut()
            .insert("authorization", format!("Bearer {token}").parse().unwrap());
        request
            .headers_mut()
            .insert("x-marcterm-session", workspace_id.parse().unwrap());
        request
    };
    let (mut socket, _) = tokio_tungstenite::connect_async(make_request())
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(Ok(message)) = socket.next().await {
            if let Message::Text(text) = message {
                let frame: Value = serde_json::from_str(&text).unwrap();
                if frame["type"] == "ready" {
                    assert_eq!(frame["controlling"], true);
                    return;
                }
            }
        }
        panic!("Missing controller ready frame");
    })
    .await
    .unwrap();
    let (mut observer, _) = tokio_tungstenite::connect_async(make_request())
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(Ok(message)) = observer.next().await {
            if let Message::Text(text) = message {
                let frame: Value = serde_json::from_str(&text).unwrap();
                if frame["type"] == "ready" {
                    assert_eq!(frame["controlling"], false);
                    return;
                }
            }
        }
        panic!("Missing observer ready frame");
    })
    .await
    .unwrap();
    observer.close(None).await.unwrap();
    drop(observer);
    socket
        .send(Message::Text(
            json!({"type": "resize", "rows": 27, "columns": 91})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    socket
        .send(Message::Text(
            json!({"type": "input", "data": command}).to_string().into(),
        ))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut output = Vec::new();
        loop {
            let message = socket.next().await.unwrap().unwrap();
            if let Message::Text(text) = message {
                let event: Value = serde_json::from_str(&text).unwrap();
                if event["type"] == "output" {
                    output.extend(
                        event["data"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|value| value.as_u64().unwrap() as u8),
                    );
                    if String::from_utf8_lossy(&output).contains("server-ready") {
                        break;
                    }
                }
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(session.info().unwrap().columns, 91);
    socket.close(None).await.unwrap();
    drop(socket);
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while session.info().unwrap().controller_attached {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(!session.info().unwrap().exited);
    let (mut socket, _) = tokio_tungstenite::connect_async(make_request())
        .await
        .unwrap();
    socket
        .send(Message::Text(
            json!({"type": "input", "data": exit_command})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(Ok(message)) = socket.next().await {
            if let Message::Text(text) = message {
                let event: Value = serde_json::from_str(&text).unwrap();
                if event["type"] == "exit" {
                    assert_eq!(event["code"], 7);
                    return;
                }
            }
        }
        panic!("Missing shell exit event");
    })
    .await
    .unwrap();
    state.shutdown().await;
    server.abort();
}
