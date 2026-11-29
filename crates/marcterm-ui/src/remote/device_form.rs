use freya::icons::lucide;
use freya::prelude::*;

use crate::RoundedRippleExt;
use marcterm_secrets::SecretString;

use crate::DeviceProfile;
use crate::remote::ClientContext;

#[derive(Clone, PartialEq)]
pub struct DeviceForm {
    profile: DeviceProfile,
    on_cancel: EventHandler<()>,
    on_connected: EventHandler<()>,
}

impl DeviceForm {
    pub fn new(
        profile: DeviceProfile,
        on_cancel: EventHandler<()>,
        on_connected: EventHandler<()>,
    ) -> Self {
        Self {
            profile,
            on_cancel,
            on_connected,
        }
    }
}

#[derive(PartialEq)]
enum ConnectionStatus {
    Idle,
    Connecting,
    Failed(String),
}

impl ComponentOwned for DeviceForm {
    fn render(self) -> impl IntoElement {
        let context = use_hook(ClientContext::get);
        let theme = use_theme();
        let name = use_state(move || self.profile.name);
        let address = use_state(move || self.profile.endpoint);
        let mut api_key = use_state(String::new);
        let mut status = use_state(|| ConnectionStatus::Idle);

        let on_connected = self.on_connected;
        let on_cancel = self.on_cancel;
        let expected_id = self.profile.id;
        let is_new = expected_id.is_empty();

        let connect: EventHandler<()> = (move |()| {
            if *status.peek() == ConnectionStatus::Connecting {
                return;
            }
            let profile = DeviceProfile {
                id: expected_id.clone(),
                name: name.peek().clone(),
                endpoint: address.peek().clone(),
            };
            let key_value = api_key.peek().trim().to_owned();
            if key_value.is_empty() {
                status.set_if_modified(ConnectionStatus::Failed("Enter the API key".into()));
                return;
            }
            status.set(ConnectionStatus::Connecting);
            api_key.set(String::new());
            let on_connected = on_connected.clone();
            spawn_in_window(async move {
                let is_current = || {
                    status
                        .try_peek()
                        .is_some_and(|status| *status == ConnectionStatus::Connecting)
                };
                let result = context
                    .connect_device(profile, SecretString::from(key_value), is_current)
                    .await;
                if !is_current() {
                    return;
                }
                match result {
                    Ok(connected) => {
                        status.set(ConnectionStatus::Idle);
                        if connected {
                            on_connected.call(());
                        }
                    }
                    Err(message) => status.set(ConnectionStatus::Failed(message)),
                }
            });
        })
        .into();

        let on_paste = move |_| {
            let read = Clipboard::get_text();
            spawn(async move {
                let result = read.await;
                if *status.peek() == ConnectionStatus::Connecting {
                    return;
                }
                match result {
                    Ok(text) => {
                        api_key.set_if_modified(text.trim().to_owned());
                        status.set_if_modified(ConnectionStatus::Idle);
                    }
                    Err(_) => status.set_if_modified(ConnectionStatus::Failed(
                        "Could not read the clipboard".into(),
                    )),
                }
            });
        };

        let on_cancel_press = move |_| {
            status.set_if_modified(ConnectionStatus::Idle);
            on_cancel.call(());
        };

        let on_pointer_down = |event: Event<PointerEventData>| event.stop_propagation();

        let on_pointer_press = |event: Event<PointerEventData>| event.stop_propagation();

        let on_submit = {
            let connect = connect.clone();
            move |_| connect.call(())
        };
        let on_connect = move |_| connect.call(());

        let status = status.read();
        let busy = *status == ConnectionStatus::Connecting;
        let error = match &*status {
            ConnectionStatus::Failed(message) => Some(message.clone()),
            _ => None,
        };
        let error_color = *theme.read().get_var::<Color>(ColorRole::Error.key());
        let paste_button = TooltipContainer::new(Tooltip::new_text("Paste from clipboard")).child(
            Button::new()
                .flat()
                .compact()
                .padding(0.)
                .width(Size::px(26.))
                .height(Size::px(26.))
                .enabled(!busy)
                .on_press(on_paste)
                .child(
                    SvgViewer::new(lucide::clipboard_paste())
                        .width(Size::px(16.))
                        .height(Size::px(16.))
                        .a11y_alt("Paste from clipboard")
                        .theme_color(),
                ),
        );

        rect()
            .width(Size::fill())
            .vertical()
            .spacing(4.)
            .child(PopupTitle::new(if is_new {
                "Add device".to_owned()
            } else {
                "Connect to device".to_owned()
            }))
            .child(
                PopupContent::new().child(
                    ScrollView::new()
                        .height(Size::auto())
                        .max_height(Size::window_percent(60.))
                        .child(
                            rect()
                                .width(Size::fill())
                                .spacing(10.)
                                .child("Device name")
                                .child(
                                    Input::new(name)
                                        .width(Size::fill())
                                        .enabled(!busy)
                                        .placeholder("Build server")
                                        .on_submit(on_submit.clone()),
                                )
                                .child("Server URL")
                                .child(
                                    Input::new(address)
                                        .width(Size::fill())
                                        .enabled(!busy)
                                        .placeholder("http://127.0.0.1:8787")
                                        .on_submit(on_submit.clone()),
                                )
                                .child("API key")
                                .child(
                                    Input::new(api_key)
                                        .width(Size::fill())
                                        .enabled(!busy)
                                        .placeholder("16-character API key")
                                        .mode(InputMode::new_password())
                                        .on_submit(on_submit)
                                        .trailing(
                                            rect()
                                                .on_pointer_down(on_pointer_down)
                                                .on_pointer_press(on_pointer_press)
                                                .child(paste_button),
                                        ),
                                )
                                .child(
                                    label()
                                        .caption()
                                        .text("Saved securely on this device after connecting."),
                                )
                                .map(error, |el, message| {
                                    el.child(label().text(message).color(error_color))
                                }),
                        ),
                ),
            )
            .child(
                PopupButtons::new()
                    .child(
                        Button::new()
                            .on_press(on_cancel_press)
                            .rounded_ripple()
                            .child("Cancel"),
                    )
                    .child(
                        Button::new()
                            .filled()
                            .enabled(!busy)
                            .on_press(on_connect)
                            .rounded_ripple()
                            .child(if busy { "Connecting…" } else { "Connect" }),
                    ),
            )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.profile.id)
    }
}
