use freya::prelude::*;
use marcterm_ui::SettingsSection;

use crate::shell::pages::settings::detail::SettingsDetail;

#[derive(PartialEq)]
pub(in crate::shell) struct Metrics;

impl Component for Metrics {
    fn render(&self) -> impl IntoElement {
        SettingsDetail(SettingsSection::Metrics)
    }
}
