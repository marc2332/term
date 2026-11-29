mod app;
mod device_dialog;
mod device_home;
mod device_switcher;
mod navigation;
mod panel;
mod sessions;
mod settings;
mod shortcuts;
mod tab_bar;
mod tab_content;
mod titlebar;
mod welcome;

use std::path::PathBuf;

use freya::prelude::*;
use marcterm_ui::remote::{ClientContext, ClientRuntime};
use marcterm_ui::workspace::ServerWorkspace;
use marcterm_ui::{AppBackdrop, AppTheme};

use crate::shell::{
    app::DesktopWorkspace, device_dialog::DeviceDialog, device_home::DeviceHome,
    navigation::ClientNavigation, sessions::SessionHome, titlebar::Titlebar,
};

const PAGE_PADDING: f32 = 8.;

pub use navigation::LocalServerLauncher;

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
            child: ClientView.into_element(),
        }
    }
}

#[derive(PartialEq)]
struct ClientView;

impl Component for ClientView {
    fn render(&self) -> impl IntoElement {
        let navigation = ClientNavigation::provide();
        let context = use_hook(ClientContext::get);
        let home = navigation.is_home();
        let (workspace, error, profiles_loading) = {
            let model = context.read();
            (
                model
                    .current()
                    .filter(|_| !home)
                    .and_then(|device| device.workspace.clone()),
                model.error.clone(),
                model.profiles_loading,
            )
        };
        rect().expanded().child(AppBackdrop).child(
            rect()
                .expanded()
                .vertical()
                .content(Content::flex())
                .color((225, 225, 230))
                .map(error, |el, error| {
                    el.child(rect().padding(10.).background((90, 35, 35)).child(error))
                })
                .child(if let Some(workspace) = workspace {
                    ServerWorkspace {
                        workspace,
                        child: DesktopWorkspace.into_element(),
                    }
                    .into_element()
                } else {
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
                                    if context
                                        .read()
                                        .current()
                                        .is_some_and(|device| device.connection.is_some())
                                        && !home
                                    {
                                        SessionHome { context }.into_element()
                                    } else {
                                        DeviceHome { context }.into_element()
                                    }
                                }),
                        )
                        .into_element()
                })
                .child(
                    rect()
                        .layer(Layer::OverlayLevel(4))
                        .child(DeviceDialog { context }),
                ),
        )
    }
}
