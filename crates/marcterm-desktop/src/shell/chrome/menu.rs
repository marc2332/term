use freya::prelude::*;

pub(in crate::shell) fn menu_item(
    icon: SvgViewer,
    text: impl Into<String>,
    mut action: impl FnMut() + 'static,
) -> MenuButton {
    let text = text.into();
    let on_press = move |e: Event<PressEventData>| {
        e.stop_propagation();
        e.prevent_default();
        ContextMenu::close();
        action();
    };

    MenuButton::new()
        .on_press(on_press)
        .child(menu_label(icon, text))
}

pub(in crate::shell) fn menu_separator(color: Color) -> impl IntoElement {
    rect()
        .width(Size::fill_minimum())
        .height(Size::px(1.))
        .margin((5., 10.))
        .background(color)
}

pub(in crate::shell) fn menu_label(icon: SvgViewer, text: impl Into<String>) -> impl IntoElement {
    rect()
        .horizontal()
        .spacing(8.)
        .cross_align(Alignment::Center)
        .child(icon.width(Size::px(14.)).height(Size::px(14.)))
        .child(text.into())
}
