use std::path::PathBuf;

use axum::http::StatusCode;
use marcterm_protocol::TabId;
use serde::{Deserialize, Serialize};

use crate::agents::AgentStore;
use crate::api::{ApiError, MAX_TERMINALS, ServerState};
use crate::workspace::{PanelDestination, PanelOperation, SharedLayout};

struct TabPanels {
    tab_id: TabId,
    ids: Vec<String>,
    can_split: bool,
}

#[derive(Serialize)]
struct PanelDescription {
    panel_id: String,
    caller: bool,
    running: bool,
    program: Option<String>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum PanelReply {
    List {
        panels: Vec<PanelDescription>,
        can_split: bool,
    },
    Split {
        panel_id: String,
    },
    Focus {
        focus_requested: bool,
    },
    Close {
        closed: bool,
    },
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum PanelAction {
    List {},
    Split {
        command: Vec<String>,
        direction: Direction,
        cwd: PathBuf,
        target_panel_id: Option<String>,
    },
    Focus {
        panel_id: String,
    },
    Close {
        panel_id: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Direction {
    Right,
    Below,
}

impl PanelAction {
    pub(crate) async fn execute(
        self,
        state: ServerState,
        source: String,
    ) -> Result<String, ApiError> {
        let admission = state
            .session_creation_requests
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                ApiError(
                    StatusCode::TOO_MANY_REQUESTS,
                    "Session operation queue is full".into(),
                )
            })?;
        // Finish publication or cleanup even if the calling panel disappears.
        tokio::spawn(async move {
            let _admission = admission;
            state.ensure_running()?;
            let result = match self {
                Self::List {} => state.list_tab_panels(source).await?,
                Self::Split {
                    command,
                    direction,
                    cwd,
                    target_panel_id,
                } => {
                    state
                        .split_agent_panel(source, command, direction, cwd, target_panel_id)
                        .await?
                }
                Self::Focus { panel_id } => {
                    SharedLayout::target_panel(&state, &source, panel_id, PanelOperation::Focus)
                        .await?;
                    PanelReply::Focus {
                        focus_requested: true,
                    }
                }
                Self::Close { panel_id } => {
                    SharedLayout::target_panel(&state, &source, panel_id, PanelOperation::Close)
                        .await?;
                    PanelReply::Close { closed: true }
                }
            };

            let mut reply = serde_json::to_string(&result).map_err(ApiError::internal)?;
            reply.push('\n');
            Ok(reply)
        })
        .await
        .map_err(ApiError::internal)?
    }
}

impl ServerState {
    async fn source_tab(&self, source: &str) -> Result<TabPanels, ApiError> {
        if !self.find_session(source).await?.is_running() {
            return Err(ApiError::bad_request("Source terminal has exited"));
        }

        let workspace = self.layout.lock().await.workspace()?;
        let (_, tab) = workspace
            .terminal_location(source)
            .ok_or_else(|| ApiError::bad_request("Source panel is no longer open"))?;
        let mut ids = Vec::new();
        tab.layout.session_ids(&mut ids);
        Ok(TabPanels {
            tab_id: tab.id,
            ids,
            can_split: !tab.is_standalone_agent(),
        })
    }

    async fn list_tab_panels(&self, source: String) -> Result<PanelReply, ApiError> {
        let tab = self.source_tab(&source).await?;
        let panels = {
            let sessions = self.sessions.lock().await;
            tab.ids
                .into_iter()
                .filter_map(|id| sessions.get(&id).cloned())
                .collect::<Vec<_>>()
        };

        tokio::task::spawn_blocking(move || {
            let panels = panels
                .into_iter()
                .map(|session| PanelDescription {
                    panel_id: session.id.clone(),
                    caller: session.id == source,
                    running: session.is_running(),
                    program: session
                        .foreground_process()
                        .ok()
                        .flatten()
                        .map(|process| process.name.chars().take(80).collect()),
                })
                .collect();
            PanelReply::List {
                panels,
                can_split: tab.can_split,
            }
        })
        .await
        .map_err(ApiError::internal)
    }

    async fn split_agent_panel(
        &self,
        source: String,
        command: Vec<String>,
        direction: Direction,
        cwd: PathBuf,
        target_panel_id: Option<String>,
    ) -> Result<PanelReply, ApiError> {
        let _creation = self.session_creation.lock().await;
        self.ensure_running()?;
        let tab = self.source_tab(&source).await?;
        if !tab.can_split {
            return Err(ApiError::bad_request(
                "Standalone bots cannot be split. Move to a worktree first",
            ));
        }
        let target = target_panel_id.unwrap_or_else(|| source.clone());
        if !tab.ids.contains(&target) {
            return Err(ApiError::bad_request("Panel is not in this tab"));
        }

        if self.all_terminals().await.len() >= MAX_TERMINALS {
            return Err(ApiError::bad_request("Terminal limit reached"));
        }
        if !cwd.is_absolute()
            || command
                .first()
                .is_none_or(|program| program.trim().is_empty())
        {
            return Err(ApiError::bad_request(
                "Provide an executable and an absolute working directory",
            ));
        }

        let (command, cwd) = tokio::task::spawn_blocking(move || {
            let mut command = command;
            let program = &mut command[0];
            if program.contains('/') {
                *program = cwd
                    .join(&*program)
                    .into_os_string()
                    .into_string()
                    .map_err(|_| ApiError::bad_request("Invalid executable path"))?;
            }
            *program = AgentStore::executable(program)?;
            Ok::<_, ApiError>((command, cwd))
        })
        .await
        .map_err(ApiError::internal)??;
        let destination = PanelDestination::Split {
            tab_id: tab.tab_id,
            source,
            target,
            vertical: matches!(direction, Direction::Below),
        };
        let (_, panel_id) = self
            .start_panel_terminal(destination, &cwd, command)
            .await?;
        Ok(PanelReply::Split { panel_id })
    }
}
