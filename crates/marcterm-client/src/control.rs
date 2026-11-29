mod transport;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;

use marcterm_protocol::{
    ControlCommand, ControlEvent, LayoutDocument, MAX_INPUT_BYTES, WorkspaceCommand,
};
use tokio::sync::{oneshot, watch};

use crate::control::transport::ControlTransport;
use crate::{StreamCommand, StreamEvent};

#[derive(Clone, Debug, Default)]
pub struct ControlState {
    pub connected: bool,
    pub epoch: u64,
    pub layout: Option<LayoutDocument>,
    pub error: Option<String>,
    pub worktree_revisions: HashMap<PathBuf, u64>,
    worktree_revision: u64,
    pub(crate) terminals: HashMap<String, Result<Option<u64>, String>>,
    pub(crate) attached: HashSet<String>,
}

#[derive(Clone, Debug)]
pub struct WorkspaceResponse {
    pub epoch: u64,
    pub document: LayoutDocument,
}

#[derive(Clone)]
pub struct ControlHandle(Arc<ControlInner>);

struct ControlInner {
    commands: async_channel::Sender<Outbound>,
    state: watch::Receiver<ControlState>,
    next_request: AtomicU64,
    stop: watch::Sender<bool>,
    worktrees: watch::Sender<HashSet<PathBuf>>,
}

pub(super) struct Outbound {
    epoch: u64,
    command: ControlCommand,
    reply: Option<oneshot::Sender<Result<ControlEvent, String>>>,
}

impl ControlHandle {
    pub(crate) fn start(
        endpoint: String,
        token: String,
        workspace_session: Option<String>,
    ) -> Self {
        let (commands, receiver) = async_channel::bounded(128);
        let (state, changes) = watch::channel(ControlState::default());
        let (stop, stopped) = watch::channel(false);
        let (worktrees, desired_worktrees) = watch::channel(HashSet::new());
        tokio::spawn(ControlTransport::run(
            endpoint,
            token,
            workspace_session,
            receiver,
            state,
            stopped,
            desired_worktrees,
        ));
        Self(Arc::new(ControlInner {
            commands,
            state: changes,
            next_request: AtomicU64::new(1),
            stop,
            worktrees,
        }))
    }

    pub fn close(&self) {
        self.0.stop.send_replace(true);
        self.0.commands.close();
    }

    pub fn watch_worktrees(&self, projects: HashSet<PathBuf>) {
        self.0.worktrees.send_if_modified(|current| {
            if *current == projects {
                return false;
            }
            *current = projects;
            true
        });
    }

    pub fn subscribe(&self) -> watch::Receiver<ControlState> {
        self.0.state.clone()
    }

    fn request_id(&self) -> Result<u64, String> {
        self.0
            .next_request
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                next.checked_add(1)
            })
            .map_err(|_| "Control request IDs exhausted".into())
    }

    async fn connected(&self) -> Result<u64, String> {
        let mut state = self.subscribe();
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let snapshot = state.borrow_and_update().clone();
                if snapshot.connected {
                    return Ok(snapshot.epoch);
                }
                if self.0.commands.is_closed() {
                    return Err(snapshot
                        .error
                        .unwrap_or_else(|| "Control connection closed".into()));
                }
                state
                    .changed()
                    .await
                    .map_err(|_| "Control connection closed".to_owned())?;
            }
        })
        .await
        .map_err(|_| "Control connection timed out".to_owned())?
    }

    async fn request(&self, epoch: u64, command: ControlCommand) -> Result<ControlEvent, String> {
        let (reply, response) = oneshot::channel();
        self.0
            .commands
            .try_send(Outbound {
                epoch,
                command,
                reply: Some(reply),
            })
            .map_err(|_| "Control queue is busy or disconnected".to_owned())?;
        tokio::time::timeout(Duration::from_secs(15), response)
            .await
            .map_err(|_| "Control request timed out".to_owned())?
            .map_err(|_| "Control connection closed".to_owned())?
    }

    pub async fn send_workspace_command(
        &self,
        command: WorkspaceCommand,
    ) -> Result<WorkspaceResponse, String> {
        let epoch = self.connected().await?;
        let event = self
            .request(
                epoch,
                ControlCommand::Workspace {
                    request_id: self.request_id()?,
                    command,
                },
            )
            .await?;
        match event {
            ControlEvent::WorkspaceResult { document, .. } => {
                Ok(WorkspaceResponse { epoch, document })
            }
            _ => Err("Invalid workspace update response".into()),
        }
    }

    pub(crate) async fn attach(
        &self,
        session_id: String,
        observe: bool,
    ) -> Result<ControlAttachment, String> {
        let epoch = self.connected().await?;
        let event = self
            .request(
                epoch,
                ControlCommand::AttachTerminal {
                    request_id: self.request_id()?,
                    session_id: session_id.clone(),
                    observe,
                },
            )
            .await?;
        match event {
            ControlEvent::TerminalAttached { attachment_id, .. } => Ok(ControlAttachment {
                control: self.clone(),
                epoch,
                session_id,
                id: attachment_id,
            }),
            _ => Err("Invalid terminal attachment response".into()),
        }
    }

    fn send(&self, epoch: u64, command: ControlCommand) -> Result<(), String> {
        let state = self.0.state.borrow();
        if !state.connected || state.epoch != epoch {
            return Err("Control connection changed. Input was not retried".into());
        }
        self.0
            .commands
            .try_send(Outbound {
                epoch,
                command,
                reply: None,
            })
            .map_err(|_| {
                "Control queue is busy. Input delivery is uncertain and will not be retried".into()
            })
    }
}

pub(crate) struct ControlAttachment {
    pub id: String,
    pub session_id: String,
    pub epoch: u64,
    pub control: ControlHandle,
}

impl Drop for ControlAttachment {
    fn drop(&mut self) {
        let _ = self.control.send(
            self.epoch,
            ControlCommand::DetachTerminal {
                request_id: 0,
                session_id: self.session_id.clone(),
                attachment_id: self.id.clone(),
            },
        );
    }
}

impl ControlAttachment {
    fn generation(&self, state: &ControlState) -> Result<Option<Option<u64>>, String> {
        if !state.connected || state.epoch != self.epoch {
            return Err("Control connection closed. Input was not retried".into());
        }
        if !state.attached.contains(&self.id) {
            return Err("Terminal attachment closed".into());
        }
        state.terminals.get(&self.id).cloned().transpose()
    }

    pub async fn initialized(&self) -> Result<Option<u64>, String> {
        let mut changes = self.control.subscribe();
        loop {
            if let Some(generation) = self.generation(&changes.borrow_and_update())? {
                return Ok(generation);
            }
            changes
                .changed()
                .await
                .map_err(|_| "Control connection closed".to_owned())?;
        }
    }

    pub async fn forward(
        &self,
        commands: &async_channel::Receiver<StreamCommand>,
        events: &async_channel::Sender<StreamEvent>,
        mut ready: watch::Receiver<bool>,
    ) -> Result<(), String> {
        let mut changes = self.control.subscribe();
        let mut previous = None;
        loop {
            let state = changes.borrow_and_update().clone();
            let generation = self.generation(&state)?;
            let notification = generation.filter(|_| *ready.borrow() && previous != generation);
            let notify = async {
                if let Some(generation) = notification {
                    events
                        .send(StreamEvent::ControlChanged(generation.is_some()))
                        .await
                        .map_err(|_| "Terminal closed".to_owned())
                } else {
                    std::future::pending().await
                }
            };
            tokio::pin!(notify);
            tokio::select! {
                biased;
                changed = changes.changed() => { changed.map_err(|_| "Control connection closed".to_owned())?; },
                changed = ready.changed() => { changed.map_err(|_| "Terminal closed".to_owned())?; },
                result = &mut notify => { result?; previous = generation; },
                command = commands.recv() => {
                    let command = command.map_err(|_| "Terminal closed".to_owned())?;
                    if !*ready.borrow() { continue; }
                    match command {
                        StreamCommand::TakeControl => self.control.send(self.epoch, ControlCommand::TakeTerminalControl { request_id: 0, session_id: self.session_id.clone(), attachment_id: self.id.clone() })?,
                        StreamCommand::Input { data } => {
                            let Some(Some(generation)) = generation else { continue; };
                            for chunk in data.chunks(MAX_INPUT_BYTES) {
                                self.control.send(self.epoch, ControlCommand::TerminalInput { session_id: self.session_id.clone(), attachment_id: self.id.clone(), generation, data: chunk.to_vec() })?;
                                tokio::task::yield_now().await;
                            }
                        }
                        StreamCommand::Resize { rows, columns } => {
                            let Some(Some(generation)) = generation else { continue; };
                            self.control.send(self.epoch, ControlCommand::TerminalResize { session_id: self.session_id.clone(), attachment_id: self.id.clone(), generation, rows, columns })?;
                        }
                    }
                }
            }
        }
    }
}
