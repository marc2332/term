use std::collections::HashMap;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{FromRequestParts, State};
use axum::http::{StatusCode, request::Parts};
use axum::{
    Json, Router,
    routing::{get, patch},
};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, watch};

use crate::api::{ApiError, ServerState};
use crate::auth::random_id;
use crate::sessions::{CreateSession, Session};
use crate::storage::AtomicFile;
use crate::workspace::SharedLayout;

#[derive(Clone, Deserialize, Serialize)]
pub struct WorkspaceSessionInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub saved_at: u64,
    #[serde(default)]
    pub projects: Vec<PathBuf>,
}

impl WorkspaceSessionInfo {
    fn validated_name(name: &str) -> Result<String, ApiError> {
        let name = name.trim();
        if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
            return Err(ApiError::bad_request(
                "Enter a session name between 1 and 128 bytes",
            ));
        }
        Ok(name.to_owned())
    }

    async fn save(&self, data_directory: &Path) -> Result<(), ApiError> {
        let path = data_directory
            .join("session-workspaces")
            .join(&self.id)
            .join("session.json");
        let contents = serde_json::to_string(self).map_err(ApiError::internal)?;
        tokio::task::spawn_blocking(move || AtomicFile::save(&path, &contents))
            .await
            .map_err(ApiError::internal)?
            .map_err(ApiError::internal)
    }
}

#[derive(Clone)]
pub(crate) struct WorkspaceSession {
    pub info: WorkspaceSessionInfo,
    pub terminals: Arc<Mutex<HashMap<String, Arc<Session>>>>,
    pub layout: Arc<Mutex<SharedLayout>>,
    pub changes: watch::Sender<SharedLayout>,
    removed: Arc<AtomicBool>,
}

impl WorkspaceSession {
    async fn overview(&self, directory: &Path) -> Result<Option<WorkspaceSessionInfo>, ApiError> {
        let layout = self.layout.lock().await;
        if self.removed.load(Ordering::Acquire) {
            return Ok(None);
        }
        let mut info = self.info.clone();
        info.projects = layout
            .workspace()?
            .projects
            .into_iter()
            .map(|project| project.root)
            .collect();

        let metadata = match tokio::fs::metadata(directory.join("layout.json")).await {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                tokio::fs::metadata(directory.join("session.json"))
                    .await
                    .map_err(ApiError::internal)?
            }
            Err(error) => return Err(ApiError::internal(error)),
        };
        info.saved_at = metadata
            .modified()
            .map_err(ApiError::internal)?
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        Ok(Some(info))
    }

    fn new(info: WorkspaceSessionInfo) -> Self {
        Self {
            info,
            terminals: Arc::default(),
            layout: Arc::default(),
            changes: watch::channel(SharedLayout::default()).0,
            removed: Arc::default(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct SessionState {
    pub server: ServerState,
    pub info: WorkspaceSessionInfo,
    pub sessions: Arc<Mutex<HashMap<String, Arc<Session>>>>,
    pub layout: Arc<Mutex<SharedLayout>>,
    pub layout_changes: watch::Sender<SharedLayout>,
    removed: Arc<AtomicBool>,
}

impl Deref for SessionState {
    type Target = ServerState;

    fn deref(&self) -> &ServerState {
        &self.server
    }
}

impl SessionState {
    pub(crate) fn ensure_running(&self) -> Result<(), ApiError> {
        if self.removed.load(Ordering::Acquire) {
            return Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()));
        }
        self.server.ensure_running()
    }

    pub(crate) fn workspace_directory(&self) -> PathBuf {
        self.auth
            .data_directory()
            .join("session-workspaces")
            .join(&self.info.id)
    }

    pub(crate) async fn find_session(&self, id: &str) -> Result<Arc<Session>, ApiError> {
        self.sessions
            .lock()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Terminal not found".into()))
    }
}

impl FromRequestParts<ServerState> for SessionState {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &ServerState) -> Result<Self, ApiError> {
        match parts.headers.get("x-marcterm-session") {
            Some(id) => {
                let id = id.to_str().map_err(ApiError::bad_request)?;
                state.session_state(id).await
            }
            None => Err(ApiError::bad_request("Choose a session first")),
        }
    }
}

impl ServerState {
    pub(crate) async fn session_state(&self, id: &str) -> Result<SessionState, ApiError> {
        let session = self
            .workspace_sessions
            .lock()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Session not found".into()))?;
        Ok(SessionState {
            server: self.clone(),
            sessions: session.terminals,
            layout: session.layout,
            layout_changes: session.changes,
            info: session.info,
            removed: session.removed,
        })
    }

    pub(crate) async fn load_workspace_sessions(&self) -> Result<(), String> {
        let directory = self.auth.data_directory().join("session-workspaces");
        let mut entries = match tokio::fs::read_dir(directory).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.to_string()),
        };
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|error| error.to_string())?
        {
            if !entry
                .file_type()
                .await
                .map_err(|error| error.to_string())?
                .is_dir()
            {
                continue;
            }
            let bytes = tokio::fs::read(entry.path().join("session.json"))
                .await
                .map_err(|error| error.to_string())?;
            if bytes.len() > 4096 {
                return Err("Session metadata exceeds size limit".into());
            }
            let info: WorkspaceSessionInfo =
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            if info.id != entry.file_name().to_string_lossy() || !Self::valid_workspace_id(&info.id)
            {
                return Err("Invalid stored session ID".into());
            }
            let id = info.id.clone();
            self.workspace_sessions
                .lock()
                .await
                .insert(id.clone(), WorkspaceSession::new(info));
            let scoped = self.session_state(&id).await.map_err(|error| error.1)?;
            SharedLayout::load(&scoped).await?;
        }
        Ok(())
    }

    fn valid_workspace_id(id: &str) -> bool {
        !id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    }

    pub(crate) async fn recover_workspace_sessions(&self) -> Result<(), String> {
        let ids: Vec<_> = self
            .workspace_sessions
            .lock()
            .await
            .keys()
            .cloned()
            .collect();
        for id in ids {
            let state = self.session_state(&id).await.map_err(|error| error.1)?;
            let terminals = state
                .layout
                .lock()
                .await
                .terminals()
                .map_err(|error| error.1)?;
            for (terminal, cwd) in terminals {
                let request = CreateSession {
                    shell: None,
                    cwd,
                    rows: 24,
                    columns: 80,
                };
                state
                    .create_terminal(request, None, Some(terminal))
                    .await
                    .map_err(|error| error.1)?;
            }
        }
        Ok(())
    }
}

pub(crate) fn routes() -> Router<ServerState> {
    Router::new()
        .route("/api/workspaces", get(list).post(create).delete(remove))
        .route("/api/workspaces/name", patch(rename))
}

async fn list(
    State(state): State<ServerState>,
) -> Result<Json<Vec<WorkspaceSessionInfo>>, ApiError> {
    let workspaces: Vec<_> = state
        .workspace_sessions
        .lock()
        .await
        .values()
        .cloned()
        .collect();
    let directory = state.auth.data_directory().join("session-workspaces");
    let mut sessions = Vec::new();
    for workspace in workspaces {
        if let Some(info) = workspace
            .overview(&directory.join(&workspace.info.id))
            .await?
        {
            sessions.push(info);
        }
    }
    sessions.sort_by(|first, second| {
        second
            .saved_at
            .cmp(&first.saved_at)
            .then(first.id.cmp(&second.id))
    });
    Ok(Json(sessions))
}

#[derive(Deserialize)]
struct WorkspaceName {
    name: String,
}

async fn create(
    State(state): State<ServerState>,
    Json(request): Json<WorkspaceName>,
) -> Result<(StatusCode, Json<WorkspaceSessionInfo>), ApiError> {
    Ok((
        StatusCode::CREATED,
        Json(state.create_workspace_session(&request.name).await?),
    ))
}

async fn rename(
    session: SessionState,
    Json(request): Json<WorkspaceName>,
) -> Result<Json<WorkspaceSessionInfo>, ApiError> {
    let SessionState { server, info, .. } = session;
    Ok(Json(
        server
            .rename_workspace_session(info.id, &request.name)
            .await?,
    ))
}

async fn remove(session: SessionState) -> Result<StatusCode, ApiError> {
    tokio::spawn(async move { session.remove_workspace().await })
        .await
        .map_err(ApiError::internal)??;
    Ok(StatusCode::NO_CONTENT)
}

impl SessionState {
    async fn remove_workspace(&self) -> Result<(), ApiError> {
        let directory = self.workspace_directory();
        let removed_directory = self
            .auth
            .data_directory()
            .join(format!(".removed-session-{}", self.info.id));
        {
            let _creation = self.session_creation.lock().await;
            {
                let mut workspaces = self.workspace_sessions.lock().await;
                let _layout = self.layout.lock().await;
                self.ensure_running()?;
                tokio::fs::rename(directory, &removed_directory)
                    .await
                    .map_err(ApiError::internal)?;
                self.removed.store(true, Ordering::Release);
                workspaces.remove(&self.info.id);
            }
            let terminals: Vec<_> = self.sessions.lock().await.keys().cloned().collect();
            for id in terminals {
                if let Err(error) = self.close_terminal_locked(&id).await {
                    tracing::error!(terminal = %id, ?error, "Could not stop removed session terminal");
                }
            }
        }
        if let Err(error) = tokio::fs::remove_dir_all(removed_directory).await {
            tracing::error!(session = %self.info.id, %error, "Could not clean up removed session files");
        }
        Ok(())
    }
}

impl ServerState {
    async fn rename_workspace_session(
        &self,
        id: String,
        name: &str,
    ) -> Result<WorkspaceSessionInfo, ApiError> {
        let name = WorkspaceSessionInfo::validated_name(name)?;
        let state = self.clone();
        tokio::spawn(async move {
            let mut sessions = state.workspace_sessions.lock().await;
            state.ensure_running()?;
            let session = sessions
                .get_mut(&id)
                .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Session not found".into()))?;
            let mut info = session.info.clone();
            info.name = name;
            info.save(state.auth.data_directory()).await?;
            session.info = info.clone();
            Ok(info)
        })
        .await
        .map_err(ApiError::internal)?
    }

    pub async fn create_workspace_session(
        &self,
        name: &str,
    ) -> Result<WorkspaceSessionInfo, ApiError> {
        self.ensure_running()?;
        let name = WorkspaceSessionInfo::validated_name(name)?;
        let state = self.clone();
        tokio::spawn(async move {
            let mut sessions = state.workspace_sessions.lock().await;
            state.ensure_running()?;
            let info = WorkspaceSessionInfo {
                id: random_id(),
                name,
                saved_at: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|duration| duration.as_secs())
                    .unwrap_or(0),
                projects: Vec::new(),
            };
            info.save(state.auth.data_directory()).await?;
            sessions.insert(info.id.clone(), WorkspaceSession::new(info.clone()));
            Ok(info)
        })
        .await
        .map_err(ApiError::internal)?
    }
}
