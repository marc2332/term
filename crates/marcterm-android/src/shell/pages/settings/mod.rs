mod about;
mod detail;
mod metrics;
mod overview;
mod plugins;

pub(in crate::shell) use about::About;
pub(in crate::shell) use metrics::Metrics;
pub(in crate::shell) use overview::Settings;
pub(in crate::shell) use plugins::Plugins;
