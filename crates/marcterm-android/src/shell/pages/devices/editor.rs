use freya::prelude::*;
use freya::router::RouterContext;
use freya_page::Page;
use marcterm_ui::DeviceProfile;
use marcterm_ui::remote::{ClientContext, DeviceForm};

use crate::shell::routes::Route;

#[derive(PartialEq)]
pub(in crate::shell) struct NewDeviceEditor;

impl Component for NewDeviceEditor {
    fn render(&self) -> impl IntoElement {
        DeviceEditor::new(DeviceProfile::default())
    }
}

#[derive(PartialEq)]
pub(in crate::shell) struct SavedDeviceEditor {
    pub(in crate::shell) id: String,
}

impl Component for SavedDeviceEditor {
    fn render(&self) -> impl IntoElement {
        let client = use_hook(ClientContext::get);

        let on_go_back = |_| RouterContext::get().go_back();

        let profile = client
            .read()
            .device(&self.id)
            .map(|device| device.profile.clone());

        match profile {
            Some(profile) => DeviceEditor::new(profile).into_element(),
            None => Button::new()
                .on_press(on_go_back)
                .child("Device not found. Go back")
                .into_element(),
        }
    }
}

#[derive(PartialEq)]
struct DeviceEditor {
    profile: DeviceProfile,
}

impl DeviceEditor {
    fn new(profile: DeviceProfile) -> Self {
        Self { profile }
    }
}

impl Component for DeviceEditor {
    fn render(&self) -> impl IntoElement {
        let on_cancel = (|()| RouterContext::get().go_back()).into();
        let on_connected = EventHandler::new_current(|()| {
            let router = RouterContext::get();
            router.go_back();
            if router.current::<Route>() != Route::Sessions {
                router.push(Route::Sessions);
            }
        });

        Page::new(DeviceForm::new(
            self.profile.clone(),
            on_cancel,
            on_connected,
        ))
    }
}
