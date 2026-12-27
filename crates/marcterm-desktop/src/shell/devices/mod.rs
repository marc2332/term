mod dialog;
mod home;
mod navigation;
pub(super) mod switcher;

pub(super) use dialog::DeviceDialog;
pub(super) use home::DeviceHome;
pub(super) use navigation::ClientNavigation;
pub use navigation::LocalServerLauncher;
