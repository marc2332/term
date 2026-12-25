use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use marcterm_protocol::{
    AgentCatalog, AgentProfileDefinition, AgentProfileDraft, LaunchAgentRequest, LayoutDocument,
    TabId, UpdateAgentProfile,
};
use serde::Deserialize;

use crate::agents::AgentStore;
use crate::api::{ApiError, ServerState, bearer};
use crate::workspaces::SessionState;

pub(super) fn routes() -> Router<ServerState> {
    Router::new()
        .route("/api/sessions/agents", get(catalog).post(launch))
        .route("/api/agent-profiles", post(create))
        .route(
            "/api/agent-profiles/{id}",
            get(definition).put(update).delete(remove),
        )
}

async fn catalog(state: SessionState) -> Result<Json<AgentCatalog>, ApiError> {
    state.ensure_running()?;
    let profiles = AgentStore::load(state.auth.data_directory()).await?;
    Ok(Json(AgentCatalog {
        profiles: profiles
            .iter()
            .map(AgentProfileDefinition::summary)
            .collect(),
    }))
}

async fn launch(
    state: SessionState,
    headers: HeaderMap,
    Json(request): Json<LaunchAgentRequest>,
) -> Result<(StatusCode, Json<LayoutDocument>), ApiError> {
    let document = state.launch_agent(request, bearer(&headers)?).await?;
    Ok((StatusCode::CREATED, Json(document)))
}

async fn definition(
    State(state): State<ServerState>,
    Path(id): Path<TabId>,
) -> Result<Json<AgentProfileDefinition>, ApiError> {
    state.ensure_running()?;
    let mut profiles = AgentStore::load(state.auth.data_directory()).await?;
    let index = AgentStore::find(&profiles, id)?;
    Ok(Json(profiles.swap_remove(index)))
}

async fn create(
    State(state): State<ServerState>,
    Json(draft): Json<AgentProfileDraft>,
) -> Result<(StatusCode, Json<AgentProfileDefinition>), ApiError> {
    let draft = AgentStore::validate(draft)?;
    let profile = state
        .change_agent_profiles(move |profiles| {
            let profile = AgentProfileDefinition {
                id: TabId::new(),
                revision: 1,
                draft,
            };
            profiles.push(profile.clone());
            Ok(profile)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(profile)))
}

async fn update(
    State(state): State<ServerState>,
    Path(id): Path<TabId>,
    Json(request): Json<UpdateAgentProfile>,
) -> Result<Json<AgentProfileDefinition>, ApiError> {
    let draft = AgentStore::validate(request.draft)?;
    state
        .change_agent_profiles(move |profiles| {
            let index = AgentStore::find(profiles, id)?;
            let profile = &mut profiles[index];
            ServerState::check_agent_revision(profile.revision, request.revision)?;
            profile.revision = profile
                .revision
                .checked_add(1)
                .ok_or_else(|| ApiError::bad_request("Bot profile revision exhausted"))?;
            profile.draft = draft;
            Ok(Json(profile.clone()))
        })
        .await
}

#[derive(Deserialize)]
struct ProfileRevision {
    revision: u64,
}

async fn remove(
    State(state): State<ServerState>,
    Path(id): Path<TabId>,
    Query(request): Query<ProfileRevision>,
) -> Result<StatusCode, ApiError> {
    state
        .change_agent_profiles(move |profiles| {
            let index = AgentStore::find(profiles, id)?;
            ServerState::check_agent_revision(profiles[index].revision, request.revision)?;
            profiles.remove(index);
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}

impl ServerState {
    fn check_agent_revision(current: u64, supplied: u64) -> Result<(), ApiError> {
        if current == supplied {
            Ok(())
        } else {
            Err(ApiError(
                StatusCode::CONFLICT,
                "Bot profile changed. Reopen it before saving or removing".into(),
            ))
        }
    }

    async fn change_agent_profiles<T: Send + 'static>(
        &self,
        change: impl FnOnce(&mut Vec<AgentProfileDefinition>) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        let state = self.clone();
        tokio::spawn(async move {
            state.ensure_running()?;
            state
                .agents
                .change(state.auth.data_directory(), change)
                .await
        })
        .await
        .map_err(ApiError::internal)?
    }
}
