use bytes::Bytes;
use serde::{Deserialize, Serialize};

use crate::TerminalEvent;

#[derive(Clone, Debug)]
pub enum EncodedFrame {
    Text(Bytes),
    Binary(Bytes),
}

#[derive(Debug)]
pub struct DecodeError;

impl std::fmt::Display for DecodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Invalid terminal frame")
    }
}

impl std::error::Error for DecodeError {}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ServerMessage {
    Event(TerminalEvent),
    Connection(ConnectionEvent),
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConnectionEvent {
    Ready {
        next_sequence: u64,
        controlling: Option<bool>,
    },
    Control {
        controlling: bool,
    },
}

impl ServerMessage {
    pub fn decode(frame: EncodedFrame, binary: bool) -> Result<Self, DecodeError> {
        match frame {
            EncodedFrame::Text(bytes) => serde_json::from_slice(&bytes).map_err(|_| DecodeError),
            EncodedFrame::Binary(bytes) if binary => {
                let kind = *bytes.first().ok_or(DecodeError)?;
                let sequence = u64::from_be_bytes(
                    bytes
                        .get(1..9)
                        .ok_or(DecodeError)?
                        .try_into()
                        .map_err(|_| DecodeError)?,
                );
                let event = match kind {
                    1 => TerminalEvent::Output {
                        sequence,
                        data: bytes[9..].to_vec(),
                    },
                    2 => {
                        let rows = u16::from_be_bytes(
                            bytes
                                .get(9..11)
                                .ok_or(DecodeError)?
                                .try_into()
                                .map_err(|_| DecodeError)?,
                        );
                        let columns = u16::from_be_bytes(
                            bytes
                                .get(11..13)
                                .ok_or(DecodeError)?
                                .try_into()
                                .map_err(|_| DecodeError)?,
                        );
                        if rows == 0 || columns == 0 || rows > 1000 || columns > 1000 {
                            return Err(DecodeError);
                        }
                        TerminalEvent::Snapshot {
                            sequence,
                            rows,
                            columns,
                            data: bytes[13..].to_vec(),
                        }
                    }
                    _ => return Err(DecodeError),
                };
                Ok(Self::Event(event))
            }
            _ => Err(DecodeError),
        }
    }

    pub fn encode(&self) -> Result<EncodedFrame, serde_json::Error> {
        serde_json::to_vec(self).map(|bytes| EncodedFrame::Text(bytes.into()))
    }
}
