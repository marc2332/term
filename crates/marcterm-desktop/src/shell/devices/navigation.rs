use std::sync::Arc;

use freya::prelude::*;
use freya::router::RouterContext;
use marcterm_secrets::SecretString;
use marcterm_ui::DeviceProfile;
use marcterm_ui::remote::ClientContext;

use crate::shell::routes::Route;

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
    router: RouterContext,
    dialog: State<Option<DeviceProfile>>,
    generation: State<u64>,
}

impl ClientNavigation {
    pub fn provide() -> Self {
        let navigation = Self {
            router: use_hook(RouterContext::get),
            dialog: use_state(|| None),
            generation: use_state(|| 0),
        };
        use_provide_context(move || navigation);
        navigation
    }

    pub fn get() -> Self {
        consume_context()
    }

    pub fn sync_workspace_route(self, client: ClientContext) {
        let current = self.router.current::<Route>();
        if current == Route::Devices {
            return;
        }

        let has_workspace = client
            .read()
            .current()
            .is_some_and(|device| device.workspace.is_some());

        if has_workspace != current.is_workspace() {
            self.router.replace(if has_workspace {
                Route::Workspace
            } else {
                Route::Sessions
            });
        }
    }

    pub fn dialog(self) -> Option<DeviceProfile> {
        self.dialog.read().clone()
    }

    pub fn session_guard(self) -> impl Fn() -> bool + use<> {
        let generation = *self.generation.peek();
        move || {
            *self.generation.peek() == generation
                && self.router.current::<Route>() != Route::Devices
        }
    }

    pub fn show_devices(self) {
        self.close_dialog();
        self.router.push(Route::Devices);
    }

    pub fn edit_device(mut self, profile: DeviceProfile) {
        *self.generation.write() += 1;
        self.dialog.set(Some(profile));
    }

    pub fn close_dialog(mut self) {
        *self.generation.write() += 1;
        self.dialog.set(None);
    }

    pub fn connected(self) {
        self.close_dialog();
        if self.router.current::<Route>() == Route::Devices {
            self.router.push(Route::Sessions);
        } else {
            self.router.replace(Route::Sessions);
        }
    }

    pub fn select(self, client: ClientContext, id: String) {
        self.close_dialog();
        if self.router.current::<Route>() == Route::Devices {
            self.router.push(Route::Sessions);
        }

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
