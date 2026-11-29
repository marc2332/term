use freya::prelude::*;
use freya::radio::use_radio;
use freya::router::*;
use freya_page::Page;
use marcterm_ui::remote::{ClientContext, DeviceForm};
use marcterm_ui::state::AppChannel;
use marcterm_ui::workspace::current_backend;
use marcterm_ui::{DeviceProfile, ModalHost};

use crate::shell::{
    ClientView,
    add_project::AddProject,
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
struct NewDeviceEditor;

impl Component for NewDeviceEditor {
    fn render(&self) -> impl IntoElement {
        DeviceEditor {
            profile: DeviceProfile::default(),
        }
    }
}

#[derive(PartialEq)]
struct SavedDeviceEditor {
    id: String,
}

impl Component for SavedDeviceEditor {
    fn render(&self) -> impl IntoElement {
        let client = use_hook(ClientContext::get);
        let model = client.read();
        match model.device(&self.id) {
            Some(device) => DeviceEditor {
                profile: device.profile.clone(),
            }
            .into_element(),
            None => {
                let on_press = |_| RouterContext::get().go_back();

                Button::new()
                    .on_press(on_press)
                    .child("Device not found. Go back")
                    .into_element()
            }
        }
    }
}

#[derive(PartialEq)]
struct DeviceEditor {
    profile: DeviceProfile,
}

impl Component for DeviceEditor {
    fn render(&self) -> impl IntoElement {
        let client = use_hook(ClientContext::get);

        let on_cancel = (|()| RouterContext::get().go_back()).into();
        let on_connected = EventHandler::new_current(|()| {
            let router = RouterContext::get();
            router.go_back();
            if router.current::<Route>() != Route::Sessions {
                router.push(Route::Sessions);
            }
        });

        Page::new(DeviceForm {
            context: client,
            profile: self.profile.clone(),
            on_cancel,
            on_connected,
        })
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
