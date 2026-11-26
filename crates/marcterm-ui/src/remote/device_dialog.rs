use freya::icons::lucide;
use freya::material_design::ButtonRippleExt;
use freya::prelude::*;
use marcterm_secrets::{ExposeSecret, SecretString};

use crate::DeviceProfile;
use crate::remote::{ClientContext, ConnectedDevice};

#[derive(PartialEq)]
pub struct DeviceDialog {
    pub context: ClientContext,
}

impl Component for DeviceDialog {
    fn render(&self) -> impl IntoElement {
        let mut context = self.context;
        let profile = context.0.read().dialog.clone();

        Popup::new()
            .width(Size::window_percent(90.))
            .min_width(Size::px(0.))
            .max_width(Size::px(480.))
            .height(Size::auto())
            .min_height(Size::px(0.))
            .max_height(Size::window_percent(95.))
            .on_close_request(move |_| {
                let mut model = context.0.write();
                model.dialog = None;
                model.dialog_generation += 1;
            })
            .map(profile, |el, profile| {
                el.child(DeviceForm { context, profile })
            })
    }
}

#[derive(Clone, PartialEq)]
struct DeviceForm {
    context: ClientContext,
    profile: DeviceProfile,
}

impl ComponentOwned for DeviceForm {
    fn render(self) -> impl IntoElement {
        let mut context = self.context;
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
            let generation = context.0.peek().dialog_generation;
            let expected_id = expected_id.clone();
            spawn_in_window(async move {
                let result = async {
                    let secret = SecretString::from(key_value);
                    let connected = ConnectedDevice::connect(profile, secret.expose_secret()).await?;
                    Ok::<_, String>((connected, secret))
                }.await;
                if context.0.peek().dialog_generation != generation {
                    if let Ok((connected, _)) = result {
                        let _ = connected.connection.logout().await;
                    }
                    return;
                }
                busy.set(false);
                match result {
                    Ok((mut connected, secret)) => {
                        let duplicate_name = context.0.peek().devices.iter().any(|device| {
                            device.profile.id != expected_id
                                && device.profile.name == connected.profile.name
                        });
                        if duplicate_name {
                            error.set(Some("A device with this name is already saved. Choose a different name.".into()));
                            let _ = connected.connection.logout().await;
                            return;
                        }
                        if is_new && context.0.peek().device(&connected.profile.id).is_some() {
                            connected.profile.id = format!(
                                "{}:{}",
                                connected.profile.id, connected.profile.name
                            );
                        }
                        let id = connected.profile.id.clone();
                        context.attach(connected, true);
                        context.remember(id, secret);
                    }
                    Err(message) => error.set(Some(message)),
                }
            });
        })
        .into();

        let paste_button = TooltipContainer::new(Tooltip::new_text("Paste from clipboard")).child(
            Button::new()
                .flat()
                .compact()
                .padding(0.)
                .width(Size::px(26.))
                .height(Size::px(26.))
                .on_press(move |_| {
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
                })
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
                                        .on_submit({
                                            let connect = connect.clone();
                                            move |_| connect.call(())
                                        })
                                        .trailing(
                                            rect()
                                                .on_pointer_down(
                                                    |event: Event<PointerEventData>| {
                                                        event.stop_propagation()
                                                    },
                                                )
                                                .on_pointer_press(
                                                    |event: Event<PointerEventData>| {
                                                        event.stop_propagation()
                                                    },
                                                )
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
                            .on_press(move |_| {
                                let mut model = context.0.write();
                                model.dialog = None;
                                model.dialog_generation += 1;
                            })
                            .ripple()
                            .child("Cancel"),
                    )
                    .child(
                        Button::new()
                            .filled()
                            .on_press(move |_| connect.call(()))
                            .ripple()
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
