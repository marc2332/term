use crate::api::{ApiError, MAX_TERMINALS, ServerState};
use axum::{Json, extract::State, response::Html};
use marcterm_protocol::API_PROTOCOL_VERSION;

pub(super) fn public_routes() -> axum::Router<ServerState> {
    axum::Router::new()
        .route("/info", axum::routing::get(status_page))
        .route("/api/identity", axum::routing::get(identity))
        .route(
            "/health",
            axum::routing::get(|| async { Json(serde_json::json!({"status": "ok"})) }),
        )
}

async fn status_page(State(state): State<ServerState>) -> Result<Html<String>, ApiError> {
    let connected_clients = state.auth.connected_clients().await;
    let running_ptys = state
        .all_terminals()
        .await
        .iter()
        .filter(|session| session.is_running())
        .count();
    Ok(Html(format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>marcterm</title><style>body {{ background: #222; color: #eee; font-family: Inter, Roboto, sans-serif; padding: 24px; }}</style><h1>marcterm</h1><p>Connected clients: {connected_clients}</p><p>Total PTYs: {running_ptys}</p></html>"
    )))
}

pub(super) fn protected_routes() -> axum::Router<ServerState> {
    axum::Router::new().route("/api/info", axum::routing::get(info))
}

pub(super) async fn identity(State(state): State<ServerState>) -> Json<serde_json::Value> {
    Json(
        serde_json::json!({"server_id": *state.server_id, "protocol_version": API_PROTOCOL_VERSION}),
    )
}

pub(super) async fn info(State(state): State<ServerState>) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "name": "marcterm", "server_id": *state.server_id, "version": env!("CARGO_PKG_VERSION"), "protocol_version": API_PROTOCOL_VERSION,
        "operating_system": std::env::consts::OS,
        "capabilities": ["pty", "resume", "single_controller", "observers", "take_control", "workspace_sync", "directories"],
        "max_sessions": MAX_TERMINALS, "history_bytes_per_session": 1048576
    }))
}
