use freya::icons::lucide;
use freya::material_design::MenuItemRippleExt;
use freya::prelude::*;

use crate::{remote::ClientContext, theme::AppTheme};

#[derive(PartialEq)]
pub enum DevicePicker {
    Standard,
    Sidebar,
    Titlebar,
}

impl DevicePicker {
    fn device_icon(connected: bool, accent: Color) -> SvgViewer {
        SvgViewer::new(lucide::laptop())
            .color(accent)
            .a11y_alt(if connected {
                "Connected"
            } else {
                "Not connected"
            })
    }
}

impl Component for DevicePicker {
    fn render(&self) -> impl IntoElement {
        let mut context = use_hook(ClientContext::get);
        let placeholder_color = *use_theme().read().get_var(ColorRole::TextPlaceholder.key());
        let mut open = use_state(|| false);
        let mut trigger_width = use_state(|| 0_f32);
        let mut hovering = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let titlebar = *self == Self::Titlebar;
        let expanded = *self != Self::Standard;
        let devices = {
            let model = context.0.read();
            model
                .devices
                .iter()
                .enumerate()
                .map(|(index, device)| {
                    (
                        device.profile.clone(),
                        model.selected.as_ref() == Some(&device.profile.id),
                        device.connection.is_some(),
                        AppTheme::device_accent(index),
                    )
                })
                .collect::<Vec<_>>()
        };
        let (selected, connected, accent) = devices
            .iter()
            .find(|(_, selected, _, _)| *selected)
            .map(|(profile, _, connected, accent)| (profile.name.clone(), *connected, *accent))
            .unwrap_or_else(|| ("Select device".into(), false, placeholder_color));

        let selected_item = rect()
            .width(if expanded {
                Size::flex(1.)
            } else {
                Size::auto()
            })
            .horizontal()
            .content(Content::flex())
            .cross_align(Alignment::Center)
            .spacing(6.)
            .child(
                Self::device_icon(connected, accent)
                    .width(Size::px(14.))
                    .height(Size::px(14.)),
            )
            .child(
                label()
                    .text(selected)
                    .width(if expanded {
                        Size::flex(1.)
                    } else {
                        Size::auto()
                    })
                    .max_lines(1),
            );

        let items =
            |el: &mut Vec<Element>| {
                el.extend(devices.into_iter().map(
                    move |(profile, selected, connected, accent)| {
                        let id = profile.id;
                        MenuItem::new()
                            .key(id.clone())
                            .selected(selected)
                            .on_press(move |_| {
                                open.set_if_modified(false);
                                context.select(id.clone());
                            })
                            .ripple()
                            .child(menu_row(
                                Self::device_icon(connected, accent),
                                profile.name,
                                selected,
                                expanded,
                            ))
                            .into_element()
                    },
                ));
                let separator = || {
                    rect()
                        .width(Size::fill_minimum())
                        .maybe(titlebar, |el| {
                            el.min_width(Size::px((trigger_width() - 16.).max(0.)))
                        })
                        .height(Size::px(1.))
                        .margin((5., 2.))
                        .background((61, 61, 68))
                        .into_element()
                };
                el.push(separator());
                if connected {
                    el.push(
                        MenuItem::new()
                            .on_press(move |_| {
                                open.set_if_modified(false);
                                context.leave_session();
                            })
                            .ripple()
                            .child(menu_row(
                                SvgViewer::new(lucide::history()),
                                "Manage sessions".into(),
                                false,
                                expanded,
                            ))
                            .into_element(),
                    );
                    el.push(separator());
                }
                el.push(
                    MenuItem::new()
                        .on_press(move |_| {
                            open.set_if_modified(false);
                            context.0.write().home = true;
                        })
                        .ripple()
                        .child(menu_row(
                            SvgViewer::new(lucide::layout_grid()),
                            "Manage devices".into(),
                            false,
                            expanded,
                        ))
                        .into_element(),
                );
            };

        if !titlebar {
            let mut select = Select::new()
                .width(if expanded { Size::fill() } else { Size::auto() })
                .list_match_width(expanded)
                .selected_item(selected_item);
            items(select.children_mut());
            return select.into_element();
        }

        let select_theme = get_theme!(&None, SelectThemePreference, "select");
        rect()
            .width(Size::fill())
            .on_sized(move |event: Event<SizedEventData>| {
                trigger_width.set_if_modified(event.area.width())
            })
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(24.))
                    .horizontal()
                    .content(Content::flex())
                    .cross_align(Alignment::Center)
                    .spacing(4.)
                    .corner_radius(12.)
                    .padding((0., 6., 0., 10.))
                    .overflow(Overflow::Clip)
                    .a11y_id(a11y_id)
                    .a11y_focusable(true)
                    .a11y_role(AccessibilityRole::ListBox)
                    .a11y_builder(move |node| node.set_expanded(open()))
                    .background(if open() || hovering() {
                        select_theme.hover_background
                    } else {
                        select_theme.background_button
                    })
                    .color(select_theme.color)
                    .font_size(select_theme.font_size)
                    .maybe(focus() == Focus::Keyboard, |el| {
                        el.border(
                            Border::new()
                                .width(2.)
                                .alignment(BorderAlignment::Inner)
                                .fill(select_theme.focus_border_fill),
                        )
                    })
                    .on_pointer_enter(move |_| hovering.set_if_modified(true))
                    .on_pointer_leave(move |_| hovering.set_if_modified(false))
                    .on_press(move |event: Event<PressEventData>| {
                        event.prevent_default();
                        event.stop_propagation();
                        a11y_id.request_focus();
                        open.toggle();
                    })
                    .child(selected_item)
                    .child(
                        SvgViewer::new(if open() {
                            lucide::chevron_up()
                        } else {
                            lucide::chevron_down()
                        })
                        .width(Size::px(12.))
                        .height(Size::px(12.))
                        .stroke(select_theme.arrow_fill),
                    ),
            )
            .maybe(open(), |el| {
                let mut menu = Menu::new().on_close(move |()| open.set_if_modified(false));
                items(menu.children_mut());
                el.child(
                    rect()
                        .width(Size::px(0.))
                        .height(Size::px(0.))
                        .offset_y(4.)
                        .on_pointer_down(|event: Event<PointerEventData>| event.stop_propagation())
                        .child(menu),
                )
            })
            .into_element()
    }
}

fn menu_row(icon: SvgViewer, title: String, selected: bool, expanded: bool) -> Rect {
    rect()
        .width(if expanded { Size::fill() } else { Size::auto() })
        .horizontal()
        .content(Content::flex())
        .cross_align(Alignment::Center)
        .spacing(6.)
        .child(icon.width(Size::px(14.)).height(Size::px(14.)))
        .child(
            label()
                .text(title)
                .width(if expanded {
                    Size::flex(1.)
                } else {
                    Size::auto()
                })
                .max_lines(1),
        )
        .maybe_child(selected.then(|| {
            SvgViewer::new(lucide::check())
                .width(Size::px(14.))
                .height(Size::px(14.))
        }))
}
