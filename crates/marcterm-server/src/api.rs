use std::collections::HashMap;
use std::ops::Deref;
use std::sync::Arc;
#[cfg(unix)]
use std::sync::Weak;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tokio::sync::{Mutex, Semaphore, watch};

use crate::agents::AgentStore;
use crate::api::projects::WorktreeCache;
use crate::auth::Auth;
use crate::config::ResumeConfig;
use crate::control::{self, AttachmentRegistry};
use crate::github::PullRequestCache;
use crate::sessions::Session;
use crate::workspace;
use crate::workspace::SharedLayout;

mod agents;
mod auth;
mod directories;
pub(crate) mod projects;
mod sessions;
mod streams;
mod system;

pub(crate) const MAX_TERMINALS: usize = 256;
const MAX_STREAMS: usize = 64;
const MAX_SESSION_CREATION_REQUESTS: usize = 32;

#[derive(Clone)]
pub struct ServerState {
    inner: Arc<ServerStateInner>,
}

#[cfg(unix)]
pub(crate) struct WeakServerState(Weak<ServerStateInner>);

#[cfg(unix)]
impl WeakServerState {
    pub(crate) fn upgrade(&self) -> Option<ServerState> {
        self.0.upgrade().map(|inner| ServerState { inner })
    }
}

impl Deref for ServerState {
    type Target = ServerStateInner;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

#[derive(Clone)]
pub struct ServerStateInner {
    pub(crate) resume: Arc<ResumeConfig>,
    pub(crate) agents: Arc<AgentStore>,
    pub auth: Arc<Auth>,
    pub sessions: Arc<Mutex<HashMap<String, Arc<Session>>>>,
    server_id: Arc<String>,
    pub(crate) shell: Option<Arc<str>>,
    pub(crate) session_creation: Arc<Mutex<()>>,
    pub(crate) session_creation_requests: Arc<Semaphore>,
    pub(crate) stopping: Arc<AtomicBool>,
    logins: Arc<Semaphore>,
    streams: Arc<Semaphore>,
    pub(crate) layout: Arc<Mutex<SharedLayout>>,
    pub(crate) layout_changes: watch::Sender<SharedLayout>,
    workspace_initialized: Arc<Mutex<bool>>,
    pub(crate) pull_requests: Arc<PullRequestCache>,
    pub(crate) worktrees: Arc<WorktreeCache>,
    pub(crate) attachments: Arc<AttachmentRegistry>,
    pub(crate) controls: Arc<Semaphore>,
}

impl ServerState {
    #[cfg(unix)]
    pub(crate) fn downgrade(&self) -> WeakServerState {
        WeakServerState(Arc::downgrade(&self.inner))
    }

    pub fn new(auth: Auth, server_id: String) -> Self {
        Self {
            inner: Arc::new(ServerStateInner {
                auth: Arc::new(auth),
                stopping: Arc::new(AtomicBool::new(false)),
                sessions: Arc::default(),
                server_id: Arc::new(server_id),
                shell: None,
                resume: Arc::default(),
                agents: Arc::default(),
                session_creation: Arc::new(Mutex::new(())),
                session_creation_requests: Arc::new(Semaphore::new(MAX_SESSION_CREATION_REQUESTS)),
                logins: Arc::new(Semaphore::new(2)),
                streams: Arc::new(Semaphore::new(MAX_STREAMS)),
                layout: Arc::default(),
                layout_changes: watch::channel(SharedLayout::default()).0,
                workspace_initialized: Arc::default(),
                pull_requests: Arc::default(),
                worktrees: Arc::default(),
                attachments: Arc::default(),
                controls: Arc::new(Semaphore::new(64)),
            }),
        }
    }

    pub fn with_shell(mut self, shell: Option<String>) -> Self {
        Arc::make_mut(&mut self.inner).shell = shell.map(Arc::from);
        self
    }

    pub fn with_resume(mut self, resume: ResumeConfig) -> Self {
        Arc::make_mut(&mut self.inner).resume = Arc::new(resume);
        self
    }

    pub async fn restore_workspace(&self) -> Result<(), String> {
        let mut initialized = self.workspace_initialized.lock().await;
        if *initialized {
            return Err("Server layout has already been restored".into());
        }

        SharedLayout::load(self).await?;
        self.recover_terminals().await?;
        *initialized = true;
        Ok(())
    }

    pub(crate) fn ensure_running(&self) -> Result<(), ApiError> {
        if self.stopping.load(Ordering::Acquire) {
            return Err(ApiError::bad_request("Server is shutting down"));
        }
        Ok(())
    }

    pub(crate) async fn all_terminals(&self) -> Vec<Arc<Session>> {
        self.sessions.lock().await.values().cloned().collect()
    }

    pub async fn log_statistics(&self) {
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await;
        loop {
            interval.tick().await;
            let connected_clients = self.auth.connected_clients().await;
            let running_ptys = self
                .all_terminals()
                .await
                .iter()
                .filter(|session| session.is_running())
                .count();
            let memory_rss_mb = tokio::task::spawn_blocking(Self::memory_rss_bytes)
                .await
                .ok()
                .flatten()
                .map(|bytes| {
                    let megabytes = bytes as f64 / 1_000_000.;
                    (megabytes * 100.).round() / 100.
                });
            tracing::info!(
                connected_clients,
                running_ptys,
                memory_rss_mb,
                "Server statistics"
            );
        }
    }

    fn memory_rss_bytes() -> Option<u64> {
        let pid = Pid::from_u32(std::process::id());
        let mut system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing().without_tasks().with_memory(),
        );
        system.process(pid).map(sysinfo::Process::memory)
    }

    pub async fn shutdown(&self) {
        if self.stopping.swap(true, Ordering::AcqRel) {
            return;
        }
        self.worktrees.stop();
        let _creation = self.session_creation.lock().await;
        self.snapshot_resume().await;
        for session in self.all_terminals().await {
            let _ = tokio::task::spawn_blocking(move || session.terminate()).await;
        }
        #[cfg(unix)]
        self.agents.checkouts.lock().await.clear();
    }
}

#[derive(Debug)]
pub struct ApiError(pub(crate) StatusCode, pub(crate) String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({"error": self.1}))).into_response()
    }
}

impl ApiError {
    pub(crate) fn bad_request(message: impl ToString) -> Self {
        Self(StatusCode::BAD_REQUEST, message.to_string())
    }

    pub(crate) fn internal(message: impl ToString) -> Self {
        tracing::error!(error = %message.to_string(), "Request failed");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Internal server error".into(),
        )
    }
}

pub(crate) fn bearer(headers: &HeaderMap) -> Result<String, ApiError> {
    headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|value| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(str::to_owned)
        .ok_or_else(|| ApiError(StatusCode::UNAUTHORIZED, "Authentication required".into()))
}

async fn require_auth(
    State(state): State<ServerState>,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if request.headers().contains_key("origin") {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Browser access is not enabled".into(),
        ));
    }
    let token = Arc::from(bearer(request.headers())?);
    let valid = state.auth.valid(&token).await;
    if !valid {
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "Login expired or revoked".into(),
        ));
    }
    Ok(next.run(request).await)
}

async fn log_request(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let started = Instant::now();
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    tracing::info!(%method, %path, status = response.status().as_u16(), duration_ms = started.elapsed().as_millis() as u64, "HTTP request");
    response
}

pub fn router(state: ServerState) -> Router {
    let protected = Router::new()
        .merge(system::protected_routes())
        .merge(auth::protected_routes())
        .merge(sessions::routes())
        .merge(agents::routes())
        .merge(streams::routes())
        .merge(directories::routes())
        .merge(projects::routes())
        .merge(workspace::routes())
        .merge(control::routes())
        .route_layer(middleware::from_fn_with_state(state.clone(), require_auth));
    Router::new()
        .merge(system::public_routes())
        .merge(auth::public_routes())
        .merge(protected)
        .layer(DefaultBodyLimit::max(65536))
        .layer(middleware::from_fn(log_request))
        .with_state(state)
}
