use freya::prelude::spawn_in_window;

use crate::state::{AppChannel, AppState, AppStation, ProjectId};

impl AppState {
    pub fn refresh_branches(mut station: AppStation, project_id: ProjectId) {
        if !station
            .peek()
            .project(project_id)
            .is_some_and(|project| project.filtering)
        {
            return;
        }

        spawn_in_window(async move {
            if let Err(error) = Self::load_branches(station, project_id).await {
                station.write_channel(AppChannel::Tabs).notice = Some(error);
            }
        });
    }

    async fn load_branches(mut station: AppStation, project_id: ProjectId) -> Result<(), String> {
        let (main, generation) = {
            let mut state = station.write_channel(AppChannel::Tabs);
            let Some(project) = state
                .project_mut(project_id)
                .filter(|project| project.filtering)
            else {
                return Ok(());
            };
            project.branch_generation = project.branch_generation.wrapping_add(1);
            (project.main.clone(), project.branch_generation)
        };

        let connection = station
            .peek()
            .backend
            .as_ref()
            .map(|backend| backend.connection.clone())
            .ok_or("A server connection is required")?;
        let result = connection.branches(&main).await;

        if !station
            .peek()
            .project(project_id)
            .is_some_and(|project| project.filtering && project.branch_generation == generation)
        {
            return Ok(());
        }

        let branches = result?;
        if station
            .peek()
            .project(project_id)
            .is_some_and(|project| project.branches == branches)
        {
            return Ok(());
        }

        let mut state = station.write_channel(AppChannel::Tabs);
        if let Some(project) = state.project_mut(project_id) {
            project.branches = branches;
        }

        Ok(())
    }

    pub fn refresh_worktrees(mut station: AppStation, project_id: ProjectId, forced: bool) {
        spawn_in_window(async move {
            if let Err(error) = Self::load_worktrees(station, project_id, forced).await {
                station.write_channel(AppChannel::Tabs).notice = Some(error);
            }
        });
    }

    pub(crate) async fn load_worktrees(
        mut station: AppStation,
        project_id: ProjectId,
        forced: bool,
    ) -> Result<(), String> {
        let (main, skip_all, generation) = {
            let mut state = station.write_channel(AppChannel::Tabs);
            let Some(project) = state.project_mut(project_id) else {
                return Ok(());
            };
            project.refresh_generation = project.refresh_generation.wrapping_add(1);
            (
                project.main.clone(),
                project.collapsed && !forced,
                project.refresh_generation,
            )
        };

        let connection = station
            .peek()
            .backend
            .as_ref()
            .map(|backend| backend.connection.clone())
            .ok_or("A server connection is required")?;
        Self::refresh_branches(station, project_id);
        let result = connection.worktrees(main, Vec::new(), skip_all).await;

        if !station
            .peek()
            .project(project_id)
            .is_some_and(|project| project.refresh_generation == generation)
        {
            return Ok(());
        }

        let worktrees = result?;
        let changed = station
            .peek()
            .project(project_id)
            .is_some_and(|project| project.worktrees != worktrees);
        if changed {
            let mut state = station.write_channel(AppChannel::Tabs);
            if let Some(project) = state.project_mut(project_id) {
                project.worktrees = worktrees;
            }
        }

        Ok(())
    }
}
