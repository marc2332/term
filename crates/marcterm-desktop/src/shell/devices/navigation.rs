use std::sync::Arc;

use freya::prelude::*;
use marcterm_secrets::SecretString;
use marcterm_ui::DeviceProfile;
use marcterm_ui::remote::ClientContext;

#[derive(Clone)]
pub struct LocalServerLauncher(
    pub Arc<dyn Fn() -> Result<(DeviceProfile, SecretString), String> + Send + Sync>,
);

impl LocalServerLauncher {
    pub fn get() -> Option<Self> {
        try_consume_context()
    }
}

#[derive(Clone, Copy)]
pub(in crate::shell) struct ClientNavigation {
    devices: State<bool>,
    dialog: State<Option<DeviceProfile>>,
    generation: State<u64>,
}

impl ClientNavigation {
    pub fn provide() -> Self {
        let navigation = Self {
            devices: use_state(|| true),
            dialog: use_state(|| None),
            generation: use_state(|| 0),
        };
        use_provide_context(move || navigation);
        navigation
    }

    pub fn get() -> Self {
        consume_context()
    }

    pub fn is_home(self) -> bool {
        *self.devices.read()
    }

    pub fn dialog(self) -> Option<DeviceProfile> {
        self.dialog.read().clone()
    }

    pub fn session_guard(self) -> impl Fn() -> bool + use<> {
        let generation = *self.generation.peek();
        move || !*self.devices.peek() && *self.generation.peek() == generation
    }

    pub fn show_devices(mut self) {
        self.devices.set(true);
        self.close_dialog();
    }

    pub fn edit_device(mut self, profile: DeviceProfile) {
        *self.generation.write() += 1;
        self.dialog.set(Some(profile));
    }

    pub fn close_dialog(mut self) {
        *self.generation.write() += 1;
        self.dialog.set(None);
    }

    pub fn connected(mut self) {
        self.devices.set(false);
        self.close_dialog();
    }

    pub fn select(mut self, client: ClientContext, id: String) {
        self.devices.set(false);
        self.close_dialog();
        if id.ends_with(":local")
            && client
                .peek()
                .device(&id)
                .is_some_and(|device| device.connection.is_none())
            && let Some(launcher) = LocalServerLauncher::get()
        {
            self.run_local_server(client, launcher);
            return;
        }
        let current = self.session_guard();
        client.select(id, move |result| {
            if let Err(profile) = result
                && current()
                && self.dialog.peek().is_none()
            {
                self.edit_device(profile);
            }
        });
    }

    pub fn run_local_server(self, client: ClientContext, launcher: LocalServerLauncher) {
        client.run_local_server(move || launcher.0(), move || self.connected());
    }
}
