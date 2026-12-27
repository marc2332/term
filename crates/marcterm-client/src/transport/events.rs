pub use marcterm_protocol::ClientCommand as StreamCommand;

#[derive(Debug)]
pub enum StreamEvent {
    Output(Vec<u8>),
    Resized { rows: u16, columns: u16 },
    Ready,
    ControlChanged(bool),
    Exit(u32),
    Disconnected(String),
}

pub struct TerminalStream {
    pub commands: async_channel::Sender<StreamCommand>,
    pub events: async_channel::Receiver<StreamEvent>,
}

pub struct TerminalEvents {
    receiver: async_channel::Receiver<StreamEvent>,
    pending: Option<StreamEvent>,
}

impl TerminalEvents {
    const MAX_BATCH_BYTES: usize = 64 * 1024;
    const MAX_BATCH_EVENTS: usize = 32;

    pub fn new(receiver: async_channel::Receiver<StreamEvent>) -> Self {
        Self {
            receiver,
            pending: None,
        }
    }

    /// Combines queued output without waiting or crossing a control event.
    pub async fn recv(&mut self) -> Result<StreamEvent, async_channel::RecvError> {
        let event = match self.pending.take() {
            Some(event) => event,
            None => self.receiver.recv().await?,
        };
        let StreamEvent::Output(mut data) = event else {
            return Ok(event);
        };
        for _ in 1..Self::MAX_BATCH_EVENTS {
            if data.len() >= Self::MAX_BATCH_BYTES {
                break;
            }
            let Ok(event) = self.receiver.try_recv() else {
                break;
            };
            match event {
                StreamEvent::Output(next) if next.len() <= Self::MAX_BATCH_BYTES - data.len() => {
                    data.extend_from_slice(&next)
                }
                event => {
                    self.pending = Some(event);
                    break;
                }
            }
        }
        Ok(StreamEvent::Output(data))
    }
}
