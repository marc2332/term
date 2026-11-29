use freya::animation::{AnimNum, Ease, Function, use_animation_transition};
use freya::icons::lucide;
use freya::material_design::MenuItemRippleExt;
use freya::prelude::*;

use marcterm_ui::{AppTheme, remote::ClientContext};

use crate::shell::navigation::ClientNavigation;

#[derive(PartialEq)]
pub enum DevicePicker {
    Standard,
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
        let context = use_hook(ClientContext::get);
        let navigation = use_hook(ClientNavigation::get);
        let placeholder_color = *use_theme().read().get_var(ColorRole::TextPlaceholder.key());
        let mut open = use_state(|| false);
        let mut trigger_width = use_state(|| 0_f32);
        let mut hovering = use_state(|| false);
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let transition = use_animation_transition(open, |from: bool, to| {
            AnimNum::new(f32::from(u8::from(from)), f32::from(u8::from(to)))
                .time(150)
                .function(Function::Cubic)
                .ease(Ease::Out)
        });
        let select_theme = get_theme!(&None, SelectThemePreference, "select");

        let titlebar = *self == Self::Titlebar;
        let expanded = titlebar;
        let devices = {
            let model = context.read();
            let current = model.current();
            model
                .devices
                .iter()
                .enumerate()
                .map(|(index, device)| {
                    (
                        device.profile.clone(),
                        current.is_some_and(|selected| selected.profile.id == device.profile.id),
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
            .width(Size::flex(1.))
            .horizontal()
            .content(Content::flex())
            .cross_align(Alignment::Center)
            .spacing(6.)
            .child(
                Self::device_icon(connected, accent)
                    .width(Size::px(14.))
                    .height(Size::px(14.)),
            )
            .child(label().text(selected).width(Size::flex(1.)).max_lines(1));

        let items =
            |el: &mut Vec<Element>| {
                el.extend(devices.into_iter().map(
                    move |(profile, selected, connected, accent)| {
                        let id = profile.id.clone();
                        let on_press = move |_| {
                            open.set_if_modified(false);
                            navigation.select(context, id.clone());
                        };

                        MenuItem::new()
                            .key(&profile.id)
                            .selected(selected)
                            .on_press(on_press)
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
                    let on_press = move |_| {
                        open.set_if_modified(false);
                        context.leave_session();
                    };

                    el.push(
                        MenuItem::new()
                            .on_press(on_press)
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
                let on_press = move |_| {
                    open.set_if_modified(false);
                    navigation.show_devices();
                };

                el.push(
                    MenuItem::new()
                        .on_press(on_press)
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
                .width(Size::px(200.))
                .padding((8., 18.))
                .list_match_width(true)
                .selected_item(selected_item);
            items(select.children_mut());
            return select.into_element();
        }

        let progress = transition.read().value();

        let on_pointer_enter = move |_| hovering.set_if_modified(true);

        let on_pointer_leave = move |_| hovering.set_if_modified(false);

        let on_press = move |event: Event<PressEventData>| {
            event.prevent_default();
            event.stop_propagation();
            a11y_id.request_focus();
            open.toggle();
        };

        let on_sized =
            move |event: Event<SizedEventData>| trigger_width.set_if_modified(event.area.width());

        rect()
            .width(Size::fill())
            .on_sized(on_sized)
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
                    .on_pointer_enter(on_pointer_enter)
                    .on_pointer_leave(on_pointer_leave)
                    .on_press(on_press)
                    .child(selected_item)
                    .child(
                        SvgViewer::new(lucide::chevron_down())
                            .width(Size::px(12.))
                            .height(Size::px(12.))
                            .rotation(progress * 180.)
                            .stroke(select_theme.arrow_fill),
                    ),
            )
            .maybe(open(), |el| {
                let on_close = move |()| open.set_if_modified(false);

                let mut menu = Menu::new().on_close(on_close);
                items(menu.children_mut());
                let on_pointer_down = |event: Event<PointerEventData>| event.stop_propagation();

                el.child(
                    rect()
                        .width(Size::px(0.))
                        .height(Size::px(0.))
                        .offset_y(4. * progress)
                        .opacity(progress)
                        .on_pointer_down(on_pointer_down)
                        .child(menu),
                )
            })
            .into_element()
    }
}

fn menu_row(icon: SvgViewer, title: String, selected: bool, titlebar: bool) -> Rect {
    rect()
        .width(Size::fill())
        .maybe(!titlebar, |el| el.min_height(Size::px(24.)))
        .horizontal()
        .content(Content::flex())
        .cross_align(Alignment::Center)
        .spacing(6.)
        .child(icon.width(Size::px(14.)).height(Size::px(14.)))
        .child(label().text(title).width(Size::flex(1.)).max_lines(1))
        .maybe_child(selected.then(|| {
            SvgViewer::new(lucide::check())
                .width(Size::px(14.))
                .height(Size::px(14.))
        }))
}
