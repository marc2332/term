mod device_dialog;
mod device_home;
mod device_switcher;
mod sessions;

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use futures::future::{Either, select};

use freya::prelude::*;
use marcterm_client::{Connection, WorkspaceSessionInfo};
use marcterm_secrets::{ExposeSecret, SecretString, Secrets};
use sessions::SessionHome;

use crate::components::app::AppBackdrop;
use crate::components::titlebar::Titlebar;
use crate::theme::AppTheme;
use crate::workspace::{ServerWorkspace, WorkspaceContext};
use crate::{ANDROID_BOTTOM_PADDING, DeviceProfile, PAGE_PADDING};
use device_dialog::DeviceDialog;
use device_home::DeviceHome;
pub use device_switcher::DevicePicker;

#[derive(Clone)]
pub struct LocalServerLauncher(
    pub std::sync::Arc<dyn Fn() -> Result<(DeviceProfile, SecretString), String> + Send + Sync>,
);

impl LocalServerLauncher {
    pub fn get() -> Option<Self> {
        try_consume_context()
    }
}

struct ConnectedDevice {
    profile: DeviceProfile,
    connection: Connection,
    sessions: Vec<WorkspaceSessionInfo>,
}

impl ConnectedDevice {
    async fn connect(mut profile: DeviceProfile, api_key: &str) -> Result<Self, String> {
        profile.normalize()?;
        let connection =
            Connection::connect(&profile.endpoint, api_key, profile.server_id()).await?;
        if profile.id.is_empty() {
            profile.id = connection.server_id().to_owned();
        }
        let loaded = connection.workspace_sessions().await.map_err(String::from);
        let sessions = match loaded {
            Ok(loaded) => loaded,
            Err(error) => {
                let _ = connection.logout().await;
                return Err(error);
            }
        };
        Ok(Self {
            profile,
            connection,
            sessions,
        })
    }
}

pub struct ClientDevice {
    pub profile: DeviceProfile,
    pub connection: Option<Connection>,
    pub workspace: Option<Rc<WorkspaceContext>>,
    pub sessions: Vec<WorkspaceSessionInfo>,
    pub status: String,
    generation: usize,
}

pub struct ClientModel {
    pub devices: Vec<ClientDevice>,
    pub selected: Option<String>,
    pub home: bool,
    pub dialog: Option<DeviceProfile>,
    pub dialog_generation: usize,
    pub error: Option<String>,
    pub local_starting: bool,
    pub profile_path: PathBuf,
    secrets: Option<Secrets>,
    profiles_loading: bool,
    profile_writes: tokio::sync::watch::Sender<Option<Vec<DeviceProfile>>>,
}

impl ClientModel {
    fn new(
        profile_path: PathBuf,
        profile_writes: tokio::sync::watch::Sender<Option<Vec<DeviceProfile>>>,
    ) -> Self {
        Self {
            devices: Vec::new(),
            selected: None,
            home: true,
            dialog: None,
            dialog_generation: 0,
            error: None,
            local_starting: false,
            profile_path,
            secrets: None,
            profiles_loading: true,
            profile_writes,
        }
    }

    fn loaded_profiles(&mut self, result: Result<Vec<DeviceProfile>, String>) {
        match result {
            Ok(profiles) => {
                self.devices = profiles
                    .into_iter()
                    .map(|profile| ClientDevice {
                        status: if profile.id.ends_with(":local") {
                            "Not connected".into()
                        } else {
                            "API key required".into()
                        },
                        profile,
                        connection: None,
                        workspace: None,
                        sessions: Vec::new(),
                        generation: 0,
                    })
                    .collect();
            }
            Err(error) => self.error = Some(error),
        }
        self.profiles_loading = false;
    }

    pub fn device(&self, id: &str) -> Option<&ClientDevice> {
        self.devices.iter().find(|device| device.profile.id == id)
    }

    pub fn device_mut(&mut self, id: &str) -> Option<&mut ClientDevice> {
        self.devices
            .iter_mut()
            .find(|device| device.profile.id == id)
    }

    pub fn current(&self) -> Option<&ClientDevice> {
        self.selected.as_deref().and_then(|id| self.device(id))
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct ClientContext(pub State<ClientModel>);

impl ClientContext {
    pub fn get() -> Self {
        consume_context()
    }

    pub fn try_get() -> Option<Self> {
        try_consume_context()
    }

    pub fn run_local_server(mut self, launcher: LocalServerLauncher) {
        if self.0.peek().local_starting {
            return;
        }
        {
            let mut model = self.0.write();
            model.local_starting = true;
            model.error = None;
        }
        spawn_in_window(async move {
            let result = async {
                let (profile, secret) = blocking::unblock(move || launcher.0()).await?;
                ConnectedDevice::connect(profile, secret.expose_secret()).await
            }
            .await;
            self.0.write().local_starting = false;
            match result {
                Ok(connected) => self.attach(connected, true),
                Err(error) => {
                    self.0.write().error = Some(format!("Could not run local server: {error}"))
                }
            }
        });
    }

    pub fn add_device(mut self) {
        let mut model = self.0.write();
        model.dialog_generation += 1;
        model.dialog = Some(DeviceProfile::default());
    }

    pub fn select(mut self, id: String) {
        let profile = {
            let mut model = self.0.write();
            let Some(device) = model.device(&id) else {
                return;
            };
            let profile = device.connection.is_none().then(|| device.profile.clone());
            model.selected = Some(id.clone());
            model.home = false;
            profile
        };
        if let Some(profile) = profile {
            self.reconnect(profile, true);
        } else {
            self.refresh(id);
        }
    }

    fn reconnect(mut self, profile: DeviceProfile, show_dialog: bool) {
        if profile.id.ends_with(":local") {
            if let Some(launcher) = LocalServerLauncher::get() {
                self.run_local_server(launcher);
                return;
            }
        }
        let secrets = self.0.peek().secrets.clone();
        let generation = {
            let mut model = self.0.write();
            let Some(device) = model.device_mut(&profile.id) else {
                return;
            };
            device.generation += 1;
            device.status = "Reading saved API key…".into();
            device.generation
        };
        spawn_in_window(async move {
            let original = profile.clone();
            let result = async {
                let Some(secrets) = secrets else {
                    return Ok(None);
                };
                let id = profile.id.clone();
                let loading = blocking::unblock(move || secrets.load(&id));
                let secret = match select(
                    Box::pin(loading),
                    Box::pin(async_io::Timer::after(Duration::from_secs(5))),
                )
                .await
                {
                    Either::Left((result, _)) => result.map_err(|error| error.to_string())?,
                    Either::Right(_) => {
                        return Err(
                            "Saved API key timed out. Unlock your keyring or enter the key again."
                                .into(),
                        );
                    }
                };
                let Some(secret) = secret else {
                    return Ok(None);
                };
                {
                    let mut model = self.0.write();
                    let Some(device) = model.device_mut(&profile.id).filter(|device| {
                        device.generation == generation && device.connection.is_none()
                    }) else {
                        return Ok(None);
                    };
                    device.status = "Connecting…".into();
                }
                ConnectedDevice::connect(profile, secret.expose_secret())
                    .await
                    .map(Some)
            }
            .await;
            let current = self.0.peek().device(&original.id).is_some_and(|device| {
                device.generation == generation && device.connection.is_none()
            });
            if !current {
                if let Ok(Some(connected)) = result {
                    let _ = connected.connection.logout().await;
                }
                return;
            }
            match result {
                Ok(Some(connected)) => self.attach(connected, false),
                result => {
                    let mut model = self.0.write();
                    if let Some(device) = model.device_mut(&original.id) {
                        device.status = match result {
                            Err(error) => error,
                            _ => "API key required".into(),
                        };
                    }
                    if show_dialog && model.selected.as_ref() == Some(&original.id) {
                        model.dialog_generation += 1;
                        model.dialog = Some(original);
                    }
                }
            }
        });
    }

    fn attach(mut self, connected: ConnectedDevice, select: bool) {
        let ConnectedDevice {
            profile,
            connection,
            sessions,
        } = connected;
        let id = profile.id.clone();
        let previous = {
            let mut model = self.0.write();
            let previous = model
                .devices
                .iter()
                .position(|device| device.profile.id == id)
                .map(|index| model.devices.remove(index));
            let generation = previous.as_ref().map_or(0, |device| device.generation + 1);
            model.devices.push(ClientDevice {
                profile,
                connection: Some(connection),
                workspace: None,
                sessions,
                status: "Connected".into(),
                generation,
            });
            if select {
                model.selected = Some(id);
                model.home = false;
                model.dialog = None;
                model.dialog_generation += 1;
            }
            previous
        };
        if let Some(previous) = previous {
            if let Some(workspace) = previous.workspace {
                workspace.disconnect();
            }
            if let Some(connection) = previous.connection {
                spawn_in_window(async move {
                    let _ = connection.logout().await;
                });
            }
        }
        self.persist();
    }

    fn remember(mut self, id: String, secret: SecretString) {
        let Some(secrets) = self.0.peek().secrets.clone() else {
            self.0.write().error = Some(
                "Connected, but secure storage is unavailable. The API key was not saved.".into(),
            );
            return;
        };
        spawn_in_window(async move {
            let saved_id = id.clone();
            let saved_secrets = secrets.clone();
            let result =
                blocking::unblock(move || saved_secrets.save(&saved_id, secret.expose_secret()))
                    .await;
            if self.0.peek().device(&id).is_none() {
                let _ = blocking::unblock(move || secrets.delete(&id)).await;
            } else if let Err(error) = result {
                self.0.write().error = Some(format!(
                    "Connected, but the API key could not be saved: {error}"
                ));
            }
        });
    }

    pub fn refresh(mut self, id: String) {
        let Some(connection) = self
            .0
            .peek()
            .device(&id)
            .and_then(|device| device.connection.clone())
        else {
            return;
        };
        spawn_in_window(async move {
            let original = connection.clone();
            let result = connection.workspace_sessions().await;
            let reconnect = {
                let mut model = self.0.write();
                let Some(device) = model
                    .device_mut(&id)
                    .filter(|device| device.connection.as_ref() == Some(&original))
                else {
                    return;
                };
                match result {
                    Ok(sessions) => {
                        device.sessions = sessions;
                        device.status = "Connected".into();
                        None
                    }
                    Err(error) => {
                        let expired = error.is_unauthorized();
                        device.status = error.to_string();
                        if expired {
                            if let Some(workspace) = device.workspace.take() {
                                workspace.disconnect();
                            }
                            device.connection = None;
                            Some(device.profile.clone())
                        } else {
                            None
                        }
                    }
                }
            };
            if let Some(profile) = reconnect {
                self.reconnect(profile, false);
            }
        });
    }

    pub fn disconnect(mut self, id: String) {
        let connection = {
            let mut model = self.0.write();
            let Some(device) = model.device_mut(&id) else {
                return;
            };
            if let Some(workspace) = device.workspace.take() {
                workspace.disconnect();
            }
            device.generation += 1;
            device.status = "Disconnected".into();
            device.connection.take()
        };
        if let Some(connection) = connection {
            spawn_in_window(async move {
                let _ = connection.logout().await;
            });
        }
    }

    pub fn forget(mut self, id: String) {
        self.disconnect(id.clone());
        if let Some(secrets) = self.0.peek().secrets.clone() {
            let forgotten_id = id.clone();
            spawn_in_window(async move {
                if let Err(error) = blocking::unblock(move || secrets.delete(&forgotten_id)).await {
                    self.0.write().error =
                        Some(format!("Could not remove the saved API key: {error}"));
                }
            });
        }
        {
            let mut model = self.0.write();
            model.devices.retain(|device| device.profile.id != id);
            if model.selected.as_ref() == Some(&id) {
                model.selected = None;
                model.home = true;
            }
        }
        self.persist();
    }

    fn persist(self) {
        let model = self.0.peek();
        let profiles = model
            .devices
            .iter()
            .map(|device| device.profile.clone())
            .collect();
        model.profile_writes.send_replace(Some(profiles));
    }
}

#[derive(Clone, PartialEq)]
pub struct ClientApp {
    pub profile_path: PathBuf,
}

impl Default for ClientApp {
    fn default() -> Self {
        Self {
            profile_path: dirs::config_dir()
                .or_else(dirs::data_local_dir)
                .unwrap_or_else(|| PathBuf::from("."))
                .join("marcterm/devices.json"),
        }
    }
}

impl Component for ClientApp {
    fn render(&self) -> impl IntoElement {
        use_init_theme(AppTheme::dark);
        let path = self.profile_path.clone();
        let (profile_writes, mut pending_profiles) = use_hook(|| tokio::sync::watch::channel(None));
        let mut model = use_state(move || ClientModel::new(path, profile_writes));
        let context = ClientContext(model);
        use_provide_context(move || context);
        use_hook(move || {
            spawn_in_window(async move {
                while pending_profiles.changed().await.is_ok() {
                    let profiles = pending_profiles.borrow_and_update().clone();
                    let Some(profiles) = profiles else {
                        continue;
                    };
                    let path = model.peek().profile_path.clone();
                    if let Err(error) = DeviceProfile::save(&path, &profiles).await {
                        model.write().error = Some(error);
                    }
                }
            });
        });
        let provided_secrets = use_try_consume::<Secrets>();
        use_hook(move || {
            spawn_in_window(async move {
                let path = model.peek().profile_path.clone();
                let profiles = DeviceProfile::load(&path).await;
                model.write().loaded_profiles(profiles);

                let result = blocking::unblock(move || match provided_secrets {
                    Some(secrets) => Ok(secrets),
                    None => Secrets::new(),
                })
                .await;
                match result {
                    Ok(secrets) => {
                        model.write().secrets = Some(secrets);
                        let profiles: Vec<_> = model
                            .peek()
                            .devices
                            .iter()
                            .filter(|device| {
                                device.connection.is_none()
                                    && !device.profile.id.ends_with(":local")
                            })
                            .map(|device| device.profile.clone())
                            .collect();
                        for profile in profiles {
                            context.reconnect(profile, false);
                        }
                    }
                    Err(error) => {
                        model.write().error =
                            Some(format!("Saved authentication is unavailable: {error}"));
                    }
                }
            });
        });
        use_hook(move || {
            spawn_in_window(async move {
                loop {
                    async_io::Timer::after(std::time::Duration::from_secs(5)).await;
                    let selected = model.peek().selected.clone();
                    if let Some(id) = selected {
                        context.refresh(id);
                    }
                }
            });
        });
        ClientShell { context }
    }
}

#[derive(PartialEq)]
struct ClientShell {
    context: ClientContext,
}

impl Component for ClientShell {
    fn render(&self) -> impl IntoElement {
        let context = self.context;
        let (workspace, error, profiles_loading) = {
            let model = context.0.read();
            (
                model
                    .current()
                    .filter(|_| !model.home)
                    .and_then(|device| device.workspace.clone()),
                model.error.clone(),
                model.profiles_loading,
            )
        };
        rect().expanded().child(AppBackdrop).child(
            rect()
                .expanded()
                .vertical()
                .content(Content::flex())
                .padding(Gaps::new(
                    if cfg!(any(target_os = "android", feature = "simulate-android")) {
                        50.
                    } else {
                        0.
                    },
                    0.,
                    ANDROID_BOTTOM_PADDING,
                    0.,
                ))
                .color((225, 225, 230))
                .map(error, |el, error| {
                    el.child(rect().padding(10.).background((90, 35, 35)).child(error))
                })
                .child(if let Some(workspace) = workspace {
                    ServerWorkspace { workspace }.into_element()
                } else {
                    rect()
                        .expanded()
                        .vertical()
                        .content(Content::flex())
                        .overflow(Overflow::Clip)
                        .child(
                            rect()
                                .expanded()
                                .vertical()
                                .content(Content::flex())
                                .maybe(
                                    !cfg!(any(target_os = "android", feature = "simulate-android")),
                                    |el| el.padding(PAGE_PADDING),
                                )
                                .maybe(
                                    !cfg!(any(target_os = "android", feature = "simulate-android")),
                                    |el| el.child(Titlebar::Standard),
                                )
                                .child(if profiles_loading {
                                    rect()
                                        .expanded()
                                        .center()
                                        .child("Loading saved devices…")
                                        .into_element()
                                } else {
                                    if context
                                        .0
                                        .read()
                                        .current()
                                        .is_some_and(|device| device.connection.is_some())
                                        && !context.0.read().home
                                    {
                                        SessionHome { context }.into_element()
                                    } else {
                                        DeviceHome { context }.into_element()
                                    }
                                }),
                        )
                        .into_element()
                })
                .child(
                    rect()
                        .layer(Layer::OverlayLevel(4))
                        .child(DeviceDialog { context }),
                ),
        )
    }
}
