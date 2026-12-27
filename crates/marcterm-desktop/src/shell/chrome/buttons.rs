use freya::icons::lucide;
use freya::prelude::*;

pub(in crate::shell) fn remove_button(
    stroke: impl Into<Color>,
    on_press: impl FnMut(Event<PressEventData>) + 'static,
) -> impl IntoElement {
    let stroke = stroke.into();
    Button::new()
        .flat()
        .width(Size::px(22.))
        .height(Size::px(22.))
        .compact()
        .rounded_full()
        .on_press(on_press)
        .child(
            SvgViewer::new(lucide::x())
                .width(Size::px(14.))
                .height(Size::px(14.))
                .stroke(stroke),
        )
}
