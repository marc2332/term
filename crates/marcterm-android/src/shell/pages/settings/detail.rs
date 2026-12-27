use freya::prelude::*;
use freya::router::RouterContext;
use freya_page::Page;
use marcterm_ui::{SettingsContent, SettingsSection};

use crate::shell::top_bar::TopBar;

#[derive(PartialEq)]
pub(super) struct SettingsDetail(pub(super) SettingsSection);

impl Component for SettingsDetail {
    fn render(&self) -> impl IntoElement {
        let title = match self.0 {
            SettingsSection::Metrics => "Metrics",
            SettingsSection::About => "About",
        };

        Page::new(
            rect()
                .width(Size::fill())
                .padding(12.)
                .child(SettingsContent { section: self.0 }),
        )
        .scroll_body(true)
        .header(TopBar::new(title).back(|_| RouterContext::get().go_back()))
    }
}
