use freya::icons::lucide;
use freya::material_design::ButtonRippleExt;
use freya::prelude::*;

use crate::components::tab_bar::menu_item;
use crate::gestures::LongPress;
use crate::remote::{ClientContext, LocalServerLauncher};
use crate::theme::AppTheme;
use crate::{DeviceProfile, MobileLayout};

const CARD_SIZE: f32 = 152.;
const MOBILE_ICON_SLOT_HEIGHT: f32 = 52.;
const CARD_GAP: f32 = 12.;

#[derive(PartialEq)]
pub(super) struct DeviceHome {
    pub context: ClientContext,
}

impl DeviceHome {
    fn card_size(mobile: bool) -> (Size, Size) {
        if mobile {
            (Size::px(264.), Size::auto())
        } else {
            (Size::px(CARD_SIZE), Size::px(CARD_SIZE))
        }
    }

    fn action_tile(mobile: bool, theme: &Theme) -> Button {
        let (width, height) = Self::card_size(mobile);
        Button::new()
            .outline()
            .width(width)
            .height(height)
            .padding(*theme.get_var::<Gaps>(PaddingRole::STANDARD.key()))
            .corner_radius(*theme.get_var::<CornerRadius>(CornerRadiusRole::Lg.key()))
    }

    fn action_content(icon: Bytes, title: &'static str, mobile: bool) -> impl IntoElement {
        rect()
            .width(Size::fill())
            .center()
            .maybe(!mobile, |el| el.height(Size::fill()))
            .maybe(mobile, |el| el.horizontal().main_align(Alignment::Start))
            .spacing(10.)
            .child(
                rect()
                    .center()
                    .maybe(mobile, |el| el.height(Size::px(MOBILE_ICON_SLOT_HEIGHT)))
                    .child(
                        SvgViewer::new(icon)
                            .width(Size::px(24.))
                            .height(Size::px(24.))
                            .theme_color(),
                    ),
            )
            .child(
                label()
                    .text(title)
                    .maybe(!mobile, |el| {
                        el.width(Size::fill()).text_align(TextAlign::Center)
                    })
                    .theme_font_size(TextRole::Control),
            )
    }
}

impl Component for DeviceHome {
    fn render(&self) -> impl IntoElement {
        let context = self.context;
        let mobile = use_hook(MobileLayout::get).0;
        let launcher = use_hook(LocalServerLauncher::get);
        let theme = use_theme();
        let theme = theme.read();
        let model = context.0.read();
        let local_starting = model.local_starting;
        let launcher = launcher.filter(|_| {
            !model
                .devices
                .iter()
                .any(|device| device.profile.id.ends_with(":local"))
        });
        let tile_count = model.devices.len() + usize::from(launcher.is_some()) + 1;
        let row_width = tile_count as f32 * (CARD_SIZE + CARD_GAP) - CARD_GAP;

        rect()
            .width(Size::fill())
            .height(Size::flex(1.))
            .padding((8., 16.))
            .center()
            .maybe(mobile, |el| {
                el.content(Content::flex()).main_align(Alignment::Start)
            })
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
                    .height(if mobile {
                        Size::flex(1.)
                    } else {
                        Size::px(CARD_SIZE + 16.)
                    })
                    .maybe(!mobile, |el| {
                        el.max_width(Size::px(row_width)).invert_scroll_wheel(true)
                    })
                    .child(
                        rect()
                            .width(Size::fill())
                            .cross_align(Alignment::Center)
                            .maybe(!mobile, |el| el.width(Size::px(row_width)).horizontal())
                            .spacing(CARD_GAP)
                            .children(model.devices.iter().enumerate().map(|(index, device)| {
                                DeviceCard {
                                    context,
                                    profile: device.profile.clone(),
                                    status: device.status.clone(),
                                    connected: device.connection.is_some(),
                                    accent: AppTheme::device_accent(index),
                                    mobile,
                                }
                            }))
                            .map(launcher, |el, launcher| {
                                el.child(
                                    Self::action_tile(mobile, &theme)
                                        .key("run-local-server")
                                        .enabled(!local_starting)
                                        .on_press(move |_| {
                                            context.run_local_server(launcher.clone())
                                        })
                                        .ripple()
                                        .child(Self::action_content(
                                            lucide::terminal(),
                                            if local_starting {
                                                "Starting local server…"
                                            } else {
                                                "Run local server"
                                            },
                                            mobile,
                                        )),
                                )
                            })
                            .child(
                                Self::action_tile(mobile, &theme)
                                    .key("add-device")
                                    .on_press(move |_| context.add_device())
                                    .ripple()
                                    .child(Self::action_content(
                                        lucide::plus(),
                                        "Add a device",
                                        mobile,
                                    )),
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
    mobile: bool,
}

impl DeviceCard {
    fn remove_menu(context: ClientContext, id: String) -> Menu {
        Menu::new().child(menu_item(
            SvgViewer::new(lucide::trash_2()),
            "Remove",
            move || {
                context.forget(id.clone());
            },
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
            mobile,
        } = self;
        let (width, height) = DeviceHome::card_size(mobile);
        let text_align = if mobile {
            TextAlign::Left
        } else {
            TextAlign::Center
        };
        let id = profile.id;
        let remove_id = id.clone();
        let touch_remove_id = id.clone();
        let disconnect_id = id.clone();
        let disconnect_label = format!("Disconnect {}", profile.name);
        let theme = use_theme();
        let theme = theme.read();
        let secondary = *theme.get_var::<Color>(ColorRole::TextSecondary.key());
        let success = *theme.get_var::<Color>(ColorRole::Success.key());

        LongPress::new(move |_| {
            ContextMenu::open(Self::remove_menu(context, touch_remove_id.clone()))
        })
        .width(width.clone())
        .height(height.clone())
        .child(
            Button::new()
                .outline()
                .width(width)
                .height(height)
                .padding(*theme.get_var::<Gaps>(PaddingRole::STANDARD.key()))
                .corner_radius(*theme.get_var::<CornerRadius>(CornerRadiusRole::Lg.key()))
                .background(Color::TRANSPARENT)
                .on_press(move |_| context.select(id.clone()))
                .on_secondary_down(move |event: Event<PressEventData>| {
                    event.stop_propagation();
                    ContextMenu::open_from_down(Self::remove_menu(context, remove_id.clone()));
                })
                .ripple()
                .child(
                    rect()
                        .width(Size::fill())
                        .center()
                        .maybe(!mobile, |el| el.height(Size::fill()))
                        .maybe(mobile, |el| {
                            el.horizontal()
                                .content(Content::flex())
                                .main_align(Alignment::Start)
                        })
                        .spacing(if mobile { 12. } else { 4. })
                        .child(
                            TooltipContainer::new(Tooltip::new_text(status.clone())).child(
                                rect()
                                    .a11y_alt(status)
                                    .width(Size::px(32.))
                                    .height(Size::px(if mobile {
                                        MOBILE_ICON_SLOT_HEIGHT
                                    } else {
                                        32.
                                    }))
                                    .center()
                                    .maybe(!mobile, |el| el.margin((0., 0., 2., 0.)))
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
                                .width(if mobile { Size::flex(1.) } else { Size::fill() })
                                .spacing(4.)
                                .child(
                                    label()
                                        .text(profile.name)
                                        .body()
                                        .font_weight(FontWeight::SEMI_BOLD)
                                        .width(Size::fill())
                                        .text_align(text_align)
                                        .max_lines(1)
                                        .text_overflow(TextOverflow::Ellipsis),
                                )
                                .child(
                                    label()
                                        .text(profile.endpoint)
                                        .color(secondary)
                                        .caption()
                                        .width(Size::fill())
                                        .text_align(text_align)
                                        .max_lines(1)
                                        .text_overflow(TextOverflow::Ellipsis),
                                ),
                        )
                        .maybe(connected, |el| {
                            el.child(
                                rect()
                                    .maybe(!mobile, |el| {
                                        el.position(Position::new_absolute().top(0.).right(0.))
                                    })
                                    .child(
                                        TooltipContainer::new(Tooltip::new_text("Disconnect"))
                                            .child(
                                                Button::new()
                                                    .flat()
                                                    .compact()
                                                    .rounded_full()
                                                    .width(Size::px(28.))
                                                    .height(Size::px(28.))
                                                    .on_press(
                                                        move |event: Event<PressEventData>| {
                                                            event.stop_propagation();
                                                            context
                                                                .disconnect(disconnect_id.clone());
                                                        },
                                                    )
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
