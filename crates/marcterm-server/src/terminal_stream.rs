mod writer;

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::ws::{CloseFrame, Message};
use futures::{Sink, SinkExt, Stream, StreamExt};
use marcterm_protocol::ClientCommand;
use tokio::sync::{broadcast, watch};

use crate::auth::Auth;
use crate::control::OutputBinding;
use crate::sessions::{ControllerLease, Session, SharedTerminalEvent, TerminalEvent};
use crate::terminal_stream::writer::OutputWriter;

pub type TerminalSubscription = (
    Vec<TerminalEvent>,
    broadcast::Receiver<Arc<SharedTerminalEvent>>,
);

pub struct TerminalConnection {
    session: Arc<Session>,
    auth: Arc<Auth>,
    token: Arc<str>,
    observe: bool,
    binary: bool,
    binding: Option<OutputBinding>,
}

impl TerminalConnection {
    pub fn new(
        session: Arc<Session>,
        auth: Arc<Auth>,
        token: Arc<str>,
        observe: bool,
        binary: bool,
    ) -> Self {
        Self {
            session,
            auth,
            token,
            observe,
            binary,
            binding: None,
        }
    }

    pub(crate) fn with_binding(mut self, binding: Option<OutputBinding>) -> Self {
        self.binding = binding;
        self
    }

    /// Drives a WebSocket with independently polled, connection-scoped I/O.
    pub async fn run<Socket, ReadError>(
        self,
        socket: Socket,
        subscription: TerminalSubscription,
        from: u64,
    ) where
        Socket: Sink<Message> + Stream<Item = Result<Message, ReadError>> + Unpin,
    {
        let (mut sink, mut source) = socket.split();
        let (replay, receiver) = subscription;
        let next_sequence = replay
            .last()
            .map(|event| event.sequence() + 1)
            .unwrap_or(from);
        let changes = self.session.control_changes();
        let lease = if self.observe || self.binding.is_some() {
            None
        } else {
            match self.session.control_if_available() {
                Ok(lease) => lease.map(Arc::new),
                Err(_) => return,
            }
        };
        let (ownership, controlling) = if let Some(binding) = &self.binding {
            (binding.0.ownership.clone(), binding.0.ownership.subscribe())
        } else {
            watch::channel(lease)
        };
        let stopped = async {
            match &self.binding {
                Some(binding) => binding.0.wait_stopped().await,
                None => std::future::pending().await,
            }
        };
        let (ready, initialized) = watch::channel(false);
        let (last_received, activity) = watch::channel(Instant::now());
        let (protocol, replies) = async_channel::bounded(8);
        let reason = {
            let mut writer = OutputWriter {
                sink: &mut sink,
                connection: &self,
                replay,
                receiver,
                next_sequence,
                ownership: controlling,
                ready,
                last_received: activity,
                protocol: replies,
            };
            let reader = self.read(
                &mut source,
                initialized,
                changes,
                &ownership,
                &last_received,
                protocol,
            );
            tokio::pin!(reader);
            tokio::select! {
                reason = writer.run() => reason,
                _ = &mut reader => None,
                _ = stopped => None,
            }
        };
        if let Some(binding) = &self.binding {
            binding.0.stop();
        }
        ownership.send_replace(None);
        let frame = reason.map(|reason| CloseFrame {
            code: 1013,
            reason: reason.into(),
        });
        let _ =
            tokio::time::timeout(Duration::from_secs(2), sink.send(Message::Close(frame))).await;
    }

    async fn read<ReadError>(
        &self,
        source: &mut (impl Stream<Item = Result<Message, ReadError>> + Unpin),
        mut ready: watch::Receiver<bool>,
        mut changes: watch::Receiver<()>,
        ownership: &watch::Sender<Option<Arc<ControllerLease>>>,
        last_received: &watch::Sender<Instant>,
        protocol: async_channel::Sender<Message>,
    ) {
        let initialized = *ready.borrow();
        if !initialized && ready.changed().await.is_err() {
            return;
        }
        if let Some(binding) = &self.binding
            && !binding.0.finish_replay()
        {
            return;
        }
        loop {
            tokio::select! {
                changed = changes.changed(), if self.binding.is_none() => {
                    if changed.is_err() { return; }
                    let current = ownership.borrow().clone();
                    let lease = if current.as_ref().is_some_and(|lease| lease.is_active()) {
                        current
                    } else if self.observe {
                        None
                    } else {
                        match self.session.control_if_available() {
                            Ok(lease) => lease.map(Arc::new),
                            Err(_) => return,
                        }
                    };
                    ownership.send_replace(lease);
                }
                message = source.next() => {
                    last_received.send_replace(Instant::now());
                    match message {
                        Some(Ok(Message::Text(text))) => {
                            if self.binding.is_some() { return; }
                            if !self.auth.valid(&self.token).await { return; }
                            let Ok(command) = serde_json::from_str::<ClientCommand>(&text) else { return; };
                            let controller = ownership.borrow().clone();
                            match command {
                                ClientCommand::TakeControl => {
                                    let session = self.session.clone();
                                    match tokio::task::spawn_blocking(move || session.take_control()).await {
                                        Ok(Ok(controller)) => { ownership.send_replace(Some(Arc::new(controller))); }
                                        _ => return,
                                    }
                                }
                                ClientCommand::Input { data } => {
                                    if let Some(controller) = controller
                                        && !matches!(tokio::task::spawn_blocking(move || controller.write(&data)).await, Ok(Ok(_))) {
                                        return;
                                    }
                                }
                                ClientCommand::Resize { rows, columns } => {
                                    if let Some(controller) = controller
                                        && !matches!(tokio::task::spawn_blocking(move || controller.resize(rows, columns)).await, Ok(Ok(_))) {
                                        return;
                                    }
                                }
                            }
                        }
                        Some(Ok(Message::Ping(bytes))) => {
                            if protocol.try_send(Message::Pong(bytes)).is_err() { return; }
                        }
                        Some(Ok(Message::Pong(_))) => {}
                        _ => return,
                    }
                }
            }
        }
    }
}
