mod dialog;
mod home;
mod navigation;
mod sessions;
pub(super) mod switcher;

pub(super) use dialog::DeviceDialog;
pub(super) use home::DeviceHome;
pub(super) use navigation::ClientNavigation;
pub use navigation::LocalServerLauncher;
pub(super) use sessions::SessionsPage;
