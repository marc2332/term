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
        forced: bool,
    },
    RefreshAllWorktrees,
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
        let control = backend.connection.control().await;

        let result = async {
            let open_terminal = matches!(action, AppAction::OpenProject { .. });
            match action {
                AppAction::OpenProject { path } | AppAction::AddProject { path } => {
                    let info = backend.connection.detect_project(&path).await?;
                    let root = info.root.clone();
                    let response = control
                        .send_workspace_command(WorkspaceCommand::OpenProject { root })
                        .await?;
                    Self::apply_workspace_response(radio, &backend, response).await?;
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
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::CloseProject { project_id } => {
                    let root = radio
                        .read()
                        .project_root(Some(project_id))
                        .ok_or("Project is no longer open")?;
                    let response = control
                        .send_workspace_command(WorkspaceCommand::CloseProject { root })
                        .await?;
                    Self::apply_workspace_response(radio, &backend, response).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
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
                    let response = control
                        .send_workspace_command(WorkspaceCommand::MoveProject { root, before })
                        .await?;
                    Self::apply_workspace_response(radio, &backend, response).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::OpenTab => {
                    Self::create_context_tab(client.station);
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::OpenPlainTab { project } => {
                    Self::create_plain_tab(client.station, project);
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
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
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::ToggleWorktreeFiltering { project } => {
                    radio.write().toggle_filtering(project);
                    Self::refresh_branches(client.station, project);
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::RefreshWorktrees { project, forced } => {
                    Self::load_worktrees(client.station, project, forced).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::RefreshAllWorktrees => {
                    let projects: Vec<_> = radio
                        .read()
                        .projects
                        .iter()
                        .map(|project| project.id)
                        .collect();
                    for project in projects {
                        if let Err(error) =
                            Self::load_worktrees(client.station, project, false).await
                        {
                            radio.write_silently().notice = Some(error);
                        }
                    }
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::RegisterTab { project, tab } => {
                    let response = control
                        .send_workspace_command(WorkspaceCommand::OpenTab { project, tab })
                        .await?;
                    Self::apply_workspace_response(radio, &backend, response).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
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
                    let response = control
                        .send_workspace_command(WorkspaceCommand::CloseTab { tab_id })
                        .await?;
                    Self::apply_workspace_response(radio, &backend, response).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::RenameTab { tab_id, name } => {
                    let title = (!name.is_empty()).then_some(name);
                    let response = control
                        .send_workspace_command(WorkspaceCommand::RenameTab { tab_id, title })
                        .await?;
                    Self::apply_workspace_response(radio, &backend, response).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::MoveTab { from, to } => {
                    let commands = radio.read().move_tab_commands(from, to);
                    for command in commands {
                        let response = control.send_workspace_command(command).await?;
                        Self::apply_workspace_response(radio, &backend, response).await?;
                    }
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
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
                    let response = control.send_workspace_command(command).await?;
                    Self::apply_workspace_response(radio, &backend, response).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::SetTabGroup { tab_id, group } => {
                    let response = control
                        .send_workspace_command(WorkspaceCommand::SetTabGroup { tab_id, group })
                        .await?;
                    Self::apply_workspace_response(radio, &backend, response).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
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
                    let response = control.send_workspace_command(command).await?;
                    Self::apply_workspace_response(radio, &backend, response).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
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
                    let response = control.send_workspace_command(command).await?;
                    Self::apply_workspace_response(radio, &backend, response).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::AppendTabToGroup {
                    tab_id,
                    project,
                    name,
                } => {
                    let commands = radio
                        .read()
                        .append_tab_to_group_commands(tab_id, project, &name);
                    for command in commands {
                        let response = control.send_workspace_command(command).await?;
                        Self::apply_workspace_response(radio, &backend, response).await?;
                    }
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::MoveTabGroup {
                    project,
                    name,
                    target,
                } => {
                    let commands = radio.read().move_tab_group_commands(project, &name, target);
                    for command in commands {
                        let response = control.send_workspace_command(command).await?;
                        Self::apply_workspace_response(radio, &backend, response).await?;
                    }
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::SplitPanel(axis) => {
                    Self::split_active_panel(client.station, axis);
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::RegisterSplit {
                    terminal_id,
                    tab_id,
                    target,
                    session_id,
                    cwd,
                    vertical,
                } => {
                    let response = control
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
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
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
                    let response = control.send_workspace_command(command).await?;
                    Self::apply_workspace_response(radio, &backend, response).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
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
                    let response = control.send_workspace_command(command).await?;
                    Self::apply_workspace_response(radio, &backend, response).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::ArchiveWorktrees { project, criteria } => {
                    let paths = radio
                        .read()
                        .archivable_worktrees(project, criteria)
                        .into_iter()
                        .map(|(_, path)| path)
                        .collect();
                    Self::remove_worktrees(radio, project, paths, false).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::RemoveWorktrees {
                    project,
                    paths,
                    force,
                } => {
                    Self::remove_worktrees(radio, project, paths, force).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::CreateWorktree { project, branch } => {
                    Self::create_worktree(radio, project, &branch).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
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
                    for command in commands {
                        let response = control.send_workspace_command(command).await?;
                        Self::apply_workspace_response(radio, &backend, response).await?;
                    }
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::CreateWorktreeGroup { project, name } => {
                    radio.write_silently().create_worktree_group(project, &name);
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::AddWorktreeToGroup {
                    project,
                    group,
                    name,
                } => {
                    radio
                        .write_silently()
                        .add_worktree_to_group(project, &group, &name);
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::RemoveWorktreeFromGroup { project, name } => {
                    radio
                        .write_silently()
                        .remove_worktree_from_group(project, &name);
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::RenameWorktreeGroup {
                    project,
                    name,
                    new_name,
                } => {
                    radio
                        .write_silently()
                        .rename_worktree_group(project, &name, new_name);
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::DissolveWorktreeGroup { project, name } => {
                    radio
                        .write_silently()
                        .dissolve_worktree_group(project, &name);
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::MoveWorktreeGroupBefore {
                    project,
                    name,
                    target,
                } => {
                    radio
                        .write_silently()
                        .move_worktree_group_before(project, &name, &target);
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
                AppAction::WorkspaceUpdated(response) => {
                    Self::apply_workspace_response(radio, &backend, response).await?;
                    Ok(ChannelSelection::Select(AppChannel::Tabs))
                }
            }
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
