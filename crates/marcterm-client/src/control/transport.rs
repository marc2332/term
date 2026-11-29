use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use marcterm_protocol::{CONTROL_PROTOCOL, ControlCommand, ControlEvent, MAX_CONTROL_MESSAGE};
use tokio::sync::{oneshot, watch};
use tokio_tungstenite::tungstenite::{
    Message, client::IntoClientRequest, protocol::WebSocketConfig,
};

use crate::control::{ControlState, Outbound};

type PendingReply = oneshot::Sender<Result<ControlEvent, String>>;

pub(super) struct ControlTransport;

impl ControlTransport {
    pub async fn run(
        endpoint: String,
        token: String,
        workspace_session: Option<String>,
        commands: async_channel::Receiver<Outbound>,
        state: watch::Sender<ControlState>,
        mut stopped: watch::Receiver<bool>,
        mut desired_worktrees: watch::Receiver<HashSet<PathBuf>>,
    ) {
        let mut delay = 1;
        loop {
            if commands.is_closed() || *stopped.borrow() {
                return;
            }
            let request = (|| {
                let endpoint = endpoint
                    .replacen("https://", "wss://", 1)
                    .replacen("http://", "ws://", 1);
                let mut request = format!("{endpoint}/api/control")
                    .into_client_request()
                    .map_err(|_| "Invalid control endpoint")?;
                request.headers_mut().insert(
                    "authorization",
                    format!("Bearer {token}")
                        .parse()
                        .map_err(|_| "Invalid authentication token")?,
                );
                if let Some(id) = &workspace_session {
                    request.headers_mut().insert(
                        "x-marcterm-session",
                        id.parse().map_err(|_| "Invalid session ID")?,
                    );
                }
                request.headers_mut().insert(
                    "sec-websocket-protocol",
                    CONTROL_PROTOCOL
                        .parse()
                        .map_err(|_| "Invalid control protocol")?,
                );
                Ok::<_, &str>(request)
            })();
            let Ok(request) = request else {
                return;
            };
            let config = WebSocketConfig::default()
                .max_message_size(Some(MAX_CONTROL_MESSAGE))
                .max_frame_size(Some(MAX_CONTROL_MESSAGE));
            let connected = tokio::select! {
                _ = stopped.changed() => return,
                connected = tokio::time::timeout(Duration::from_secs(10), tokio_tungstenite::connect_async_with_config(request, Some(config), true)) => connected,
            };
            let (socket, response) = match connected {
                Ok(Ok(connected)) => connected,
                error => {
                    let fatal = matches!(&error, Ok(Err(tokio_tungstenite::tungstenite::Error::Http(response))) if matches!(response.status().as_u16(), 401 | 403 | 404));
                    state.send_modify(|state| { state.connected = false; state.error = Some(if fatal { "Server control connection unavailable. Reconnect or upgrade the server" } else { "Control connection failed. Reconnecting" }.into()); });
                    if fatal {
                        return;
                    }
                    tokio::select! { _ = stopped.changed() => return, _ = tokio::time::sleep(Duration::from_secs(delay)) => {} }
                    delay = (delay * 2).min(10);
                    continue;
                }
            };
            if response
                .headers()
                .get("sec-websocket-protocol")
                .is_none_or(|value| value != CONTROL_PROTOCOL)
            {
                state.send_modify(|state| {
                    state.error =
                        Some("Server does not support the required control protocol".into())
                });
                return;
            }
            let Some(epoch) = state.borrow().epoch.checked_add(1) else {
                return;
            };
            state.send_modify(|state| {
                state.connected = true;
                state.epoch = epoch;
                state.layout = None;
                state.worktree_revisions.clear();
                state.worktree_revision = 0;
                state.error = None;
                state.terminals.clear();
                state.attached.clear();
            });
            delay = 1;
            let mut pending = HashMap::<u64, PendingReply>::new();
            let (mut sink, mut source) = socket.split();
            let (protocol, replies) = async_channel::bounded(8);
            let (output, messages) = async_channel::bounded(128);
            let writer_stop = stopped.clone();
            let writer = async {
                loop {
                    let message = tokio::select! {
                        biased;
                        reply = replies.recv() => reply.map_err(|_| ())?,
                        message = messages.recv() => message.map_err(|_| ())?,
                    };
                    if *writer_stop.borrow() {
                        return Err::<(), ()>(());
                    }
                    tokio::time::timeout(Duration::from_secs(5), sink.send(message))
                        .await
                        .map_err(|_| ())?
                        .map_err(|_| ())?;
                }
            };
            let reader = async {
                let mut projects = desired_worktrees.borrow_and_update().clone();
                if !projects.is_empty() {
                    Self::queue_worktree_interests(projects.clone(), &output)?;
                }
                let mut last_received = Instant::now();
                let mut heartbeat = tokio::time::interval(Duration::from_secs(10));
                loop {
                    tokio::select! {
                        message = source.next() => {
                            last_received = Instant::now();
                            match message {
                                Some(Ok(Message::Text(text))) => {
                                    let event = serde_json::from_str::<ControlEvent>(&text).map_err(|_| ())?;
                                    if let ControlEvent::WorktreesChanged { projects: changed } = event {
                                        state.send_modify(|state| {
                                            state.worktree_revision += 1;
                                            for main in changed.into_iter().filter(|main| projects.contains(main)) {
                                                state.worktree_revisions.insert(main, state.worktree_revision);
                                            }
                                        });
                                    } else {
                                        Self::receive(event, &state, &mut pending, &protocol)?;
                                    }
                                }
                                Some(Ok(Message::Ping(bytes))) => protocol.try_send(Message::Pong(bytes)).map_err(|_| ())?,
                                Some(Ok(Message::Pong(_))) => {},
                                _ => return Err::<(), ()>(()),
                            }
                        }
                        updated = desired_worktrees.changed() => {
                            updated.map_err(|_| ())?;
                            let desired = desired_worktrees.borrow_and_update().clone();
                            if projects != desired {
                                state.send_if_modified(|state| {
                                    let count = state.worktree_revisions.len();
                                    state.worktree_revisions.retain(|main, _| desired.contains(main));
                                    count != state.worktree_revisions.len()
                                });
                                Self::queue_worktree_interests(desired.clone(), &output)?;
                                projects = desired;
                            }
                        }
                        outbound = commands.recv() => {
                            let outbound = outbound.map_err(|_| ())?;
                            if outbound.epoch != epoch {
                                if let Some(reply) = outbound.reply { let _ = reply.send(Err("Control connection changed".into())); }
                                continue;
                            }
                            pending.retain(|_, reply| !reply.is_closed());
                            if let Some(reply) = outbound.reply {
                                if reply.is_closed() { continue; }
                                if pending.len() >= 64 {
                                    let _ = reply.send(Err("Too many pending control requests".into()));
                                    continue;
                                }
                                pending.insert(Self::request_id(&outbound.command), reply);
                            }
                            let text = serde_json::to_string(&outbound.command).map_err(|_| ())?;
                            if text.len() > MAX_CONTROL_MESSAGE { return Err(()); }
                            output.try_send(Message::Text(text.into())).map_err(|_| ())?;
                        }
                        _ = heartbeat.tick() => {
                            if last_received.elapsed() > Duration::from_secs(45) { return Err(()); }
                            pending.retain(|_, reply| !reply.is_closed());
                        }
                    }
                }
            };
            {
                tokio::pin!(reader, writer);
                tokio::select! { _ = &mut reader => {}, _ = &mut writer => {}, _ = stopped.changed() => {} }
            }
            state.send_modify(|state| {
                state.connected = false;
                state.error = Some("Control connection closed. Input will not be retried".into());
                state.terminals.clear();
                state.attached.clear();
            });
            for (_, reply) in pending.drain() {
                let _ = reply.send(Err("Control connection closed".into()));
            }
            let _ = tokio::time::timeout(Duration::from_secs(2), sink.close()).await;
            if *stopped.borrow() || commands.is_closed() {
                return;
            }
            tokio::select! { _ = stopped.changed() => return, _ = tokio::time::sleep(Duration::from_secs(delay)) => {} }
            delay = (delay * 2).min(10);
        }
    }

    fn queue_worktree_interests(
        projects: HashSet<PathBuf>,
        output: &async_channel::Sender<Message>,
    ) -> Result<(), ()> {
        let text =
            serde_json::to_string(&ControlCommand::WatchWorktrees { projects }).map_err(|_| ())?;
        if text.len() > MAX_CONTROL_MESSAGE {
            return Err(());
        }
        output.try_send(Message::Text(text.into())).map_err(|_| ())
    }

    fn receive(
        event: ControlEvent,
        state: &watch::Sender<ControlState>,
        pending: &mut HashMap<u64, PendingReply>,
        protocol: &async_channel::Sender<Message>,
    ) -> Result<(), ()> {
        match &event {
            ControlEvent::Layout { document } | ControlEvent::WorkspaceResult { document, .. } => {
                state.send_modify(|state| {
                    if state
                        .layout
                        .as_ref()
                        .is_none_or(|current| current.revision < document.revision)
                    {
                        state.layout = Some(document.clone());
                    }
                })
            }
            ControlEvent::TerminalAttached { attachment_id, .. } => state.send_modify(|state| {
                state.attached.insert(attachment_id.clone());
            }),
            ControlEvent::TerminalControl {
                attachment_id,
                generation,
                ..
            } => state.send_modify(|state| {
                if state.attached.contains(attachment_id) {
                    state
                        .terminals
                        .insert(attachment_id.clone(), Ok(*generation));
                }
            }),
            ControlEvent::TerminalDetached { attachment_id, .. } => state.send_modify(|state| {
                state.terminals.remove(attachment_id);
                state.attached.remove(attachment_id);
            }),
            ControlEvent::Error {
                attachment_id: Some(id),
                message,
                ..
            } => state.send_modify(|state| {
                if state.attached.contains(id) {
                    state.terminals.insert(id.clone(), Err(message.clone()));
                }
            }),
            _ => {}
        }
        let request_id = match &event {
            ControlEvent::TerminalAttached { request_id, .. }
            | ControlEvent::TerminalDetached { request_id, .. }
            | ControlEvent::WorkspaceResult { request_id, .. } => Some(*request_id),
            ControlEvent::Error { request_id, .. }
            | ControlEvent::TerminalControl { request_id, .. } => *request_id,
            _ => None,
        };
        let orphan = match request_id.and_then(|id| pending.remove(&id)) {
            Some(reply) => {
                let result = match &event {
                    ControlEvent::Error { message, .. } => Err(message.clone()),
                    _ => Ok(event.clone()),
                };
                reply.send(result).is_err()
            }
            None => true,
        };
        if let ControlEvent::TerminalAttached {
            session_id,
            attachment_id,
            ..
        } = &event
            && orphan
        {
            let command = ControlCommand::DetachTerminal {
                request_id: 0,
                session_id: session_id.clone(),
                attachment_id: attachment_id.clone(),
            };
            let text = serde_json::to_string(&command).map_err(|_| ())?;
            protocol
                .try_send(Message::Text(text.into()))
                .map_err(|_| ())?;
        }
        Ok(())
    }

    fn request_id(command: &ControlCommand) -> u64 {
        match command {
            ControlCommand::AttachTerminal { request_id, .. }
            | ControlCommand::DetachTerminal { request_id, .. }
            | ControlCommand::TakeTerminalControl { request_id, .. }
            | ControlCommand::Workspace { request_id, .. } => *request_id,
            _ => 0,
        }
    }
}
