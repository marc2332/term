use std::collections::HashSet;
use std::path::PathBuf;

use crate::{TerminalSize, WorkspaceCommand};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CONTROL_PROTOCOL: &str = "marcterm.control.v1";
pub const MAX_INPUT_BYTES: usize = 4096;
pub const MAX_CONTROL_MESSAGE: usize = 1024 * 1024;
pub const MAX_ATTACHMENTS: usize = 64;
pub const MAX_WORKTREE_SUBSCRIPTIONS: usize = 64;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct LayoutDocument {
    pub revision: u64,
    pub snapshot: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_focus: Option<PanelFocus>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PanelFocus {
    pub revision: u64,
    pub session_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlCommand {
    AttachTerminal {
        request_id: u64,
        session_id: String,
        observe: bool,
    },
    DetachTerminal {
        request_id: u64,
        session_id: String,
        attachment_id: String,
    },
    TerminalInput {
        session_id: String,
        attachment_id: String,
        generation: u64,
        data: Vec<u8>,
    },
    TerminalResize {
        session_id: String,
        attachment_id: String,
        generation: u64,
        #[serde(flatten)]
        size: TerminalSize,
    },
    TakeTerminalControl {
        request_id: u64,
        session_id: String,
        attachment_id: String,
    },
    Workspace {
        request_id: u64,
        command: WorkspaceCommand,
    },
    WatchWorktrees {
        projects: HashSet<PathBuf>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlEvent {
    TerminalAttached {
        request_id: u64,
        session_id: String,
        attachment_id: String,
    },
    TerminalDetached {
        request_id: u64,
        attachment_id: String,
    },
    TerminalControl {
        request_id: Option<u64>,
        session_id: String,
        attachment_id: String,
        generation: Option<u64>,
    },
    Layout {
        document: LayoutDocument,
    },
    WorktreesChanged {
        projects: Vec<PathBuf>,
    },
    WorkspaceResult {
        request_id: u64,
        document: LayoutDocument,
    },
    Error {
        request_id: Option<u64>,
        attachment_id: Option<String>,
        code: ControlError,
        message: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlError {
    InvalidRequest,
    NotFound,
    StaleControl,
    Overloaded,
    Disconnected,
}
