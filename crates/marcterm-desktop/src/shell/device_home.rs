use freya::icons::lucide;
use freya::material_design::ButtonRippleExt;
use freya::prelude::*;
use freya_gestures::LongPress;

use crate::shell::navigation::{ClientNavigation, LocalServerLauncher};
use crate::shell::tab_bar::menu_item;
use marcterm_ui::remote::ClientContext;
use marcterm_ui::{AppTheme, DeviceProfile};

const CARD_SIZE: f32 = 152.;
const CARD_GAP: f32 = 12.;

#[derive(PartialEq)]
pub struct DeviceHome {
    pub context: ClientContext,
}

impl DeviceHome {
    fn action_tile(theme: &Theme) -> Button {
        Button::new()
            .outline()
            .width(Size::px(CARD_SIZE))
            .height(Size::px(CARD_SIZE))
            .padding(*theme.get_var::<Gaps>(PaddingRole::STANDARD.key()))
            .corner_radius(*theme.get_var::<CornerRadius>(CornerRadiusRole::Lg.key()))
    }

    fn action_content(icon: Bytes, title: &'static str) -> impl IntoElement {
        rect()
            .width(Size::fill())
            .center()
            .height(Size::fill())
            .spacing(10.)
            .child(
                rect().center().child(
                    SvgViewer::new(icon)
                        .width(Size::px(24.))
                        .height(Size::px(24.))
                        .theme_color(),
                ),
            )
            .child(
                label()
                    .text(title)
                    .width(Size::fill())
                    .text_align(TextAlign::Center)
                    .theme_font_size(TextRole::Control),
            )
    }
}

impl Component for DeviceHome {
    fn render(&self) -> impl IntoElement {
        let context = self.context;
        let navigation = use_hook(ClientNavigation::get);
        let launcher = use_hook(LocalServerLauncher::get);
        let theme = use_theme();
        let theme = theme.read();
        let model = context.read();
        let local_starting = model.local_starting;
        let launcher = launcher.filter(|_| {
            !model
                .devices
                .iter()
                .any(|device| device.profile.id.ends_with(":local"))
        });
        let tile_count = model.devices.len() + usize::from(launcher.is_some()) + 1;
        let row_width = tile_count as f32 * (CARD_SIZE + CARD_GAP) - CARD_GAP;

        let on_press = move |_| navigation.edit_device(DeviceProfile::default());

        rect()
            .width(Size::fill())
            .height(Size::flex(1.))
            .padding((8., 16.))
            .center()
            .spacing(16.)
            .child(
                rect()
                    .position(Position::new_global())
                    .child(ContextMenuViewer::new()),
            )
            .child(label().text("Your devices").title())
            .maybe(model.devices.is_empty(), |el| {
                el.child("No saved devices yet.")
            })
            .child(
                ScrollView::new()
                    .width(Size::fill())
                    .height(Size::px(CARD_SIZE + 16.))
                    .max_width(Size::px(row_width))
                    .invert_scroll_wheel(true)
                    .child(
                        rect()
                            .width(Size::fill())
                            .cross_align(Alignment::Center)
                            .width(Size::px(row_width))
                            .horizontal()
                            .spacing(CARD_GAP)
                            .children(model.devices.iter().enumerate().map(|(index, device)| {
                                DeviceCard {
                                    context,
                                    profile: device.profile.clone(),
                                    status: device.status.clone(),
                                    connected: device.connection.is_some(),
                                    accent: AppTheme::device_accent(index),
                                }
                            }))
                            .map(launcher, |el, launcher| {
                                let on_press =
                                    move |_| navigation.run_local_server(context, launcher.clone());

                                el.child(
                                    Self::action_tile(&theme)
                                        .key("run-local-server")
                                        .enabled(!local_starting)
                                        .on_press(on_press)
                                        .ripple()
                                        .child(Self::action_content(
                                            lucide::terminal(),
                                            if local_starting {
                                                "Starting local server…"
                                            } else {
                                                "Run local server"
                                            },
                                        )),
                                )
                            })
                            .child(
                                Self::action_tile(&theme)
                                    .key("add-device")
                                    .on_press(on_press)
                                    .ripple()
                                    .child(Self::action_content(lucide::plus(), "Add a device")),
                            ),
                    ),
            )
    }
}

#[derive(Clone, PartialEq)]
struct DeviceCard {
    context: ClientContext,
    profile: DeviceProfile,
    status: String,
    connected: bool,
    accent: Color,
}

impl DeviceCard {
    fn remove_menu(context: ClientContext, id: String) -> Menu {
        let on_remove = move || {
            context.forget(id.clone());
        };

        Menu::new().child(menu_item(
            SvgViewer::new(lucide::trash_2()),
            "Remove",
            on_remove,
        ))
    }
}

impl ComponentOwned for DeviceCard {
    fn render(self) -> impl IntoElement {
        let Self {
            context,
            profile,
            status,
            connected,
            accent,
        } = self;
        let navigation = use_hook(ClientNavigation::get);
        let id = profile.id;
        let remove_id = id.clone();
        let touch_remove_id = id.clone();
        let disconnect_id = id.clone();
        let disconnect_label = format!("Disconnect {}", profile.name);
        let theme = use_theme();
        let theme = theme.read();
        let secondary = *theme.get_var::<Color>(ColorRole::TextSecondary.key());
        let success = *theme.get_var::<Color>(ColorRole::Success.key());

        let on_select = move |_| navigation.select(context, id.clone());

        let on_secondary_down = move |event: Event<PressEventData>| {
            event.stop_propagation();
            ContextMenu::open_from_down(Self::remove_menu(context, remove_id.clone()));
        };

        let on_long_press =
            move |_| ContextMenu::open(Self::remove_menu(context, touch_remove_id.clone()));

        LongPress::new(on_long_press)
            .width(Size::px(CARD_SIZE))
            .height(Size::px(CARD_SIZE))
            .child(
                Button::new()
                    .outline()
                    .width(Size::px(CARD_SIZE))
                    .height(Size::px(CARD_SIZE))
                    .padding(*theme.get_var::<Gaps>(PaddingRole::STANDARD.key()))
                    .corner_radius(*theme.get_var::<CornerRadius>(CornerRadiusRole::Lg.key()))
                    .background(Color::TRANSPARENT)
                    .on_press(on_select)
                    .on_secondary_down(on_secondary_down)
                    .ripple()
                    .child(
                        rect()
                            .width(Size::fill())
                            .center()
                            .height(Size::fill())
                            .spacing(4.)
                            .child(
                                TooltipContainer::new(Tooltip::new_text(status.clone())).child(
                                    rect()
                                        .a11y_alt(status)
                                        .width(Size::px(32.))
                                        .height(Size::px(32.))
                                        .center()
                                        .margin((0., 0., 2., 0.))
                                        .child(
                                            SvgViewer::new(lucide::laptop())
                                                .width(Size::px(32.))
                                                .height(Size::px(32.))
                                                .color(accent),
                                        ),
                                ),
                            )
                            .child(
                                rect()
                                    .width(Size::fill())
                                    .spacing(4.)
                                    .child(
                                        label()
                                            .text(profile.name)
                                            .body()
                                            .font_weight(FontWeight::SEMI_BOLD)
                                            .width(Size::fill())
                                            .text_align(TextAlign::Center)
                                            .max_lines(1)
                                            .text_overflow(TextOverflow::Ellipsis),
                                    )
                                    .child(
                                        label()
                                            .text(profile.endpoint)
                                            .color(secondary)
                                            .caption()
                                            .width(Size::fill())
                                            .text_align(TextAlign::Center)
                                            .max_lines(1)
                                            .text_overflow(TextOverflow::Ellipsis),
                                    ),
                            )
                            .maybe(connected, |el| {
                                let on_press = move |event: Event<PressEventData>| {
                                    event.stop_propagation();
                                    context.disconnect(disconnect_id.clone());
                                };

                                el.child(
                                    rect()
                                        .position(Position::new_absolute().top(0.).right(0.))
                                        .child(
                                            TooltipContainer::new(Tooltip::new_text("Disconnect"))
                                                .child(
                                                    Button::new()
                                                        .flat()
                                                        .compact()
                                                        .rounded_full()
                                                        .width(Size::px(28.))
                                                        .height(Size::px(28.))
                                                        .on_press(on_press)
                                                        .ripple()
                                                        .child(
                                                            rect()
                                                                .a11y_alt(disconnect_label)
                                                                .width(Size::px(16.))
                                                                .height(Size::px(16.))
                                                                .child(
                                                                    SvgViewer::new(lucide::plug())
                                                                        .expanded()
                                                                        .stroke(success),
                                                                ),
                                                        ),
                                                ),
                                        ),
                                )
                            }),
                    ),
            )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.profile.id)
    }
}
