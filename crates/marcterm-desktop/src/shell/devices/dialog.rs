use freya::prelude::*;
use marcterm_ui::remote::DeviceForm;

use crate::shell::devices::ClientNavigation;

#[derive(PartialEq)]
pub(in crate::shell) struct DeviceDialog;

impl Component for DeviceDialog {
    fn render(&self) -> impl IntoElement {
        let navigation = use_hook(ClientNavigation::get);

        let on_close_request = move |_| navigation.close_dialog();
        let on_cancel = (move |()| navigation.close_dialog()).into();
        let on_connected = (move |()| navigation.connected()).into();

        let profile = navigation.dialog();

        Popup::new()
            .width(Size::window_percent(90.))
            .min_width(Size::px(0.))
            .max_width(Size::px(480.))
            .height(Size::auto())
            .min_height(Size::px(0.))
            .max_height(Size::window_percent(95.))
            .on_close_request(on_close_request)
            .map(profile, |el, profile| {
                el.child(DeviceForm::new(profile, on_cancel, on_connected))
            })
    }
}
