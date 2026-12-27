use freya::prelude::*;
use marcterm_ui::SettingsSection;

use crate::shell::pages::settings::detail::SettingsDetail;

#[derive(PartialEq)]
pub(in crate::shell) struct About;

impl Component for About {
    fn render(&self) -> impl IntoElement {
        SettingsDetail(SettingsSection::About)
    }
}
