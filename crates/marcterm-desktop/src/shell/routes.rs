use freya::prelude::freya_router;
use freya::router::Routable;
use marcterm_ui::state::TabId;

use crate::shell::{
    ClientView, Lobby,
    devices::{DeviceHome, SessionsPage},
    workspace::{EmptyTab, TabContent, WorkspacePage},
};

#[derive(Clone, Copy, PartialEq, Routable)]
#[rustfmt::skip]
pub(in crate::shell) enum Route {
    #[layout(ClientView)]
        #[layout(Lobby)]
            #[route("/", DeviceHome)]
            Devices,
            #[route("/sessions", SessionsPage)]
            Sessions,
        #[end_layout]
        #[layout(WorkspacePage)]
            #[route("/workspace", EmptyTab)]
            Workspace,
            #[route("/workspace/:tab_id", TabContent)]
            WorkspaceTab { tab_id: TabId },
}

impl Route {
    pub fn is_workspace(self) -> bool {
        matches!(self, Self::Workspace | Self::WorkspaceTab { .. })
    }

    pub fn tab_id(self) -> Option<TabId> {
        match self {
            Self::WorkspaceTab { tab_id } => Some(tab_id),
            _ => None,
        }
    }
}
