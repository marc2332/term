mod add_project;
mod terminal;
mod tree;

pub(in crate::shell) use add_project::AddProject;
pub(in crate::shell) use terminal::{BotTerminalPage, TerminalPage};
pub(in crate::shell) use tree::SessionTree;

use freya::prelude::*;
use freya::radio::use_radio;
use freya::router::Outlet;
use marcterm_ui::ModalHost;
use marcterm_ui::state::AppChannel;
use marcterm_ui::workspace::current_backend;

use crate::shell::{pages::sessions::Sessions, routes::Route};

#[derive(PartialEq)]
pub(in crate::shell) struct WorkspaceView;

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
