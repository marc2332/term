use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiError, ServerState, bearer};
use crate::plugins::CALLBACK_TIMEOUT;
use crate::workspaces::SessionState;

pub(crate) fn protected_routes() -> Router<ServerState> {
    Router::new()
        .route("/api/plugins", get(list))
        .route("/api/plugins/actions", get(actions))
        .route("/api/plugins/{plugin}/actions/{action}", post(invoke))
}

pub(crate) fn reporting_routes() -> Router<ServerState> {
    Router::new().route("/api/plugins/report", post(report))
}

async fn list(State(state): State<ServerState>) -> Result<Json<Value>, ApiError> {
    let Some(vm) = state.plugins.vm().map_err(ApiError::internal)? else {
        return Ok(Json(json!([])));
    };
    let plugins = tokio::time::timeout(CALLBACK_TIMEOUT, vm.plugins())
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)?;
    Ok(Json(
        serde_json::to_value(plugins).map_err(ApiError::internal)?,
    ))
}

async fn actions(State(state): State<ServerState>) -> Result<Json<Value>, ApiError> {
    let Some(vm) = state.plugins.vm().map_err(ApiError::internal)? else {
        return Ok(Json(json!([])));
    };
    let actions = tokio::time::timeout(CALLBACK_TIMEOUT, vm.actions())
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::bad_request)?;
    Ok(Json(
        serde_json::to_value(actions).map_err(ApiError::internal)?,
    ))
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Invocation {
    #[serde(default)]
    args: Value,
}

async fn invoke(
    state: SessionState,
    Path((plugin, action)): Path<(String, String)>,
    Json(invocation): Json<Invocation>,
) -> Result<Json<Value>, ApiError> {
    let vm = state
        .plugins
        .vm()
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::bad_request("Plugins are not enabled"))?;
    let result = tokio::time::timeout(
        CALLBACK_TIMEOUT,
        vm.invoke(
            plugin,
            action,
            json!({"workspace_session_id": state.info.id}),
            invocation.args,
        ),
    )
    .await
    .map_err(|_| ApiError::bad_request("Plugin action timed out"))?
    .map_err(ApiError::bad_request)?;
    Ok(Json(result))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    payload: Value,
}

async fn report(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(report): Json<Report>,
) -> Result<Json<Value>, ApiError> {
    if headers.contains_key("origin") {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Browser access is not enabled".into(),
        ));
    }
    let permit = state
        .plugins
        .reporting
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Plugin reporting is busy".into(),
            )
        })?;
    let token = bearer(&headers)?;
    let operation = tokio::spawn(async move {
        let _permit = permit;
        state.deliver_plugin_report(token, report.payload).await
    });
    let result = tokio::time::timeout(CALLBACK_TIMEOUT, operation)
        .await
        .map_err(|_| ApiError::bad_request("Plugin report timed out"))?
        .map_err(ApiError::internal)??;
    Ok(Json(result))
}

impl ServerState {
    async fn deliver_plugin_report(self, token: String, payload: Value) -> Result<Value, ApiError> {
        let _creation = self.session_creation.lock().await;
        let reporter = self
            .plugins
            .reporters
            .lock()
            .await
            .get(&token)
            .cloned()
            .ok_or_else(|| {
                ApiError(
                    StatusCode::UNAUTHORIZED,
                    "Invalid plugin reporting credential".into(),
                )
            })?;
        let state = self.session_state(&reporter.workspace_session_id).await?;
        let session = state.find_session(&reporter.session_id).await?;
        if !session.is_running() {
            return Err(ApiError(
                StatusCode::UNAUTHORIZED,
                "Reporting terminal has exited".into(),
            ));
        }
        let key = state.layout.lock().await.panel_key(&reporter.session_id);
        let vm = self
            .plugins
            .vm()
            .map_err(ApiError::internal)?
            .ok_or_else(|| ApiError::bad_request("Plugins are not enabled"))?;
        vm.message(
            reporter.plugin,
            json!({
                "session_id": reporter.session_id,
                "workspace_session_id": reporter.workspace_session_id,
                "panel_key": key,
            }),
            payload,
        )
        .await
        .map_err(ApiError::bad_request)
    }
}
