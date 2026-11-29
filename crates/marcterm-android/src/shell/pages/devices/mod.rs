mod editor;

pub(in crate::shell) use editor::{NewDeviceEditor, SavedDeviceEditor};

use freya::icons::lucide;
use freya::material_design::RippleExt;
use freya::prelude::*;
use freya::router::RouterContext;
use freya_gestures::LongPress;
use freya_page::Page;
use marcterm_ui::AppTheme;
use marcterm_ui::remote::ClientContext;

use crate::shell::{action_content, routes::Route, top_bar::TopBar};

#[derive(PartialEq)]
pub(in crate::shell) struct Devices;

impl Component for Devices {
    fn render(&self) -> impl IntoElement {
        let client = use_hook(ClientContext::get);
        let theme = use_theme();

        let model = client.read();
        if model.profiles_loading {
            return rect()
                .expanded()
                .center()
                .child("Loading saved devices…")
                .into_element();
        }

        let theme = theme.read();
        let surface = theme.color(ColorRole::SurfaceTertiary);
        let accent = theme.color(ColorRole::Primary);
        let secondary = theme.color(ColorRole::TextSecondary);

        let on_press = |_| RouterContext::get().push(Route::AddDevice);

        Page::new(
            rect()
                .width(Size::fill())
                .padding((8., 16.))
                .spacing(12.)
                .maybe(model.devices.is_empty(), |el| {
                    el.child(
                        rect()
                            .width(Size::fill())
                            .center()
                            .padding((28., 16.))
                            .spacing(10.)
                            .background(surface)
                            .corner_radius(16.)
                            .child(
                                rect()
                                    .width(Size::px(54.))
                                    .height(Size::px(54.))
                                    .center()
                                    .corner_radius(16.)
                                    .background(accent.with_af32(0.18))
                                    .child(
                                        SvgViewer::new(lucide::laptop())
                                            .width(Size::px(26.))
                                            .height(Size::px(26.))
                                            .stroke(accent),
                                    ),
                            )
                            .child(label().text("No saved devices yet.").subtitle())
                            .child(
                                label()
                                    .text("Add a Marcterm server to access its sessions.")
                                    .color(secondary)
                                    .text_align(TextAlign::Center),
                            ),
                    )
                })
                .children(model.devices.iter().enumerate().map(|(index, device)| {
                    let profile = &device.profile;
                    let id = profile.id.clone();
                    let options = id.clone();
                    let connected = device.connection.is_some();
                    let icon_color = if connected {
                        AppTheme::device_accent(index)
                    } else {
                        secondary
                    };
                    let menu = move || {
                        let edit = options.clone();
                        let remove = options.clone();
                        let disconnect = remove.clone();
                        let on_press = move |_| client.forget(remove.clone());

                        let on_edit = move |_| {
                            RouterContext::get().push(Route::EditDevice { id: edit.clone() });
                        };

                        Menu::new()
                            .child(
                                MenuItem::new()
                                    .on_press(on_edit)
                                    .child(action_content(lucide::pencil(), "Edit device")),
                            )
                            .maybe(connected, |el| {
                                let on_press = move |_| client.disconnect(disconnect.clone());

                                el.child(
                                    MenuItem::new()
                                        .on_press(on_press)
                                        .child(action_content(lucide::unplug(), "Disconnect")),
                                )
                            })
                            .child(
                                MenuItem::new()
                                    .on_press(on_press)
                                    .child(action_content(lucide::trash_2(), "Remove device")),
                            )
                    };
                    let touch_menu = menu.clone();
                    let on_secondary_down = move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        ContextMenu::open_from_down(menu());
                    };

                    let on_long_press = move |_| ContextMenu::open(touch_menu());

                    let on_select = EventHandler::new_current(move |_| {
                        let router = RouterContext::get();
                        let (sender, result) = async_channel::bounded(1);
                        client.select(id.clone(), move |selection| {
                            let _ = sender.try_send(selection);
                        });
                        spawn(async move {
                            if let Ok(selection) = result.recv().await
                                && router.current::<Route>() == Route::Devices
                            {
                                router.push(match selection {
                                    Ok(()) => Route::Sessions,
                                    Err(profile) => Route::EditDevice { id: profile.id },
                                });
                            }
                        });
                    });

                    LongPress::new(on_long_press)
                        .key(&profile.id)
                        .height(Size::auto())
                        .child(
                            Button::new()
                                .flat()
                                .width(Size::fill())
                                .on_secondary_down(on_secondary_down)
                                .on_press(on_select)
                                .ripple()
                                .child(
                                    rect()
                                        .width(Size::fill())
                                        .horizontal()
                                        .content(Content::flex())
                                        .cross_align(Alignment::Center)
                                        .padding(8.)
                                        .spacing(12.)
                                        .child(
                                            SvgViewer::new(lucide::laptop())
                                                .width(Size::px(22.))
                                                .height(Size::px(22.))
                                                .stroke(icon_color),
                                        )
                                        .child(
                                            rect()
                                                .width(Size::flex(1.))
                                                .spacing(4.)
                                                .child(
                                                    label()
                                                        .text(profile.name.clone())
                                                        .body()
                                                        .max_lines(1),
                                                )
                                                .child(
                                                    label()
                                                        .text(profile.endpoint.clone())
                                                        .caption()
                                                        .color(secondary)
                                                        .max_lines(1),
                                                )
                                                .child(
                                                    label()
                                                        .text(device.status.clone())
                                                        .caption()
                                                        .color(secondary),
                                                ),
                                        ),
                                ),
                        )
                })),
        )
        .scroll_body(true)
        .header(
            TopBar::new("Your devices").action(
                Button::new()
                    .flat()
                    .on_press(on_press)
                    .ripple()
                    .child(action_content(lucide::plus(), "Add a device")),
            ),
        )
        .into_element()
    }
}
