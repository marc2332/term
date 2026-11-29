use std::path::PathBuf;

use axum::{Json, Router, extract::State, routing::post};
use marcterm_projects::{ArchiveOutcome, Branch, ProjectRepository};
use serde::Deserialize;

use crate::api::projects::{ProjectPath, WorktreeCache};
use crate::api::{ApiError, ServerState};

pub(super) fn routes() -> Router<ServerState> {
    Router::new()
        .route("/api/projects/archive", post(archive))
        .route("/api/projects/branches", post(branches))
        .route("/api/projects/create-worktree", post(create_worktree))
}

#[derive(Deserialize)]
struct ArchiveRequest {
    main: String,
    worktrees: Vec<PathBuf>,
    #[serde(default)]
    force: bool,
    #[serde(default)]
    preview: bool,
}

async fn archive(
    State(state): State<ServerState>,
    Json(request): Json<ArchiveRequest>,
) -> Result<Json<ArchiveOutcome>, ApiError> {
    let main = ProjectPath::resolve(&request.main)?;
    if request.worktrees.is_empty() || request.worktrees.len() > 1024 {
        return Err(ApiError::bad_request(
            "Provide between 1 and 1024 worktrees",
        ));
    }
    let key = WorktreeCache::key(main.clone()).await;
    let preview = request.preview;
    let outcome = tokio::task::spawn_blocking(move || {
        ProjectRepository::open(&main)?.archive(&request.worktrees, request.force, preview)
    })
    .await;

    if !preview && !matches!(outcome, Ok(Ok(ArchiveOutcome::NeedsConfirmation(_)))) {
        state.worktrees.invalidate(&key).await;
    }
    outcome
        .map_err(ApiError::internal)?
        .map(Json)
        .map_err(ApiError::bad_request)
}

#[derive(Deserialize)]
struct RepositoryRequest {
    main: String,
}

async fn branches(Json(request): Json<RepositoryRequest>) -> Result<Json<Vec<Branch>>, ApiError> {
    let main = ProjectPath::resolve(&request.main)?;
    tokio::task::spawn_blocking(move || ProjectRepository::open(&main)?.branches())
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .map_err(ApiError::bad_request)
}

#[derive(Deserialize)]
struct CreateWorktreeRequest {
    main: String,
    branch: String,
}

async fn create_worktree(
    State(state): State<ServerState>,
    Json(request): Json<CreateWorktreeRequest>,
) -> Result<Json<PathBuf>, ApiError> {
    let main = ProjectPath::resolve(&request.main)?;
    let key = WorktreeCache::key(main.clone()).await;
    let path = tokio::task::spawn_blocking(move || {
        ProjectRepository::open(&main)?.create_worktree(&request.branch)
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::bad_request)?;

    state.worktrees.invalidate(&key).await;
    Ok(Json(path))
}
