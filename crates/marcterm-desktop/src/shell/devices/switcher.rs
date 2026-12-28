use freya::icons::lucide;
use freya::material_design::RippleExt;
use freya::prelude::*;

use marcterm_ui::{AppTheme, remote::ClientContext};

use crate::shell::devices::ClientNavigation;

#[derive(PartialEq)]
pub struct DevicePicker;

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

    fn row(icon: SvgViewer, title: impl Into<String>) -> Rect {
        rect()
            .width(Size::fill())
            .horizontal()
            .content(Content::flex())
            .cross_align(Alignment::Center)
            .spacing(6.)
            .child(icon.width(Size::px(14.)).height(Size::px(14.)))
            .child(
                label()
                    .text(title.into())
                    .width(Size::flex(1.))
                    .max_lines(1),
            )
    }

    // Freya's MenuItem only closes the dropdown on pointer activation.
    fn close_on_keyboard(event: &Event<PressEventData>) {
        if matches!(event.data(), PressEventData::Keyboard(_)) {
            let group = consume_context::<MenuGroup>();
            event.prevent_default();
            group.group_id.request_focus();
            if let Some(on_close) = group.on_close {
                on_close.call(());
            }
        }
    }
}

impl Component for DevicePicker {
    fn render(&self) -> impl IntoElement {
        let context = use_hook(ClientContext::get);
        let navigation = use_hook(ClientNavigation::get);
        let theme = use_theme();

        let on_manage = move |event: Event<PressEventData>| {
            Self::close_on_keyboard(&event);
            navigation.show_devices();
        };

        let model = context.read();
        let current = model.current();
        let selected_index = current.and_then(|current| {
            model
                .devices
                .iter()
                .position(|device| current.profile.id == device.profile.id)
        });
        let selected_item = selected_index.map_or_else(
            || {
                Self::row(
                    Self::device_icon(false, theme.read().color(ColorRole::TextPlaceholder)),
                    "Select device",
                )
            },
            |index| {
                let device = &model.devices[index];
                Self::row(
                    Self::device_icon(device.connection.is_some(), AppTheme::device_accent(index)),
                    device.profile.name.clone(),
                )
            },
        );
        let options = model.devices.iter().enumerate().map(|(index, device)| {
            let selected = selected_index == Some(index);
            let icon =
                Self::device_icon(device.connection.is_some(), AppTheme::device_accent(index));
            let id = device.profile.id.clone();
            let on_press = move |event: Event<PressEventData>| {
                Self::close_on_keyboard(&event);
                navigation.select(context, id.clone());
            };

            MenuItem::new()
                .key(&device.profile.id)
                .selected(selected)
                .on_press(on_press)
                .ripple()
                .child(
                    Self::row(icon, device.profile.name.clone()).maybe(selected, |row| {
                        row.child(
                            SvgViewer::new(lucide::check())
                                .width(Size::px(14.))
                                .height(Size::px(14.)),
                        )
                    }),
                )
        });

        Select::new()
            .theme(SelectThemePartial {
                width: Some(Size::fill().into()),
                padding: Some(Gaps::new(5., 6., 5., 10.).into()),
                ..Default::default()
            })
            .selected_item(selected_item.width(Size::flex(1.)))
            .list_match_width(true)
            .children(options)
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(1.))
                    .margin((5., 2.))
                    .background(theme.read().color(ColorRole::Border)),
            )
            .child(
                MenuItem::new()
                    .on_press(on_manage)
                    .ripple()
                    .child(Self::row(
                        SvgViewer::new(lucide::layout_grid()),
                        "Manage devices",
                    )),
            )
    }
}
