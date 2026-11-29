use freya::prelude::*;
use marcterm_client::Connection;

use crate::components::settings::about::AboutView;
use crate::components::settings::metrics::MetricsView;
use crate::components::settings::plugins::PluginsView;

mod about;
mod metrics;
mod plugins;

#[derive(Clone, Copy, PartialEq)]
pub enum SettingsSection {
    Plugins,
    Metrics,
    About,
}

#[derive(PartialEq)]
pub struct SettingsContent {
    pub section: SettingsSection,
    pub connection: Option<Connection>,
}

impl Component for SettingsContent {
    fn render(&self) -> impl IntoElement {
        match (self.section, &self.connection) {
            (SettingsSection::Plugins, Some(connection)) => PluginsView {
                connection: connection.clone(),
            }
            .into_element(),
            (SettingsSection::Plugins, None) => label()
                .text("Connect to a session to see its plugins.")
                .into_element(),
            (SettingsSection::Metrics, _) => MetricsView.into_element(),
            (SettingsSection::About, _) => AboutView.into_element(),
        }
    }
}
