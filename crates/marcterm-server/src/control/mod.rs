mod attachment;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::{
    Router,
    extract::ws::{Message, WebSocketUpgrade},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::get,
};
use futures::{SinkExt, StreamExt};
use marcterm_protocol::{
    CONTROL_PROTOCOL, ControlCommand, ControlError, ControlEvent, MAX_ATTACHMENTS,
    MAX_CONTROL_MESSAGE, MAX_INPUT_BYTES, MAX_WORKTREE_SUBSCRIPTIONS,
};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::api::projects::WorktreeSubscription;
use crate::api::{ApiError, ServerState, bearer};
use crate::control::attachment::TerminalWork;
use crate::workspace::SharedLayout;
use crate::workspaces::SessionState;
pub(crate) use attachment::{Attachment, AttachmentRegistry, OutputBinding};

pub(crate) fn routes() -> Router<ServerState> {
    Router::new().route("/api/control", get(upgrade))
}

async fn upgrade(
    state: SessionState,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let permit = state.controls.clone().try_acquire_owned().map_err(|_| {
        ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            "Control connection limit reached".into(),
        )
    })?;
    let token = Arc::<str>::from(bearer(&headers)?);
    let upgrade = upgrade.protocols([CONTROL_PROTOCOL]);
    if upgrade.selected_protocol().is_none() {
        return Err(ApiError::bad_request(
            "Control protocol negotiation required",
        ));
    }
    Ok(upgrade
        .max_message_size(MAX_CONTROL_MESSAGE)
        .max_frame_size(MAX_CONTROL_MESSAGE)
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            ControlConnection {
                state,
                token,
                attachments: HashMap::new(),
                workers: JoinSet::new(),
            }
            .run(socket)
            .await;
        }))
}

struct ControlConnection {
    state: SessionState,
    token: Arc<str>,
    attachments: HashMap<String, Arc<Attachment>>,
    workers: JoinSet<()>,
}

impl Drop for ControlConnection {
    fn drop(&mut self) {
        for attachment in self.attachments.values() {
            attachment.stop();
        }
    }
}

impl ControlConnection {
    async fn run(mut self, socket: axum::extract::ws::WebSocket) {
        let (mut sink, mut source) = socket.split();
        let (events, replies) = async_channel::bounded::<ControlEvent>(128);
        let (protocol, pongs) = async_channel::bounded(8);
        let (layout_commands, updates) = async_channel::bounded(8);
        let (worktree_interests, mut desired_worktrees) = watch::channel(HashSet::<PathBuf>::new());
        let mut worktree_changes = self.state.worktrees.changes();
        let mut layouts = self.state.layout_changes.subscribe();
        let initial = layouts.borrow_and_update().document();
        let state = self.state.clone();
        let token = self.token.clone();
        let (activity, last_received) = watch::channel(Instant::now());
        let writer = async {
            let initial = serde_json::to_string(&ControlEvent::Layout { document: initial })
                .map_err(|_| ())?;
            tokio::time::timeout(
                Duration::from_secs(5),
                sink.send(Message::Text(initial.into())),
            )
            .await
            .map_err(|_| ())?
            .map_err(|_| ())?;
            let mut heartbeat = tokio::time::interval(Duration::from_secs(10));
            let mut worktrees = HashMap::<PathBuf, WorktreeSubscription>::new();
            loop {
                let message = tokio::select! {
                    biased;
                    pong = pongs.recv() => pong.map_err(|_| ())?,
                    event = replies.recv() => Message::Text(serde_json::to_string(&event.map_err(|_| ())?).map_err(|_| ())?.into()),
                    changed = layouts.changed() => {
                        changed.map_err(|_| ())?;
                        let document = layouts.borrow_and_update().document();
                        Message::Text(serde_json::to_string(&ControlEvent::Layout { document }).map_err(|_| ())?.into())
                    }
                    changed = desired_worktrees.changed() => {
                        changed.map_err(|_| ())?;
                        let desired = desired_worktrees.borrow_and_update().clone();
                        worktrees.retain(|main, _| desired.contains(main));
                        let mut projects = Vec::new();
                        for main in desired {
                            if worktrees.contains_key(&main) {
                                continue;
                            }
                            let subscription = state.worktrees.subscribe(main.clone(), &state.pull_requests).await;
                            worktrees.insert(main.clone(), subscription);
                            projects.push(main);
                        }
                        if projects.is_empty() { continue; }
                        let event = ControlEvent::WorktreesChanged { projects };
                        Message::Text(serde_json::to_string(&event).map_err(|_| ())?.into())
                    }
                    changed = worktree_changes.changed() => {
                        changed.map_err(|_| ())?;
                        let projects: Vec<_> = worktrees.iter_mut()
                            .filter_map(|(main, subscription)| subscription.take_change().then(|| main.clone()))
                            .collect();
                        if projects.is_empty() { continue; }
                        let event = ControlEvent::WorktreesChanged { projects };
                        Message::Text(serde_json::to_string(&event).map_err(|_| ())?.into())
                    }
                    _ = heartbeat.tick() => {
                        if last_received.borrow().elapsed() > Duration::from_secs(60) || !state.auth.valid(&token).await { return Err::<(), ()>(()); }
                        Message::Ping(Vec::new().into())
                    }
                };
                tokio::time::timeout(Duration::from_secs(5), sink.send(message))
                    .await
                    .map_err(|_| ())?
                    .map_err(|_| ())?;
            }
        };
        let layout_state = self.state.clone();
        let layout_token = self.token.clone();
        let layout_events = events.clone();
        let layout_worker = async move {
            while let Ok((request_id, command)) = updates.recv().await {
                if !layout_state.auth.valid(&layout_token).await {
                    return;
                }
                let event = match SharedLayout::command(&layout_state, command).await {
                    Ok(layout) => ControlEvent::WorkspaceResult {
                        request_id,
                        document: layout.document(),
                    },
                    Err(_) => ControlEvent::Error {
                        request_id: Some(request_id),
                        attachment_id: None,
                        code: ControlError::InvalidRequest,
                        message: "Invalid workspace layout".into(),
                    },
                };
                if layout_events.try_send(event).is_err() {
                    return;
                }
            }
        };
        let reader = async {
            loop {
                let message = source.next().await.ok_or(())?.map_err(|_| ())?;
                activity.send_replace(Instant::now());
                match message {
                    Message::Text(text) => {
                        if !self.state.auth.valid(&self.token).await {
                            return Err::<(), ()>(());
                        }
                        let command =
                            serde_json::from_str::<ControlCommand>(&text).map_err(|_| ())?;
                        match command {
                            ControlCommand::Workspace {
                                request_id,
                                command,
                            } => {
                                layout_commands
                                    .try_send((request_id, command))
                                    .map_err(|_| ())?;
                            }
                            ControlCommand::WatchWorktrees { projects } => {
                                if projects.len() > MAX_WORKTREE_SUBSCRIPTIONS
                                    || projects.iter().any(|main| !main.is_absolute())
                                {
                                    Self::error(
                                        &events,
                                        None,
                                        None,
                                        ControlError::InvalidRequest,
                                        "Invalid worktree subscriptions",
                                    )?;
                                } else {
                                    worktree_interests.send_replace(projects);
                                }
                            }
                            command => self.handle(command, &events).await?,
                        }
                    }
                    Message::Ping(bytes) => {
                        protocol.try_send(Message::Pong(bytes)).map_err(|_| ())?
                    }
                    Message::Pong(_) => {}
                    _ => return Err(()),
                }
                while self.workers.try_join_next().is_some() {}
            }
        };
        tokio::pin!(reader, writer, layout_worker);
        tokio::select! { _ = &mut reader => {}, _ = &mut writer => {}, _ = &mut layout_worker => {} }
    }

    async fn handle(
        &mut self,
        command: ControlCommand,
        events: &async_channel::Sender<ControlEvent>,
    ) -> Result<(), ()> {
        let (session_id, attachment_id, generation, work, request_id) = match command {
            ControlCommand::AttachTerminal {
                request_id,
                session_id,
                observe,
            } => {
                self.attachments
                    .retain(|_, attachment| !attachment.is_stopped());
                if self.attachments.len() >= MAX_ATTACHMENTS {
                    return Self::error(
                        events,
                        Some(request_id),
                        None,
                        ControlError::Overloaded,
                        "Terminal attachment limit reached",
                    );
                }
                let session = match self.state.find_session(&session_id).await {
                    Ok(session) => session,
                    Err(_) => {
                        return Self::error(
                            events,
                            Some(request_id),
                            None,
                            ControlError::NotFound,
                            "Terminal session not found",
                        );
                    }
                };
                let (attachment, commands) = Attachment::new(session, self.token.clone(), observe);
                if self.state.attachments.insert(&attachment).is_err() {
                    return Self::error(
                        events,
                        Some(request_id),
                        None,
                        ControlError::Overloaded,
                        "Terminal attachment limit reached",
                    );
                }
                let id = attachment.id.clone();
                self.attachments.insert(id.clone(), attachment.clone());
                self.workers.spawn(attachment.run(
                    self.state.server.clone(),
                    commands,
                    events.clone(),
                ));
                return events
                    .try_send(ControlEvent::TerminalAttached {
                        request_id,
                        session_id,
                        attachment_id: id,
                    })
                    .map_err(|_| ());
            }
            ControlCommand::DetachTerminal {
                request_id,
                session_id,
                attachment_id,
            } => {
                if let Some(attachment) = self.attachments.get(&attachment_id)
                    && attachment.session.id == session_id
                {
                    attachment.stop();
                    self.attachments.remove(&attachment_id);
                    return events
                        .try_send(ControlEvent::TerminalDetached {
                            request_id,
                            attachment_id,
                        })
                        .map_err(|_| ());
                }
                return Self::error(
                    events,
                    Some(request_id),
                    Some(attachment_id),
                    ControlError::NotFound,
                    "Terminal attachment not found",
                );
            }
            ControlCommand::TerminalInput {
                session_id,
                attachment_id,
                generation,
                data,
            } => {
                if data.len() > MAX_INPUT_BYTES {
                    return Self::error(
                        events,
                        None,
                        Some(attachment_id),
                        ControlError::InvalidRequest,
                        "Input chunk exceeds limit",
                    );
                }
                (
                    session_id,
                    attachment_id,
                    Some(generation),
                    Some((data, None)),
                    None,
                )
            }
            ControlCommand::TerminalResize {
                session_id,
                attachment_id,
                generation,
                rows,
                columns,
            } => (
                session_id,
                attachment_id,
                Some(generation),
                Some((Vec::new(), Some((rows, columns)))),
                None,
            ),
            ControlCommand::TakeTerminalControl {
                request_id,
                session_id,
                attachment_id,
            } => (session_id, attachment_id, None, None, Some(request_id)),
            ControlCommand::Workspace { .. } | ControlCommand::WatchWorktrees { .. } => {
                return Err(());
            }
        };
        let Some(attachment) = self
            .attachments
            .get(&attachment_id)
            .filter(|attachment| attachment.session.id == session_id && !attachment.is_stopped())
        else {
            return Self::error(
                events,
                request_id,
                Some(attachment_id),
                ControlError::NotFound,
                "Terminal attachment not found",
            );
        };
        let work = if let Some((data, size)) = work {
            let Some(lease) = generation.and_then(|generation| attachment.lease(generation)) else {
                return Self::error(
                    events,
                    request_id,
                    Some(attachment_id),
                    ControlError::StaleControl,
                    "Terminal is not controlled by this attachment",
                );
            };
            match size {
                Some((rows, columns)) => TerminalWork::Resize(lease, rows, columns),
                None => TerminalWork::Input(lease, data),
            }
        } else {
            TerminalWork::TakeControl(request_id.unwrap_or_default())
        };
        if attachment.commands.try_send(work).is_err() {
            attachment.stop();
            return Self::error(
                events,
                request_id,
                Some(attachment_id),
                ControlError::Overloaded,
                "Terminal queue is busy. Input was not retried",
            );
        }
        Ok(())
    }

    fn error(
        events: &async_channel::Sender<ControlEvent>,
        request_id: Option<u64>,
        attachment_id: Option<String>,
        code: ControlError,
        message: &str,
    ) -> Result<(), ()> {
        events
            .try_send(ControlEvent::Error {
                request_id,
                attachment_id,
                code,
                message: message.into(),
            })
            .map_err(|_| ())
    }
}
