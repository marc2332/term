use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use freya::prelude::*;
use freya::radio::{Radio, RadioAntenna};
use freya::terminal::TerminalId;
use marcterm_client::WorkspaceResponse;
use marcterm_projects::ProjectInfo;
use marcterm_protocol::{WorkspaceCommand, WorkspaceLayout};

use crate::state::{
    AppAction, AppChannel, AppRadio, AppState, AppStation, ProjectId, TabId, TabRegistration,
};
use crate::workspace::WorkspaceBackend;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct WorkspaceVersion {
    connection: u64,
    revision: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct WorkspaceClient {
    pub station: AppStation,
    pub radio: Radio<AppState, AppChannel>,
    version: Option<WorkspaceVersion>,
}

#[derive(Clone)]
pub(crate) struct PendingSplit {
    pub tab_id: TabId,
    pub target: String,
    pub vertical: bool,
}

impl WorkspaceClient {
    /// Rejects responses older than the workspace state already displayed.
    fn accepts(&self, version: WorkspaceVersion) -> bool {
        self.version.is_none_or(|current| version >= current)
    }

    /// Connects incoming workspace messages to the window-scoped application reducer.
    pub(crate) fn start(station: AppStation, backend: Rc<WorkspaceBackend>) {
        if backend.control_task.borrow().is_some() {
            return;
        }

        let radio = Radio::new(State::create_global(RadioAntenna::new(
            AppChannel::Tabs,
            station,
        )));
        let mut workspace = backend.workspace;
        workspace.set(Some(Self {
            station,
            radio,
            version: None,
        }));

        let worker_backend = backend.clone();
        let task = spawn_in_window(async move {
            let control = worker_backend.connection.control().await;
            station.peek().sync_worktree_interests();
            let mut messages = control.subscribe();
            let mut previous = None;
            let mut worktree_epoch = None;
            let mut worktree_revisions = HashMap::new();

            loop {
                let state = messages.borrow_and_update().clone();
                if let Some(document) = state.layout.filter(|_| state.connected) {
                    let version = WorkspaceVersion {
                        connection: state.epoch,
                        revision: document.revision,
                    };
                    if previous != Some(version) {
                        previous = Some(version);
                        worker_backend.dispatch(AppAction::WorkspaceUpdated(WorkspaceResponse {
                            epoch: state.epoch,
                            document,
                        }));
                    }
                }

                if state.connected {
                    if worktree_epoch != Some(state.epoch) {
                        worktree_epoch = Some(state.epoch);
                        worktree_revisions.clear();
                    }
                    let projects = station
                        .peek()
                        .projects
                        .iter()
                        .filter(|project| {
                            state
                                .worktree_revisions
                                .get(&project.main)
                                .is_some_and(|revision| {
                                    worktree_revisions.get(&project.main) != Some(revision)
                                })
                        })
                        .map(|project| project.id)
                        .collect::<Vec<_>>();
                    worktree_revisions = state.worktree_revisions;
                    for project in projects {
                        AppState::refresh_worktrees(station, project);
                    }
                }

                if messages.changed().await.is_err() {
                    break;
                }
            }
        });
        *backend.control_task.borrow_mut() = Some(task);
    }
}

impl AppState {
    pub(crate) fn sync_worktree_interests(&self) {
        if let Some(backend) = &self.backend {
            backend.connection.watch_worktrees(
                self.projects
                    .iter()
                    .map(|project| project.main.clone())
                    .collect(),
            );
        }
    }

    pub(crate) async fn execute_workspace_commands(
        radio: &mut AppRadio,
        backend: &WorkspaceBackend,
        commands: impl IntoIterator<Item = WorkspaceCommand>,
    ) -> Result<(), String> {
        let control = backend.connection.control().await;
        for command in commands {
            let response = control.send_workspace_command(command).await?;
            Self::apply_workspace_response(radio, backend, response).await?;
        }
        Ok(())
    }

    /// Loads missing project metadata and applies a confirmed server workspace response.
    pub(crate) async fn apply_workspace_response(
        radio: &mut Radio<Self, AppChannel>,
        backend: &WorkspaceBackend,
        response: WorkspaceResponse,
    ) -> Result<(), String> {
        let version = WorkspaceVersion {
            connection: response.epoch,
            revision: response.document.revision,
        };
        let Some(client) = *backend.workspace.peek() else {
            return Ok(());
        };
        if !client.accepts(version) {
            return Ok(());
        }

        let saved = match response.document.snapshot {
            Some(snapshot) => serde_json::from_value::<WorkspaceLayout>(snapshot)
                .map_err(|error| error.to_string())?,
            None => WorkspaceLayout::default(),
        };
        let mut projects: Vec<ProjectInfo> = Vec::new();
        for project in &saved.projects {
            let already_open = radio
                .read()
                .projects
                .iter()
                .any(|existing| existing.root == project.root);
            let already_loaded = projects
                .iter()
                .any(|existing| existing.root == project.root);
            if !already_open && !already_loaded {
                projects.push(backend.connection.detect_project(&project.root).await?);
            }
        }

        let Some(current) = *backend.workspace.peek() else {
            return Ok(());
        };
        if !current.accepts(version) {
            return Ok(());
        }

        Self::apply_shared_layout(radio, client.station, &saved, projects)?;

        // Only follow new focus requests in the visible tab, never on reconnect.
        if let Some(focus) = response.document.panel_focus
            && current.version.is_some_and(|previous| {
                previous.connection == version.connection && previous.revision < focus.revision
            })
            && let Some(tab) = radio.write_silently().active_tab_mut()
        {
            let mut target = None;
            tab.panels.visit_leaves(&mut |_, panel, handle| {
                if backend.session_id(handle.id()).as_deref() == Some(focus.session_id.as_str()) {
                    target = Some(panel);
                }
            });
            if let Some(panel) = target {
                tab.activate_panel(panel);
            }
        }

        let mut workspace = backend.workspace;
        if let Some(client) = workspace.write().as_mut() {
            client.version = Some(version);
        }
        Ok(())
    }

    /// Builds RegisterTab or RegisterSplit after a terminal receives its server session ID.
    pub(crate) fn terminal_registration_action(
        &self,
        backend: &WorkspaceBackend,
        terminal_id: TerminalId,
    ) -> Result<Option<AppAction>, String> {
        let tab = self.tabs.iter().find(|tab| {
            tab.panels.leaves().iter().any(|panel| {
                tab.panels
                    .handle(*panel)
                    .is_some_and(|handle| handle.id() == terminal_id)
            })
        });
        let Some(tab) = tab else {
            return Ok(None);
        };
        let session_id = backend
            .session_id(terminal_id)
            .ok_or("Terminal session is unavailable")?;
        let split = backend.pending_splits.peek().get(&terminal_id).cloned();

        if let Some(split) = split {
            return Ok(Some(AppAction::RegisterSplit {
                terminal_id,
                tab_id: split.tab_id,
                target: split.target,
                session_id,
                cwd: backend.cwd(terminal_id),
                vertical: split.vertical,
            }));
        }

        if tab.registration == TabRegistration::Registered {
            return Ok(None);
        }
        let Some(saved_tab) = tab.workspace_tab(backend) else {
            return Ok(None);
        };
        Ok(Some(AppAction::RegisterTab {
            project: self.project_root(tab.project),
            tab: saved_tab,
        }))
    }

    /// Builds the ordered commands for moving a tab and matching its destination group.
    pub(crate) fn move_tab_commands(&self, from: TabId, to: TabId) -> Vec<WorkspaceCommand> {
        if from == to {
            return Vec::new();
        }
        let Some(from_index) = self.tabs.iter().position(|tab| tab.id == from) else {
            return Vec::new();
        };
        let Some(to_index) = self.tabs.iter().position(|tab| tab.id == to) else {
            return Vec::new();
        };
        let source = &self.tabs[from_index];
        let target = &self.tabs[to_index];
        if source.project != target.project && source.worktree.is_some() {
            return Vec::new();
        }
        let before = if from_index < to_index {
            self.tabs
                .iter()
                .skip(to_index + 1)
                .find(|tab| tab.project == target.project)
                .map(|tab| tab.id)
        } else {
            Some(to)
        };
        let group = if source.worktree.is_none() {
            target.group.clone()
        } else {
            source.group.clone()
        };
        vec![
            WorkspaceCommand::MoveTab {
                tab_id: from,
                project: self.project_root(target.project),
                before,
            },
            WorkspaceCommand::SetTabGroup {
                tab_id: from,
                group,
            },
        ]
    }

    /// Builds the ordered commands for placing a tab after the group's last member.
    pub(crate) fn append_tab_to_group_commands(
        &self,
        tab_id: TabId,
        project: Option<ProjectId>,
        name: &str,
    ) -> Vec<WorkspaceCommand> {
        if self.tab(tab_id).is_none_or(|tab| tab.worktree.is_some()) {
            return Vec::new();
        }
        let after = self
            .tabs
            .iter()
            .rposition(|tab| tab.id != tab_id && tab.in_group(project, name));
        let before = after
            .and_then(|index| {
                self.tabs
                    .iter()
                    .skip(index + 1)
                    .find(|tab| tab.id != tab_id && tab.project == project)
            })
            .map(|tab| tab.id);

        vec![
            WorkspaceCommand::MoveTab {
                tab_id,
                project: self.project_root(project),
                before,
            },
            WorkspaceCommand::SetTabGroup {
                tab_id,
                group: Some(name.to_owned()),
            },
        ]
    }

    /// Builds one move command per group member while preserving their current order.
    pub(crate) fn move_tab_group_commands(
        &self,
        project: Option<ProjectId>,
        name: &str,
        target: TabId,
    ) -> Vec<WorkspaceCommand> {
        let Some(target_tab) = self.tab(target) else {
            return Vec::new();
        };
        if target_tab.in_group(project, name)
            || target_tab.project != project
                && self
                    .tabs
                    .iter()
                    .any(|tab| tab.in_group(target_tab.project, name))
        {
            return Vec::new();
        }
        self.tabs
            .iter()
            .filter(|tab| tab.in_group(project, name))
            .map(|tab| WorkspaceCommand::MoveTab {
                tab_id: tab.id,
                project: self.project_root(target_tab.project),
                before: Some(target),
            })
            .collect()
    }

    /// Builds close commands for every initialized tab belonging to a worktree.
    pub(crate) fn close_worktree_commands(&self, path: &Path) -> Vec<WorkspaceCommand> {
        self.tabs
            .iter()
            .filter(|tab| tab.worktree.as_deref() == Some(path))
            .map(|tab| WorkspaceCommand::CloseTab { tab_id: tab.id })
            .collect()
    }

    /// Resolves a project selection to its server path, leaving loose tabs unscoped.
    pub(crate) fn project_root(&self, project: Option<ProjectId>) -> Option<PathBuf> {
        project
            .and_then(|id| self.project(id))
            .map(|project| project.root.clone())
    }
}
