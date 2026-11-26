use crate::api::{ApiError, ServerState};
use axum::{Json, extract::Query};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub(super) fn routes() -> axum::Router<ServerState> {
    axum::Router::new().route("/api/directories", axum::routing::get(directories))
}

#[derive(Deserialize)]
pub(super) struct DirectoryQuery {
    path: Option<PathBuf>,
    #[serde(default)]
    offset: usize,
}

#[derive(Serialize)]
struct DirectoryEntry {
    name: String,
    path: PathBuf,
}

pub(super) async fn directories(
    Query(query): Query<DirectoryQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    tokio::task::spawn_blocking(move || {
        let path = query
            .path
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")));
        let path = std::fs::canonicalize(path).map_err(ApiError::bad_request)?;
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(&path)
            .map_err(ApiError::bad_request)?
            .take(10000)
        {
            let entry = entry.map_err(ApiError::bad_request)?;
            if entry.path().is_dir() {
                entries.push(DirectoryEntry {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    path: entry.path(),
                });
            }
        }
        entries.sort_by(|first, second| first.name.cmp(&second.name));
        let has_more = entries.len() > query.offset.saturating_add(100);
        let entries: Vec<_> = entries.into_iter().skip(query.offset).take(100).collect();
        Ok(Json(
            serde_json::json!({"path": path, "entries": entries, "has_more": has_more}),
        ))
    })
    .await
    .map_err(ApiError::internal)?
}
