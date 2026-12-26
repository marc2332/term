use std::sync::Arc;

use axum::http::StatusCode;

#[cfg(unix)]
use crate::agent_checkout::CheckoutSocket;
use crate::api::ServerState;
use crate::api::{ApiError, MAX_TERMINALS};
use crate::sessions::{CreateSession, Session};
use crate::workspace::SharedLayout;

impl ServerState {
    pub(crate) fn workspace_directory(&self) -> std::path::PathBuf {
        self.auth.data_directory().join("host-workspace")
    }

    pub(crate) async fn find_session(&self, id: &str) -> Result<Arc<Session>, ApiError> {
        self.sessions
            .lock()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Terminal not found".into()))
    }

    pub(crate) async fn recover_terminals(&self) -> Result<(), String> {
        let terminals = self
            .layout
            .lock()
            .await
            .terminals()
            .map_err(|error| error.1)?;
        for (terminal, mut cwd) in terminals {
            if let Some(directory) = cwd.as_deref() {
                let available = match tokio::fs::metadata(directory).await {
                    Ok(metadata) => metadata.is_dir(),
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                        ) =>
                    {
                        false
                    }
                    Err(error) => return Err(format!("{}: {error}", directory.display())),
                };
                if !available {
                    cwd = None;
                }
            }
            self.restore_terminal(
                CreateSession {
                    shell: None,
                    cwd,
                    rows: 24,
                    columns: 80,
                },
                terminal,
            )
            .await
            .map_err(|error| error.1)?;
        }
        Ok(())
    }

    pub(crate) async fn restore_terminal(
        &self,
        request: CreateSession,
        previous: String,
    ) -> Result<Arc<Session>, ApiError> {
        self.create_terminal_authorized(request, None, Some(previous), None)
            .await
    }

    pub(crate) async fn create_terminal_authorized(
        &self,
        request: CreateSession,
        command: Option<Vec<String>>,
        previous: Option<String>,
        authorization: Option<String>,
    ) -> Result<Arc<Session>, ApiError> {
        let admission = self
            .session_creation_requests
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                ApiError(
                    StatusCode::TOO_MANY_REQUESTS,
                    "Session creation queue is full, retry later".into(),
                )
            })?;
        let creation = self.session_creation.clone().lock_owned().await;
        if let Some(token) = authorization
            && !self.auth.valid(&token).await
        {
            return Err(ApiError(
                StatusCode::UNAUTHORIZED,
                "Login expired or revoked".into(),
            ));
        }

        let state = self.clone();
        tokio::spawn(async move {
            let _admission = admission;
            let _creation = creation;
            state
                .create_terminal_inner(request, command, previous)
                .await
        })
        .await
        .map_err(ApiError::internal)?
    }

    async fn create_terminal_inner(
        &self,
        mut request: CreateSession,
        command: Option<Vec<String>>,
        previous: Option<String>,
    ) -> Result<Arc<Session>, ApiError> {
        self.ensure_running()?;
        let (previous, panel_key, require_previous, is_bot) = if let Some(previous) = previous {
            let layout = self.layout.lock().await;
            let current = layout.current_session(&previous);
            let key = layout.panel_key(&current);
            let workspace = layout.workspace()?;
            let require_previous = workspace.session_ids().contains(&current);
            let is_bot = workspace.agent_location(&current).is_some();
            drop(layout);
            if let Some(session) = self
                .sessions
                .lock()
                .await
                .get(&current)
                .filter(|session| session.is_running())
                .cloned()
            {
                return Ok(session);
            }
            (Some(current), Some(key), require_previous, is_bot)
        } else {
            (None, None, false, false)
        };
        let replacing = {
            let sessions = self.sessions.lock().await;
            previous
                .as_ref()
                .is_some_and(|id| sessions.contains_key(id))
        };
        let terminal_count = self.all_terminals().await.len();
        if terminal_count >= MAX_TERMINALS && !replacing {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "Terminal limit reached, remove unused terminals".into(),
            ));
        }
        if request.shell.is_none() {
            request.shell = self.shell.as_deref().map(str::to_owned);
        }

        let allow_reports = self.resume.reports_enabled();
        let resume = if !replacing && let Some(key) = &panel_key {
            let resume = self.take_resume(key).await;
            resume.filter(|_| command.is_none())
        } else {
            if let Some(key) = &panel_key {
                self.clear_resume(key).await;
            }
            None
        };
        #[cfg(unix)]
        let checkout = if is_bot && resume.is_some() {
            CheckoutSocket::open().await.ok()
        } else {
            None
        };
        #[cfg(unix)]
        let mut resume_environment = checkout
            .as_ref()
            .map(CheckoutSocket::environment)
            .unwrap_or_default();
        #[cfg(not(unix))]
        let mut resume_environment = {
            let _ = is_bot;
            Vec::new()
        };
        let (session, resumed_program) = tokio::task::spawn_blocking(move || {
            if let Some(resume) = resume {
                resume_environment.push(("PATH".into(), resume.path));
                let resumed = CreateSession {
                    cwd: Some(resume.cwd),
                    ..request.clone()
                };
                match Session::create_with_resume(
                    resumed,
                    Some(resume.argv),
                    resume_environment,
                    allow_reports,
                ) {
                    Ok(session) => return Ok((session, true)),
                    Err(_) => tracing::warn!("Could not resume terminal program, starting a shell"),
                }
            }
            Session::create_with_resume(request, command, Vec::new(), allow_reports)
                .map(|session| (session, false))
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::bad_request)?;
        self.sessions
            .lock()
            .await
            .insert(session.id.clone(), session.clone());
        let key = match SharedLayout::register_terminal(
            self,
            &session.id,
            previous.as_deref(),
            require_previous,
        )
        .await
        {
            Ok(key) => key,
            Err(error) => {
                self.sessions.lock().await.remove(&session.id);
                let cleanup = session.clone();
                let _ = tokio::task::spawn_blocking(move || cleanup.terminate()).await;
                return Err(error);
            }
        };
        if let Some(previous) = previous {
            #[cfg(unix)]
            self.agents.checkouts.lock().await.remove(&previous);
            if let Some(old) = self.sessions.lock().await.remove(&previous) {
                let _ = tokio::task::spawn_blocking(move || old.terminate()).await;
            }
        }

        if resumed_program {
            #[cfg(unix)]
            self.attach_agent_checkout(&session.id, checkout).await;
        }
        self.watch_resume(session.clone(), key);
        Ok(session)
    }

    pub(crate) async fn close_terminal(&self, id: &str) -> Result<(), ApiError> {
        let _creation = self.session_creation.lock().await;
        let key = self.layout.lock().await.panel_key(id);
        self.clear_resume(&key).await;
        self.close_terminal_locked(id).await
    }

    pub(crate) async fn close_panel_terminal(&self, id: &str, key: &str) -> Result<(), ApiError> {
        let _creation = self.session_creation.lock().await;
        self.clear_resume(key).await;
        self.close_terminal_locked(id).await
    }

    pub(crate) async fn close_terminal_locked(&self, id: &str) -> Result<(), ApiError> {
        #[cfg(unix)]
        self.agents.checkouts.lock().await.remove(id);
        let session = self.sessions.lock().await.get(id).cloned();
        if let Some(session) = session {
            tokio::task::spawn_blocking(move || session.terminate())
                .await
                .map_err(ApiError::internal)?
                .map_err(ApiError::internal)?;
            self.sessions.lock().await.remove(id);
        }
        Ok(())
    }
}
