use std::sync::OnceLock;

use bytes::Bytes;
use serde::{Deserialize, Serialize};

use crate::EncodedFrame;

#[derive(Clone, Deserialize, Serialize, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TerminalEvent {
    Snapshot {
        sequence: u64,
        rows: u16,
        columns: u16,
        data: Vec<u8>,
    },
    Output {
        sequence: u64,
        data: Vec<u8>,
    },
    Resized {
        sequence: u64,
        rows: u16,
        columns: u16,
    },
    Exit {
        sequence: u64,
        code: u32,
    },
    Error {
        sequence: u64,
        message: String,
    },
}

impl TerminalEvent {
    pub fn sequence(&self) -> u64 {
        match self {
            Self::Snapshot { sequence, .. }
            | Self::Output { sequence, .. }
            | Self::Resized { sequence, .. }
            | Self::Exit { sequence, .. }
            | Self::Error { sequence, .. } => *sequence,
        }
    }

    pub fn output_bytes(&self) -> usize {
        match self {
            Self::Output { data, .. } => data.len(),
            _ => 0,
        }
    }
}

pub struct SharedTerminalEvent {
    event: TerminalEvent,
    encoded: OnceLock<Result<Bytes, serde_json::Error>>,
    binary: OnceLock<Bytes>,
}

impl SharedTerminalEvent {
    pub fn new(event: TerminalEvent) -> Self {
        Self {
            event,
            encoded: OnceLock::new(),
            binary: OnceLock::new(),
        }
    }

    pub fn event(&self) -> &TerminalEvent {
        &self.event
    }

    pub fn binary_message(&self) -> Result<EncodedFrame, &serde_json::Error> {
        let (kind, sequence, data, size) = match &self.event {
            TerminalEvent::Output { sequence, data } => (1, sequence, data, None),
            TerminalEvent::Snapshot {
                sequence,
                rows,
                columns,
                data,
            } => (2, sequence, data, Some((*rows, *columns))),
            _ => return self.message(),
        };
        let bytes = self.binary.get_or_init(|| {
            let mut bytes = Vec::with_capacity(data.len() + if size.is_some() { 13 } else { 9 });
            bytes.push(kind);
            bytes.extend_from_slice(&sequence.to_be_bytes());
            if let Some((rows, columns)) = size {
                bytes.extend_from_slice(&rows.to_be_bytes());
                bytes.extend_from_slice(&columns.to_be_bytes());
            }
            bytes.extend_from_slice(data);
            bytes.into()
        });
        Ok(EncodedFrame::Binary(bytes.clone()))
    }

    pub fn message(&self) -> Result<EncodedFrame, &serde_json::Error> {
        self.encoded
            .get_or_init(|| serde_json::to_vec(&self.event).map(Into::into))
            .as_ref()
            .map(|text| EncodedFrame::Text(text.clone()))
    }
}
