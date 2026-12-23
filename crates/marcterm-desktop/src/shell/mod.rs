mod chrome;
mod devices;
mod routes;
mod settings_window;
mod workspace;

use std::path::PathBuf;

use freya::components::NativeRouterExt;
use freya::prelude::*;
use freya::router::{Outlet, Router, RouterConfig};
use marcterm_ui::remote::{ClientContext, ClientRuntime};
use marcterm_ui::{AppBackdrop, AppTheme};

use self::chrome::Titlebar;
use self::devices::{ClientNavigation, DeviceDialog};
use self::routes::Route;

const PAGE_PADDING: f32 = 8.;

pub use devices::LocalServerLauncher;

#[derive(Clone, PartialEq)]
pub struct DesktopShell {
    pub profile_path: PathBuf,
}

impl Default for DesktopShell {
    fn default() -> Self {
        Self {
            profile_path: dirs::config_dir()
                .or_else(dirs::data_local_dir)
                .unwrap_or_else(|| PathBuf::from("."))
                .join("marcterm/devices.json"),
        }
    }
}

impl Component for DesktopShell {
    fn render(&self) -> impl IntoElement {
        use_init_theme(AppTheme::dark);
        ClientRuntime {
            only_active_worktrees_by_default: false,
            profile_path: self.profile_path.clone(),
            child: Router::<Route>::new(RouterConfig::default).into_element(),
        }
    }
}

#[derive(PartialEq)]
struct ClientView;

impl Component for ClientView {
    fn render(&self) -> impl IntoElement {
        let navigation = ClientNavigation::provide();
        let context = use_hook(ClientContext::get);
        use_side_effect(move || navigation.sync_workspace_route(context));

        let error = context.read().error.clone();

        rect().expanded().native_router().child(AppBackdrop).child(
            rect()
                .expanded()
                .vertical()
                .content(Content::flex())
                .color((225, 225, 230))
                .map(error, |el, error| {
                    el.child(rect().padding(10.).background((90, 35, 35)).child(error))
                })
                .child(Outlet::<Route>::new())
                .child(rect().layer(Layer::OverlayLevel(4)).child(DeviceDialog)),
        )
    }
}

#[derive(PartialEq)]
struct Lobby;

impl Component for Lobby {
    fn render(&self) -> impl IntoElement {
        let context = use_hook(ClientContext::get);

        let profiles_loading = context.read().profiles_loading;

        rect()
            .expanded()
            .vertical()
            .content(Content::flex())
            .overflow(Overflow::Clip)
            .child(
                rect()
                    .expanded()
                    .vertical()
                    .content(Content::flex())
                    .padding(PAGE_PADDING)
                    .child(Titlebar::Standard)
                    .child(if profiles_loading {
                        rect()
                            .expanded()
                            .center()
                            .child("Loading saved devices…")
                            .into_element()
                    } else {
                        Outlet::<Route>::new().into_element()
                    }),
            )
    }
}
