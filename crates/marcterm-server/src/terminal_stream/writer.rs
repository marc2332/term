use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::ws::Message;
use futures::{Sink, SinkExt};
use marcterm_protocol::{ConnectionEvent, EncodedFrame, ServerMessage};
use tokio::sync::{broadcast, watch};

use crate::sessions::{ControllerLease, SharedTerminalEvent, TerminalEvent};
use crate::terminal_stream::TerminalConnection;

pub(super) struct OutputWriter<'connection, Output> {
    pub sink: &'connection mut Output,
    pub connection: &'connection TerminalConnection,
    pub replay: Vec<TerminalEvent>,
    pub receiver: broadcast::Receiver<Arc<SharedTerminalEvent>>,
    pub next_sequence: u64,
    pub ownership: watch::Receiver<Option<Arc<ControllerLease>>>,
    pub ready: watch::Sender<bool>,
    pub last_received: watch::Receiver<Instant>,
    pub protocol: async_channel::Receiver<Message>,
}

impl<Output> OutputWriter<'_, Output>
where
    Output: Sink<Message> + Unpin,
{
    pub async fn run(&mut self) -> Option<&'static str> {
        for event in std::mem::take(&mut self.replay) {
            if !self.connection.auth.valid(&self.connection.token).await {
                return None;
            }
            let exited = matches!(event, TerminalEvent::Exit { .. });
            let event = SharedTerminalEvent::new(event);
            let Ok(message) = EventBatch::event(&event, self.connection.binary) else {
                return None;
            };
            if !self.send(message).await || exited {
                return None;
            }
        }
        if !self
            .connection_message(ConnectionEvent::Ready {
                next_sequence: self.next_sequence,
                controlling: Some(self.controlling()),
            })
            .await
        {
            return None;
        }
        self.ready.send_replace(true);

        let mut heartbeat = tokio::time::interval(Duration::from_secs(10));
        let mut batch = EventBatch::default();
        loop {
            tokio::select! {
                reply = self.protocol.recv() => {
                    let Ok(reply) = reply else { return None; };
                    if !self.send(reply).await { return None; }
                }
                changed = self.ownership.changed() => {
                    if changed.is_err() { return None; }
                    if self.connection.binding.is_none() && !self.connection_message(ConnectionEvent::Control { controlling: self.controlling() }).await { return None; }
                }
                _ = heartbeat.tick() => {
                    let inactive = self.last_received.borrow().elapsed() > Duration::from_secs(60);
                    if inactive || !self.connection.auth.valid(&self.connection.token).await {
                        return None;
                    }
                    if !self.send(Message::Ping(Vec::new().into())).await { return None; }
                }
                event = self.receiver.recv() => {
                    match event {
                        Ok(event) => {
                            if !self.connection.auth.valid(&self.connection.token).await { return None; }
                            if let Err(reason) = batch.collect(event, &mut self.receiver, self.connection.binary) { return Some(reason); }
                            if !batch.send(self.sink).await || batch.exited { return None; }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => return Some("Terminal output lagged, reconnect to resume"),
                        Err(_) => return None,
                    }
                }
            }
        }
    }

    fn controlling(&self) -> bool {
        self.ownership
            .borrow()
            .as_ref()
            .is_some_and(|lease| lease.is_active())
    }

    async fn connection_message(&mut self, event: ConnectionEvent) -> bool {
        let Ok(frame) = ServerMessage::Connection(event).encode() else {
            return false;
        };
        let Ok(message) = EventBatch::message(frame) else {
            return false;
        };
        self.send(message).await
    }

    async fn send(&mut self, message: Message) -> bool {
        matches!(
            tokio::time::timeout(Duration::from_secs(10), self.sink.send(message)).await,
            Ok(Ok(()))
        )
    }
}

#[derive(Default)]
struct EventBatch {
    messages: Vec<Message>,
    exited: bool,
}

impl EventBatch {
    fn message(frame: EncodedFrame) -> Result<Message, &'static str> {
        match frame {
            EncodedFrame::Text(bytes) => bytes
                .try_into()
                .map(Message::Text)
                .map_err(|_| "Cannot encode terminal output"),
            EncodedFrame::Binary(bytes) => Ok(Message::Binary(bytes)),
        }
    }

    fn event(event: &SharedTerminalEvent, binary: bool) -> Result<Message, &'static str> {
        let frame = if binary {
            event.binary_message()
        } else {
            event.message()
        }
        .map_err(|_| "Cannot encode terminal output")?;
        Self::message(frame)
    }

    fn collect(
        &mut self,
        first: Arc<SharedTerminalEvent>,
        receiver: &mut broadcast::Receiver<Arc<SharedTerminalEvent>>,
        binary: bool,
    ) -> Result<(), &'static str> {
        self.messages.clear();
        self.exited = false;
        let mut event = first;
        let mut bytes = 0;
        loop {
            let message = Self::event(&event, binary)?;
            bytes += match &message {
                Message::Text(text) => text.len(),
                Message::Binary(data) => data.len(),
                _ => 0,
            };
            self.exited = matches!(event.event(), TerminalEvent::Exit { .. });
            self.messages.push(message);
            if self.exited || self.messages.len() >= 32 || bytes >= 65536 {
                return Ok(());
            }
            match receiver.try_recv() {
                Ok(next) => event = next,
                Err(broadcast::error::TryRecvError::Lagged(_)) => {
                    return Err("Terminal output lagged, reconnect to resume");
                }
                Err(_) => return Ok(()),
            }
        }
    }

    async fn send(&mut self, sink: &mut (impl Sink<Message> + Unpin)) -> bool {
        matches!(
            tokio::time::timeout(Duration::from_secs(10), async {
                for message in self.messages.drain(..) {
                    sink.feed(message).await?;
                }
                sink.flush().await
            })
            .await,
            Ok(Ok(()))
        )
    }
}
