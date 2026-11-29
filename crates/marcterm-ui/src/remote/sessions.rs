use marcterm_client::Connection;

use crate::remote::ClientContext;
use crate::state::AppAction;
use crate::workspace::WorkspaceContext;

impl ClientContext {
    pub fn leave_session(mut self) {
        let (id, workspace) = {
            let mut model = self.0.write();
            let Some(id) = model.selected.clone() else {
                return;
            };
            let Some(device) = model.device_mut(&id) else {
                return;
            };
            device.generation += 1;
            (id, device.workspace.take())
        };
        if let Some(workspace) = workspace {
            workspace.disconnect();
        }
        self.refresh(id);
    }

    fn session_connection(self, device_id: &str) -> Result<Connection, String> {
        self.0
            .peek()
            .device(device_id)
            .and_then(|device| device.connection.clone())
            .ok_or_else(|| "Server disconnected".into())
    }

    pub async fn open_session(
        self,
        id: String,
        session_id: &str,
        is_current: impl Fn() -> bool,
    ) -> Result<(), String> {
        self.enter_session(id, Some(session_id), is_current).await
    }

    pub async fn new_session(
        self,
        id: String,
        is_current: impl Fn() -> bool,
    ) -> Result<(), String> {
        self.enter_session(id, None, is_current).await
    }

    async fn enter_session(
        mut self,
        id: String,
        session_id: Option<&str>,
        is_current: impl Fn() -> bool,
    ) -> Result<(), String> {
        let (connection, generation) = {
            let mut model = self.0.write();
            if model.selected.as_ref() != Some(&id) || !is_current() {
                return Ok(());
            }
            let device = model.device_mut(&id).ok_or("Server unavailable")?;
            let connection = device.connection.clone().ok_or("Server disconnected")?;
            device.generation += 1;
            (connection, device.generation)
        };
        let created;
        let id_to_open = if let Some(session_id) = session_id {
            session_id
        } else {
            created = connection
                .create_workspace_session("Unnamed session")
                .await?;
            self.refresh(id.clone());
            &created.id
        };
        let scoped = connection.for_workspace_session(id_to_open)?;
        let files = scoped.workspace_files().await?;
        let mut model = self.0.write();
        if model.selected.as_ref() != Some(&id) || !is_current() {
            return Ok(());
        }
        let only_active_worktrees_by_default = model.only_active_worktrees_by_default;
        let Some(device) = model.device_mut(&id).filter(|device| {
            device.generation == generation && device.connection.as_ref() == Some(&connection)
        }) else {
            return Ok(());
        };
        let workspace = WorkspaceContext::new(scoped, files, only_active_worktrees_by_default);
        if let Some(previous) = device.workspace.replace(workspace.clone()) {
            previous.disconnect();
        }
        if session_id.is_none() {
            workspace.start();
            workspace
                .backend
                .dispatch(AppAction::OpenPlainTab { project: None });
        }
        Ok(())
    }

    pub async fn rename_session(
        self,
        device_id: String,
        session_id: &str,
        name: &str,
    ) -> Result<(), String> {
        let connection = self.session_connection(&device_id)?;
        connection
            .rename_workspace_session(session_id, name)
            .await?;
        self.refresh(device_id);
        Ok(())
    }

    pub async fn remove_session(self, device_id: String, session_id: &str) -> Result<(), String> {
        self.session_connection(&device_id)?
            .remove_workspace_session(session_id)
            .await?;
        self.refresh(device_id);
        Ok(())
    }
}
