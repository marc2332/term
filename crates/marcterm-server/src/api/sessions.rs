use axum::extract::State;

use crate::api::{ApiError, ServerState, bearer};
use crate::sessions::{CreateSession, SessionInfo};
use serde::Deserialize;

use axum::{
    Json,
    extract::Path,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};

pub(super) fn routes() -> axum::Router<ServerState> {
    axum::Router::new()
        .route(
            "/api/sessions",
            axum::routing::get(list_sessions).post(create_session),
        )
        .route(
            "/api/sessions/{id}",
            axum::routing::get(get_session).delete(terminate_session),
        )
}

pub(super) async fn list_sessions(
    State(state): State<ServerState>,
) -> Result<Json<Vec<SessionInfo>>, ApiError> {
    let sessions: Vec<_> = state.sessions.lock().await.values().cloned().collect();
    let info = tokio::task::spawn_blocking(move || {
        sessions
            .iter()
            .map(|session| session.info())
            .collect::<Result<Vec<_>, _>>()
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::internal)?;
    Ok(Json(info))
}

pub(super) async fn create_session(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(request): Json<CreateTerminal>,
) -> Result<impl IntoResponse, ApiError> {
    let session = state
        .create_terminal_authorized(
            request.terminal,
            request.command,
            request.restore_session_id,
            Some(bearer(&headers)?),
        )
        .await?;
    let info = session.info().map_err(ApiError::internal)?;
    Ok((StatusCode::CREATED, Json(info)))
}

#[derive(Deserialize)]
pub(super) struct CreateTerminal {
    #[serde(flatten)]
    terminal: CreateSession,
    #[serde(default)]
    command: Option<Vec<String>>,
    #[serde(default)]
    restore_session_id: Option<String>,
}

pub(super) async fn get_session(
    State(state): State<ServerState>,
    Path(id): Path<String>,
) -> Result<Json<SessionInfo>, ApiError> {
    let session = state.find_session(&id).await?;
    let info = tokio::task::spawn_blocking(move || session.info())
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)?;
    Ok(Json(info))
}

pub(super) async fn terminate_session(
    State(state): State<ServerState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state.find_session(&id).await?;
    state.close_terminal(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}
