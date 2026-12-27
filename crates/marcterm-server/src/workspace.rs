use axum::extract::State;

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use marcterm_protocol::{
    AgentPanel, AgentTarget, LayoutDocument, MAX_CONTROL_MESSAGE, PanelFocus, TabId,
    WorkspaceCommand, WorkspaceLayout, WorkspacePanel,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::sync::MutexGuard;

use crate::api::{ApiError, ServerState};
use crate::storage::AtomicFile;

pub(crate) fn routes() -> axum::Router<ServerState> {
    use axum::{
        extract::DefaultBodyLimit,
        routing::{get, put},
    };

    axum::Router::new()
        .route("/api/workspace", get(load_files))
        .route("/api/workspace/layout", get(load_layout).put(save_layout))
        .route("/api/workspace/{file}", put(save_file))
        .layer(DefaultBodyLimit::max(1024 * 1024))
}

#[cfg(unix)]
pub(crate) enum PanelOperation {
    Focus,
    Close,
}

pub(crate) enum PanelDestination {
    Profile {
        target: AgentTarget,
        agent: AgentPanel,
    },
    #[cfg(unix)]
    Split {
        tab_id: TabId,
        source: String,
        target: String,
        vertical: bool,
    },
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct SharedLayout {
    #[serde(skip)]
    panel_focus: Option<PanelFocus>,
    revision: u64,
    snapshot: Option<Arc<Value>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    panel_keys: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    replacements: BTreeMap<String, String>,
}

#[derive(Deserialize)]
pub struct LayoutUpdate {
    revision: u64,
    snapshot: Value,
}

#[derive(Deserialize, Serialize)]
struct StoredLayout {
    version: u32,
    layout: SharedLayout,
}

pub async fn load_layout(State(state): State<ServerState>) -> Json<SharedLayout> {
    Json(state.layout.lock().await.clone())
}

pub async fn save_layout(
    State(state): State<ServerState>,
    Json(update): Json<LayoutUpdate>,
) -> Result<(StatusCode, Json<SharedLayout>), ApiError> {
    let (accepted, layout) = SharedLayout::update(&state, update.revision, update.snapshot).await?;
    Ok((
        if accepted {
            StatusCode::OK
        } else {
            StatusCode::CONFLICT
        },
        Json(layout),
    ))
}

impl SharedLayout {
    pub(crate) async fn load(state: &ServerState) -> Result<(), String> {
        let path = state.workspace_directory().join("layout.json");
        let layout = tokio::task::spawn_blocking(move || match std::fs::read(path) {
            Ok(bytes) => {
                if bytes.len() > 2 * 1024 * 1024 {
                    return Err("Stored workspace exceeds size limit".to_owned());
                }

                let stored: StoredLayout =
                    serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
                if stored.version != 1 {
                    return Err("Unsupported workspace document version".into());
                }
                stored.layout.workspace().map_err(|error| error.1)?;
                Ok(stored.layout)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.to_string()),
        })
        .await
        .map_err(|error| error.to_string())??;
        *state.layout.lock().await = layout.clone();
        state.layout_changes.send_replace(layout);
        Ok(())
    }

    pub(crate) fn document(&self) -> LayoutDocument {
        LayoutDocument {
            revision: self.revision,
            snapshot: self.snapshot.as_deref().cloned(),
            panel_focus: self.panel_focus.clone(),
        }
    }

    pub(crate) fn workspace(&self) -> Result<WorkspaceLayout, ApiError> {
        let workspace = self
            .snapshot
            .as_deref()
            .cloned()
            .map(serde_json::from_value::<WorkspaceLayout>)
            .transpose()
            .map_err(ApiError::bad_request)?
            .unwrap_or_default();
        workspace.validate().map_err(ApiError::bad_request)?;
        Ok(workspace)
    }

    pub(crate) fn current_session(&self, id: &str) -> String {
        self.replacements
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_owned())
    }

    pub(crate) fn panel_key(&self, id: &str) -> String {
        self.panel_keys
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_owned())
    }

    pub(crate) async fn commit(
        &mut self,
        state: &ServerState,
        mut candidate: Self,
    ) -> Result<Self, ApiError> {
        candidate.revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| ApiError::bad_request("Layout revision exhausted"))?;
        if candidate.panel_keys.len() > 4096 || candidate.replacements.len() > 4096 {
            return Err(ApiError::bad_request("Workspace association limit reached"));
        }

        let path = state.workspace_directory().join("layout.json");
        let contents = serde_json::to_string(&StoredLayout {
            version: 1,
            layout: candidate.clone(),
        })
        .map_err(ApiError::internal)?;
        tokio::task::spawn_blocking(move || AtomicFile::save(&path, &contents))
            .await
            .map_err(ApiError::internal)?
            .map_err(ApiError::internal)?;
        *self = candidate.clone();
        state.layout_changes.send_replace(candidate.clone());
        Ok(candidate)
    }

    pub(crate) async fn register_terminal(
        state: &ServerState,
        id: &str,
        previous: Option<&str>,
        require_previous: bool,
    ) -> Result<String, ApiError> {
        let mut layout = state.layout.lock().await;
        let mut candidate = layout.clone();
        if require_previous
            && !previous.is_some_and(|id| {
                candidate.workspace().is_ok_and(|workspace| {
                    workspace
                        .session_ids()
                        .iter()
                        .any(|session_id| session_id == id)
                })
            })
        {
            return Err(ApiError::bad_request(
                "Panel was removed during terminal creation",
            ));
        }
        let key = previous
            .map(|previous| candidate.panel_key(previous))
            .unwrap_or_else(|| id.to_owned());
        if key != id {
            candidate.panel_keys.insert(id.to_owned(), key.clone());
        }
        if let Some(previous) = previous {
            candidate.panel_keys.remove(previous);
            for replacement in candidate.replacements.values_mut() {
                if replacement == previous {
                    *replacement = id.to_owned();
                }
            }
            candidate
                .replacements
                .insert(previous.to_owned(), id.to_owned());
            if let Some(snapshot) = &candidate.snapshot {
                let mut snapshot = snapshot.as_ref().clone();
                Self::map_snapshot(&mut snapshot, &candidate.replacements);
                candidate.snapshot = Some(Arc::new(snapshot));
            }
        }
        layout.commit(state, candidate).await?;
        Ok(key)
    }

    pub(crate) fn terminals(&self) -> Result<Vec<(String, Option<std::path::PathBuf>)>, ApiError> {
        let workspace = self.workspace()?;
        let mut terminals = Vec::new();
        for tab in workspace
            .loose_tabs
            .iter()
            .chain(workspace.projects.iter().flat_map(|project| &project.tabs))
        {
            Self::collect_terminals(&tab.layout, &mut terminals);
        }
        Ok(terminals)
    }

    fn collect_terminals(
        panel: &WorkspacePanel,
        terminals: &mut Vec<(String, Option<std::path::PathBuf>)>,
    ) {
        match panel {
            WorkspacePanel::Leaf {
                session_id, cwd, ..
            } => terminals.push((session_id.clone(), cwd.clone())),
            WorkspacePanel::Horizontal(first, second) | WorkspacePanel::Vertical(first, second) => {
                Self::collect_terminals(first, terminals);
                Self::collect_terminals(second, terminals);
            }
        }
    }

    fn map_snapshot(value: &mut Value, replacements: &BTreeMap<String, String>) {
        match value {
            Value::Object(object) => {
                if let Some(Value::Object(leaf)) = object.get_mut("Leaf")
                    && let Some(Value::String(session_id)) = leaf.get_mut("session_id")
                    && let Some(replacement) = replacements.get(session_id)
                {
                    *session_id = replacement.clone();
                    if let Some(Value::Object(agent)) = leaf.get_mut("agent") {
                        agent.remove("activity");
                    }
                }
                for value in object.values_mut() {
                    Self::map_snapshot(value, replacements);
                }
            }
            Value::Array(values) => {
                for value in values {
                    Self::map_snapshot(value, replacements);
                }
            }
            _ => {}
        }
    }

    pub(crate) async fn publish_panel(
        state: &ServerState,
        destination: PanelDestination,
        cwd: PathBuf,
        session_id: &str,
    ) -> Result<LayoutDocument, ApiError> {
        let mut layout = state.layout.lock().await;
        state.ensure_running()?;
        let mut workspace = layout.workspace()?;
        let mut candidate = layout.clone();
        match destination {
            PanelDestination::Profile { target, agent } => {
                candidate
                    .panel_keys
                    .insert(session_id.to_owned(), agent.panel_id.to_string());
                workspace
                    .publish_agent(&target, agent, cwd, session_id.to_owned())
                    .map_err(ApiError::bad_request)?;
            }
            #[cfg(unix)]
            PanelDestination::Split {
                tab_id,
                source,
                target,
                vertical,
            } => {
                if workspace.terminal_location(&source).map(|(_, tab)| tab.id) != Some(tab_id) {
                    return Err(ApiError::bad_request(
                        "Source panel is no longer in this tab",
                    ));
                }
                if !state.find_session(&source).await?.is_running() {
                    return Err(ApiError::bad_request("Source terminal has exited"));
                }
                workspace
                    .apply(WorkspaceCommand::SplitPanel {
                        tab_id,
                        target,
                        session_id: session_id.to_owned(),
                        cwd: Some(cwd),
                        vertical,
                    })
                    .map_err(ApiError::bad_request)?;
                candidate.request_focus(session_id);
            }
        }
        workspace.validate().map_err(ApiError::bad_request)?;
        candidate.snapshot = Some(Self::encode_workspace(workspace)?);
        Ok(layout.commit(state, candidate).await?.document())
    }

    #[cfg(unix)]
    pub(crate) async fn update_agent(
        state: &ServerState,
        terminal: &str,
        update: impl FnOnce(&mut WorkspaceLayout) -> Result<bool, String>,
    ) -> Result<(), ApiError> {
        state.ensure_running()?;
        if !state.find_session(terminal).await?.is_running() {
            return Err(ApiError::bad_request("Bot terminal has exited"));
        }
        let mut layout = state.layout.lock().await;
        state.ensure_running()?;
        let mut workspace = layout.workspace()?;
        if update(&mut workspace).map_err(ApiError::bad_request)? {
            let mut candidate = layout.clone();
            candidate.snapshot = Some(Self::encode_workspace(workspace)?);
            layout.commit(state, candidate).await?;
        }
        Ok(())
    }

    pub(crate) async fn move_panel_to_worktree(
        state: &ServerState,
        terminal: &str,
        project: &PathBuf,
        worktree: PathBuf,
    ) -> Result<(), ApiError> {
        let mut layout = state.layout.lock().await;
        state.ensure_running()?;
        let mut workspace = layout.workspace()?;
        if workspace
            .terminal_location(terminal)
            .is_some_and(|(root, tab)| {
                root == Some(project) && tab.worktree.as_ref() == Some(&worktree)
            })
        {
            return Ok(());
        }
        workspace
            .move_panel_to_worktree(terminal, project, worktree)
            .map_err(ApiError::bad_request)?;
        workspace.validate().map_err(ApiError::bad_request)?;
        let mut candidate = layout.clone();
        candidate.snapshot = Some(Self::encode_workspace(workspace)?);
        layout.commit(state, candidate).await?;
        Ok(())
    }

    #[cfg(unix)]
    fn request_focus(&mut self, session_id: &str) {
        self.panel_focus = Some(PanelFocus {
            revision: self.revision.saturating_add(1),
            session_id: session_id.to_owned(),
        });
    }

    #[cfg(unix)]
    pub(crate) async fn target_panel(
        state: &ServerState,
        source: &str,
        target: String,
        operation: PanelOperation,
    ) -> Result<(), ApiError> {
        let mut layout = state.layout.lock().await;
        state.ensure_running()?;
        if !state.find_session(source).await?.is_running() {
            return Err(ApiError::bad_request("Source terminal has exited"));
        }
        let workspace = layout.workspace()?;
        let (_, tab) = workspace
            .terminal_location(source)
            .ok_or_else(|| ApiError::bad_request("Source panel is no longer open"))?;
        let tab_id = tab.id;
        if !workspace
            .terminal_location(&target)
            .is_some_and(|(_, tab)| tab.id == tab_id)
        {
            return Err(ApiError::bad_request("Panel is not in this tab"));
        }

        match operation {
            PanelOperation::Focus => {
                let mut candidate = layout.clone();
                candidate.request_focus(&target);
                layout.commit(state, candidate).await?;
            }
            PanelOperation::Close => {
                if source == target {
                    return Err(ApiError::bad_request("Cannot close the calling panel"));
                }
                let command = WorkspaceCommand::ClosePanel {
                    tab_id,
                    session_id: target,
                };
                Self::apply_command(state, layout, workspace, command).await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn command(
        state: &ServerState,
        command: WorkspaceCommand,
    ) -> Result<Self, ApiError> {
        let state = state.clone();
        tokio::spawn(async move { Self::command_inner(&state, command).await })
            .await
            .map_err(ApiError::internal)?
    }

    async fn command_inner(
        state: &ServerState,
        command: WorkspaceCommand,
    ) -> Result<Self, ApiError> {
        let layout = state.layout.lock().await;
        state.ensure_running()?;
        let workspace = layout.workspace()?;
        Self::apply_command(state, layout, workspace, command).await
    }

    async fn apply_command(
        state: &ServerState,
        layout: MutexGuard<'_, Self>,
        mut workspace: WorkspaceLayout,
        command: WorkspaceCommand,
    ) -> Result<Self, ApiError> {
        let previous = workspace.session_ids().into_iter().collect();
        workspace.apply(command).map_err(ApiError::bad_request)?;
        workspace.validate().map_err(ApiError::bad_request)?;
        let current = workspace.session_ids().into_iter().collect();
        Self::validate_added_sessions(
            state,
            &previous,
            &current,
            "Terminal session does not exist",
        )
        .await?;

        let snapshot = Self::encode_workspace(workspace)?;
        Self::commit_workspace_update(state, layout, snapshot, &previous, &current).await
    }

    async fn validate_added_sessions(
        state: &ServerState,
        previous: &HashSet<String>,
        current: &HashSet<String>,
        message: &str,
    ) -> Result<(), ApiError> {
        let sessions = state.sessions.lock().await;
        if current
            .difference(previous)
            .any(|id| !sessions.contains_key(id))
        {
            return Err(ApiError::bad_request(message));
        }
        Ok(())
    }

    async fn commit_workspace_update(
        state: &ServerState,
        mut layout: MutexGuard<'_, Self>,
        snapshot: Arc<Value>,
        previous: &HashSet<String>,
        current: &HashSet<String>,
    ) -> Result<Self, ApiError> {
        let mut candidate = layout.clone();
        candidate.snapshot = Some(snapshot);
        let removed: Vec<_> = previous
            .difference(current)
            .map(|id| (id, candidate.panel_key(id)))
            .collect();
        for (id, _) in &removed {
            candidate.prune(id);
        }
        let document = layout.commit(state, candidate).await?;
        drop(layout);

        for (id, key) in removed {
            state.close_panel_terminal(id, &key).await?;
        }
        Ok(document)
    }

    fn encode_workspace(workspace: WorkspaceLayout) -> Result<Arc<Value>, ApiError> {
        let snapshot = serde_json::to_value(workspace).map_err(ApiError::internal)?;
        Self::validate_size(&snapshot)?;
        Ok(Arc::new(snapshot))
    }

    fn validate_size(snapshot: &Value) -> Result<(), ApiError> {
        if serde_json::to_vec(snapshot)
            .map_err(ApiError::bad_request)?
            .len()
            > MAX_CONTROL_MESSAGE - 1024
        {
            return Err(ApiError::bad_request("Workspace layout exceeds size limit"));
        }
        Ok(())
    }

    fn prune(&mut self, id: &str) {
        self.panel_keys.remove(id);
        self.replacements
            .retain(|previous, current| previous != id && current != id);
    }

    pub(crate) async fn update(
        state: &ServerState,
        revision: u64,
        snapshot: Value,
    ) -> Result<(bool, Self), ApiError> {
        let state = state.clone();
        tokio::spawn(async move { Self::update_inner(&state, revision, snapshot).await })
            .await
            .map_err(ApiError::internal)?
    }

    async fn update_inner(
        state: &ServerState,
        revision: u64,
        mut snapshot: Value,
    ) -> Result<(bool, Self), ApiError> {
        if !snapshot.get("projects").is_some_and(Value::is_array)
            || !snapshot.get("loose_tabs").is_some_and(Value::is_array)
        {
            return Err(ApiError::bad_request("Invalid workspace layout"));
        }
        Self::validate_size(&snapshot)?;

        let layout = state.layout.lock().await;
        state.ensure_running()?;
        if layout.revision != revision {
            return Ok((false, layout.clone()));
        }
        Self::map_snapshot(&mut snapshot, &layout.replacements);
        let workspace: WorkspaceLayout =
            serde_json::from_value(snapshot.clone()).map_err(ApiError::bad_request)?;
        workspace.validate().map_err(ApiError::bad_request)?;
        let previous = layout.workspace()?.session_ids().into_iter().collect();
        let current = workspace.session_ids().into_iter().collect();
        Self::validate_added_sessions(
            state,
            &previous,
            &current,
            "Terminal does not belong to this session",
        )
        .await?;

        let document =
            Self::commit_workspace_update(state, layout, Arc::new(snapshot), &previous, &current)
                .await?;
        Ok((true, document))
    }
}

const FILES: [&str; 3] = ["projects.json", "project-prefs.json", "archived.json"];

pub async fn load_files(
    State(state): State<ServerState>,
) -> Result<Json<Map<String, Value>>, ApiError> {
    tokio::task::spawn_blocking(move || {
        let directory = state.workspace_directory();
        let mut documents = Map::new();
        for name in FILES {
            match std::fs::read(directory.join(name)) {
                Ok(bytes) => {
                    documents.insert(
                        name.to_owned(),
                        serde_json::from_slice(&bytes).map_err(ApiError::bad_request)?,
                    );
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(ApiError::bad_request(error)),
            }
        }
        Ok(Json(documents))
    })
    .await
    .map_err(ApiError::bad_request)?
}

pub async fn save_file(
    State(state): State<ServerState>,
    Path(name): Path<String>,
    Json(value): Json<Value>,
) -> Result<StatusCode, ApiError> {
    if !FILES.contains(&name.as_str()) || !value.is_array() {
        return Err(ApiError::bad_request("Invalid workspace document"));
    }
    tokio::spawn(async move {
        let _layout = state.layout.lock().await;
        state.ensure_running()?;
        let path = state.workspace_directory().join(name);
        tokio::task::spawn_blocking(move || {
            let contents = serde_json::to_string(&value).map_err(ApiError::bad_request)?;
            AtomicFile::save(&path, &contents).map_err(ApiError::bad_request)?;
            Ok(StatusCode::NO_CONTENT)
        })
        .await
        .map_err(ApiError::internal)?
    })
    .await
    .map_err(ApiError::internal)?
}
