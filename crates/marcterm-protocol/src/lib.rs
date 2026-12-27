//! Terminal wire messages and codecs without transport-specific dependencies.

mod agents;
mod codec;
mod control;
mod tab_id;
mod workspace;
pub use agents::{
    AgentActivity, AgentCatalog, AgentIcon, AgentIconColor, AgentPanel, AgentProfileDefinition,
    AgentProfileDraft, AgentProfileSummary, AgentRole, AgentTarget, LaunchAgentRequest,
    UpdateAgentProfile,
};
pub use tab_id::TabId;
pub use workspace::{
    WorkspaceCommand, WorkspaceLayout, WorkspacePanel, WorkspaceProject, WorkspaceTab,
};

pub use control::{
    CONTROL_PROTOCOL, ControlCommand, ControlError, ControlEvent, LayoutDocument, MAX_ATTACHMENTS,
    MAX_CONTROL_MESSAGE, MAX_INPUT_BYTES, MAX_WORKTREE_SUBSCRIPTIONS, PanelFocus,
};
mod event;

pub use codec::{ConnectionEvent, DecodeError, EncodedFrame, ServerMessage};
pub use event::{SharedTerminalEvent, TerminalEvent};
use serde::{Deserialize, Serialize};

pub const API_PROTOCOL_VERSION: u64 = 7;
pub const BINARY_PROTOCOL: &str = "marcterm.binary.v1";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientCommand {
    Input { data: Vec<u8> },
    Resize { rows: u16, columns: u16 },
    TakeControl,
}
