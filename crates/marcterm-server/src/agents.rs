#[cfg(unix)]
use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use marcterm_projects::{ProjectRepository, detect_project};
use marcterm_protocol::{
    AgentIcon, AgentPanel, AgentProfileDefinition, AgentProfileDraft, AgentTarget,
    LaunchAgentRequest, LayoutDocument, TabId,
};
use tokio::sync::Mutex;

#[cfg(unix)]
use crate::agent_checkout::{CheckoutChannel, CheckoutSocket};
use crate::api::ServerState;
use crate::api::{ApiError, MAX_TERMINALS};
use crate::sessions::{CreateSession, Session};
use crate::storage::AtomicFile;
use crate::workspace::{PanelDestination, SharedLayout};

#[derive(Default)]
pub(crate) struct AgentStore {
    mutation: Mutex<()>,
    #[cfg(unix)]
    pub(crate) checkouts: Mutex<HashMap<String, CheckoutChannel>>,
}

impl AgentStore {
    const MAX_PROFILES: usize = 64;
    const MAX_FILE_BYTES: usize = 1024 * 1024;

    pub(crate) async fn load(directory: &Path) -> Result<Vec<AgentProfileDefinition>, ApiError> {
        let path = directory.join("agent-profiles.json");
        match tokio::fs::read(path).await {
            Ok(bytes) if bytes.len() <= Self::MAX_FILE_BYTES => serde_json::from_slice(&bytes)
                .map_err(|_| {
                    ApiError(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Invalid bot catalog".into(),
                    )
                }),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(ApiError::internal(error)),
            _ => Err(ApiError::bad_request("Bot catalog exceeds size limit")),
        }
    }

    pub(crate) fn find(profiles: &[AgentProfileDefinition], id: TabId) -> Result<usize, ApiError> {
        profiles
            .iter()
            .position(|profile| profile.id == id)
            .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Bot profile no longer exists".into()))
    }

    pub(crate) async fn change<T>(
        &self,
        directory: &Path,
        change: impl FnOnce(&mut Vec<AgentProfileDefinition>) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let _mutation = self.mutation.lock().await;
        let mut profiles = Self::load(directory).await?;
        let result = change(&mut profiles)?;
        let contents = serde_json::to_string(&profiles).map_err(|_| {
            ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not save bot catalog".into(),
            )
        })?;
        if profiles.len() > Self::MAX_PROFILES || contents.len() > Self::MAX_FILE_BYTES {
            return Err(ApiError::bad_request("Bot catalog limit reached"));
        }
        let path = directory.join("agent-profiles.json");
        tokio::task::spawn_blocking(move || AtomicFile::save(&path, &contents))
            .await
            .map_err(ApiError::internal)?
            .map_err(ApiError::internal)?;
        Ok(result)
    }

    pub(crate) fn validate(mut draft: AgentProfileDraft) -> Result<AgentProfileDraft, ApiError> {
        draft.name = draft.name.trim().to_owned();
        draft.executable = draft.executable.trim().to_owned();
        if draft.name.is_empty()
            || draft.name.len() > 128
            || draft.name.chars().any(char::is_control)
        {
            return Err(ApiError::bad_request(
                "Enter a bot name between 1 and 128 bytes",
            ));
        }
        let executable = Path::new(&draft.executable);
        if draft.executable.is_empty()
            || draft.executable.len() > 4096
            || draft.executable.chars().any(char::is_control)
            || (!executable.is_absolute() && executable.file_name() != Some(executable.as_os_str()))
        {
            return Err(ApiError::bad_request(
                "Use an executable name or absolute path",
            ));
        }
        if draft.args.len() > 64
            || draft
                .args
                .iter()
                .any(|arg| arg.len() > 4096 || arg.contains('\0'))
            || draft.args.iter().map(String::len).sum::<usize>() > 60 * 1024
        {
            return Err(ApiError::bad_request(
                "Use up to 64 arguments of at most 4096 bytes each and 60 KiB total",
            ));
        }
        if !draft.icon.is_some_and(AgentIcon::supports_color) {
            draft.icon_color = None;
        }
        Ok(draft)
    }

    pub(crate) fn executable(value: &str) -> Result<String, ApiError> {
        let executable = Path::new(value);
        let candidates = if executable.is_absolute() {
            vec![executable.to_path_buf()]
        } else {
            std::env::var_os("PATH")
                .map(|path| {
                    std::env::split_paths(&path)
                        .filter(|entry| entry.is_absolute())
                        .map(|entry| entry.join(executable))
                        .collect()
                })
                .unwrap_or_default()
        };
        candidates
            .into_iter()
            .find(|candidate| {
                candidate.metadata().is_ok_and(|metadata| {
                    if !metadata.is_file() {
                        return false;
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        metadata.permissions().mode() & 0o111 != 0
                    }
                    #[cfg(not(unix))]
                    true
                })
            })
            .and_then(|path| path.into_os_string().into_string().ok())
            .ok_or_else(|| {
                ApiError::bad_request("Bot executable not found or not executable on this host")
            })
    }
}

impl ServerState {
    pub(crate) async fn launch_agent(
        &self,
        request: LaunchAgentRequest,
        token: String,
    ) -> Result<LayoutDocument, ApiError> {
        let admission = self
            .session_creation_requests
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                ApiError(
                    StatusCode::TOO_MANY_REQUESTS,
                    "Session creation queue is full".into(),
                )
            })?;
        let state = self.clone();
        tokio::spawn(async move {
            let _admission = admission;
            let _creation = state.session_creation.lock().await;
            if !state.auth.valid(&token).await {
                return Err(ApiError(
                    StatusCode::UNAUTHORIZED,
                    "Login expired or revoked".into(),
                ));
            }
            state.launch_agent_locked(request).await
        })
        .await
        .map_err(ApiError::internal)?
    }

    async fn launch_agent_locked(
        &self,
        request: LaunchAgentRequest,
    ) -> Result<LayoutDocument, ApiError> {
        self.ensure_running()?;
        if self
            .layout
            .lock()
            .await
            .workspace()?
            .has_agent_panel(request.panel_id)
        {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "Bot panel already exists".into(),
            ));
        }
        if self.all_terminals().await.len() >= MAX_TERMINALS {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "Terminal limit reached".into(),
            ));
        }
        let mut profiles = AgentStore::load(self.auth.data_directory()).await?;
        let index = AgentStore::find(&profiles, request.profile_id)?;
        let profile = profiles.swap_remove(index);
        let agent = AgentPanel {
            panel_id: request.panel_id,
            profile: Some(profile.summary()),
            role: None,
            title: None,
            activity: None,
        };
        let target = request.target;
        let workspace = self.layout.lock().await.workspace()?;
        let workspace_directory = self.workspace_directory();
        let pending_target = target.clone();
        let executable = profile.draft.executable;
        let (cwd, executable) = tokio::task::spawn_blocking(move || {
            let executable = AgentStore::executable(&executable)?;
            let cwd = match &pending_target {
                AgentTarget::Standalone => {
                    let parent = workspace_directory.join("bot-runs");
                    std::fs::create_dir_all(&parent).map_err(ApiError::internal)?;
                    let path = parent.join(request.panel_id.to_string());
                    let mut builder = std::fs::DirBuilder::new();
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::DirBuilderExt;
                        builder.mode(0o700);
                    }
                    builder.create(&path).map_err(|error| {
                        if error.kind() == ErrorKind::AlreadyExists {
                            ApiError(
                                StatusCode::CONFLICT,
                                "Bot run directory already exists".into(),
                            )
                        } else {
                            ApiError::internal(error)
                        }
                    })?;
                    path
                }
                AgentTarget::WorktreeSplit {
                    project,
                    worktree,
                    target_session_id,
                    ..
                } => {
                    let current = workspace
                        .projects
                        .iter()
                        .find(|open| open.root == *project)
                        .and_then(|open| {
                            open.tabs
                                .iter()
                                .find(|tab| tab.worktree.as_ref() == Some(worktree))
                        })
                        .ok_or_else(|| ApiError::bad_request("Worktree is no longer open"))?;
                    let mut ids = Vec::new();
                    current.layout.session_ids(&mut ids);
                    if !ids.contains(target_session_id) {
                        return Err(ApiError::bad_request("Source panel is no longer open"));
                    }
                    Self::agent_worktree(project, worktree)?
                }
            };
            Ok::<_, ApiError>((cwd, executable))
        })
        .await
        .map_err(ApiError::internal)??;
        let standalone = matches!(target, AgentTarget::Standalone);
        let result = self
            .start_panel_terminal(
                PanelDestination::Profile { target, agent },
                &cwd,
                std::iter::once(executable)
                    .chain(profile.draft.args)
                    .collect(),
            )
            .await
            .map(|(document, _)| document);
        if standalone && result.is_err() {
            let _ = tokio::fs::remove_dir(cwd).await;
        }
        result
    }

    pub(crate) fn agent_worktree(project: &Path, worktree: &Path) -> Result<PathBuf, ApiError> {
        if !project.is_absolute() || !worktree.is_absolute() {
            return Err(ApiError::bad_request(
                "Use absolute project and worktree paths",
            ));
        }
        let checkout = worktree
            .canonicalize()
            .map_err(|_| ApiError::bad_request("Worktree no longer exists"))?;
        let project_info = detect_project(project)
            .map_err(|_| ApiError::bad_request("Project is no longer available"))?;
        let repository = ProjectRepository::open(&project_info.main)
            .map_err(|_| ApiError::bad_request("Project is no longer available"))?;
        if !repository
            .worktrees()
            .map_err(ApiError::bad_request)?
            .iter()
            .any(|entry| entry.path.canonicalize().is_ok_and(|path| path == checkout))
        {
            return Err(ApiError::bad_request(
                "Checkout is not a worktree of this project",
            ));
        }
        Ok(checkout)
    }

    #[cfg(unix)]
    pub(crate) async fn attach_agent_checkout(
        &self,
        terminal: &str,
        checkout: Option<CheckoutSocket>,
    ) {
        if let Some(checkout) = checkout {
            self.agents.checkouts.lock().await.insert(
                terminal.to_owned(),
                checkout.listen(self, terminal.to_owned()),
            );
        }
    }

    pub(crate) async fn start_panel_terminal(
        &self,
        destination: PanelDestination,
        cwd: &Path,
        command: Vec<String>,
    ) -> Result<(LayoutDocument, String), ApiError> {
        let request = CreateSession {
            shell: None,
            cwd: Some(cwd.to_owned()),
            rows: 24,
            columns: 80,
        };
        let allow_reports = self.resume.reports_enabled();
        #[cfg(unix)]
        let checkout = CheckoutSocket::open().await.ok();
        #[cfg(unix)]
        let environment = checkout
            .as_ref()
            .map(CheckoutSocket::environment)
            .unwrap_or_default();
        #[cfg(not(unix))]
        let environment = Vec::new();
        let session = tokio::task::spawn_blocking(move || {
            Session::create_with_resume(request, Some(command), environment, allow_reports)
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(|_| {
            ApiError::bad_request(
                "Could not start the bot. Check its executable and host permissions",
            )
        })?;
        self.sessions
            .lock()
            .await
            .insert(session.id.clone(), session.clone());
        let key = match &destination {
            PanelDestination::Profile { agent, .. } => agent.panel_id.to_string(),
            #[cfg(unix)]
            PanelDestination::Split { .. } => session.id.clone(),
        };
        match SharedLayout::publish_panel(self, destination, cwd.to_owned(), &session.id).await {
            Ok(document) => {
                #[cfg(unix)]
                self.attach_agent_checkout(&session.id, checkout).await;
                let id = session.id.clone();
                self.watch_resume(session, key);
                Ok((document, id))
            }
            Err(error) => {
                self.sessions.lock().await.remove(&session.id);
                let _ = tokio::task::spawn_blocking(move || session.terminate()).await;
                Err(error)
            }
        }
    }
}
