use freya::prelude::*;
use freya::radio::use_radio;
use freya::router::*;
use marcterm_ui::ModalHost;
use marcterm_ui::state::AppChannel;
use marcterm_ui::workspace::current_backend;

use crate::shell::{
    ClientView,
    add_project::AddProject,
    device_editor::{NewDeviceEditor, SavedDeviceEditor},
    entry::Devices,
    navigation_bar::NavDestination,
    session_tree::SessionTree,
    sessions::Sessions,
    settings::{About, Metrics, Plugins, Settings},
    terminal::TerminalPage,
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
            #[route("/session/project/add", AddProject)]
            AddProject,
        #[end_layout]
        #[route("/settings", Settings)]
        Settings,
        #[route("/settings/plugins", Plugins)]
        Plugins,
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
            Self::Terminal => None,
            Self::Settings | Self::Plugins | Self::Metrics | Self::About => {
                Some(NavDestination::Settings)
            }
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
        matches!(self, Self::Session | Self::Terminal | Self::AddProject)
    }
}

#[derive(PartialEq)]
struct WorkspaceView;

impl Component for WorkspaceView {
    fn render(&self) -> impl IntoElement {
        let backend = use_hook(current_backend);
        if backend.is_none() {
            return Sessions.into_element();
        }

        rect()
            .expanded()
            .vertical()
            .content(Content::flex())
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::flex(1.))
                    .child(Outlet::<Route>::new()),
            )
            .child(WorkspaceChrome)
            .into_element()
    }
}

#[derive(PartialEq)]
struct WorkspaceChrome;

impl Component for WorkspaceChrome {
    fn render(&self) -> impl IntoElement {
        let radio = use_radio(AppChannel::Tabs);
        rect()
            .width(Size::fill())
            .child(rect().layer(Layer::OverlayLevel(3)).child(ModalHost))
            .map(radio.read().notice.clone(), |el, notice| {
                el.child(rect().padding(8.).child(notice))
            })
    }
}
