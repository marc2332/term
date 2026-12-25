use freya::icons::lucide;
use freya::material_design::RippleExt;
use freya::prelude::*;

use crate::shell::workspace::tab_bar::TRAILING_INSET;

pub(super) const SECTION_HEIGHT: f32 = 28.;
const HEADER_ACTION_SIZE: f32 = 20.;

pub(super) fn section_button() -> Button {
    Button::new()
        .flat()
        .compact()
        .width(Size::fill())
        .height(Size::px(SECTION_HEIGHT))
        .color((200, 200, 200))
}

pub(super) fn section_heading(
    name: String,
    collapsed: bool,
    compact: bool,
    icon: Option<SvgViewer>,
) -> Rect {
    let chevron = SvgViewer::new(if collapsed {
        lucide::chevron_right()
    } else {
        lucide::chevron_down()
    })
    .width(Size::px(14.))
    .height(Size::px(14.))
    .stroke((150, 150, 150));

    if compact {
        rect().expanded().center().a11y_alt(name).child(chevron)
    } else {
        rect()
            .width(Size::fill())
            .horizontal()
            .content(Content::flex())
            .cross_align(Alignment::Center)
            .padding((0., TRAILING_INSET, 0., 0.))
            .spacing(6.)
            .child(chevron)
            .maybe_child(icon)
            .child(
                label()
                    .text(name)
                    .width(Size::flex(1.))
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            )
    }
}

pub(super) fn hover_action_slot(
    hovered: bool,
    icon: SvgViewer,
    tooltip: &'static str,
    on_press: impl FnMut(Event<PressEventData>) + 'static,
) -> Rect {
    rect()
        .width(Size::px(HEADER_ACTION_SIZE))
        .height(Size::px(HEADER_ACTION_SIZE))
        .center()
        .maybe(hovered, |slot| {
            slot.child(header_action(icon, tooltip, on_press))
        })
}

pub(super) fn header_action(
    icon: SvgViewer,
    tooltip: &'static str,
    on_press: impl FnMut(Event<PressEventData>) + 'static,
) -> impl IntoElement {
    TooltipContainer::new(Tooltip::new_text(tooltip))
        .position(AttachedPosition::Top)
        .child(
            Button::new()
                .flat()
                .width(Size::px(HEADER_ACTION_SIZE))
                .height(Size::px(HEADER_ACTION_SIZE))
                .compact()
                .rounded_full()
                .on_press(on_press)
                .ripple()
                .child(
                    icon.width(Size::px(14.))
                        .height(Size::px(14.))
                        .stroke((150, 150, 150))
                        .a11y_alt(tooltip),
                ),
        )
}
