use std::path::PathBuf;

use axum::{Json, Router, routing::post};
use marcterm_projects::{ArchiveOutcome, Branch, ProjectRepository};
use serde::Deserialize;

use crate::api::projects::ProjectPath;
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

async fn archive(Json(request): Json<ArchiveRequest>) -> Result<Json<ArchiveOutcome>, ApiError> {
    let main = ProjectPath::resolve(&request.main)?;
    if request.worktrees.is_empty() || request.worktrees.len() > 1024 {
        return Err(ApiError::bad_request(
            "Provide between 1 and 1024 worktrees",
        ));
    }
    tokio::task::spawn_blocking(move || {
        ProjectRepository::open(&main)?.archive(&request.worktrees, request.force, request.preview)
    })
    .await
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
    Json(request): Json<CreateWorktreeRequest>,
) -> Result<Json<PathBuf>, ApiError> {
    let main = ProjectPath::resolve(&request.main)?;
    tokio::task::spawn_blocking(move || {
        ProjectRepository::open(&main)?.create_worktree(&request.branch)
    })
    .await
    .map_err(ApiError::internal)?
    .map(Json)
    .map_err(ApiError::bad_request)
}
