#![cfg(unix)]

use std::time::Duration;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
    response::Response,
};
use futures::future::join_all;
use marcterm_server::{
    api::{ServerState, router},
    auth::{Auth, random_id},
    keys::ApiKeys,
};
use tower::ServiceExt;

struct CreationFixture {
    directory: tempfile::TempDir,
    state: ServerState,
    application: Router,
    token: String,
    key_id: String,
    session_id: String,
}

impl Drop for CreationFixture {
    fn drop(&mut self) {
        if let Ok(sessions) = self.state.sessions.try_lock() {
            for session in sessions.values() {
                let _ = session.terminate();
            }
        }
    }
}

impl CreationFixture {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let (key, secret) = ApiKeys::new(directory.path().into())
            .create("creation test")
            .unwrap();
        let state = ServerState::new(Auth::new(directory.path().into()), random_id())
            .with_shell(Some("/bin/sh".into()));
        let token = state.auth.login_api_key(&secret).await.unwrap();
        let session_id = state
            .create_workspace_session("Creation test")
            .await
            .unwrap()
            .id;
        let application = router(state.clone());
        Self {
            directory,
            state,
            application,
            token,
            key_id: key.id,
            session_id,
        }
    }

    async fn create(&self) -> Response {
        self.application
            .clone()
            .oneshot(
                Request::post("/api/sessions")
                    .header("content-type", "application/json")
                    .header("authorization", format!("Bearer {}", self.token))
                    .header("x-marcterm-session", &self.session_id)
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn concurrent(&self, count: usize, before_release: impl FnOnce()) -> Vec<Response> {
        let sessions = self.state.sessions.lock().await;
        let mut requests: Vec<_> = (0..count).map(|_| Box::pin(self.create())).collect();
        for request in &mut requests {
            assert!(futures::poll!(request.as_mut()).is_pending());
        }
        let completed = join_all(requests);
        tokio::pin!(completed);
        // Wait behind the initial authorization checks before releasing creation.
        tokio::time::timeout(Duration::from_secs(5), async {
            tokio::select! {
                valid = self.state.auth.valid(&self.token) => assert!(valid),
                _ = &mut completed => panic!("Creation completed while the registry was locked"),
            }
        })
        .await
        .unwrap();
        before_release();
        drop(sessions);
        tokio::time::timeout(Duration::from_secs(10), completed)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn concurrent_panel_creations_wait_instead_of_failing_busy() {
    let fixture = CreationFixture::new().await;
    let responses = fixture.concurrent(8, || {}).await;
    for response in responses {
        assert_eq!(response.status(), StatusCode::CREATED);
    }
    assert_eq!(fixture.state.sessions.lock().await.len(), 8);
    fixture.state.shutdown().await;
}

#[tokio::test]
async fn creation_admission_remains_bounded() {
    let fixture = CreationFixture::new().await;
    let responses = fixture.concurrent(33, || {}).await;
    assert_eq!(
        responses
            .iter()
            .filter(|response| response.status() == StatusCode::CREATED)
            .count(),
        32
    );
    assert_eq!(
        responses
            .iter()
            .filter(|response| response.status() == StatusCode::TOO_MANY_REQUESTS)
            .count(),
        1
    );
    assert_eq!(fixture.state.sessions.lock().await.len(), 32);
    fixture.state.shutdown().await;
}

#[tokio::test]
async fn queued_creations_recheck_credentials_before_starting_a_pty() {
    let fixture = CreationFixture::new().await;
    let responses = fixture
        .concurrent(3, || {
            ApiKeys::new(fixture.directory.path().into())
                .remove(&fixture.key_id)
                .unwrap();
        })
        .await;
    assert_eq!(
        responses
            .iter()
            .filter(|response| response.status() == StatusCode::CREATED)
            .count(),
        1
    );
    assert_eq!(
        responses
            .iter()
            .filter(|response| response.status() == StatusCode::UNAUTHORIZED)
            .count(),
        2
    );
    assert_eq!(fixture.state.sessions.lock().await.len(), 1);
    fixture.state.shutdown().await;
}

#[tokio::test]
async fn cancelling_a_queued_request_does_not_create_a_session() {
    let fixture = CreationFixture::new().await;
    let sessions = fixture.state.sessions.lock().await;
    let mut first = Box::pin(fixture.create());
    let mut cancelled = Box::pin(fixture.create());
    assert!(futures::poll!(first.as_mut()).is_pending());
    assert!(futures::poll!(cancelled.as_mut()).is_pending());
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::select! {
            valid = fixture.state.auth.valid(&fixture.token) => assert!(valid),
            _ = &mut first => panic!("Creation completed while the registry was locked"),
            _ = &mut cancelled => panic!("Queued creation completed before cancellation"),
        }
    })
    .await
    .unwrap();
    drop(cancelled);
    drop(sessions);
    let response = tokio::time::timeout(Duration::from_secs(5), first)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(fixture.state.sessions.lock().await.len(), 1);
    fixture.state.shutdown().await;
}
