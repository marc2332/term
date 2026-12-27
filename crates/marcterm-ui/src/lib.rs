mod config;
pub mod remote;
mod settings;
mod theme;
mod ui;
pub mod workspace;

pub use config::Config;
pub use remote::DeviceProfile;
pub use settings::{SettingsContent, SettingsSection};
pub use theme::AppTheme;
pub use ui::{AppBackdrop, BotIcon, WorkspaceRow};
pub use workspace::{
    ModalHost, ProgramIcon, RecentProject, TerminalProgress, TerminalStatus, TerminalSurface, state,
};
