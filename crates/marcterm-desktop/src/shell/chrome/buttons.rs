use freya::material_design::RippleExt;
use freya::prelude::*;

pub(in crate::shell) fn welcome_button(
    icon: SvgViewer,
    text: &'static str,
    flat: bool,
    enabled: bool,
    on_press: impl FnMut(Event<PressEventData>) + 'static,
) -> impl IntoElement {
    Button::new()
        .maybe(flat, |el| el.flat())
        .enabled(enabled)
        .on_press(on_press)
        .ripple()
        .color((230, 230, 230))
        .child(
            rect()
                .horizontal()
                .spacing(6.)
                .cross_align(Alignment::Center)
                .child(
                    icon.width(Size::px(16.))
                        .height(Size::px(16.))
                        .stroke((220, 220, 220)),
                )
                .child(text),
        )
}
