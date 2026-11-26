use crate::api::{ApiError, ServerState, bearer};
use crate::auth::LoginError;
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde::Deserialize;

pub(super) fn public_routes() -> axum::Router<ServerState> {
    axum::Router::new().route("/api/login", axum::routing::post(login))
}

pub(super) fn protected_routes() -> axum::Router<ServerState> {
    axum::Router::new().route("/api/logout", axum::routing::post(logout))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Login {
    api_key: Option<String>,
}

pub(super) async fn login(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(request): Json<Login>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if headers.contains_key("origin") {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Browser access is not enabled".into(),
        ));
    }
    let api_key = request
        .api_key
        .filter(|key| key.len() <= 16)
        .ok_or_else(|| ApiError::bad_request("Provide one API key"))?;
    let _permit = state.logins.clone().try_acquire_owned().map_err(|_| {
        ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            "Login busy, retry later".into(),
        )
    })?;
    let result = state.auth.login_api_key(&api_key).await;
    let token = result.map_err(|error| {
        let status = if matches!(error, LoginError::RateLimited | LoginError::ClientLimit) {
            StatusCode::TOO_MANY_REQUESTS
        } else {
            StatusCode::UNAUTHORIZED
        };
        let message = if status == StatusCode::TOO_MANY_REQUESTS {
            "Too many login attempts or authenticated clients"
        } else {
            "Invalid credentials or authentication unavailable"
        };
        ApiError(status, message.into())
    })?;
    Ok(Json(
        serde_json::json!({"token": token, "expires_in_seconds": 43200}),
    ))
}

pub(super) async fn logout(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let token = bearer(&headers)?;
    state.auth.logout(&token).await;
    Ok(StatusCode::NO_CONTENT)
}
