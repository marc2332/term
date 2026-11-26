use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use axum::{
    Json, Router,
    routing::{get, post},
};
use marcterm_client::Connection;
use serde_json::json;

#[tokio::test]
async fn incompatible_server_is_rejected_before_login() {
    let logins = Arc::new(AtomicUsize::new(0));
    let login_count = logins.clone();
    let application = Router::new()
        .route(
            "/api/identity",
            get(|| async { Json(json!({"server_id": "old-server", "protocol_version": 1})) }),
        )
        .route(
            "/api/login",
            post(move || {
                let logins = login_count.clone();
                async move {
                    logins.fetch_add(1, Ordering::Relaxed);
                    Json(json!({"token": "unexpected"}))
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, application).await.unwrap() });
    for _ in 0..12 {
        let error = Connection::connect(&endpoint, "testkey123456789", None)
            .await
            .err()
            .unwrap();
        assert!(error.contains("Restart the local server"), "{error}");
    }
    assert_eq!(logins.load(Ordering::Relaxed), 0);
    task.abort();
}
