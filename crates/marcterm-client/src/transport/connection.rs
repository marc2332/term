use std::time::Duration;

use futures::{Sink, SinkExt, Stream, StreamExt};
use marcterm_protocol::{ConnectionEvent, EncodedFrame, ServerMessage, TerminalEvent};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::{Error, Message};

use crate::control::ControlAttachment;
use crate::transport::{StreamCommand, StreamEvent};

#[derive(Default)]
pub(super) struct ReplayCursor {
    next_sequence: u64,
}

impl ReplayCursor {
    pub fn next_sequence(&self) -> u64 {
        self.next_sequence
    }

    fn after_event(&self, sequence: u64) -> Result<u64, ConnectionEnd> {
        if sequence != self.next_sequence {
            return Err(ConnectionEnd::Disconnected(
                "Terminal output gap, refusing an invalid restore".into(),
            ));
        }
        Self::after_snapshot(sequence)
    }

    fn after_snapshot(sequence: u64) -> Result<u64, ConnectionEnd> {
        sequence
            .checked_add(1)
            .ok_or_else(|| ConnectionEnd::Disconnected("Invalid terminal frame".into()))
    }

    fn commit(&mut self, sequence: u64) {
        self.next_sequence = sequence;
    }
}

pub(super) enum ConnectionEnd {
    Stopped,
    Exited,
    Disconnected(String),
}

pub(super) struct ConnectionAttempt<Socket> {
    pub socket: Socket,
    pub binary: bool,
}

impl<Socket> ConnectionAttempt<Socket>
where
    Socket: Sink<Message, Error = Error> + Stream<Item = Result<Message, Error>> + Unpin,
{
    pub async fn run(
        self,
        cursor: &mut ReplayCursor,
        commands: &async_channel::Receiver<StreamCommand>,
        events: &async_channel::Sender<StreamEvent>,
        attachment: &ControlAttachment,
    ) -> ConnectionEnd {
        let (mut sink, mut source) = self.socket.split();
        let (ready, initialized) = watch::channel(false);
        let (protocol, replies) = async_channel::bounded(8);
        let end = {
            let reader = Self::read(
                &mut source,
                self.binary,
                cursor,
                attachment,
                &ready,
                events,
                protocol,
            );
            let writer = Self::write(&mut sink, replies);
            let forward = attachment.forward(commands, events, initialized);
            tokio::pin!(reader, writer, forward);
            tokio::select! {
                _ = events.closed() => ConnectionEnd::Stopped,
                end = &mut reader => end,
                end = &mut writer => end,
                error = &mut forward => ConnectionEnd::Disconnected(error.err().unwrap_or_else(|| "Terminal closed".into())),
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(2), sink.close()).await;
        end
    }

    async fn write(
        sink: &mut (impl Sink<Message, Error = Error> + Unpin),
        replies: async_channel::Receiver<Message>,
    ) -> ConnectionEnd {
        loop {
            let Ok(message) = replies.recv().await else {
                return ConnectionEnd::Stopped;
            };
            let failure = if matches!(&message, Message::Pong(_)) {
                "Connection closed. Reconnecting…"
            } else {
                "Input delivery is uncertain. Input will not be retried"
            };
            if !matches!(
                tokio::time::timeout(Duration::from_secs(5), sink.send(message)).await,
                Ok(Ok(()))
            ) {
                return ConnectionEnd::Disconnected(failure.into());
            }
        }
    }

    async fn read(
        source: &mut (impl Stream<Item = Result<Message, Error>> + Unpin),
        binary: bool,
        cursor: &mut ReplayCursor,
        attachment: &ControlAttachment,
        ready: &watch::Sender<bool>,
        events: &async_channel::Sender<StreamEvent>,
        protocol: async_channel::Sender<Message>,
    ) -> ConnectionEnd {
        loop {
            let frame = match source.next().await {
                Some(Ok(Message::Text(text))) => EncodedFrame::Text(text.into()),
                Some(Ok(Message::Binary(bytes))) => EncodedFrame::Binary(bytes),
                Some(Ok(Message::Ping(data))) => {
                    if protocol.try_send(Message::Pong(data)).is_err() {
                        return ConnectionEnd::Disconnected(
                            "Terminal control queue is busy".into(),
                        );
                    }
                    continue;
                }
                Some(Ok(Message::Pong(_))) => continue,
                _ => return ConnectionEnd::Disconnected("Connection closed. Reconnecting…".into()),
            };
            let Ok(frame) = ServerMessage::decode(frame, binary) else {
                return ConnectionEnd::Disconnected("Invalid terminal frame".into());
            };
            let mut ended = false;
            let mut committed_sequence = None;
            let (sequence, event) = match frame {
                ServerMessage::Event(TerminalEvent::Snapshot {
                    sequence,
                    rows,
                    columns,
                    data,
                }) => {
                    committed_sequence = Some(match ReplayCursor::after_snapshot(sequence) {
                        Ok(next) => next,
                        Err(end) => return end,
                    });
                    if events
                        .send(StreamEvent::Resized { rows, columns })
                        .await
                        .is_err()
                    {
                        return ConnectionEnd::Stopped;
                    }
                    (None, StreamEvent::Output(data))
                }
                ServerMessage::Event(TerminalEvent::Output { sequence, data }) => {
                    (Some(sequence), StreamEvent::Output(data))
                }
                ServerMessage::Event(TerminalEvent::Resized {
                    sequence,
                    rows,
                    columns,
                }) => (Some(sequence), StreamEvent::Resized { rows, columns }),
                ServerMessage::Event(TerminalEvent::Exit { sequence, code }) => {
                    ended = true;
                    (Some(sequence), StreamEvent::Exit(code))
                }
                ServerMessage::Event(TerminalEvent::Error { sequence, message }) => {
                    (Some(sequence), StreamEvent::Disconnected(message))
                }
                ServerMessage::Connection(ConnectionEvent::Ready {
                    next_sequence: watermark,
                    controlling: _,
                }) => {
                    if watermark != cursor.next_sequence() {
                        return ConnectionEnd::Disconnected(
                            "Terminal replay sequence mismatch".into(),
                        );
                    }
                    let generation = match attachment.initialized().await {
                        Ok(generation) => generation,
                        Err(error) => return ConnectionEnd::Disconnected(error),
                    };
                    if events
                        .send(StreamEvent::ControlChanged(generation.is_some()))
                        .await
                        .is_err()
                    {
                        return ConnectionEnd::Stopped;
                    }
                    (None, StreamEvent::Ready)
                }
                ServerMessage::Connection(ConnectionEvent::Control { .. }) => continue,
            };
            if let Some(sequence) = sequence {
                committed_sequence = Some(match cursor.after_event(sequence) {
                    Ok(next) => next,
                    Err(end) => return end,
                });
            }
            let initialized = matches!(event, StreamEvent::Ready);
            if events.send(event).await.is_err() {
                return ConnectionEnd::Stopped;
            }
            if initialized {
                ready.send_replace(true);
            }
            // Commit replay progress after the application queue owns the event.
            if let Some(next) = committed_sequence {
                cursor.commit(next);
            }
            if ended {
                return ConnectionEnd::Exited;
            }
        }
    }
}
