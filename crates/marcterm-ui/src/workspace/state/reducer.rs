use std::path::PathBuf;
use std::time::Duration;

use freya::prelude::AccessibilityId;
use freya::radio::{ChannelSelection, DataAsyncReducer, Radio};
use freya::terminal::TerminalId;
use marcterm_client::WorkspaceResponse;
use marcterm_protocol::{WorkspaceCommand, WorkspaceTab};

use crate::state::{
    AppChannel, AppRadio, AppState, ArchiveWorktrees, Axis, ProjectId, TabId, TabRegistration,
};
use crate::workspace::persistence::RecentProject;

pub enum AppAction {
    AddProject {
        path: PathBuf,
    },
    OpenProject {
        path: PathBuf,
    },
    CloseProject {
        project_id: ProjectId,
    },
    MoveProject {
        from: ProjectId,
        to: ProjectId,
    },
    OpenTab,
    OpenPlainTab {
        project: Option<ProjectId>,
    },
    OpenWorktree {
        project: ProjectId,
        path: PathBuf,
    },
    RefreshWorktrees {
        project: ProjectId,
    },
    ToggleWorktreeFiltering {
        project: ProjectId,
    },
    RegisterTab {
        project: Option<PathBuf>,
        tab: WorkspaceTab,
    },
    CloseTab {
        tab_id: TabId,
    },
    RenameTab {
        tab_id: TabId,
        name: String,
    },
    MoveTab {
        from: TabId,
        to: TabId,
    },
    ReparentTab {
        tab_id: TabId,
        project: Option<ProjectId>,
    },
    SetTabGroup {
        tab_id: TabId,
        group: Option<String>,
    },
    CreateTabGroup {
        tab_id: TabId,
    },
    RenameTabGroup {
        project: Option<ProjectId>,
        name: String,
        new_name: Option<String>,
    },
    AppendTabToGroup {
        tab_id: TabId,
        project: Option<ProjectId>,
        name: String,
    },
    MoveTabGroup {
        project: Option<ProjectId>,
        name: String,
        target: TabId,
    },
    SplitPanel(Axis),
    RegisterSplit {
        terminal_id: TerminalId,
        tab_id: TabId,
        target: String,
        session_id: String,
        cwd: Option<PathBuf>,
        vertical: bool,
    },
    ClosePanel {
        tab_id: TabId,
        panel: AccessibilityId,
    },
    SwapPanels {
        tab_id: TabId,
        first: AccessibilityId,
        second: AccessibilityId,
    },
    ArchiveWorktrees {
        project: ProjectId,
        criteria: ArchiveWorktrees,
    },
    RemoveWorktrees {
        project: ProjectId,
        paths: Vec<PathBuf>,
        force: bool,
    },
    CreateWorktree {
        project: ProjectId,
        branch: String,
    },
    SleepOldWorktrees {
        project: ProjectId,
    },
    CreateWorktreeGroup {
        project: ProjectId,
        name: String,
    },
    AddWorktreeToGroup {
        project: ProjectId,
        group: String,
        name: String,
    },
    RemoveWorktreeFromGroup {
        project: ProjectId,
        name: String,
    },
    RenameWorktreeGroup {
        project: ProjectId,
        name: String,
        new_name: String,
    },
    DissolveWorktreeGroup {
        project: ProjectId,
        name: String,
    },
    MoveWorktreeGroupBefore {
        project: ProjectId,
        name: String,
        target: String,
    },
    WorkspaceUpdated(WorkspaceResponse),
}

impl AppAction {
    pub fn dispatch(self, radio: AppRadio) {
        if let Some(backend) = radio.read().backend.clone() {
            backend.dispatch(self);
        }
    }
}

impl DataAsyncReducer for AppState {
    type Channel = AppChannel;
    type Action = AppAction;

    async fn async_reduce(
        radio: &mut Radio<Self, AppChannel>,
        action: AppAction,
    ) -> ChannelSelection<AppChannel> {
        let backend = radio.read().backend.clone();
        let Some(backend) = backend else {
            return ChannelSelection::Silence;
        };
        let Some(client) = *backend.workspace.peek() else {
            return ChannelSelection::Silence;
        };

        let result = async {
            let open_terminal = matches!(action, AppAction::OpenProject { .. });
            match action {
                AppAction::OpenProject { path } | AppAction::AddProject { path } => {
                    let info = backend.connection.detect_project(&path).await?;
                    let command = WorkspaceCommand::OpenProject {
                        root: info.root.clone(),
                    };
                    Self::execute_workspace_commands(radio, &backend, [command]).await?;
                    RecentProject::touch(&info.root);
                    if !open_terminal {
                        return Ok(ChannelSelection::Select(AppChannel::Tabs));
                    }
                    radio.write_silently().close_modal();

                    let selected = {
                        let state = radio.read();
                        state
                            .projects
                            .iter()
                            .find(|project| project.root == info.root)
                            .map(|project| {
                                let tab = state
                                    .tabs
                                    .iter()
                                    .find(|tab| tab.project == Some(project.id))
                                    .map(|tab| tab.id);
                                (project.id, tab)
                            })
                    };
                    if let Some((project_id, tab)) = selected {
                        match tab {
                            Some(tab_id) => radio.write_silently().switch_to_tab(tab_id),
                            None => Self::create_tab(
                                client.station,
                                Some(project_id),
                                Some(info.main),
                                None,
                            ),
                        }
                    }
                }
                AppAction::CloseProject { project_id } => {
                    let root = radio
                        .read()
                        .project_root(Some(project_id))
                        .ok_or("Project is no longer open")?;
                    let command = WorkspaceCommand::CloseProject { root };
                    Self::execute_workspace_commands(radio, &backend, [command]).await?;
                }
                AppAction::MoveProject { from, to } => {
                    let (root, before) = {
                        let state = radio.read();
                        (
                            state
                                .project_root(Some(from))
                                .ok_or("Project is no longer open")?,
                            state
                                .project_root(Some(to))
                                .ok_or("Target project is no longer open")?,
                        )
                    };
                    let command = WorkspaceCommand::MoveProject { root, before };
                    Self::execute_workspace_commands(radio, &backend, [command]).await?;
                }
                AppAction::OpenTab => {
                    Self::create_context_tab(client.station);
                }
                AppAction::OpenPlainTab { project } => {
                    Self::create_plain_tab(client.station, project);
                }
                AppAction::OpenWorktree { project, path } => {
                    let existing = radio
                        .read()
                        .tab_for_worktree(project, &path)
                        .map(|tab| tab.id);
                    match existing {
                        Some(tab_id) => radio.write_silently().switch_to_tab(tab_id),
                        None => Self::create_tab(client.station, Some(project), Some(path), None),
                    }
                }
                AppAction::ToggleWorktreeFiltering { project } => {
                    radio.write().toggle_filtering(project);
                    Self::refresh_branches(client.station, project);
                }
                AppAction::RefreshWorktrees { project } => {
                    Self::load_worktrees(client.station, project).await?;
                }
                AppAction::RegisterTab { project, tab } => {
                    let command = WorkspaceCommand::OpenTab { project, tab };
                    Self::execute_workspace_commands(radio, &backend, [command]).await?;
                }
                AppAction::CloseTab { tab_id } => {
                    let pending = radio
                        .read()
                        .tab(tab_id)
                        .is_some_and(|tab| tab.registration == TabRegistration::Pending);
                    if pending {
                        let terminals = {
                            let state = radio.read();
                            let mut terminals = Vec::new();
                            if let Some(tab) = state.tab(tab_id) {
                                tab.panels
                                    .visit_leaves(&mut |_, _, handle| terminals.push(handle.id()));
                            }
                            terminals
                        };
                        for terminal in terminals {
                            backend.terminate(terminal);
                        }
                        radio.write_silently().close_tab_by_id(tab_id);
                    }
                    let command = WorkspaceCommand::CloseTab { tab_id };
                    Self::execute_workspace_commands(radio, &backend, [command]).await?;
                }
                AppAction::RenameTab { tab_id, name } => {
                    let title = (!name.is_empty()).then_some(name);
                    let command = WorkspaceCommand::RenameTab { tab_id, title };
                    Self::execute_workspace_commands(radio, &backend, [command]).await?;
                }
                AppAction::MoveTab { from, to } => {
                    let commands = radio.read().move_tab_commands(from, to);
                    Self::execute_workspace_commands(radio, &backend, commands).await?;
                }
                AppAction::ReparentTab { tab_id, project } => {
                    let command = {
                        let state = radio.read();
                        let tab = state.tab(tab_id).ok_or("Tab is no longer open")?;
                        if tab.worktree.is_some() || tab.project == project {
                            return Ok(ChannelSelection::Silence);
                        }
                        WorkspaceCommand::MoveTab {
                            tab_id,
                            project: state.project_root(project),
                            before: None,
                        }
                    };
                    Self::execute_workspace_commands(radio, &backend, [command]).await?;
                }
                AppAction::SetTabGroup { tab_id, group } => {
                    let command = WorkspaceCommand::SetTabGroup { tab_id, group };
                    Self::execute_workspace_commands(radio, &backend, [command]).await?;
                }
                AppAction::CreateTabGroup { tab_id } => {
                    let command = {
                        let state = radio.read();
                        let tab = state.tab(tab_id).ok_or("Tab is no longer open")?;
                        let name = Self::unique_group_name(|name| {
                            state
                                .tabs
                                .iter()
                                .any(|other| other.in_group(tab.project, name))
                        });
                        WorkspaceCommand::SetTabGroup {
                            tab_id,
                            group: Some(name),
                        }
                    };
                    Self::execute_workspace_commands(radio, &backend, [command]).await?;
                }
                AppAction::RenameTabGroup {
                    project,
                    name,
                    new_name,
                } => {
                    let command = {
                        let state = radio.read();
                        if new_name.as_ref().is_some_and(|new_name| {
                            new_name.is_empty()
                                || state.tabs.iter().any(|tab| tab.in_group(project, new_name))
                        }) {
                            return Ok(ChannelSelection::Silence);
                        }
                        WorkspaceCommand::RenameTabGroup {
                            project: state.project_root(project),
                            name,
                            new_name,
                        }
                    };
                    Self::execute_workspace_commands(radio, &backend, [command]).await?;
                }
                AppAction::AppendTabToGroup {
                    tab_id,
                    project,
                    name,
                } => {
                    let commands = radio
                        .read()
                        .append_tab_to_group_commands(tab_id, project, &name);
                    Self::execute_workspace_commands(radio, &backend, commands).await?;
                }
                AppAction::MoveTabGroup {
                    project,
                    name,
                    target,
                } => {
                    let commands = radio.read().move_tab_group_commands(project, &name, target);
                    Self::execute_workspace_commands(radio, &backend, commands).await?;
                }
                AppAction::SplitPanel(axis) => {
                    Self::split_active_panel(client.station, axis);
                }
                AppAction::RegisterSplit {
                    terminal_id,
                    tab_id,
                    target,
                    session_id,
                    cwd,
                    vertical,
                } => {
                    let response = backend
                        .connection
                        .control()
                        .await
                        .send_workspace_command(WorkspaceCommand::SplitPanel {
                            tab_id,
                            target,
                            session_id,
                            cwd,
                            vertical,
                        })
                        .await;
                    let mut pending = backend.pending_splits;
                    pending.write().remove(&terminal_id);
                    Self::apply_workspace_response(radio, &backend, response?).await?;
                }
                AppAction::ClosePanel { tab_id, panel } => {
                    let command = {
                        let state = radio.read();
                        let tab = state.tab(tab_id).ok_or("Tab is no longer open")?;
                        if tab.panels.leaf_handle().is_some() {
                            return Ok(ChannelSelection::Silence);
                        }
                        let handle = tab.panels.handle(panel).ok_or("Panel is no longer open")?;
                        WorkspaceCommand::ClosePanel {
                            tab_id,
                            session_id: backend
                                .session_id(handle.id())
                                .ok_or("Panel is not ready")?,
                        }
                    };
                    Self::execute_workspace_commands(radio, &backend, [command]).await?;
                }
                AppAction::SwapPanels {
                    tab_id,
                    first,
                    second,
                } => {
                    let command = {
                        let state = radio.read();
                        let tab = state.tab(tab_id).ok_or("Tab is no longer open")?;
                        let first = tab
                            .panels
                            .handle(first)
                            .and_then(|handle| backend.session_id(handle.id()))
                            .ok_or("Panel is not ready")?;
                        let second = tab
                            .panels
                            .handle(second)
                            .and_then(|handle| backend.session_id(handle.id()))
                            .ok_or("Panel is not ready")?;
                        WorkspaceCommand::SwapPanels {
                            tab_id,
                            first,
                            second,
                        }
                    };
                    Self::execute_workspace_commands(radio, &backend, [command]).await?;
                }
                AppAction::ArchiveWorktrees { project, criteria } => {
                    let paths = radio
                        .read()
                        .archivable_worktrees(project, criteria)
                        .into_iter()
                        .map(|(_, path)| path)
                        .collect();
                    Self::remove_worktrees(radio, project, paths, false).await?;
                }
                AppAction::RemoveWorktrees {
                    project,
                    paths,
                    force,
                } => {
                    Self::remove_worktrees(radio, project, paths, force).await?;
                }
                AppAction::CreateWorktree { project, branch } => {
                    Self::create_worktree(radio, project, &branch).await?;
                }
                AppAction::SleepOldWorktrees { project } => {
                    let commands: Vec<_> = {
                        let state = radio.read();
                        state
                            .tabs
                            .iter()
                            .filter(|tab| {
                                tab.project == Some(project)
                                    && tab.worktree.is_some()
                                    && tab.last_output.elapsed() > Duration::from_secs(3600)
                            })
                            .map(|tab| WorkspaceCommand::CloseTab { tab_id: tab.id })
                            .collect()
                    };
                    Self::execute_workspace_commands(radio, &backend, commands).await?;
                }
                AppAction::CreateWorktreeGroup { project, name } => {
                    radio.write_silently().create_worktree_group(project, &name);
                }
                AppAction::AddWorktreeToGroup {
                    project,
                    group,
                    name,
                } => {
                    radio
                        .write_silently()
                        .add_worktree_to_group(project, &group, &name);
                }
                AppAction::RemoveWorktreeFromGroup { project, name } => {
                    radio
                        .write_silently()
                        .remove_worktree_from_group(project, &name);
                }
                AppAction::RenameWorktreeGroup {
                    project,
                    name,
                    new_name,
                } => {
                    radio
                        .write_silently()
                        .rename_worktree_group(project, &name, new_name);
                }
                AppAction::DissolveWorktreeGroup { project, name } => {
                    radio
                        .write_silently()
                        .dissolve_worktree_group(project, &name);
                }
                AppAction::MoveWorktreeGroupBefore {
                    project,
                    name,
                    target,
                } => {
                    radio
                        .write_silently()
                        .move_worktree_group_before(project, &name, &target);
                }
                AppAction::WorkspaceUpdated(response) => {
                    Self::apply_workspace_response(radio, &backend, response).await?;
                }
            }
            Ok(ChannelSelection::Select(AppChannel::Tabs))
        }
        .await;

        match result {
            Ok(channel) => channel,
            Err(error) => {
                radio.write_silently().notice = Some(error);
                ChannelSelection::Select(AppChannel::Tabs)
            }
        }
    }
}
