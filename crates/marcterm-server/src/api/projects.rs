use axum::extract::State;

mod cache;
mod listing;
mod worktree_management;
use std::path::PathBuf;

use axum::{Json, Router, routing::post};
use marcterm_projects::{ProjectInfo, Worktree, detect_project as detect};
use serde::Deserialize;
use serde_json::Value;

pub(crate) use crate::api::projects::cache::{WorktreeCache, WorktreeSubscription};
use crate::api::{ApiError, ServerState};

pub(super) fn routes() -> Router<ServerState> {
    Router::new()
        .merge(worktree_management::routes())
        .route("/api/projects/detect", post(detect_project))
        .route("/api/projects/worktrees", post(worktrees))
        .route("/api/paths/validate", post(validate_path))
}

#[derive(Deserialize)]
pub struct ProjectPath {
    path: String,
}

impl ProjectPath {
    fn resolve(path: &str) -> Result<PathBuf, ApiError> {
        let path = path.trim();
        if path.is_empty() {
            return Err(ApiError::bad_request("Enter a project path on the server"));
        }

        let home = dirs::home_dir();
        if path == "~" {
            return home
                .ok_or_else(|| ApiError::bad_request("Server home directory is unavailable"));
        }
        if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
            return home
                .map(|home| home.join(rest))
                .ok_or_else(|| ApiError::bad_request("Server home directory is unavailable"));
        }

        Ok(PathBuf::from(path))
    }
}

pub async fn detect_project(
    Json(request): Json<ProjectPath>,
) -> Result<Json<ProjectInfo>, ApiError> {
    let path = ProjectPath::resolve(&request.path)?;
    tokio::task::spawn_blocking(move || detect(&path))
        .await
        .map_err(ApiError::bad_request)?
        .map(Json)
        .map_err(ApiError::bad_request)
}

#[derive(Deserialize)]
pub struct WorktreeRequest {
    main: String,
    #[serde(default)]
    skip_diffs: Vec<String>,
    #[serde(default)]
    skip_all: bool,
}

async fn worktrees(
    State(state): State<ServerState>,
    Json(request): Json<WorktreeRequest>,
) -> Result<Json<Vec<Worktree>>, ApiError> {
    let main = ProjectPath::resolve(&request.main)?;
    state
        .worktree_listing(main, request.skip_diffs, request.skip_all)
        .await
        .map(Json)
}

pub async fn validate_path(Json(request): Json<ProjectPath>) -> Result<Json<Value>, ApiError> {
    let path = ProjectPath::resolve(&request.path)?;
    tokio::task::spawn_blocking(move || {
        Json(serde_json::json!({"is_directory": path.is_dir(), "path": path}))
    })
    .await
    .map_err(ApiError::bad_request)
}
