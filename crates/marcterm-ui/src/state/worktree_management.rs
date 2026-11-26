use std::path::PathBuf;

use marcterm_projects::{ArchiveOutcome, Worktree};

use crate::state::{AppRadio, AppState, Modal, ProjectId};

impl AppState {
    pub(crate) async fn remove_worktrees(
        radio: &mut AppRadio,
        project: ProjectId,
        paths: Vec<PathBuf>,
        force: bool,
    ) -> Result<(), String> {
        if paths.is_empty() {
            return Ok(());
        }

        let (main, backend) = {
            let state = radio.read();
            let main = state
                .project(project)
                .ok_or("Project is no longer open")?
                .main
                .clone();
            let backend = state.backend.clone().ok_or("Server disconnected")?;
            (main, backend)
        };

        if let ArchiveOutcome::NeedsConfirmation(dirty) = backend
            .connection
            .archive_worktrees(&main, &paths, force, true)
            .await?
        {
            radio.write().modal = Some(Modal::ConfirmArchive {
                project,
                paths,
                dirty,
            });
            return Ok(());
        }

        let control = backend.connection.control().await;
        for path in &paths {
            let commands = radio.read().close_worktree_commands(path);
            for command in commands {
                let response = control.send_workspace_command(command).await?;
                Self::apply_workspace_response(radio, &backend, response).await?;
            }
        }

        let result = backend
            .connection
            .archive_worktrees(&main, &paths, force, false)
            .await;
        let station = backend
            .workspace
            .peek()
            .as_ref()
            .ok_or("Workspace disconnected")?
            .station;
        match result {
            Ok(ArchiveOutcome::Completed(removed)) => {
                let mut state = radio.write();
                if let Some(project) = state.project_mut(project) {
                    project.refresh_generation = project.refresh_generation.wrapping_add(1);
                    project
                        .worktrees
                        .retain(|worktree| !removed.contains(&worktree.path));
                }
                state.close_modal();
            }
            Ok(ArchiveOutcome::NeedsConfirmation(dirty)) => {
                radio.write().modal = Some(Modal::ConfirmArchive {
                    project,
                    paths,
                    dirty,
                });
            }
            Err(error) => {
                Self::refresh_worktrees(station, project, true);
                return Err(error);
            }
        }

        Self::refresh_worktrees(station, project, true);
        Ok(())
    }

    pub(crate) async fn create_worktree(
        radio: &mut AppRadio,
        project: ProjectId,
        branch: &str,
    ) -> Result<(), String> {
        let (main, backend) = {
            let mut state = radio.write();
            let backend = state.backend.clone().ok_or("Server disconnected")?;
            let project = state
                .project_mut(project)
                .ok_or("Project is no longer open")?;
            if !project.pending_branches.insert(branch.to_string()) {
                return Ok(());
            }
            (project.main.clone(), backend)
        };

        let result = backend.connection.create_worktree(&main, branch).await;
        if let Some(project) = radio.write().project_mut(project) {
            project.pending_branches.remove(branch);
        }

        let path = result?;
        let station = backend
            .workspace
            .peek()
            .as_ref()
            .ok_or("Workspace disconnected")?
            .station;
        {
            let mut state = radio.write();
            if let Some(project) = state.project_mut(project) {
                project.branches.retain(|cached| cached.name != branch);
                project.branch_generation = project.branch_generation.wrapping_add(1);
                if !project
                    .worktrees
                    .iter()
                    .any(|worktree| worktree.path == path)
                {
                    project.refresh_generation = project.refresh_generation.wrapping_add(1);
                    project.worktrees.push(Worktree {
                        branch: Some(branch.to_string()),
                        ..Worktree::placeholder(path.clone())
                    });
                }
            }
        }

        Self::refresh_worktrees(station, project, true);
        let tab = radio
            .read()
            .tab_for_worktree(project, &path)
            .map(|tab| tab.id);
        if let Some(tab) = tab {
            radio.write().switch_to_tab(tab);
        } else {
            Self::create_tab(station, Some(project), Some(path), None);
        }

        Ok(())
    }
}
