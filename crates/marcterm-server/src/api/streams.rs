use axum::extract::State;

use std::sync::Arc;

use axum::{
    extract::{Path, Query, ws::WebSocketUpgrade},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use marcterm_protocol::BINARY_PROTOCOL;
use serde::Deserialize;

use crate::api::{ApiError, ServerState, bearer};
use crate::control::OutputBinding;
use crate::terminal_stream::TerminalConnection;

pub(super) fn routes() -> axum::Router<ServerState> {
    axum::Router::new().route("/api/sessions/{id}/stream", axum::routing::get(stream))
}

#[derive(Deserialize)]
pub(super) struct StreamQuery {
    #[serde(default)]
    from: u64,
    #[serde(default)]
    observe: bool,
    attachment_id: Option<String>,
}

pub(super) async fn stream(
    State(state): State<ServerState>,
    Path(id): Path<String>,
    Query(query): Query<StreamQuery>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let permit = state
        .streams
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError(StatusCode::TOO_MANY_REQUESTS, "Stream limit reached".into()))?;
    let session = state.find_session(&id).await?;
    let subscription = session
        .subscribe(query.from)
        .map_err(|message| ApiError(StatusCode::CONFLICT, message))?;
    let token = Arc::from(bearer(&headers)?);
    let upgrade = upgrade.protocols([BINARY_PROTOCOL]);
    let binary = upgrade.selected_protocol().is_some();
    let binding = if let Some(id) = &query.attachment_id {
        Some(OutputBinding(
            state
                .attachments
                .bind(id, &session.id, &token)
                .ok_or_else(|| {
                    ApiError(
                        StatusCode::CONFLICT,
                        "Terminal attachment unavailable".into(),
                    )
                })?,
        ))
    } else {
        None
    };
    let connection =
        TerminalConnection::new(session, state.auth.clone(), token, query.observe, binary)
            .with_binding(binding);
    Ok(upgrade
        .max_message_size(65536)
        .max_frame_size(65536)
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            connection.run(socket, subscription, query.from).await;
        }))
}
