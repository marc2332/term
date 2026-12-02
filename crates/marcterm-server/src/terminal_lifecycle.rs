use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::json;

use crate::api::ApiError;
use crate::auth::random_id;
use crate::plugins::Reporter;
use crate::sessions::{CreateSession, Session};
use crate::workspace::SharedLayout;
use crate::workspaces::SessionState;

impl SessionState {
    pub(crate) async fn create_terminal(
        &self,
        request: CreateSession,
        command: Option<Vec<String>>,
        previous: Option<String>,
    ) -> Result<Arc<Session>, ApiError> {
        self.create_terminal_authorized(request, command, previous, None)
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
        let (previous, panel_key, require_previous) = if let Some(previous) = previous {
            let layout = self.layout.lock().await;
            let current = layout.current_session(&previous);
            let key = layout.panel_key(&current);
            let require_previous = layout.workspace()?.session_ids().contains(&current);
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
            (Some(current), Some(key), require_previous)
        } else {
            (None, None, false)
        };
        let replacing = {
            let sessions = self.sessions.lock().await;
            previous
                .as_ref()
                .is_some_and(|id| sessions.contains_key(id))
        };
        let terminal_count = self.all_terminals().await.len();
        if terminal_count >= 32 && !replacing {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "Terminal limit reached, remove unused terminals".into(),
            ));
        }
        if request.shell.is_none() {
            request.shell = self.shell.as_deref().map(str::to_owned);
        }
        let revision = self.layout.lock().await.document().revision;
        let generation = random_id();
        let reason = if previous.is_some() { "restore" } else { "new" };
        let context = json!({
            "workspace_session_id": self.info.id,
            "panel_key": panel_key,
            "revision": revision,
            "creation_generation": generation,
            "previous_session_id": previous,
            "reason": reason,
            "command": command,
            "cwd": request.cwd,
        });
        let proposed = self
            .plugins
            .hook(context)
            .await
            .map_err(ApiError::bad_request)?;
        let command: Option<Vec<String>> =
            serde_json::from_value(proposed.get("command").cloned().unwrap_or_default())
                .map_err(ApiError::bad_request)?;
        request.cwd = serde_json::from_value(proposed.get("cwd").cloned().unwrap_or_default())
            .map_err(ApiError::bad_request)?;
        let started_command = command.clone();
        let (environment, tokens) = self
            .plugins
            .environment()
            .await
            .map_err(ApiError::internal)?;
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
        let session = tokio::task::spawn_blocking(move || {
            if let Some(resume) = resume {
                let mut resume_environment = environment.clone();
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
                    Ok(session) => return Ok(session),
                    Err(_) => tracing::warn!("Could not resume terminal program, starting a shell"),
                }
            }
            Session::create_with_resume(request, command, environment, allow_reports)
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::bad_request)?;
        self.sessions
            .lock()
            .await
            .insert(session.id.clone(), session.clone());
        self.server
            .sessions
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
                self.server.sessions.lock().await.remove(&session.id);
                let cleanup = session.clone();
                let _ = tokio::task::spawn_blocking(move || cleanup.terminate()).await;
                return Err(error);
            }
        };
        if let Some(previous) = previous {
            self.plugins.remove_reporters(&previous).await;
            self.server.sessions.lock().await.remove(&previous);
            if let Some(old) = self.sessions.lock().await.remove(&previous) {
                let _ = tokio::task::spawn_blocking(move || old.terminate()).await;
            }
        }
        {
            let mut reporters = self.plugins.reporters.lock().await;
            for (plugin, token) in tokens {
                reporters.insert(
                    token,
                    Reporter {
                        plugin,
                        session_id: session.id.clone(),
                        workspace_session_id: self.info.id.clone(),
                    },
                );
            }
        }
        self.watch_resume(session.clone(), key.clone());
        if self.plugins.vm().map_err(ApiError::internal)?.is_some() {
            let state = self.clone();
            let terminal = session.clone();
            tokio::spawn(async move {
                state
                    .plugins
                    .event(
                        "terminal.started",
                        json!({ "session_id": terminal.id, "workspace_session_id": state.info.id, "panel_key": key, "reason": reason, "creation_generation": generation, "command": started_command, "cwd": terminal.info().ok().map(|info| info.cwd) }),
                    )
                    .await;
                let mut previous_process = None;
                while terminal.is_running() && !state.stopping.load(Ordering::Acquire) {
                    if cfg!(unix) && state.plugins.observe_processes.load(Ordering::Acquire) {
                        let inspected = terminal.clone();
                        let process =
                            tokio::task::spawn_blocking(move || inspected.foreground_process())
                                .await;
                        if let Ok(Ok(Some(process))) = process
                            && previous_process.as_ref() != Some(&process)
                        {
                            if state.stopping.load(Ordering::Acquire)
                                || state.layout.lock().await.current_session(&terminal.id)
                                    != terminal.id
                            {
                                return;
                            }
                            state
                                .plugins
                                .event(
                                    "terminal.process_changed",
                                    json!({
                                        "session_id": terminal.id,
                                        "workspace_session_id": state.info.id,
                                        "panel_key": key,
                                        "process": process,
                                        "previous_process": previous_process,
                                    }),
                                )
                                .await;
                            previous_process = Some(process);
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                state.plugins.remove_reporters(&terminal.id).await;
                if state.stopping.load(Ordering::Acquire)
                    || state.layout.lock().await.current_session(&terminal.id) != terminal.id
                {
                    return;
                }
                let code = terminal.info().ok().and_then(|info| info.exit_code);
                state
                    .plugins
                    .event(
                        "terminal.exited",
                        json!({ "session_id": terminal.id, "workspace_session_id": state.info.id, "panel_key": key, "exit_code": code }),
                    )
                    .await;
            });
        }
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
        let session = self.sessions.lock().await.get(id).cloned();
        if let Some(session) = session {
            tokio::task::spawn_blocking(move || session.terminate())
                .await
                .map_err(ApiError::internal)?
                .map_err(ApiError::internal)?;
            self.sessions.lock().await.remove(id);
            self.server.sessions.lock().await.remove(id);
        }
        self.plugins.remove_reporters(id).await;
        Ok(())
    }
}
