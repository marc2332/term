use freya::prelude::*;
use freya::radio::use_radio;
use freya::router::RouterContext;
use freya_page::Page;
use marcterm_ui::state::{AppChannel, TabId};

use crate::shell::pages::workspace::terminal::{controls::TerminalControls, panel::Panel};
use crate::shell::top_bar::TopBar;

#[derive(PartialEq)]
pub(in crate::shell) struct BotTerminalPage {
    pub panel_id: TabId,
}

impl Component for BotTerminalPage {
    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.panel_id)
    }

    fn render(&self) -> impl IntoElement {
        let radio = use_radio(AppChannel::Tabs);
        let router = use_hook(RouterContext::get);

        let state = radio.read();
        let target = state
            .agent_panel(self.panel_id)
            .and_then(|(tab, panel_id)| {
                let leaf = tab.panels.leaf(panel_id)?;
                let title = leaf.agent()?.display_title().to_owned();
                let handle = leaf.leaf_handle()?.clone();
                Some((
                    title,
                    Panel {
                        panel_id,
                        tab_id: tab.id,
                        handle,
                        font_size: state.font_size,
                        font_family: state.font_family.clone(),
                    },
                ))
            });
        let on_back = move |_| router.go_back();

        if let Some((title, panel)) = target {
            let controls = TerminalControls {
                handle: panel.handle.clone(),
            };
            Page::new(panel)
                .header(TopBar::new(title).back(on_back))
                .footer(controls)
                .into_element()
        } else {
            Page::new(
                rect()
                    .expanded()
                    .center()
                    .child("Bot panel is no longer open"),
            )
            .header(TopBar::new("Bot panel").back(on_back))
            .into_element()
        }
    }
}
