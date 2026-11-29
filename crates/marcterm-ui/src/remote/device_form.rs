use freya::icons::lucide;
use freya::prelude::*;

use crate::RoundedRippleExt;
use marcterm_secrets::SecretString;

use crate::DeviceProfile;
use crate::remote::ClientContext;

#[derive(Clone, PartialEq)]
pub struct DeviceForm {
    pub context: ClientContext,
    pub profile: DeviceProfile,
    pub on_cancel: EventHandler<()>,
    pub on_connected: EventHandler<()>,
}

impl ComponentOwned for DeviceForm {
    fn render(self) -> impl IntoElement {
        let context = self.context;
        let on_connected = self.on_connected;
        let on_cancel = self.on_cancel;
        let is_new = self.profile.id.is_empty();
        let name = use_state(move || self.profile.name);
        let address = use_state(move || self.profile.endpoint);
        let mut api_key = use_state(String::new);
        let mut error = use_state(|| None::<String>);
        let mut busy = use_state(|| false);
        let expected_id = self.profile.id;

        let connect: EventHandler<()> = (move |()| {
            if *busy.peek() {
                return;
            }
            let profile = DeviceProfile {
                id: expected_id.clone(),
                name: name.peek().clone(),
                endpoint: address.peek().clone(),
            };
            let key_value = api_key.peek().trim().to_owned();
            if key_value.is_empty() {
                error.set(Some("Enter the API key".into()));
                return;
            }
            busy.set(true);
            error.set(None);
            api_key.set(String::new());
            let on_connected = on_connected.clone();
            spawn_in_window(async move {
                let is_current = || busy.try_peek().is_some_and(|busy| *busy);
                let result = context
                    .connect_device(profile, SecretString::from(key_value), is_current)
                    .await;
                if !is_current() {
                    return;
                }
                busy.set(false);
                match result {
                    Ok(true) => on_connected.call(()),
                    Ok(false) => {}
                    Err(message) => error.set(Some(message)),
                }
            });
        })
        .into();

        let on_paste = move |_| {
            let read = Clipboard::get_text();
            spawn(async move {
                match read.await {
                    Ok(text) => {
                        api_key.set(text.trim().to_owned());
                        error.set(None);
                    }
                    Err(_) => error.set(Some("Could not read the clipboard".into())),
                }
            });
        };

        let paste_button = TooltipContainer::new(Tooltip::new_text("Paste from clipboard")).child(
            Button::new()
                .flat()
                .compact()
                .padding(0.)
                .width(Size::px(26.))
                .height(Size::px(26.))
                .on_press(on_paste)
                .child(
                    rect()
                        .width(Size::px(16.))
                        .height(Size::px(16.))
                        .a11y_alt("Paste from clipboard")
                        .child(
                            SvgViewer::new(lucide::clipboard_paste())
                                .expanded()
                                .theme_color(),
                        ),
                ),
        );

        let on_cancel_press = move |_| {
            busy.set_if_modified(false);
            on_cancel.call(());
        };

        let on_pointer_down = |event: Event<PointerEventData>| event.stop_propagation();

        let on_pointer_press = |event: Event<PointerEventData>| event.stop_propagation();

        let on_submit = {
            let connect = connect.clone();
            move |_| connect.call(())
        };
        let on_connect = move |_| connect.call(());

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
                                        .placeholder("Build server"),
                                )
                                .child("Server URL")
                                .child(
                                    Input::new(address)
                                        .width(Size::fill())
                                        .placeholder("http://127.0.0.1:8787"),
                                )
                                .child("API key")
                                .child(
                                    Input::new(api_key)
                                        .width(Size::fill())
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
                                .map(error.read().clone(), |el, message| {
                                    el.child(label().text(message).color((255, 150, 150)))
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
                            .on_press(on_connect)
                            .rounded_ripple()
                            .child(if *busy.read() {
                                "Connecting…"
                            } else {
                                "Connect"
                            }),
                    ),
            )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.profile.id)
    }
}
