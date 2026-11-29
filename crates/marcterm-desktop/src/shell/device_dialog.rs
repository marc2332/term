use freya::prelude::*;
use marcterm_ui::remote::{ClientContext, DeviceForm};

use crate::shell::navigation::ClientNavigation;

#[derive(PartialEq)]
pub struct DeviceDialog {
    pub context: ClientContext,
}

impl Component for DeviceDialog {
    fn render(&self) -> impl IntoElement {
        let context = self.context;
        let navigation = use_hook(ClientNavigation::get);
        let profile = navigation.dialog();

        let on_close_request = move |_| navigation.close_dialog();

        Popup::new()
            .width(Size::window_percent(90.))
            .min_width(Size::px(0.))
            .max_width(Size::px(480.))
            .height(Size::auto())
            .min_height(Size::px(0.))
            .max_height(Size::window_percent(95.))
            .on_close_request(on_close_request)
            .map(profile, |el, profile| {
                el.child(DeviceForm {
                    context,
                    profile,
                    on_cancel: (move |()| navigation.close_dialog()).into(),
                    on_connected: (move |()| navigation.connected()).into(),
                })
            })
    }
}
