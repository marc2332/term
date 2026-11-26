mod components;
mod config;
pub mod gestures;
mod profiles;
mod project_loading;
mod session;
mod shortcuts;
mod state;
mod terminal_events;
mod theme;
mod workspace;

use freya::prelude::{EventHandler, State, try_consume_context};

pub use components::app::App;
pub use components::program_icon::ProgramIcon;
pub use config::Config;
pub use profiles::DeviceProfile;

pub mod remote;
pub use remote::ClientApp;

#[derive(Clone, Copy)]
pub struct MobileLayout(pub bool);

impl MobileLayout {
    pub fn get() -> Self {
        try_consume_context().unwrap_or_default()
    }
}

impl Default for MobileLayout {
    fn default() -> Self {
        Self(cfg!(any(
            target_os = "android",
            feature = "simulate-android"
        )))
    }
}

#[derive(Clone, Copy)]
pub struct KeyboardInset(pub State<f32>);

impl KeyboardInset {
    pub fn get() -> Option<Self> {
        try_consume_context()
    }
}

pub(crate) const PAGE_PADDING: f32 = 8.;

pub(crate) const ANDROID_BOTTOM_PADDING: f32 =
    if cfg!(any(target_os = "android", feature = "simulate-android")) {
        40.
    } else {
        0.
    };

#[derive(Clone)]
pub struct KeyboardControl(pub EventHandler<()>);

impl KeyboardControl {
    pub fn get() -> Option<Self> {
        try_consume_context()
    }
}
