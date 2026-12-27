use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::http::StatusCode;
use marcterm_projects::detect_project;
use marcterm_protocol::{AgentActivity, AgentRole, TabId};
use serde::{Deserialize, Deserializer};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::task::JoinHandle;

use crate::agent_panels::PanelAction;
use crate::api::ApiError;
use crate::api::ServerState;
use crate::workspace::SharedLayout;

const MAX_REPORT_BYTES: usize = 4096;

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum PanelReport {
    Panel {
        panel: PanelAction,
    },
    Checkout {
        worktree: String,
    },
    Title {
        title: Option<String>,
        #[serde(default, deserialize_with = "PanelReport::deserialize_role")]
        role: Option<Option<AgentRole>>,
    },
    Activity {
        activity: ReportedActivity,
    },
    Lifecycle {
        lifecycle: ReportedLifecycle,
    },
}

impl PanelReport {
    fn deserialize_role<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Option<AgentRole>>, D::Error> {
        Option::<AgentRole>::deserialize(deserializer).map(Some)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ReportedActivity {
    Working,
    Stopped,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ReportedLifecycle {
    Quit,
}

pub(crate) struct CheckoutSocket {
    directory: TempDir,
    listener: UnixListener,
}

pub(crate) struct CheckoutChannel {
    _directory: TempDir,
    listener: JoinHandle<()>,
}

impl CheckoutSocket {
    pub(crate) async fn open() -> io::Result<Self> {
        let (directory, listener) = tokio::task::spawn_blocking(|| {
            let directory = tempfile::Builder::new().prefix("marcterm-").tempdir()?;
            let listener =
                std::os::unix::net::UnixListener::bind(directory.path().join("checkout"))?;
            listener.set_nonblocking(true)?;
            Ok::<_, io::Error>((directory, listener))
        })
        .await
        .map_err(io::Error::other)??;
        Ok(Self {
            directory,
            listener: UnixListener::from_std(listener)?,
        })
    }

    pub(crate) fn environment(&self) -> Vec<(String, String)> {
        vec![(
            "MARCTERM_CHECKOUT_SOCKET".into(),
            self.directory
                .path()
                .join("checkout")
                .to_string_lossy()
                .into_owned(),
        )]
    }

    pub(crate) fn listen(self, state: &ServerState, terminal: String) -> CheckoutChannel {
        let server = state.downgrade();
        let Self {
            directory,
            listener,
        } = self;
        let listener = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let result = async {
                    let report = Self::read_report(&mut stream).await?;
                    let state = server.upgrade().ok_or_else(|| {
                        ApiError::bad_request("Marcterm server is no longer available")
                    })?;
                    match report {
                        PanelReport::Panel { panel } => {
                            panel.execute(state, terminal.clone()).await
                        }
                        PanelReport::Checkout { worktree } => {
                            if worktree.chars().any(char::is_control)
                                || !Path::new(&worktree).is_absolute()
                            {
                                return Err(ApiError::bad_request(
                                    "Report an absolute Git worktree path",
                                ));
                            }
                            state
                                .move_panel_to_checkout(&terminal, PathBuf::from(worktree))
                                .await?;
                            Ok("moved\n".to_owned())
                        }
                        PanelReport::Title { title, role } => {
                            if title.is_none() && role.is_none() {
                                return Err(ApiError::bad_request("Provide a title or role"));
                            }
                            SharedLayout::update_agent(&state, &terminal, |workspace| {
                                workspace.set_agent_identity(&terminal, title, role)
                            })
                            .await?;
                            Ok("titled\n".to_owned())
                        }
                        PanelReport::Activity { activity } => {
                            let activity = match activity {
                                ReportedActivity::Working => AgentActivity::Working,
                                ReportedActivity::Stopped => AgentActivity::Stopped(TabId::new()),
                            };
                            SharedLayout::update_agent(&state, &terminal, |workspace| {
                                workspace.set_agent_activity(&terminal, activity)
                            })
                            .await?;
                            Ok("activity-set\n".to_owned())
                        }
                        PanelReport::Lifecycle {
                            lifecycle: ReportedLifecycle::Quit,
                        } => {
                            SharedLayout::update_agent(&state, &terminal, |workspace| {
                                workspace.clear_detected_agent(&terminal)
                            })
                            .await?;
                            Ok("identity-cleared\n".to_owned())
                        }
                    }
                }
                .await;
                match result {
                    Ok(reply) => {
                        let _ = stream.write_all(reply.as_bytes()).await;
                    }
                    Err(error) => {
                        let _ = stream.write_all(error.1.as_bytes()).await;
                    }
                }
            }
        });
        CheckoutChannel {
            _directory: directory,
            listener,
        }
    }

    async fn read_report(stream: &mut UnixStream) -> Result<PanelReport, ApiError> {
        let mut bytes = Vec::new();
        tokio::time::timeout(
            Duration::from_secs(2),
            stream
                .take((MAX_REPORT_BYTES + 1) as u64)
                .read_to_end(&mut bytes),
        )
        .await
        .map_err(|_| ApiError::bad_request("Timed out reading the bot panel report"))?
        .map_err(|_| ApiError::bad_request("Could not read the bot panel report"))?;
        if bytes.len() > MAX_REPORT_BYTES {
            return Err(ApiError::bad_request("Bot panel report is too large"));
        }
        serde_json::from_slice(&bytes)
            .map_err(|_| ApiError::bad_request("Invalid bot panel report"))
    }
}

impl Drop for CheckoutChannel {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

impl ServerState {
    async fn move_panel_to_checkout(
        &self,
        terminal: &str,
        reported: PathBuf,
    ) -> Result<(), ApiError> {
        let _admission = self.session_creation_requests.try_acquire().map_err(|_| {
            ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Session operation queue is full".into(),
            )
        })?;
        let _creation = self.session_creation.lock().await;
        self.ensure_running()?;
        if !self.find_session(terminal).await?.is_running() {
            return Err(ApiError::bad_request("Terminal has exited"));
        }
        let workspace = self.layout.lock().await.workspace()?;
        let original_project = workspace
            .terminal_location(terminal)
            .ok_or_else(|| ApiError::bad_request("Terminal panel is not in the layout"))?
            .0
            .cloned();
        let (project, worktree) = tokio::task::spawn_blocking(move || {
            let detected = detect_project(&reported)
                .map_err(|_| ApiError::bad_request("The reported path is not a Git worktree"))?;
            let root = detected
                .root
                .canonicalize()
                .map_err(ApiError::bad_request)?;
            let mut candidates = workspace
                .projects
                .into_iter()
                .filter(|project| project.root.canonicalize().is_ok_and(|open| open == root));
            let project = candidates.next().ok_or_else(|| {
                ApiError::bad_request("Open the reported worktree's project in Marcterm first")
            })?;
            if candidates.next().is_some() {
                return Err(ApiError::bad_request(
                    "The checkout matches more than one open project",
                ));
            }
            if original_project
                .as_ref()
                .is_some_and(|root| root != &project.root)
            {
                return Err(ApiError::bad_request(
                    "Terminal panel belongs to a different project",
                ));
            }
            let canonical = Self::agent_worktree(&project.root, &reported)?;
            let worktree = project
                .tabs
                .into_iter()
                .filter_map(|tab| tab.worktree)
                .find(|path| path.canonicalize().is_ok_and(|path| path == canonical))
                .unwrap_or(canonical);
            Ok::<_, ApiError>((project.root, worktree))
        })
        .await
        .map_err(ApiError::internal)??;
        SharedLayout::move_panel_to_worktree(self, terminal, &project, worktree).await
    }
}
