use std::io::Write;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use marcterm_server::api::{ServerState, router};
use marcterm_server::auth::{Auth, random_id};
use tower::ServiceExt;
use tracing::instrument::WithSubscriber;

struct LogWriter(Arc<Mutex<Vec<u8>>>);
impl Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn request_logs_include_status_but_never_credentials_or_query_strings() {
    let directory = tempfile::tempdir().unwrap();
    let state = ServerState::new(Auth::new(directory.path().to_path_buf()), random_id());
    let logs = Arc::new(Mutex::new(Vec::new()));
    let writer_logs = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || LogWriter(writer_logs.clone()))
        .finish();
    let request = Request::builder()
        .method("POST")
        .uri("/api/login?token=private-query-value")
        .header("content-type", "application/json")
        .header("authorization", "Bearer private-header-value")
        .body(Body::from(r#"{"api_key":"ApiKey12AbCd3456"}"#))
        .unwrap();
    let response = router(state)
        .oneshot(request)
        .with_subscriber(subscriber)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let output = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
    for value in ["HTTP request", "POST", "/api/login", "401", "duration_ms"] {
        assert!(output.contains(value), "Missing {value}: {output}");
    }
    for value in [
        "private-query-value",
        "private-header-value",
        "ApiKey12AbCd3456",
        "authorization",
    ] {
        assert!(!output.contains(value), "Leaked {value}");
    }
}
