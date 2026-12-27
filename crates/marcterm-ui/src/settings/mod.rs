use freya::prelude::*;

use crate::settings::about::AboutView;
use crate::settings::metrics::MetricsView;

mod about;
mod metrics;

#[derive(Clone, Copy, PartialEq)]
pub enum SettingsSection {
    Metrics,
    About,
}

#[derive(PartialEq)]
pub struct SettingsContent {
    pub section: SettingsSection,
}

impl Component for SettingsContent {
    fn render(&self) -> impl IntoElement {
        match self.section {
            SettingsSection::Metrics => MetricsView.into_element(),
            SettingsSection::About => AboutView.into_element(),
        }
    }
}
