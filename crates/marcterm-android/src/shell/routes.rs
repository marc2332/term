use freya::prelude::*;
use freya::router::*;
use marcterm_ui::state::TabId;

use crate::shell::{
    ClientView,
    navigation_bar::NavDestination,
    pages::{
        devices::{Devices, NewDeviceEditor, SavedDeviceEditor},
        sessions::Sessions,
        settings::{About, Metrics, Settings},
        workspace::{AddProject, BotTerminalPage, SessionTree, TerminalPage, WorkspaceView},
    },
};

#[derive(Clone, PartialEq, Routable)]
#[rustfmt::skip]
pub(super) enum Route {
    #[layout(ClientView)]
        #[route("/", Devices)]
        Devices,
        #[route("/sessions", Sessions)]
        Sessions,
        #[route("/device/add", NewDeviceEditor)]
        AddDevice,
        #[route("/device/edit/:id", SavedDeviceEditor)]
        EditDevice { id: String },
        #[layout(WorkspaceView)]
            #[route("/session", SessionTree)]
            Session,
            #[route("/session/terminal", TerminalPage)]
            Terminal,
            #[route("/session/bot/:panel_id", BotTerminalPage)]
            BotPanel { panel_id: TabId },
            #[route("/session/project/add", AddProject)]
            AddProject,
        #[end_layout]
        #[route("/settings", Settings)]
        Settings,
        #[route("/settings/metrics", Metrics)]
        Metrics,
        #[route("/settings/about", About)]
        About,
}

impl Route {
    pub fn destination(&self) -> Option<NavDestination> {
        match self {
            Self::Devices => Some(NavDestination::Devices),
            Self::Sessions => Some(NavDestination::Sessions),
            Self::AddDevice | Self::EditDevice { .. } => None,
            Self::Session | Self::AddProject => Some(NavDestination::Session),
            Self::Terminal | Self::BotPanel { .. } => None,
            Self::Settings | Self::Metrics | Self::About => Some(NavDestination::Settings),
        }
    }

    pub fn select_destination(&self, destination: NavDestination) {
        let active = self.destination();
        if active == Some(destination) {
            return;
        }

        let router = RouterContext::get();
        let target = destination.route();
        if target == Self::Settings {
            router.push(target);
        } else if active == Some(NavDestination::Settings) {
            while router.current::<Self>().destination() == Some(NavDestination::Settings)
                && router.can_go_back()
            {
                router.go_back();
            }
            if router.current::<Self>().destination() != Some(destination) {
                router.replace(target);
            }
        } else if target == Self::Devices && router.can_go_back() {
            router.go_back();
        } else if *self == Self::Devices {
            router.push(target);
        } else {
            router.replace(target);
        }
    }

    pub fn workspace(&self) -> bool {
        matches!(
            self,
            Self::Session | Self::Terminal | Self::BotPanel { .. } | Self::AddProject
        )
    }
}
